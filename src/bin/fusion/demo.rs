use fusion_ui::{App, FrameInput, Program, Size, Style, Ui};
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

pub(super) fn demo_app() -> App<CounterApp> {
    let mut app = App::<CounterApp>::new(0, Size::new(400.0, 300.0));
    app.frame(&FrameInput::default());
    app
}

pub(super) fn version() -> String {
    format!("fusion-ui {}", fusion_ui::VERSION)
}

pub(super) fn features() -> String {
    fusion_ui::compiled_features().join(", ")
}

pub(super) fn version_json() -> Value {
    json!({"name": "fusion-ui", "version": fusion_ui::VERSION})
}

pub(super) fn features_json() -> Value {
    json!({"features": fusion_ui::compiled_features()})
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
        "width": app.renderer.w,
        "height": app.renderer.h,
        "texts": app.scene_texts(),
        "stats": stats_json(app),
    })
}
