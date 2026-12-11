//! Input latency in a virtualized 100,000-line document.
mod bench_support;

use bench_support::{configure_text, measure};
use irui::*;

#[cfg(feature = "rope")]
type Buffer = RopeEditor;
#[cfg(not(feature = "rope"))]
type Buffer = Lines;

struct Editor;

impl Program for Editor {
    type Model = TextView<Buffer>;
    type Msg = ();

    fn update(_: &mut Self::Model, _: ()) -> Task<()> {
        Task::none()
    }

    fn view(model: &mut Self::Model, ui: &mut Ui<'_, ()>) {
        ui.text_view(model, Style::default().width(620.0).height(320.0));
    }
}

fn main() {
    let text: String = (0..100_000)
        .map(|row| format!("{row:06} INFO · état normal · Καλημέρα · request completed\n"))
        .collect();
    #[cfg(feature = "rope")]
    let doc = RopeEditor::new(text);
    #[cfg(not(feature = "rope"))]
    let doc = Lines::from_text(&text);
    let mut h = TestHarness::<Editor>::new(TextView::editor(doc), Size::new(660.0, 380.0));
    configure_text(&mut h.app);
    h.app.model.scroll_to_line(50_000);
    h.frame(&FrameInput::default());
    let (a, b) = (Point::new(90.0, 60.0), Point::new(216.0, 60.0));
    h.click_at(a);
    let caret = h.app.model.edit.cursor();
    let line = h.app.model.doc.line(caret.line).into_owned();
    let mut typing = true;
    measure("typing and backspace", 12, 240, || {
        let input = if typing {
            FrameInput {
                text: "é".into(),
                ..Default::default()
            }
        } else {
            FrameInput {
                backspace: true,
                ..Default::default()
            }
        };
        h.frame(&input);
        typing = !typing;
    });
    assert_eq!(h.app.model.doc.line(caret.line), line);

    let mut right = true;
    measure("caret navigation", 12, 240, || {
        h.frame(&FrameInput {
            key: Some(if right {
                KeyAction::Right
            } else {
                KeyAction::Left
            }),
            ..Default::default()
        });
        right = !right;
    });
    assert_eq!(h.app.model.edit.cursor(), caret);

    h.frame(&FrameInput {
        mouse: Some(a),
        mouse_down: true,
        click_edge: true,
        ..Default::default()
    });
    measure("selection drag", 12, 240, || {
        h.frame(&FrameInput {
            mouse: Some(if right { b } else { a }),
            mouse_down: true,
            ..Default::default()
        });
        right = !right;
    });
    h.frame(&FrameInput::default());
    let first = h.app.model.first_visible_line();
    measure("large-log wheel scroll", 12, 240, || {
        h.frame(&FrameInput {
            mouse: Some(a),
            scroll_y: 16.0,
            ..Default::default()
        });
    });
    assert_ne!(h.app.model.first_visible_line(), first);
}
