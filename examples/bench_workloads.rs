//! Headless dashboard, input, resize, animation, and churn workloads.
mod bench_support;

use bench_support::{configure_text, measure};
use irui::*;

const WIDTH: f32 = 900.0;
const HEIGHT: f32 = 700.0;
const WARMUP: usize = 24;
const FRAMES: usize = 240;

#[derive(Default)]
struct Dashboard {
    tick: usize,
    animate: bool,
    long_churn: bool,
    #[cfg(feature = "window")]
    gpu: Option<GpuWorkload>,
}

#[cfg(feature = "window")]
enum GpuWorkload {
    Update,
    FullRedraw,
    Table(TableState),
}

impl ImmediateApp for Dashboard {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
        #[cfg(feature = "window")]
        if let Some(workload) = &mut self.gpu {
            match workload {
                GpuWorkload::Table(state) => {
                    CentralPanel::default().show(ui, |ui| {
                        Table::new("gpu benchmark")
                            .columns([
                                Column::fixed(120.0).header("ID"),
                                Column::remainder().header("Status"),
                            ])
                            .show(ui, state, 100_000, |index, row| {
                                row.cell(|ui| ui.label(format!("svc-{index:05}")));
                                row.cell(|ui| ui.label("Ready"));
                            });
                    });
                    return;
                }
                GpuWorkload::FullRedraw => {
                    ui.root_style(Style::default().bg(if self.tick.is_multiple_of(2) {
                        Color::rgb(30, 38, 52)
                    } else {
                        Color::rgb(60, 43, 38)
                    }))
                }
                GpuWorkload::Update => {}
            }
        }
        if self.long_churn {
            ui.column(Style::default(), |ui| {
                for row in 0..40 {
                    let color = Color::from_hex((self.tick * 40 + row) as u32);
                    ui.label_styled(
                        format!(
                            "event {}: service {row:02} polled the status endpoint and updated the local cache after processing the previous request",
                            self.tick
                        ),
                        Style::default().fg(color),
                    );
                }
            });
            return;
        }
        if self.animate {
            ui.grid(
                10,
                Style::default().gap(3.0 + (self.tick % 2) as f32 * 3.0),
                |ui| {
                    for card in 0..120 {
                        ui.motion(card, Spring::critically_damped(0.0, 0.0, 16.0));
                        ui.label_styled(
                            "spring",
                            Style::default().size(64.0, 20.0 + (self.tick % 2) as f32 * 8.0),
                        );
                    }
                },
            );
            return;
        }
        ui.horizontal(|ui| {
            ui.column(Style::default().size(336.0, 410.0).clip(), |ui| {
                let card = Style::default()
                    .size(310.0, 198.0)
                    .padding_all(10.0)
                    .gap(5.0)
                    .radius(10.0)
                    .border(Color::WHITE)
                    .shadow(Shadow::soft())
                    .bg(Color::rgb(42, 60, 78));
                ui.column(card.clone().opacity(0.85), |ui| {
                    ui.image("telemetry", Style::default().size(140.0, 34.0));
                    ui.label_styled(
                        format!("Sample {} · Résumé, Καλημέρα, مرحباً. The wrapped status paragraph covers several scripts and line breaks in the right-sized card.", self.tick),
                        Style::default().width(270.0).font_size(16.0),
                    );
                });
                ui.column(card.clip(), |ui| {
                    ScrollArea::vertical().show(ui, |ui| {
                        for row in 0..30 {
                            ui.label(format!("Event details {row:02}"));
                        }
                    });
                });
            });
            ui.grid(6, Style::default().size(500.0, 360.0).gap(4.0), |ui| {
                for button in 0..60 {
                    ui.button(format!("Action {button:02}"));
                }
            });
        });
    }
}

fn main() {
    if std::env::args().any(|arg| arg == "--gpu") {
        #[cfg(feature = "window")]
        return gpu();
        #[cfg(not(feature = "window"))]
        panic!("--gpu requires the window feature");
    }
    if std::env::args().any(|arg| arg == "--long-churn") {
        let mut app = App::<Immediate<Dashboard>>::new(
            Dashboard {
                long_churn: true,
                ..Default::default()
            },
            Size::new(WIDTH, HEIGHT),
        );
        configure_text(&mut app);
        measure(
            "changing text and styles (long tail)",
            WARMUP,
            10_000,
            || {
                app.model.tick += 1;
                assert!(!app.frame(&FrameInput::default()).skipped);
            },
        );
        println!("interner compactions={}", app.stats.interner_compactions);
        return;
    }

    let mut app = App::<Immediate<Dashboard>>::new(Dashboard::default(), Size::new(WIDTH, HEIGHT));
    configure_text(&mut app);
    app.register_image(
        "telemetry",
        ImageData::new(16, 16, [70, 142, 230, 172].repeat(16 * 16)).unwrap(),
    );
    let input = FrameInput::default();
    app.frame(&input);
    let points: Vec<_> = (0..60)
        .map(|button| {
            let r = app
                .find_rect(&format!("Action {button:02}"))
                .expect("laid-out button");
            Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0)
        })
        .collect();
    let mut pointer = 0;
    measure("pointer sweep over buttons", WARMUP, FRAMES, || {
        let stats = app.frame(&FrameInput {
            mouse: Some(points[pointer]),
            ..Default::default()
        });
        std::hint::black_box(app.cursor_icon());
        assert!(!stats.skipped && stats.damage_area > 0.0);
        pointer = (pointer + 1) % points.len();
    });
    measure(
        "clipped rich dashboard and wrapped Unicode",
        WARMUP,
        FRAMES,
        || {
            app.model.tick += 1;
            assert!(!app.frame(&input).skipped);
        },
    );
    let detail = app
        .find_rect("Event details 00")
        .expect("laid-out scroll content");
    let wheel_pointer = Point::new(detail.x + 8.0, detail.y + 5.0);
    let mut wheel_frame = 0;
    measure("wheel scroll in clipped card", WARMUP, FRAMES, || {
        let scroll = if wheel_frame % 40 < 20 { 12.0 } else { -12.0 };
        wheel_frame += 1;
        assert!(
            !app.frame(&FrameInput {
                mouse: Some(wheel_pointer),
                scroll_y: scroll,
                ..Default::default()
            })
            .skipped
        );
    });
    measure("alternating viewport resize", WARMUP, FRAMES, || {
        app.model.tick += 1;
        let size = if app.model.tick.is_multiple_of(2) {
            Size::new(WIDTH, HEIGHT)
        } else {
            Size::new(1280.0, 800.0)
        };
        app.resize(size);
        assert!(!app.frame(&input).skipped);
    });
    app.model.animate = true;
    measure(
        "120 springs with alternating targets",
        WARMUP,
        FRAMES,
        || {
            app.model.tick += 1;
            assert!(!app.frame(&input).skipped);
        },
    );
}

#[cfg(feature = "window")]
fn gpu() {
    let mut app = App::<Immediate<Dashboard>>::new(Dashboard::default(), Size::new(WIDTH, HEIGHT));
    let mut renderer =
        WgpuRenderer::new_offscreen(WIDTH as u32, HEIGHT as u32).expect("offscreen adapter");
    app.set_cpu_render(false);
    app.register_image(
        "telemetry",
        ImageData::new(16, 16, [70, 142, 230, 172].repeat(16 * 16)).unwrap(),
    );
    #[cfg(feature = "shaped-text")]
    {
        let text = std::rc::Rc::new(CosmicTextSystem::new());
        app.set_text_system(text.clone());
        renderer.set_dynamic_text_system(text);
    }
    let timestamps = renderer.enable_profiling();
    println!(
        "adapter={} gpu_timestamps={timestamps}",
        renderer.adapter_name
    );
    for (name, workload) in [
        ("wgpu offscreen update", GpuWorkload::Update),
        ("wgpu offscreen full redraw", GpuWorkload::FullRedraw),
        (
            "wgpu offscreen virtual table",
            GpuWorkload::Table(TableState::new()),
        ),
    ] {
        app.model.gpu = Some(workload);
        let mut submissions = Vec::with_capacity(FRAMES);
        let mut draws = Vec::with_capacity(FRAMES);
        let previous = renderer.frames_presented;
        for index in 0..WARMUP + FRAMES {
            app.model.tick += 1;
            if let Some(GpuWorkload::Table(state)) = &mut app.model.gpu {
                state.scroll_to_row(32 + (index % 48) * 31);
            }
            let start = std::time::Instant::now();
            let frame = app.frame_with(&FrameInput::default(), &mut renderer);
            let elapsed = start.elapsed().as_secs_f64() * 1e6;
            assert!(!frame.skipped);
            if index >= WARMUP {
                submissions.push(elapsed);
                if let Some(gpu_us) = renderer.last_gpu_us() {
                    draws.push(gpu_us);
                }
            }
        }
        assert_eq!(
            renderer.frames_presented - previous,
            (WARMUP + FRAMES) as u64
        );
        bench_support::report(name, submissions);
        if timestamps {
            assert_eq!(draws.len(), FRAMES);
            bench_support::report(&format!("{name} (device draw)"), draws);
        }
    }
}
