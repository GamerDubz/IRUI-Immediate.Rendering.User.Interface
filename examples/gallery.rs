//! Native component gallery. The default run writes target/gallery.ppm.
//! Add --features window,clipboard for the interactive gallery with copying.
use irui::*;

const SIZE: Size = Size { w: 880.0, h: 520.0 };
const ROWS: usize = 100_000;
const VISIBLE: usize = 4;
const ROW_HEIGHT: f32 = 28.0;
const PATTERNS: &str = r#"ui.text_input(&mut draft, "Name", style.clone());
let can_save = !draft.trim().is_empty();
if ui.button_enabled("Save", can_save) {
    saved.clone_from(&draft);
}
ui.checkbox("Swap row pairs", &mut swap_pairs);

// Build only the visible rows.
for i in first..(first + visible).min(total) {
    let id = if swap_pairs { i ^ 1 } else { i };
    ui.key(id as u64);
    let mut edit = edits.remove(&id)
        .unwrap_or_default();
    let prompt = format!("Row {id}");
    ui.text_input(&mut edit, &prompt, style.clone());
    if !edit.is_empty() { edits.insert(id, edit); }
}
"#;

#[derive(Default)]
struct Gallery {
    draft: String,
    saved: String,
    swap_pairs: bool,
    scroll_px: f32,
    edits: std::collections::HashMap<usize, String>,
    clipboard: Option<Box<dyn Clipboard>>,
    copy_status: &'static str,
}

impl Gallery {
    fn first(&self) -> usize {
        (self.scroll_px / ROW_HEIGHT) as usize
    }

    fn scroll_by(&mut self, delta_px: f32) {
        let end = (ROWS - VISIBLE) as f32 * ROW_HEIGHT;
        self.scroll_px = (self.scroll_px + delta_px).clamp(0.0, end);
    }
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
                ui.label("Wheel over rows, or Tab to Earlier/Later.");
                ui.text_input(&mut model.draft, "Type a name", field.clone());
                let can_save = !model.draft.trim().is_empty();
                if ui.button_enabled_styled("Save", can_save, field.clone()) {
                    model.saved.clone_from(&model.draft);
                }
                ui.label_fmt(format_args!("Saved: {}", model.saved));
                ui.checkbox("Swap row pairs", &mut model.swap_pairs);
                let page = ROW_HEIGHT * VISIBLE as f32;
                ui.row(Style::default().gap(8.0), |ui| {
                    if ui.button_enabled("Earlier", true) {
                        model.scroll_by(-page);
                    }
                    if ui.button_enabled("Later", true) {
                        model.scroll_by(page);
                    }
                });
                ui.column(Style::default().height(page), |ui| {
                    model.scroll_by(ui.scroll_y());
                    let first = model.first();
                    for i in first..first + VISIBLE {
                        let id = if model.swap_pairs { i ^ 1 } else { i };
                        ui.key(id as u64);
                        let mut edit = model.edits.remove(&id).unwrap_or_default();
                        ui.text_input(&mut edit, &format!("Row {id}"), field.clone());
                        if !edit.is_empty() {
                            model.edits.insert(id, edit);
                        }
                    }
                });
                ui.label_fmt(format_args!(
                    "Rows {}-{} / 100,000",
                    model.first() + 1,
                    model.first() + VISIBLE,
                ));
            });
            ui.column(panel.gap(6.0), |ui| {
                ui.label("WIDGET PATTERNS");
                if let Some(clipboard) = &mut model.clipboard {
                    ui.row(Style::default().gap(8.0), |ui| {
                        if ui.button_enabled_styled("Copy Rust snippets", true, field.width(200.0))
                        {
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
            assert!(rect.right() <= SIZE.w && rect.bottom() <= SIZE.h, "{line}");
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
        let save = gallery.find_access(AccessRole::Button, "Save").unwrap();
        assert!(save.disabled);
        assert!(gallery.click_text("Save"));
        assert!(gallery.app.model.saved.is_empty());
        gallery.type_text("IRUI");
        let enabled = gallery.find_access(AccessRole::Button, "Save").unwrap();
        assert_eq!(enabled.id, save.id);
        assert!(!enabled.disabled);
        gallery.press(KeyAction::Tab);
        assert!(
            gallery
                .find_access(AccessRole::Button, "Save")
                .unwrap()
                .focused
        );
        gallery.press(KeyAction::Enter);
        assert_eq!(gallery.app.model.saved, "IRUI");
    }

    #[test]
    fn editing_follows_the_item_after_swapping() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        assert!(gallery.click_text("Row 0"));
        gallery.type_text("Row note");
        assert_eq!(gallery.app.model.edits[&0], "Row note");
        assert!(gallery.app.model.draft.is_empty());
        assert!(gallery.click_text("Swap row pairs"));
        let first = gallery.app.find_rect("Row 1").unwrap();
        let second = gallery.app.find_rect("Row note").unwrap();
        assert!(first.y < second.y, "the edit should move with the row");
        gallery.type_text(" stays");
        assert_eq!(gallery.app.model.edits[&0], "Row note stays");
        assert!(!gallery.app.model.edits.contains_key(&1));
    }

    #[test]
    fn keyboard_pages_and_edits_survive_leaving_the_viewport() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        assert!(gallery.click_text("Row 0"));
        gallery.type_text("Keep me");
        assert!(gallery.click_text("Later"));
        assert_eq!(gallery.app.model.first(), VISIBLE);
        assert!(gallery.app.find_rect("Keep me").is_none());
        gallery.press(KeyAction::Enter);
        assert_eq!(gallery.app.model.first(), 2 * VISIBLE);
        gallery.press(KeyAction::BackTab);
        gallery.press(KeyAction::Space);
        gallery.press(KeyAction::Space);
        assert_eq!(gallery.app.model.first(), 0);
        assert!(gallery.app.find_rect("Keep me").is_some());
        assert_eq!(gallery.app.model.edits.len(), 1);
    }

    #[test]
    fn wheel_scrolls_visible_rows_and_does_not_fill_empty_edits() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        let point = |gallery: &TestHarness<Demo>, label: &str| {
            let r = gallery.app.find_rect(label).unwrap();
            Point::new(r.x + 1.0, r.y + 1.0)
        };
        let scroll = |gallery: &mut TestHarness<Demo>, mouse: Point, scroll_y: f32| {
            gallery.frame(&FrameInput {
                mouse: Some(mouse),
                scroll_y,
                ..FrameInput::default()
            });
        };
        let outside = point(&gallery, "Saved: ");
        let inside = point(&gallery, "Row 0");
        scroll(&mut gallery, outside, ROW_HEIGHT);
        assert_eq!(gallery.app.model.first(), 0);
        scroll(&mut gallery, inside, ROW_HEIGHT / 2.0);
        assert_eq!(gallery.app.model.first(), 0);
        scroll(&mut gallery, inside, ROW_HEIGHT / 2.0);
        assert_eq!(gallery.app.model.first(), 1);
        assert!(gallery.app.find_rect("Row 0").is_none());
        assert_eq!(point(&gallery, "Row 1").y, inside.y);
        scroll(&mut gallery, inside, f32::MAX);
        assert_eq!(gallery.app.model.first(), ROWS - VISIBLE);
        assert!(gallery.app.find_rect("Row 99999").is_some());
        scroll(&mut gallery, inside, -f32::MAX);
        assert_eq!(gallery.app.model.first(), 0);
        assert!(gallery.app.model.edits.is_empty());
    }
}
