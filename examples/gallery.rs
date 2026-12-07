//! Native component gallery. The default run writes target/gallery.ppm.
//! Add --features window,clipboard for the interactive gallery with copying.
use irui::*;

const SIZE: Size = Size { w: 880.0, h: 460.0 };
const ROWS: usize = 100_000;
const ROW_HEIGHT: f32 = 28.0;
const PATTERNS: &str = r#"ui.text_input(&mut draft, "Name", style.clone());
if !draft.trim().is_empty() && ui.button("Save") {
    saved.clone_from(&draft);
}
ui.checkbox("Swap row pairs", &mut swap_pairs);

// In the virtual_list row callback:
let id = if swap_pairs { i ^ 1 } else { i };
ui.key(id as u64);
let edit = edits.entry(id).or_default();
let prompt = format!("Row {id}");
ui.text_input(edit, &prompt, style.clone());
"#;

#[derive(Default)]
struct Gallery {
    draft: String,
    saved: String,
    swap_pairs: bool,
    edits: std::collections::HashMap<usize, String>,
    clipboard: Option<Box<dyn Clipboard>>,
    copy_status: &'static str,
}

enum Demo {}
impl Program for Demo {
    type Model = Gallery;
    type Msg = ();

    fn update(_: &mut Gallery, _: ()) {}

    fn view(model: &mut Gallery, ui: &mut Ui<'_, ()>) {
        let panel = Style::default().padding_all(16.0).gap(10.0).grow(1.0);
        let field = Style::default().width(170.0).height(ROW_HEIGHT);
        ui.row(panel.clone().bg(Color::from_hex(0x1b202b)), |ui| {
            ui.column(panel.clone(), |ui| {
                ui.label("IRUI COMPONENT GALLERY");
                ui.label("Tab / Shift+Tab moves between inputs.");
                ui.text_input(&mut model.draft, "Type a name", field.clone());
                let can_save = !model.draft.trim().is_empty();
                if !can_save {
                    ui.label_styled(
                        "Save (disabled)",
                        field.clone().fg(Color::from_hex(0x949baa)),
                    );
                } else if ui.button_styled("Save", field.clone()) {
                    model.saved.clone_from(&model.draft);
                }
                ui.label(&format!("Saved: {}", model.saved));
                ui.label("100,000 rows / four visible");
                ui.checkbox("Swap row pairs", &mut model.swap_pairs);
                ui.column(Style::default().height(ROW_HEIGHT * 4.0), |ui| {
                    ui.virtual_list(ROWS, ROW_HEIGHT, 0.0, ROW_HEIGHT * 4.0, |ui, i| {
                        let id = if model.swap_pairs { i ^ 1 } else { i };
                        ui.key(id as u64);
                        ui.text_input(
                            model.edits.entry(id).or_default(),
                            &format!("Row {id}"),
                            field.clone(),
                        );
                    });
                });
            });
            ui.column(panel.gap(6.0), |ui| {
                ui.label("WIDGET PATTERNS");
                if let Some(clipboard) = &mut model.clipboard {
                    ui.row(Style::default().gap(8.0), |ui| {
                        if ui.button_styled("Copy Rust snippets", field.width(200.0)) {
                            model.copy_status = if clipboard.set_text(PATTERNS) {
                                "Copied"
                            } else {
                                "Copy failed"
                            };
                        }
                        ui.label(model.copy_status);
                    });
                } else {
                    ui.label("Copy from examples/gallery.rs");
                }
                for line in PATTERNS.lines().filter(|line| !line.is_empty()) {
                    ui.label(line);
                }
            });
        });
    }
}

#[cfg(feature = "window")]
fn main() {
    let model = Gallery {
        #[cfg(feature = "clipboard")]
        clipboard: ArboardClipboard::new()
            .map(|clipboard| Box::new(clipboard) as Box<dyn Clipboard>),
        ..Gallery::default()
    };
    run_windowed::<Demo>(model, "IRUI Component Gallery", SIZE).expect("open gallery");
}

#[cfg(not(feature = "window"))]
fn main() -> std::io::Result<()> {
    let mut app = App::<Demo>::new(Gallery::default(), SIZE);
    app.frame(&FrameInput::default());
    std::fs::create_dir_all("target")?;
    app.write_ppm("target/gallery.ppm")?;
    println!("Wrote target/gallery.ppm. Add --features window to interact.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct TestClipboard(String);

    impl Clipboard for TestClipboard {
        fn get_text(&mut self) -> Option<String> {
            Some(self.0.clone())
        }

        fn set_text(&mut self, text: &str) -> bool {
            self.0 = text.into();
            true
        }
    }

    #[test]
    fn copies_the_same_snippets_shown_in_the_gallery() {
        let model = Gallery {
            clipboard: Some(Box::new(TestClipboard::default())),
            ..Gallery::default()
        };
        let mut gallery = TestHarness::<Demo>::new(model, SIZE);
        for line in PATTERNS.lines().filter(|line| !line.is_empty()) {
            let rect = gallery.app.find_rect(line).unwrap();
            assert!(rect.y + rect.h <= SIZE.h, "{line}");
        }
        assert!(gallery.click_text("Copy Rust snippets"));
        let status = gallery.app.find_rect("Copied").unwrap();
        assert!(status.y + status.h <= SIZE.h);
        let clipboard = gallery.app.model.clipboard.as_mut().unwrap();
        assert_eq!(clipboard.get_text().as_deref(), Some(PATTERNS));
    }

    #[test]
    fn disabled_save_ignores_click_and_enabled_save_works() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        assert!(gallery.click_text("Save (disabled)"));
        assert!(gallery.app.model.saved.is_empty());
        gallery.type_text("IRUI");
        assert!(gallery.click_text("Save"));
        assert_eq!(gallery.app.model.saved, "IRUI");
    }

    #[test]
    fn tab_edits_a_row_without_editing_the_name() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        gallery.press(KeyAction::Tab);
        gallery.type_text("Row note");
        assert_eq!(gallery.app.model.edits[&0], "Row note");
        assert!(gallery.app.model.draft.is_empty());
        assert!(gallery.click_text("Swap row pairs"));
        let first = gallery.app.find_rect("Row 1").unwrap();
        let second = gallery.app.find_rect("Row note").unwrap();
        assert!(first.y < second.y, "the edit should move with the row");
        gallery.type_text(" stays");
        assert_eq!(gallery.app.model.edits[&0], "Row note stays");
        assert!(gallery.app.model.edits[&1].is_empty());
    }
}
