//! A small but real text-editor app on IRUI: cursor-based multi-line
//! editing, gutter line numbers, wrapping long lines, shaped text when the
//! `shaped-text` feature is on. Headless main() simulates an editing session,
//! writes the resulting document to target/editor.txt and a screenshot to
//! target/editor.ppm.
//! Run: cargo run --release --example editor [--features shaped-text]
use irui::*;

struct Model {
    ed: TextEditor,
}
#[derive(Clone)]
#[allow(dead_code)]
enum Msg {
    None,
}
struct EditorApp;
impl Program for EditorApp {
    type Model = Model;
    type Msg = Msg;
    fn update(_m: &mut Model, _msg: Msg) {}
    fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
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
                    // Gutter: line numbers (rebuilt from the document each frame;
                    // a large document would virtualise this column).
                    ui.column(Style::default().gap(0.0), |ui| {
                        for i in 1..=m.ed.line_count() {
                            ui.label_styled(
                                &format!("{i:>2}"),
                                Style::default().fg(Color::from_hex(0x6a6a75)),
                            );
                        }
                    });
                    ui.text_editor(
                        &mut m.ed,
                        "start typing…",
                        Style::default().grow(1.0).height(180.0),
                    );
                });
                ui.label(&format!(
                    "lines {} · chars {} · cursor {}",
                    m.ed.line_count(),
                    m.ed.text.chars().count(),
                    m.ed.cursor
                ));
            },
        );
    }
}

fn main() {
    let initial = "IRUI editor — a real vertical slice.\n\
                   Type, paste, navigate with arrows/Home/End, and wrap long lines.\n\
                   The quick brown fox jumps over the lazy dog repeatedly and repeatedly.";
    let mut ed = TextEditor::new(initial.to_owned());
    ed.cursor = 0; // start of document (Home alone goes to line start)
    let mut app = App::<EditorApp>::new(Model { ed }, Size::new(640.0, 420.0));
    #[cfg(feature = "shaped-text")]
    app.set_text_system(std::rc::Rc::new(CosmicTextSystem::new()));

    app.frame(&FrameInput::default());
    // Simulate an editing session: type a heading, go to line end, paste a line.
    app.frame(&FrameInput {
        text: "Note: ".to_owned(),
        ..Default::default()
    });
    app.frame(&FrameInput {
        key: Some(KeyAction::End),
        ..Default::default()
    });
    app.frame(&FrameInput {
        paste: Some("\nSaved from IRUI Editor.".to_owned()),
        ..Default::default()
    });
    let s = app.frame(&FrameInput::default());

    let doc = app.model.ed.text.clone();
    std::fs::create_dir_all("target").expect("editor output directory");
    std::fs::write("target/editor.txt", &doc).expect("write editor.txt");
    app.write_ppm("target/editor.ppm")
        .expect("write editor.ppm");
    println!(
        "editor: {} lines, {} chars, last frame nodes={} damage={} rects",
        app.model.ed.line_count(),
        doc.chars().count(),
        s.nodes,
        s.damage_rects
    );
    println!("wrote target/editor.txt and target/editor.ppm");
    assert!(doc.starts_with("Note: IRUI editor"));
    assert!(doc.contains("Saved from IRUI Editor."));
}
