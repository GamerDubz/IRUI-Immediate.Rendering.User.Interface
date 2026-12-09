use irui::{Align, App, FrameInput, Program, Rect, Size, Style, Ui};

type Model = (String, Align, bool);
struct Editor;

impl Program for Editor {
    type Model = Model;
    type Msg = ();

    fn update(_: &mut Model, _: ()) {}

    fn view((value, align, fixed): &mut Model, ui: &mut Ui<'_, ()>) {
        ui.row(Style::default(), |ui| {
            let mut column = Style::default().align(*align);
            if *fixed {
                column = column.width(480.0);
            }
            ui.column(column, |ui| {
                ui.text_input(value, "Text", Style::default().height(52.0));
            });
        });
    }
}

fn rect(app: &App<Editor>) -> Rect {
    app.accessibility_tree()
        .into_iter()
        .find(|node| node.focusable)
        .expect("editable control")
        .rect
}

#[test]
fn returning_to_intrinsic_width_uses_current_text() {
    let viewport = Size::new(600.0, 160.0);
    let mut app = App::<Editor>::new(("small\ntext".into(), Align::Start, true), viewport);
    let input = FrameInput::default();
    app.frame(&input);
    let small = rect(&app).w;
    app.model.1 = Align::Stretch;
    app.frame(&input);
    assert_eq!(rect(&app).w, 480.0);
    app.model.0 = format!("{}\nmore", "long".repeat(12));
    app.frame(&input);
    app.model.1 = Align::Start;
    app.frame(&input);
    let mut fresh = App::<Editor>::new(app.model.clone(), viewport);
    fresh.frame(&input);
    assert!(rect(&app).w > small);
    assert_eq!(rect(&app), rect(&fresh));
    app.model.2 = false;
    app.frame(&input);
    let mut auto = App::<Editor>::new(app.model.clone(), viewport);
    auto.frame(&input);
    assert_eq!(rect(&app), rect(&auto));
}
