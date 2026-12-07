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
        ui.virtual_list(ROWS, ROW_H, model.first as f32 * ROW_H, VIEW_H, |ui, i| {
            assert_eq!(i, model.first + model.built);
            model.built += 1;
            ui.key(i as u64);
            ui.label_styled(&format!("Row {i}"), irui::Style::default().height(ROW_H));
        });
    }
}

fn sample(steps: usize, mut draw: impl FnMut(usize)) -> (f64, f64) {
    let mut timings = Vec::with_capacity(steps);
    for step in 0..steps {
        let first = 1_000 + step * 19 % 97_000;
        let start = Instant::now();
        draw(first);
        timings.push(start.elapsed().as_secs_f64() * 1e6);
    }
    timings.sort_unstable_by(f64::total_cmp);
    (timings[steps / 2], timings[(steps * 95).div_ceil(100) - 1])
}

fn main() {
    let mut app = irui::App::<List>::new(Model::default(), irui::Size::new(WIDTH, VIEW_H));
    let mut device = irui::NullGpu::default();
    let input = irui::FrameInput::default();
    let mut irui = |first| {
        app.model.first = first;
        let result = app.frame_with(&input, &mut device);
        assert!(!result.skipped);
        assert_eq!(app.model.built, VISIBLE);
        std::hint::black_box(result);
    };

    let ctx = egui::Context::default();
    let mut fastframe = |first| {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIDTH, VIEW_H),
            )),
            ..Default::default()
        };
        let output = ctx.run_ui(raw, |ui| {
            let mut built = 0;
            fastframe_ui::VirtualList::new(ROWS)
                .row_height(ROW_H)
                .overscan(0)
                .row_id(|i| i)
                .max_height(VIEW_H)
                .scrollable(|s| {
                    s.mode(fastframe_ui::ScrollbarMode::Hidden)
                        .vertical_scroll_offset(first as f32 * ROW_H)
                })
                .show(ui, |ui, i| {
                    assert_eq!(i, first + built);
                    built += 1;
                    ui.label(format!("Row {i}"));
                });
            assert_eq!(built, VISIBLE);
        });
        std::hint::black_box(output.shapes);
    };

    println!("100k rows, {VISIBLE} visible, {STEPS} changed frames per sample (microseconds)");
    sample(128, &mut irui);
    sample(128, &mut fastframe);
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
