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

// Build only visible rows, keyed by item ID.
ui.virtual_scroll(&mut scroll, total, page_px,
    |i| row_ids[i],
    |id| index_by_id.get(&id).copied(),
    |ui, i, _| {
        let row = &mut items[i];
        let style = row_style.clone();
        ui.text_input(&mut row.edit, "", style);
    });
"#;

struct Gallery {
    draft: String,
    saved: String,
    swap_pairs: bool,
    scroll: ScrollController,
    edits: std::collections::HashMap<usize, String>,
    clipboard: Option<Box<dyn Clipboard>>,
    copy_status: &'static str,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            draft: String::new(),
            saved: String::new(),
            swap_pairs: false,
            scroll: ScrollController::new(ROW_HEIGHT),
            edits: Default::default(),
            clipboard: None,
            copy_status: "",
        }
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
                ui.label("Wheel or focus list for Page Up/Down.");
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
                        model.scroll.scroll_by(-page);
                    }
                    if ui.button_enabled("Later", true) {
                        model.scroll.scroll_by(page);
                    }
                });
                let id_at = |i| if model.swap_pairs { i ^ 1 } else { i };
                ui.virtual_scroll(
                    &mut model.scroll,
                    ROWS,
                    page,
                    |i| id_at(i) as u64,
                    |id| Some(id_at(id as usize)),
                    |ui, _, id| {
                        let id = id as usize;
                        let mut edit = model.edits.remove(&id).unwrap_or_default();
                        ui.text_input(&mut edit, &format!("Row {id}"), field.clone());
                        if !edit.is_empty() {
                            model.edits.insert(id, edit);
                        }
                    },
                );
                ui.label_fmt(format_args!(
                    "Rows {}-{} / 100,000",
                    model.scroll.first_visible_row() + 1,
                    model.scroll.first_visible_row() + VISIBLE,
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
            assert!(
                rect.right() <= SIZE.w && rect.bottom() <= SIZE.h,
                "{line}: {rect:?}"
            );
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
        assert_eq!(gallery.app.model.scroll.first_visible_row(), VISIBLE);
        assert!(gallery.app.find_rect("Keep me").is_none());
        gallery.press(KeyAction::Enter);
        assert_eq!(gallery.app.model.scroll.first_visible_row(), 2 * VISIBLE);
        gallery.press(KeyAction::BackTab);
        gallery.press(KeyAction::Space);
        gallery.press(KeyAction::Space);
        assert_eq!(gallery.app.model.scroll.first_visible_row(), 0);
        assert!(gallery.app.find_rect("Keep me").is_some());
        assert_eq!(gallery.app.model.edits.len(), 1);
    }

    #[test]
    fn page_keys_follow_list_focus_and_only_build_the_viewport() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        let first = |gallery: &TestHarness<Demo>| gallery.app.model.scroll.first_visible_row();
        gallery.press(KeyAction::PageDown);
        assert_eq!(first(&gallery), 0, "the name field owns keyboard focus");
        assert!(gallery.click_text("Row 0"));
        gallery.press(KeyAction::PageDown);
        assert_eq!(first(&gallery), VISIBLE);
        let focus = gallery.focused_access().unwrap();
        assert_eq!(focus.label, "Scrollable list");
        assert!(focus.focusable);
        gallery.press(KeyAction::PageDown);
        assert_eq!(first(&gallery), 2 * VISIBLE);
        assert!(gallery.app.find_rect("Row 8").is_some());
        assert!(gallery.app.find_rect("Row 12").is_none());
        gallery.press(KeyAction::PageUp);
        assert_eq!(first(&gallery), VISIBLE);
    }

    #[test]
    fn scroll_to_clamps_and_reorder_reveals_the_same_focused_row() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        gallery.app.model.scroll.scroll_to_row(usize::MAX);
        gallery.frame(&FrameInput::default());
        assert_eq!(gallery.app.model.scroll.first_visible_row(), ROWS - VISIBLE);
        assert!(gallery.app.find_rect("Row 99999").is_some());

        gallery.app.model.scroll.scroll_to_row(1);
        gallery.frame(&FrameInput::default());
        assert_eq!(gallery.app.model.scroll.first_visible_row(), 1);
        assert!(gallery.click_text("Row 1"));
        let id = gallery.focused_access().unwrap().id;
        gallery.app.model.swap_pairs = true;
        gallery.frame(&FrameInput::default());
        assert_eq!(gallery.app.model.scroll.first_visible_row(), 0);
        assert_eq!(gallery.focused_access().unwrap().id, id);
        gallery.type_text("still focused");
        assert_eq!(gallery.app.model.edits[&1], "still focused");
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
        assert_eq!(gallery.app.model.scroll.first_visible_row(), 0);
        scroll(&mut gallery, inside, ROW_HEIGHT / 2.0);
        assert_eq!(gallery.app.model.scroll.first_visible_row(), 0);
        scroll(&mut gallery, inside, ROW_HEIGHT / 2.0);
        assert_eq!(gallery.app.model.scroll.first_visible_row(), 1);
        assert!(gallery.app.find_rect("Row 0").is_none());
        assert_eq!(point(&gallery, "Row 1").y, inside.y);
        scroll(&mut gallery, inside, f32::MAX);
        assert_eq!(gallery.app.model.scroll.first_visible_row(), ROWS - VISIBLE);
        assert!(gallery.app.find_rect("Row 99999").is_some());
        scroll(&mut gallery, inside, -f32::MAX);
        assert_eq!(gallery.app.model.scroll.first_visible_row(), 0);
        assert!(gallery.app.model.edits.is_empty());
    }
}
