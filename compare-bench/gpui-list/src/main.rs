use gpui::{
    AppContext as _, Context, IntoElement, Pixels, Render, ScrollHandle, Size, Styled as _,
    TestAppContext, TestDispatcher, Window, WindowHandle, div, point, prelude::ParentElement as _,
    px, size,
};
use gpui_base::{VirtualListScrollHandle, v_virtual_list};
use std::{cell::RefCell, hint::black_box, rc::Rc, time::Instant};

const ROWS: usize = 100_000;
const WIDTH: f32 = 320.0;
const VISIBLE: usize = 10;
const ROW_H: f32 = 28.0;
const HEIGHT: f32 = ROW_H * VISIBLE as f32;
const FRAMES: usize = 480;
const REPEATS: usize = 6;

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

type VisibleRows = Rc<RefCell<Option<Vec<usize>>>>;

struct GpuiList {
    sizes: Rc<Vec<Size<Pixels>>>,
    scroll: VirtualListScrollHandle,
    visible_rows: VisibleRows,
}

impl Render for GpuiList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_virtual_list(
            cx.entity(),
            "rows",
            self.sizes.clone(),
            |list, range, _, _| {
                let inspect = list.visible_rows.borrow().is_some();
                range
                    .map(|index| {
                        let row = div().w(px(WIDTH)).h(px(ROW_H)).child(text(index));
                        if inspect {
                            let rows = list.visible_rows.clone();
                            row.on_children_prepainted(move |children, window, _| {
                                let label = children[0];
                                let clip = window.content_mask().bounds;
                                if label.intersects(&clip) {
                                    assert!(clip.contains(&label.origin));
                                    assert!(label.right() <= clip.right());
                                    assert!(label.bottom() <= clip.bottom());
                                    rows.borrow_mut().as_mut().unwrap().push(index);
                                }
                            })
                        } else {
                            row
                        }
                    })
                    .collect()
            },
        )
        .track_scroll(&self.scroll)
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .text_size(px(14.0))
    }
}

struct GpuiBench {
    cx: TestAppContext,
    window: WindowHandle<GpuiList>,
    scroll: ScrollHandle,
    rows: VisibleRows,
}

impl GpuiBench {
    fn new() -> Self {
        let text_system = gpui_platform::current_platform(true).text_system();
        let mut cx =
            TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system);
        cx.disable_accessibility();
        let scroll = VirtualListScrollHandle::new();
        let rows = Rc::new(RefCell::new(None));
        let window = cx.add_window({
            let scroll = scroll.clone();
            let visible_rows = rows.clone();
            move |_, _| GpuiList {
                sizes: Rc::new(vec![size(px(WIDTH), px(ROW_H)); ROWS]),
                scroll,
                visible_rows,
            }
        });
        cx.simulate_window_resize(window.into(), size(px(WIDTH), px(HEIGHT)));
        cx.run_until_parked();
        Self {
            cx,
            window,
            scroll: scroll.base_handle().clone(),
            rows,
        }
    }

    fn frame(&mut self, first: usize) -> f64 {
        self.scroll
            .set_offset(point(px(0.0), px(-(first as f32) * ROW_H)));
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
        assert_eq!(seen, (first..first + VISIBLE).collect::<Vec<_>>());
    }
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
    }
    assert_eq!(irui.renderer.pixels_written, 0);

    let mut run_irui = |first| {
        irui.model = first;
        let start = Instant::now();
        black_box(irui.frame_with(&input, &mut gpu));
        start.elapsed().as_secs_f64() * 1e6
    };
    println!("{ROWS} rows; {VISIBLE} visible; {WIDTH}×{HEIGHT}; timings in µs (p50/p95)");
    for trial in 0..REPEATS {
        let (i, g) = if trial % 2 == 0 {
            (measure(&mut run_irui), measure(|first| gpui.frame(first)))
        } else {
            let g = measure(|first| gpui.frame(first));
            (measure(&mut run_irui), g)
        };
        println!(
            "IRUI: {:.2}/{:.2} | GPUI Kit: {:.2}/{:.2}",
            i.0, i.1, g.0, g.1
        );
    }
}

#[cfg(test)]
mod dependency_tests;
