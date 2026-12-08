//! Headless UI preparation only: identical visible text/range, no presentation.
use std::time::Instant;

const ROWS: usize = 100_000;
const ROW_H: f32 = 20.0;
const VIEW_H: f32 = 200.0;
const WIDTH: f32 = 400.0;
const STEPS: usize = 2_000;
const VISIBLE: usize = (VIEW_H / ROW_H) as usize;

#[derive(Default)]
struct Model {
    first: usize,
    built: usize,
}
enum List {}
impl irui::Program for List {
    type Model = Model;
    type Msg = ();

    fn update(_: &mut Model, _: ()) {}

    fn view(model: &mut Model, ui: &mut irui::Ui<'_, ()>) {
        model.built = 0;
        // Keep the viewport at zero and page the data, not the geometry.
        ui.virtual_list(ROWS, ROW_H, 0.0, VIEW_H, |ui, i| {
            assert_eq!(i, model.built);
            model.built += 1;
            let id = model.first + i;
            ui.key(id as u64);
            ui.label_styled(&format!("Row {id}"), irui::Style::default().height(ROW_H));
        });
    }
}

fn first_row(step: usize) -> usize {
    1_000 + step * 19 % 97_000
}

fn sample(steps: usize, mut draw: impl FnMut(usize, bool)) -> (f64, f64) {
    let mut timings = Vec::with_capacity(steps);
    for step in 0..steps {
        let first = first_row(step);
        let start = Instant::now();
        draw(first, false);
        timings.push(start.elapsed().as_secs_f64() * 1e6);
    }
    timings.sort_unstable_by(f64::total_cmp);
    (timings[steps / 2], timings[(steps * 95).div_ceil(100) - 1])
}

// Callgrind toggles collection on this scope only: no setup, checks of
// viewport bounds, warm-up, or per-frame clock reads.
#[inline(never)]
fn count_frames(mut draw: impl FnMut(usize, bool)) {
    for step in 0..STEPS {
        draw(first_row(step), false);
    }
}

fn main() {
    let mode = std::env::args().nth(1);
    assert!(
        matches!(
            mode.as_deref(),
            None | Some("--count-irui" | "--count-fastframe")
        ),
        "expected --count-irui, --count-fastframe, or no argument"
    );
    let mut app = irui::App::<List>::new(Model::default(), irui::Size::new(WIDTH, VIEW_H));
    // App paints a CPU framebuffer even when GPU draw is a no-op.
    // Disable only raster output, not the nonzero layout viewport.
    app.renderer.resize(0, 0);
    let mut device = irui::NullGpu::default();
    let input = irui::FrameInput::default();
    let mut irui = |first, check_bounds| {
        app.model.first = first;
        let result = app.frame_with(&input, &mut device);
        assert!(!result.skipped);
        assert_eq!(app.model.built, VISIBLE);
        if check_bounds {
            assert!(app.renderer.fb.is_empty());
            for i in first..first + VISIBLE {
                let rect = app.find_rect(&format!("Row {i}")).expect("IRUI row");
                assert!(rect.x >= 0.0 && rect.x + rect.w <= WIDTH);
                assert!(rect.y >= 0.0 && rect.y + rect.h <= VIEW_H);
            }
        }
        std::hint::black_box(result);
    };

    let ctx = egui::Context::default();
    let mut fastframe = |first, check_bounds| {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIDTH, VIEW_H),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut built = 0;
            fastframe_ui::VirtualList::new(ROWS)
                .row_height(ROW_H)
                .overscan(0)
                .row_id(|i| first + i)
                .max_height(VIEW_H)
                .scrollable(|s| s.mode(fastframe_ui::ScrollbarMode::Hidden))
                .show(ui, |ui, i| {
                    assert_eq!(i, built);
                    built += 1;
                    let label = ui.label(format!("Row {}", first + i));
                    if check_bounds {
                        let viewport =
                            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(WIDTH, VIEW_H));
                        assert!(viewport.contains_rect(label.rect));
                        assert!(ui.clip_rect().contains_rect(label.rect));
                    }
                });
            assert_eq!(built, VISIBLE);
        });
        // The benchmark discards renderer output, including texture uploads.
        output.textures_delta.clear();
        std::hint::black_box(output.shapes);
    };

    sample(128, &mut irui);
    sample(128, &mut fastframe);
    for step in 0..STEPS {
        irui(first_row(step), true);
        fastframe(first_row(step), true);
    }
    if let Some(mode) = mode.as_deref() {
        if mode == "--count-irui" {
            count_frames(&mut irui);
        } else {
            count_frames(&mut fastframe);
        }
        println!("{mode}: {STEPS} frames, {VISIBLE} visible rows per frame");
        return;
    }
    println!("100k rows, {VISIBLE} visible, {STEPS} changed frames per sample (microseconds)");
    for trial in 0..6 {
        let (i, f) = if trial % 2 == 0 {
            (sample(STEPS, &mut irui), sample(STEPS, &mut fastframe))
        } else {
            let f = sample(STEPS, &mut fastframe);
            (sample(STEPS, &mut irui), f)
        };
        println!(
            "IRUI p50/p95: {:.2}/{:.2} | Fastframe: {:.2}/{:.2}",
            i.0, i.1, f.0, f.1
        );
    }
}
