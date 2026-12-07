use irui::{App, FrameInput, Program, Size, Style, Ui};
use serde_json::{json, Value};

#[derive(Clone)]
pub(super) enum Msg {
    Inc,
}

pub(super) struct CounterApp;

impl Program for CounterApp {
    type Model = i32;
    type Msg = Msg;

    fn update(m: &mut Self::Model, _msg: Msg) {
        *m += 1;
    }

    fn view(m: &mut Self::Model, ui: &mut Ui<'_, Msg>) {
        ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
            ui.label(&format!("count: {m}"));
            ui.button_msg("+", Msg::Inc);
        });
    }
}

const VIEWPORT: Size = Size { w: 400.0, h: 300.0 };

pub(super) fn demo_app() -> App<CounterApp> {
    build_demo(Size::ZERO)
}

pub(super) fn rendered_demo_app() -> App<CounterApp> {
    build_demo(VIEWPORT)
}

fn build_demo(framebuffer: Size) -> App<CounterApp> {
    // Inspect the same logical scene without allocating or filling pixels.
    let mut app = App::<CounterApp>::new(0, framebuffer);
    app.viewport = VIEWPORT;
    app.frame(&FrameInput::default());
    app
}

pub(super) fn version() -> String {
    format!("irui {}", irui::VERSION)
}

pub(super) fn features() -> String {
    irui::compiled_features().join(", ")
}

pub(super) fn version_json() -> Value {
    json!({"name": "irui", "version": irui::VERSION})
}

pub(super) fn features_json() -> Value {
    json!({"features": irui::compiled_features()})
}

pub(super) fn scene_texts(app: &App<CounterApp>) -> String {
    format!("{}\n---\n{}", app.scene_texts().join("\n"), stats_line(app))
}

pub(super) fn stats_line(app: &App<CounterApp>) -> String {
    let s = &app.stats;
    format!(
        "nodes={} items={} batches={} frames={} skipped_frames={}",
        s.nodes_total, s.items_total, s.batches_total, s.frames, s.skipped_frames
    )
}

pub(super) fn stats_json(app: &App<CounterApp>) -> Value {
    let s = &app.stats;
    json!({
        "nodes": s.nodes_total,
        "items": s.items_total,
        "batches": s.batches_total,
        "frames": s.frames,
        "skippedFrames": s.skipped_frames,
    })
}

pub(super) fn inspect_json(app: &App<CounterApp>) -> Value {
    json!({
        "scene": "counter",
        "width": app.viewport.w as u32,
        "height": app.viewport.h as u32,
        "texts": app.scene_texts(),
        "stats": stats_json(app),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_inspection_skips_pixels_without_changing_the_scene() {
        let inspection = demo_app();
        let rendered = rendered_demo_app();
        assert_eq!(inspection.renderer.fb.capacity(), 0);
        assert_eq!(inspection.renderer.pixels_written, 0);
        assert!(!rendered.renderer.fb.is_empty());
        assert_eq!(inspect_json(&inspection), inspect_json(&rendered));
        for text in inspection.scene_texts() {
            assert_eq!(inspection.find_rect(&text), rendered.find_rect(&text));
        }
    }
}
