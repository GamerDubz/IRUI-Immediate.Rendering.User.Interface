//! Native component workbench. The default run writes target/gallery.ppm.
//! Add --features window,clipboard for an interactive preview with copying.
//! High contrast is an opt-in workbench palette; Reset scenario turns it off.
use irui::*;
use std::time::Duration;

const SIZE: Size = Size {
    w: 1100.0,
    h: 760.0,
};
const ROWS: usize = 100_000;
const VISIBLE: usize = 4;
const ROW_HEIGHT: f32 = 44.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 8.0;
const TEXT_SIZE: f32 = 16.0;
const LARGE_TEXT_SCALE: f32 = 1.25;
const PAGE_BG: Color = Color::rgb(27, 32, 43);
const PANEL_BG: Color = Color::rgb(36, 44, 59);
const PREVIEW_BG: Color = Color::rgb(24, 33, 46);
const ACCENT: Color = Color::rgb(50, 91, 135);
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

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PreviewWidth {
    #[default]
    Wide,
    Narrow,
}

impl PreviewWidth {
    fn pixels(self) -> f32 {
        match self {
            Self::Wide => 440.0,
            Self::Narrow => 278.0,
        }
    }
}

struct Diagnostics {
    frame: FlightRecord,
    focus: Option<AccessNode>,
}

struct Gallery {
    draft: String,
    saved: String,
    swap_pairs: bool,
    scroll: ScrollController,
    edits: std::collections::HashMap<usize, String>,
    clipboard: Option<Box<dyn Clipboard>>,
    copy_status: &'static str,
    preview_width: PreviewWidth,
    large_text: bool,
    reduced_motion: bool,
    high_contrast: bool,
    marker_at_end: bool,
    keep_text_focus: bool,
    last_viewport: Option<Size>,
    diagnostics: Option<Diagnostics>,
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
            preview_width: PreviewWidth::Wide,
            large_text: false,
            reduced_motion: false,
            high_contrast: false,
            marker_at_end: false,
            keep_text_focus: false,
            last_viewport: None,
            diagnostics: None,
        }
    }
}

impl Gallery {
    fn text_style(&self, size: f32) -> Style {
        let style = Style::default().font_size(size);
        if self.high_contrast {
            style.fg(Color::WHITE)
        } else {
            style
        }
    }

    fn control_style(&self, style: Style) -> Style {
        if self.high_contrast {
            style.bg(Color::BLACK).border(Color::WHITE)
        } else {
            style
        }
    }

    fn panel(&self, width: f32, normal: Color) -> Style {
        let style = Style::default()
            .width(width)
            .padding_all(PADDING)
            .gap(GAP)
            .radius(8.0);
        if self.high_contrast {
            style.bg(Color::BLACK).border(Color::WHITE)
        } else {
            style.bg(normal)
        }
    }

    fn reset(&mut self) {
        *self = Self {
            clipboard: self.clipboard.take(),
            ..Self::default()
        };
    }
}

enum Demo {}
impl Program for Demo {
    type Model = Gallery;
    type Msg = ();

    fn update(_: &mut Gallery, _: ()) {}

    fn view(model: &mut Gallery, ui: &mut Ui<'_, ()>) {
        let viewport = ui.viewport().unwrap_or(SIZE);
        let available = (viewport.w - 2.0 * PADDING).max(1.0);
        let split = available >= 730.0;
        let shell = Style::default()
            .padding_all(PADDING)
            .gap(PADDING)
            .grow(1.0)
            .bg(if model.high_contrast {
                Color::BLACK
            } else {
                PAGE_BG
            });
        let (shell, left, right) = if split {
            let left = (available - PADDING) * 0.51;
            (shell.row(), left, available - PADDING - left)
        } else {
            (shell, available, available)
        };

        ui.container(shell, |ui| {
            ui.column(model.panel(left, PANEL_BG), |ui| workbench(model, ui, left));
            ui.column(model.panel(right, PANEL_BG), |ui| sidebar(model, ui));
        });
    }

    fn after_frame(app: &mut App<Self>, input: &FrameInput) {
        let keep_text_focus = std::mem::take(&mut app.model.keep_text_focus);
        if keep_text_focus && input.click_edge {
            let previous = app
                .model
                .diagnostics
                .as_ref()
                .and_then(|sample| sample.focus.as_ref());
            if let Some(editor) = previous.filter(|node| node.role == AccessRole::TextInput) {
                app.set_focus_by_id(Some(editor.id));
            }
        }

        let resized = app.model.last_viewport.replace(app.viewport) != Some(app.viewport);
        // A diagnostic repaint stays idle even if the pointer button is still held.
        let interacted = input.click_edge
            || input.scroll_y != 0.0
            || !input.text.is_empty()
            || input.backspace
            || input.paste.is_some()
            || input.ime_composition.is_some()
            || input.ime_commit.is_some()
            || input.key.is_some()
            || input.access_click.is_some();
        if !resized && !interacted {
            return;
        }
        if let Some(frame) = app.flight_recorder().back().copied() {
            let focus = focused_widget(app);
            app.model.diagnostics = Some(Diagnostics { frame, focus });
            app.wake_in(Duration::ZERO);
        }
    }
}

fn focused_widget(app: &App<Demo>) -> Option<AccessNode> {
    let nodes = app.accessibility_tree();
    let mut focus = nodes.iter().find(|node| node.focused)?.clone();
    if focus.role == AccessRole::TextInput {
        let row = nodes
            .iter()
            .find(|node| node.label == "Scrollable list")
            .and_then(|list| {
                nodes
                    .iter()
                    .filter(|node| {
                        node.parent == Some(list.id) && node.role == AccessRole::TextInput
                    })
                    .position(|node| node.id == focus.id)
            });
        focus.label = row.map_or_else(
            || "Name input".into(),
            |index| {
                let index = app.model.scroll.first_visible_row() + index;
                format!("Row {}", row_id(index, app.model.swap_pairs))
            },
        );
    }
    Some(focus)
}

fn workbench(model: &mut Gallery, ui: &mut Ui<'_, ()>, width: f32) {
    let inner = (width - 2.0 * PADDING).max(1.0);
    let text = model.text_style(TEXT_SIZE);
    let button = model.control_style(text.clone().height(44.0));
    let half = button.clone().width((inner - GAP).max(2.0) * 0.5);
    ui.label_styled("Component workbench", text.clone().font_size(24.0));
    ui.row(Style::default().gap(GAP), |ui| {
        ui.text_input(
            &mut model.draft,
            "Type a name",
            button.clone().width((inner - 104.0).max(1.0)),
        );
        if ui.button_enabled_styled(
            "Save",
            !model.draft.trim().is_empty(),
            button.clone().width(96.0),
        ) {
            model.saved.clone_from(&model.draft);
        }
    });
    ui.label_fmt_styled(format_args!("Saved: {}", model.saved), text.clone());

    ui.row(Style::default().gap(GAP), |ui| {
        for (label, preset) in [
            ("Wide", PreviewWidth::Wide),
            ("Narrow", PreviewWidth::Narrow),
        ] {
            let style = if preset == model.preview_width {
                half.clone().bg(if model.high_contrast {
                    Color::rgb(37, 62, 90)
                } else {
                    ACCENT
                })
            } else {
                half.clone()
            };
            if ui.button_enabled_styled(label, true, style) {
                model.preview_width = preset;
                model.keep_text_focus = true;
            }
        }
    });
    ui.row(Style::default().gap(GAP), |ui| {
        let text_preset = if model.large_text {
            "Standard text"
        } else {
            "Large text"
        };
        if ui.button_enabled_styled(text_preset, true, half.clone()) {
            model.large_text = !model.large_text;
            model.keep_text_focus = true;
        }
        if ui.button_enabled_styled("Reset scenario", true, half.clone()) {
            model.reset();
        }
    });
    ui.row(Style::default().gap(GAP), |ui| {
        if ui.button_enabled_styled("Move marker", true, half.clone()) {
            model.marker_at_end = !model.marker_at_end;
        }
        let motion_label = if model.reduced_motion {
            "Reduce motion: On"
        } else {
            "Reduce motion: Off"
        };
        if ui.button_enabled_styled(motion_label, true, half.clone()) {
            model.reduced_motion = !model.reduced_motion;
        }
    });

    let preview = model.preview_width.pixels().min(inner);
    ui.column(model.panel(preview, PREVIEW_BG), |ui| {
        let inside = (preview - 2.0 * PADDING).max(1.0);
        editable_list(model, ui, inside);
        let edge = if model.marker_at_end {
            Justify::End
        } else {
            Justify::Start
        };
        let track = Style::default()
            .size(inside.min(230.0), 32.0)
            .justify(edge)
            .bg(if model.high_contrast {
                Color::BLACK
            } else {
                PANEL_BG
            })
            .radius(5.0);
        ui.row(track, |ui| {
            if !model.reduced_motion {
                ui.motion(1, Spring::critically_damped(0.0, 0.0, 16.0));
            }
            ui.label_styled(
                "Marker",
                text.clone()
                    .size(85.0, 32.0)
                    .padding(Edges::symmetric(12.0, 5.0))
                    .fg(if model.high_contrast {
                        Color::WHITE
                    } else {
                        Color::rgb(164, 207, 250)
                    }),
            );
        });
    });
}

fn row_id(index: usize, swap_pairs: bool) -> usize {
    if swap_pairs {
        index ^ 1
    } else {
        index
    }
}

fn editable_list(model: &mut Gallery, ui: &mut Ui<'_, ()>, width: f32) {
    let scale = if model.large_text {
        LARGE_TEXT_SCALE
    } else {
        1.0
    };
    let text = model.text_style(TEXT_SIZE * scale);
    let field = model.control_style(text.clone().size(width, ROW_HEIGHT));
    ui.label_styled("Wheel or use Page Up/Down.", text.clone());
    ui.checkbox_styled("Swap row pairs", &mut model.swap_pairs, text.clone());
    let page = ROW_HEIGHT * VISIBLE as f32;
    ui.row(Style::default().gap(GAP), |ui| {
        let button = model.control_style(
            model
                .text_style(TEXT_SIZE)
                .size((width - GAP).max(2.0) * 0.5, 44.0),
        );
        if ui.button_enabled_styled("Earlier", true, button.clone()) {
            model.scroll.scroll_by(-page);
        }
        if ui.button_enabled_styled("Later", true, button) {
            model.scroll.scroll_by(page);
        }
    });
    let id_at = |i| row_id(i, model.swap_pairs);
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
    ui.label_fmt_styled(
        format_args!(
            "Rows {}-{} / 100,000",
            model.scroll.first_visible_row() + 1,
            model.scroll.first_visible_row() + VISIBLE
        ),
        text,
    );
}

fn sidebar(model: &mut Gallery, ui: &mut Ui<'_, ()>) {
    let text = model.text_style(TEXT_SIZE);
    let snippet = model.text_style(14.0);
    let contrast = if model.high_contrast {
        "High contrast: On"
    } else {
        "High contrast: Off"
    };
    let button = model.control_style(text.clone().size(200.0, 44.0));
    if ui.button_enabled_styled(contrast, true, button.clone()) {
        model.high_contrast = !model.high_contrast;
        model.keep_text_focus = true;
    }
    ui.label_styled("Last interaction", text.clone().font_size(20.0));
    if let Some(sample) = &model.diagnostics {
        let label = sample
            .focus
            .as_ref()
            .map_or("None", |node| node.label.as_str());
        ui.label_fmt_styled(format_args!("Focus: {label}"), text.clone());
        ui.label_fmt_styled(
            format_args!(
                "CPU frame time: {:.2} ms",
                sample.frame.duration_us as f64 / 1000.0
            ),
            text.clone(),
        );
        ui.label_fmt_styled(
            format_args!("Layout cache hits: {}", sample.frame.layout_hits),
            text.clone(),
        );
        ui.label_fmt_styled(
            format_args!("Repaint area: {:.0} px^2", sample.frame.damage_area),
            text.clone(),
        );
    }
    ui.label_styled("Widget patterns", text.clone().font_size(20.0));
    if let Some(clipboard) = &mut model.clipboard {
        if ui.button_enabled_styled("Copy Rust snippets", true, button) {
            model.copy_status = if clipboard.set_text(PATTERNS) {
                "Copied"
            } else {
                "Copy failed"
            };
        }
        if !model.copy_status.is_empty() {
            ui.label_styled(model.copy_status, text.clone());
        }
    }
    for line in PATTERNS.lines().filter(|line| !line.is_empty()) {
        ui.label_styled(line, snippet.clone());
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
    run_windowed::<Demo>(model, "IRUI Component Workbench", SIZE).expect("open gallery");
}

#[cfg(not(feature = "window"))]
fn main() -> std::io::Result<()> {
    let mut app = App::<Demo>::new(Gallery::default(), SIZE);
    app.frame(&FrameInput::default());
    app.frame(&FrameInput::default());
    std::fs::create_dir_all("target")?;
    app.write_ppm("target/gallery.ppm")?;
    println!("Wrote target/gallery.ppm. Add --features window to interact.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbench_keeps_the_same_row_focused_across_preview_changes() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        assert!(gallery.click_text("Row 1"));
        gallery.type_text("Row note");
        let focused = gallery.focused_access().unwrap();

        assert!(gallery.click_text("Narrow"));
        let narrow = gallery.focused_access().unwrap();
        assert_eq!(narrow.id, focused.id);
        assert!(narrow.rect.w < focused.rect.w);
        let note_size = |gallery: &TestHarness<Demo>| {
            gallery
                .app
                .scene()
                .iter()
                .find_map(|item| match item {
                    DisplayItem::Text(text)
                        if gallery.app.interner().resolve(text.text) == "Row note" =>
                    {
                        Some(text.size)
                    }
                    _ => None,
                })
                .unwrap()
        };
        let standard_size = note_size(&gallery);
        assert!(gallery.click_text("Large text"));
        assert_eq!(gallery.focused_access().unwrap().id, focused.id);
        assert_eq!(note_size(&gallery), standard_size * LARGE_TEXT_SCALE);
        gallery.app.resize(Size::new(800.0, SIZE.h));
        gallery.frame(&FrameInput::default());
        assert_eq!(gallery.focused_access().unwrap().id, focused.id);
        gallery.app.resize(Size::new(600.0, 1100.0));
        gallery.frame(&FrameInput::default());
        assert_eq!(gallery.focused_access().unwrap().id, focused.id);

        assert!(gallery.click_text("Swap row pairs"));
        assert_eq!(gallery.focused_access().unwrap().id, focused.id);
        gallery.type_text(" stays");
        assert_eq!(gallery.app.model.edits.get(&1).unwrap(), "Row note stays");
        assert!(!gallery.app.model.edits.contains_key(&0));

        assert!(gallery.click_text("Reset scenario"));
        assert!(gallery.app.model.edits.is_empty());
        assert!(!gallery.app.model.swap_pairs);
        assert_eq!(gallery.app.model.scroll.first_visible_row(), 0);
        assert!(gallery.app.find_rect("Row 1").unwrap().w > narrow.rect.w);
    }

    #[test]
    fn high_contrast_preserves_keyboard_focus_and_paints_its_ring() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        let button = gallery
            .find_access(AccessRole::Button, "High contrast: Off")
            .unwrap();
        for _ in 0..20 {
            if gallery
                .focused_access()
                .is_some_and(|node| node.id == button.id)
            {
                break;
            }
            gallery.press(KeyAction::Tab);
        }
        let border_pixel = |gallery: &TestHarness<Demo>| {
            let x = (button.rect.x + button.rect.w / 2.0) as usize;
            let y = button.rect.y as usize;
            gallery.app.renderer.fb[y * SIZE.w as usize + x]
        };
        let ring = Color::from_hex(0xffe080).to_argb();
        assert_eq!(gallery.focused_access().unwrap().id, button.id);
        assert_eq!(border_pixel(&gallery), ring);

        gallery.press(KeyAction::Space);
        gallery.frame(&FrameInput::default());
        let focused = gallery.focused_access().unwrap();
        assert_eq!(focused.id, button.id);
        assert_eq!(focused.label, "High contrast: On");
        assert_eq!(focused.rect, button.rect);
        assert_eq!(gallery.app.renderer.fb[0], Color::BLACK.to_argb());
        assert_eq!(border_pixel(&gallery), ring);
        gallery.press(KeyAction::Tab);
        assert_eq!(border_pixel(&gallery), Color::WHITE.to_argb());

        assert!(gallery.click_text("Row 0"));
        gallery.type_text("Keep editing");
        let editor = gallery.focused_access().unwrap().id;
        assert!(gallery.click_text("High contrast: On"));
        assert!(!gallery.app.model.high_contrast);
        assert_eq!(gallery.focused_access().unwrap().id, editor);
        gallery.type_text(" here");
        assert_eq!(gallery.app.model.edits[&0], "Keep editing here");
        assert_eq!(gallery.app.renderer.fb[0], PAGE_BG.to_argb());
    }

    #[test]
    fn workbench_animates_and_reduced_motion_snaps_to_the_same_endpoints() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        let marker = |gallery: &TestHarness<Demo>| gallery.app.find_rect("Marker").unwrap().x;
        let start = marker(&gallery);
        assert!(gallery.click_text("Move marker"));
        let intermediate = marker(&gallery);
        assert!(gallery.app.wake_deadline().is_some());
        for _ in 0..120 {
            gallery.frame(&FrameInput::default());
        }
        let end = marker(&gallery);
        assert!(start < intermediate && intermediate < end);

        assert!(gallery.click_text("Reduce motion: Off"));
        assert!(gallery.click_text("Move marker"));
        assert!((marker(&gallery) - start).abs() < 0.1);
        assert!(gallery.click_text("Move marker"));
        assert!((marker(&gallery) - end).abs() < 0.1);

        assert!(gallery.click_text("Reduce motion: On"));
        assert!((marker(&gallery) - end).abs() < 0.1);
        assert!(gallery.click_text("Move marker"));
        assert!(marker(&gallery) > start);
        assert!(gallery.click_text("Reduce motion: Off"));
        assert!((marker(&gallery) - start).abs() < 0.1);
        assert!(gallery.frame(&FrameInput::default()).skipped);
    }

    #[test]
    fn workbench_displays_diagnostics_without_turning_idle_into_an_interaction() {
        let mut gallery = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        assert!(gallery.click_text("Row 0"));
        gallery.type_text("Diagnostic note");
        let interaction = *gallery.app.flight_recorder().back().unwrap();
        assert!(interaction.damage_area > 0.0);
        gallery.frame(&FrameInput::default());
        assert!(gallery.app.find_rect("Last interaction").is_some());
        assert!(gallery.app.find_rect("Focus: Row 0").is_some());
        assert!(gallery
            .app
            .find_rect(&format!("Layout cache hits: {}", interaction.layout_hits))
            .is_some());
        assert_eq!(
            gallery.app.model.diagnostics.as_ref().unwrap().frame.frame,
            interaction.frame
        );
        let settled = gallery.frame(&FrameInput::default());
        assert!(settled.skipped);
        assert!(gallery.app.find_rect("Focus: Row 0").is_some());
    }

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
