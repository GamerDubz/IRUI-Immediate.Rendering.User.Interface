//! Text-editor app on IRUI. Run: cargo run --release --example editor [--features shaped-text]
use irui::*;

struct EditorApp;
impl Program for EditorApp {
    type Model = TextEditor;
    type Msg = ();
    fn update(_: &mut TextEditor, _: ()) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(ed: &mut TextEditor, ui: &mut Ui<'_, ()>) {
        ui.column(
            Style::default()
                .bg(Color::from_hex(0x14141a))
                .padding_all(10.0)
                .gap(6.0)
                .grow(1.0),
            |ui| {
                ui.label_styled(
                    "IRUI Editor",
                    Style::default().font_size(16.0).fg(Color::WHITE),
                );
                ui.row(Style::default().gap(8.0).grow(1.0), |ui| {
                    ui.column(Style::default().gap(0.0), |ui| {
                        for i in 1..=ed.line_count() {
                            ui.label_styled(
                                &format!("{i:>2}"),
                                Style::default().fg(Color::from_hex(0x6a6a75)),
                            );
                        }
                    });
                    ui.text_editor(
                        ed,
                        "start typing…",
                        Style::default().grow(1.0).height(180.0),
                    );
                });
                ui.label(&format!(
                    "lines {} · chars {} · cursor {}",
                    ed.line_count(),
                    ed.text.chars().count(),
                    ed.cursor
                ));
            },
        );
    }
}

fn main() {
    let mut ed = TextEditor::new("IRUI editor — a real vertical slice.\nType, paste, navigate with arrows/Home/End, and wrap long lines.\nThe quick brown fox jumps over the lazy dog repeatedly and repeatedly.".into());
    ed.cursor = 0;
    let mut app = App::<EditorApp>::new(ed, Size::new(640.0, 420.0));
    #[cfg(feature = "shaped-text")]
    app.set_text_system(std::rc::Rc::new(CosmicTextSystem::new()));
    app.frame(&FrameInput::default());
    app.frame(&FrameInput {
        text: "Note: ".into(),
        ..Default::default()
    });
    app.frame(&FrameInput {
        key: Some(KeyAction::End),
        ..Default::default()
    });
    app.frame(&FrameInput {
        paste: Some("\nSaved from IRUI Editor.".into()),
        ..Default::default()
    });
    let s = app.frame(&FrameInput::default());
    let doc = app.model.text.clone();
    std::fs::create_dir_all("target").expect("target dir");
    std::fs::write("target/editor.txt", &doc).expect("write editor.txt");
    app.write_ppm("target/editor.ppm")
        .expect("write editor.ppm");
    println!(
        "editor: {} lines, {} chars, nodes={}",
        app.model.line_count(),
        doc.chars().count(),
        s.nodes
    );
    assert!(doc.starts_with("Note: IRUI editor") && doc.contains("Saved from IRUI Editor."));
}
