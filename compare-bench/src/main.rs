//! Same program in three frameworks, measured on this machine (release):
//! a tick label plus 60 rows of (label, button, label, spacer). Every frame
//! the tick changes, so no framework can reuse the previous frame's output
//! wholesale. What is timed differs in kind and is labelled as such:
//!   irui — full pipeline: view + hash + layout + diff + scene + CPU paint
//!   egui   — begin_pass/end_pass layout + shape generation + tessellation to
//!            triangle meshes (excludes GPU upload/draw)
//!   iced   — view-tree construction only (layout/paint happen in its shell;
//!            this is a *lower bound* on an Iced frame), plus a whole-frame
//!            variant below (diff+layout+draw+tiny-skia paint to a pixmap)
//!   slint  — software-renderer whole frame into an RGB buffer
//!            (MinimalSoftwareWindow; excludes window presentation)
//! Median of 5 runs × 500 frames each.

use std::time::Instant;

slint::include_modules!();

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn bench<F: FnMut()>(name: &str, f: F) -> f64 {
    bench_n(name, 50, 500, 5, f)
}

fn bench_n<F: FnMut()>(name: &str, warmup: u32, iters: u32, nruns: usize, mut f: F) -> f64 {
    for _ in 0..warmup {
        f();
    }
    let mut runs = Vec::new();
    for _ in 0..nruns {
        let t0 = Instant::now();
        for _ in 0..iters {
            f();
        }
        runs.push(t0.elapsed().as_secs_f64() * 1e6 / iters as f64);
    }
    let m = median(runs);
    println!("{name:<52} {m:>9.1} us/frame");
    m
}

// --------------------------------------------------------------- IRUI

mod irui_bench {
    use irui::*;

    pub struct Model {
        pub tick: Signal<u64>,
    }
    #[derive(Clone)]
    pub enum Msg {
        #[allow(dead_code)]
        None,
    }
    pub struct App60;
    impl Program for App60 {
        type Model = Model;
        type Msg = Msg;
        fn update(_m: &mut Model, _msg: Msg) {}
        fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
            let t = m.tick.get();
            ui.column(
                Style::default()
                    .bg(Color::from_hex(0x16161e))
                    .padding_all(10.0)
                    .gap(4.0)
                    .grow(1.0),
                |ui| {
                    ui.label(&format!("frame tick {t}"));
                    for i in 0..60 {
                        ui.row(Style::default().gap(6.0), |ui| {
                            ui.label(&format!("row {i}"));
                            ui.button("open");
                            ui.label("ready");
                            ui.spacer(Style::default().grow(1.0));
                        });
                    }
                },
            );
        }
    }

    pub struct Bench {
        pub app: App<App60>,
        tick: u64,
    }
    impl Bench {
        pub fn new() -> Self {
            let mut b = Self {
                app: App::<App60>::new(
                    Model {
                        tick: Signal::new(0),
                    },
                    Size::new(900.0, 700.0),
                ),
                tick: 0,
            };
            b.app.frame(&FrameInput::default());
            b
        }
        pub fn tick_frame(&mut self) {
            self.tick += 1;
            self.app.model.tick.set(self.tick);
            self.app.frame(&FrameInput::default());
        }
        pub fn idle_frame(&mut self) {
            self.app.frame(&FrameInput::default());
        }
    }
}

// --------------------------------------------------------------- egui

fn egui_frame(ctx: &egui::Context, tick: u64) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::Vec2::new(900.0, 700.0),
        )),
        time: Some(tick as f64 / 60.0),
        predicted_dt: 1.0 / 60.0,
        ..Default::default()
    };
    ctx.begin_pass(input);
    ctx.root_ui(|ui| {
        ui.label(format!("frame tick {tick}"));
        for i in 0..60 {
            ui.horizontal(|ui| {
                ui.label(format!("row {i}"));
                let _ = ui.button("open");
                ui.label("ready");
            });
        }
    });
    let mut out = ctx.end_pass();
    let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
    std::hint::black_box(&prims);
    // This benchmark stops at tessellation and has no GPU texture uploader.
    out.textures_delta.clear();
}

#[test]
fn egui_tessellates_consecutive_headless_frames() {
    let context = egui::Context::default();
    egui_frame(&context, 1);
    egui_frame(&context, 2);
}

// --------------------------------------------------------------- Iced

#[derive(Debug, Clone)]
enum IcedMsg {
    #[allow(dead_code)]
    None,
}

type IcedElement<'a> = iced_core::Element<'a, IcedMsg, iced_core::Theme, iced_tiny_skia::Renderer>;

fn iced_view(tick: u64) -> IcedElement<'static> {
    use iced_widget::{button, row, text, Column, Space};
    let mut col = Column::new()
        .push(text(format!("frame tick {tick}")))
        .spacing(4)
        .padding(10);
    for i in 0..60 {
        let r: IcedElement<'_> = row![
            text(format!("row {i}")),
            button("open"),
            text("ready"),
            Space::new().width(iced_core::Length::Fill),
        ]
        .into();
        col = col.push(r);
    }
    col.into()
}

/// Whole-frame Iced driven by hand through the same sequence its runtime
/// uses: `diff` (reconcile widget tree state) -> `layout` -> `draw` into the
/// tiny-skia renderer -> paint layers into a real Pixmap. Excludes only
/// event handling and window presentation.
struct IcedBench {
    renderer: iced_tiny_skia::Renderer,
    tree: iced_core::widget::Tree,
    pixmap: tiny_skia::Pixmap,
    mask: tiny_skia::Mask,
    frames_seen: u64,
}

impl IcedBench {
    fn new() -> Self {
        Self {
            renderer: iced_tiny_skia::Renderer::new(
                iced_core::Font::default(),
                iced_core::Pixels(16.0),
            ),
            tree: iced_core::widget::tree::Tree::empty(),
            pixmap: tiny_skia::Pixmap::new(900, 700).unwrap(),
            mask: tiny_skia::Mask::new(900, 700).unwrap(),
            frames_seen: 0,
        }
    }

    fn frame(&mut self, tick: u64) -> u32 {
        self.frames_seen += 1;
        let mut el = iced_view(tick);
        el.as_widget_mut().diff(&mut self.tree);
        let limits = iced_core::layout::Limits::new(
            iced_core::Size::new(0.0, 0.0),
            iced_core::Size::new(900.0, 700.0),
        );
        let node = el
            .as_widget_mut()
            .layout(&mut self.tree, &self.renderer, &limits);
        let layout = iced_core::Layout::new(&node);
        let viewport_rect = iced_core::Rectangle::new(
            iced_core::Point::new(0.0, 0.0),
            iced_core::Size::new(900.0, 700.0),
        );
        el.as_widget().draw(
            &self.tree,
            &mut self.renderer,
            &iced_core::Theme::Dark,
            &iced_core::renderer::Style::default(),
            layout,
            iced_core::mouse::Cursor::Unavailable,
            &viewport_rect,
        );
        let viewport =
            iced_graphics::Viewport::with_physical_size(iced_core::Size::new(900, 700), 1.0);
        let binding = self.pixmap.data_mut();
        let mut pm = tiny_skia::PixmapMut::from_bytes(binding, 900, 700).unwrap();
        self.renderer.draw(
            &mut pm,
            &mut self.mask,
            &viewport,
            &[viewport_rect],
            iced_core::Color::WHITE,
        );
        self.pixmap
            .pixel(450, 350)
            .map(|p| p.red() as u32)
            .unwrap_or(0)
    }
}

// --------------------------------------------------------------- Slint (software whole-frame)

struct SlintPlatform(std::rc::Rc<slint::platform::software_renderer::MinimalSoftwareWindow>);

impl slint::platform::Platform for SlintPlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::platform::PlatformError>
    {
        Ok(self.0.clone())
    }
}

struct SlintBench {
    window: std::rc::Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
    ui: Bench,
    buffer: Vec<slint::Rgb8Pixel>,
    frames_seen: u64,
}

impl SlintBench {
    fn new() -> Self {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        slint::platform::set_platform(Box::new(SlintPlatform(window.clone())))
            .expect("set slint platform");
        let ui = Bench::new().expect("slint Bench::new");
        ui.set_tick(0);
        ui.show().expect("slint show");
        // Headless adapter starts at 0x0; without an explicit size the
        // software renderer early-outs every frame.
        let wref: &slint::platform::software_renderer::MinimalSoftwareWindow = &window;
        slint::platform::WindowAdapter::set_size(
            wref,
            slint::WindowSize::Physical(slint::PhysicalSize::new(900, 700)),
        );
        Self {
            window,
            ui,
            buffer: (0..900 * 700)
                .map(|_| slint::Rgb8Pixel::default())
                .collect(),
            frames_seen: 0,
        }
    }

    fn frame(&mut self, tick: u64) {
        self.ui.set_tick(tick as i32);
        // Explicit trait call: inherent Window::request_redraw (via Deref)
        // would bypass the adapter flag draw_if_needed checks.
        let w: &slint::platform::software_renderer::MinimalSoftwareWindow = &self.window;
        slint::platform::WindowAdapter::request_redraw(w);
        let buf = &mut self.buffer;
        let rendered = self.window.draw_if_needed(|renderer| {
            let bounds = renderer.render(buf.as_mut_slice(), 900).bounding_box_size();
            assert!(
                bounds.width > 0 && bounds.height > 0,
                "Slint returned an empty frame at tick {tick}"
            );
        });
        self.frames_seen += 1;
        assert!(rendered, "Slint skipped frame at tick {tick}");
    }
}

fn main() {
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    println!("same program (tick + 60 rows), 900x700, {profile}, this machine");
    println!("median of 5 runs x 500 frames\n");

    let mut fus = irui_bench::Bench::new();
    let f_tick = bench("irui  tick frame (full pipeline + CPU paint)", || {
        fus.tick_frame()
    });
    let f_idle = bench("irui  idle frame (identical -> skipped)", || {
        fus.idle_frame()
    });

    let ctx = egui::Context::default();
    let mut t = 0u64;
    let e_tick = bench("egui    tick frame (layout + shapes + tessellate)", || {
        t += 1;
        egui_frame(&ctx, t);
    });

    let mut it = 0u64;
    let i_view = bench("iced    view-tree build only (lower bound)", || {
        it += 1;
        let el = iced_view(it);
        std::hint::black_box(el);
    });

    let mut iced_whole = IcedBench::new();
    let mut checksum = 0u32;
    let i_whole = bench_n(
        "iced    whole frame (diff+layout+draw+paint)",
        10,
        30,
        3,
        || {
            it += 1;
            checksum = checksum.wrapping_add(iced_whole.frame(it));
        },
    );
    println!("  (iced pixmap checksum sample: {checksum:#x})");

    let mut slint_bench = SlintBench::new();
    let s_tick = bench("slint   tick frame (software render to buffer)", || {
        it += 1;
        slint_bench.frame(it);
    });

    println!("\nratios vs irui tick frame ({f_tick:.0} us):");
    println!("  egui tick / irui tick : {:.2}x", e_tick / f_tick);
    println!(
        "  iced view-build / irui: {:.2}x (iced excludes layout+paint)",
        i_view / f_tick
    );
    println!("  iced whole frame / irui: {:.2}x", i_whole / f_tick);
    println!("  slint software / irui   : {:.2}x", s_tick / f_tick);
    println!("  irui idle / irui tick: {:.3}x", f_idle / f_tick);
}
