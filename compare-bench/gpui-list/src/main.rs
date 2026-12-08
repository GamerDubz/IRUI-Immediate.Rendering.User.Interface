use gpui::{
    AppContext as _, Context, IntoElement, Render, ScrollStrategy, Styled as _, TestAppContext,
    TestDispatcher, UniformListScrollHandle, Window, WindowHandle, div,
    prelude::ParentElement as _, px, size, uniform_list,
};
use std::{cell::RefCell, hint::black_box, rc::Rc, time::Instant};

const ROWS: usize = 100_000;
const WIDTH: f32 = 320.0;
const VISIBLE: usize = 10;
const ROW_H: f32 = 28.0;
const HEIGHT: f32 = ROW_H * VISIBLE as f32;
const FRAMES: usize = 480;

fn text(index: usize) -> String {
    format!("Row {index:05}")
}

fn trace(frame: usize) -> usize {
    // Alternating forward and backward scroll bursts. This is a row-aligned
    // offset trace, not paging fake data through a top-of-list viewport.
    let step = frame % 120;
    1_000 + step.min(120 - step) + (frame / 120) * 300
}

struct IruiList;
impl irui::Program for IruiList {
    type Model = usize;
    type Msg = ();

    fn update(_: &mut usize, _: ()) {}

    fn view(first: &mut usize, ui: &mut irui::Ui<'_, ()>) {
        // The gallery's fixed-height window displays only the current slice.
        for index in *first..*first + VISIBLE {
            ui.key(index as u64);
            ui.label_styled(&text(index), irui::Style::default().height(ROW_H));
        }
    }
}

type VisibleRows = Rc<RefCell<Option<Vec<(usize, f32)>>>>;

struct GpuiList {
    scroll: UniformListScrollHandle,
    visible_rows: VisibleRows,
}

impl Render for GpuiList {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let visible_rows = self.visible_rows.clone();
        uniform_list("rows", ROWS, move |range, _, _| {
            let inspect = visible_rows.borrow().is_some();
            range
                .map(|index| {
                    let row = div().w(px(WIDTH)).h(px(ROW_H)).child(text(index));
                    if inspect {
                        let rows = visible_rows.clone();
                        row.on_children_prepainted(move |children, window, _| {
                            let label = children[0];
                            let clip = window.content_mask().bounds;
                            if label.intersects(&clip) {
                                assert!(clip.contains(&label.origin));
                                assert!(label.right() <= clip.right());
                                assert!(label.bottom() <= clip.bottom());
                                rows.borrow_mut()
                                    .as_mut()
                                    .unwrap()
                                    .push((index, (label.origin.y - clip.origin.y).into()));
                            }
                        })
                    } else {
                        row
                    }
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .text_size(px(14.0))
    }
}

struct GpuiBench {
    cx: TestAppContext,
    window: WindowHandle<GpuiList>,
    scroll: UniformListScrollHandle,
    rows: VisibleRows,
}

impl GpuiBench {
    fn new() -> Self {
        let text_system = gpui_platform::current_platform(true).text_system();
        let mut cx =
            TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system);
        cx.disable_accessibility();
        let scroll = UniformListScrollHandle::new();
        let rows = Rc::new(RefCell::new(None));
        let window = cx.add_window({
            let scroll = scroll.clone();
            let visible_rows = rows.clone();
            move |_, _| GpuiList {
                scroll,
                visible_rows,
            }
        });
        cx.simulate_window_resize(window.into(), size(px(WIDTH), px(HEIGHT)));
        cx.run_until_parked();
        Self {
            cx,
            window,
            scroll,
            rows,
        }
    }

    fn frame(&mut self, first: usize) -> f64 {
        self.scroll
            .scroll_to_item_strict(first, ScrollStrategy::Top);
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                let start = Instant::now();
                // Constructs the next scene without presenting it.
                window.draw(cx).clear(cx);
                start.elapsed().as_secs_f64() * 1e6
            })
            .unwrap()
    }

    fn check_visible(&mut self, first: usize) {
        *self.rows.borrow_mut() = Some(Vec::new());
        self.frame(first);
        let seen = self.rows.borrow_mut().take().unwrap();
        assert_rows(first, &seen);
    }
}

fn assert_rows(first: usize, seen: &[(usize, f32)]) {
    assert_eq!(seen.len(), VISIBLE);
    for (row, &(index, y)) in seen.iter().enumerate() {
        assert_eq!(index, first + row);
        assert_eq!(y, row as f32 * ROW_H);
    }
}

fn egui_frame(ctx: &egui::Context, first: usize, mut seen: Option<&mut Vec<(usize, f32)>>) -> f64 {
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(WIDTH, HEIGHT));
    let input = egui::RawInput {
        screen_rect: Some(viewport),
        ..Default::default()
    };
    let start = Instant::now();
    let output = ctx.run_ui(input, |ui| {
        if let Some(seen) = seen.as_deref_mut() {
            seen.clear();
        }
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let area = egui::ScrollArea::vertical()
            .vertical_scroll_offset(first as f32 * ROW_H)
            .content_margin(0)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false; 2])
            .show_rows(ui, ROW_H, ROWS, |ui, range| {
                for index in range {
                    let (row, _) =
                        ui.allocate_exact_size(egui::vec2(WIDTH, ROW_H), egui::Sense::hover());
                    let mut label_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(row)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    let label = label_ui.label(egui::RichText::new(text(index)).size(14.0));
                    // show_rows builds one boundary overscan row; only visible rows count.
                    if let Some(seen) = seen.as_deref_mut()
                        && row.intersect(viewport).is_positive()
                    {
                        assert_eq!(row.size(), egui::vec2(WIDTH, ROW_H));
                        assert!(label.rect.is_positive());
                        assert!(viewport.contains_rect(label.rect));
                        assert!(ui.clip_rect().contains_rect(label.rect));
                        seen.push((index, row.min.y));
                    }
                }
            });
        if seen.is_some() {
            assert_eq!(area.inner_rect, viewport);
        }
    });
    black_box(output.shapes);
    start.elapsed().as_secs_f64() * 1e6
}

fn measure(mut frame: impl FnMut(usize) -> f64) -> (f64, f64) {
    let mut samples: Vec<_> = (0..FRAMES).map(|i| frame(trace(i))).collect();
    samples.sort_unstable_by(f64::total_cmp);
    (
        samples[FRAMES / 2],
        samples[(FRAMES * 95).div_ceil(100) - 1],
    )
}

fn main() {
    let mut irui = irui::App::<IruiList>::new(0, irui::Size::new(WIDTH, HEIGHT));
    irui.set_text_system(Rc::new(irui::CosmicTextSystem::new()));
    // Match GPUI's scene-only stage: keep real layout bounds but give the
    // built-in CPU rasterizer no pixels. NullGpu counts prepared batches.
    irui.renderer.resize(0, 0);
    let mut gpu = irui::NullGpu::default();
    let input = irui::FrameInput::default();
    let mut gpui = GpuiBench::new();
    let egui = egui::Context::default();

    for first in [0, ROWS - VISIBLE]
        .into_iter()
        .chain((0..FRAMES).map(trace))
    {
        irui.model = first;
        assert!(!irui.frame_with(&input, &mut gpu).skipped);
        assert_eq!(
            irui.scene_texts(),
            (first..first + VISIBLE).map(text).collect::<Vec<_>>()
        );
        for (row, index) in (first..first + VISIBLE).enumerate() {
            let label = irui.find_rect(&text(index)).expect("IRUI row label");
            assert_eq!(label.y, row as f32 * ROW_H);
            assert_eq!(label.h, ROW_H);
            assert!(label.x >= 0.0 && label.x + label.w <= WIDTH);
        }
        gpui.check_visible(first);
        let mut seen = Vec::new();
        egui_frame(&egui, first, Some(&mut seen));
        assert_rows(first, &seen);
    }
    assert_eq!(irui.renderer.pixels_written, 0);

    let mut run_irui = |first| {
        irui.model = first;
        let start = Instant::now();
        black_box(irui.frame_with(&input, &mut gpu));
        start.elapsed().as_secs_f64() * 1e6
    };
    println!("{ROWS} rows; {VISIBLE} visible; {WIDTH}×{HEIGHT}; timings in µs (p50/p95)");
    // Each framework runs in each position twice, with both preceding orders.
    for order in [
        [0, 1, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
        [0, 2, 1],
        [1, 0, 2],
    ] {
        let mut results = [(0.0, 0.0); 3];
        for framework in order {
            results[framework] = match framework {
                0 => measure(&mut run_irui),
                1 => measure(|first| gpui.frame(first)),
                _ => measure(|first| egui_frame(&egui, first, None)),
            };
        }
        let [i, g, e] = results;
        println!(
            "IRUI: {:.2}/{:.2} | GPUI: {:.2}/{:.2} | egui: {:.2}/{:.2}",
            i.0, i.1, g.0, g.1, e.0, e.1
        );
    }
}

#[cfg(test)]
mod dependency_tests;
