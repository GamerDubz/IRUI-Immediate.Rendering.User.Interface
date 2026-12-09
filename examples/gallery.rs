//! Native component workbench. Default run writes target/gallery.ppm; add --features window,clipboard for interactive preview.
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
const PATTERNS: &str = "ui.text_input(&mut draft, \"Name\", style.clone());\nlet can_save = !draft.trim().is_empty();\nif ui.add(Button::new(\"Save\").enabled(can_save).focusable(true)).clicked() {\n    saved.clone_from(&draft);\n}\nui.checkbox(&mut swap_pairs, \"Swap row pairs\");\n\n// Build only visible rows, keyed by item ID.\nui.virtual_scroll(&mut scroll, total, page_px,\n    |i| row_ids[i],\n    |id| index_by_id.get(&id).copied(),\n    |ui, i, _| {\n        let row = &mut items[i];\n        let style = row_style.clone();\n        ui.text_input(&mut row.edit, \"\", style);\n    });\n";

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
        let s = Style::default().font_size(size);
        if self.high_contrast {
            s.fg(Color::WHITE)
        } else {
            s
        }
    }
    fn control_style(&self, s: Style) -> Style {
        if self.high_contrast {
            s.bg(Color::BLACK).border(Color::WHITE)
        } else {
            s
        }
    }
    fn panel(&self, w: f32, normal: Color) -> Style {
        let s = Style::default()
            .width(w)
            .padding_all(PADDING)
            .gap(GAP)
            .radius(8.0);
        if self.high_contrast {
            s.bg(Color::BLACK).border(Color::WHITE)
        } else {
            s.bg(normal)
        }
    }
    fn reset(&mut self) {
        *self = Self {
            clipboard: self.clipboard.take(),
            ..Self::default()
        };
    }
}

fn row_id(i: usize, swap: bool) -> usize {
    if swap {
        i ^ 1
    } else {
        i
    }
}

enum Demo {}
impl Program for Demo {
    type Model = Gallery;
    type Msg = ();
    fn update(_: &mut Gallery, _: ()) -> Task<Self::Msg> {
        Task::none()
    }
    fn view(m: &mut Gallery, ui: &mut Ui<'_, ()>) {
        let avail = (ui.viewport().unwrap_or(SIZE).w - 2.0 * PADDING).max(1.0);
        let shell = Style::default()
            .padding_all(PADDING)
            .gap(PADDING)
            .grow(1.0)
            .bg(if m.high_contrast {
                Color::BLACK
            } else {
                PAGE_BG
            });
        let (shell, left, right) = if avail >= 730.0 {
            let l = (avail - PADDING) * 0.51;
            (shell.row(), l, avail - PADDING - l)
        } else {
            (shell, avail, avail)
        };
        ui.container(shell, |ui| {
            ui.column(m.panel(left, PANEL_BG), |ui| workbench(m, ui, left));
            ui.column(m.panel(right, PANEL_BG), |ui| sidebar(m, ui));
        });
    }
    fn after_frame(app: &mut App<Self>, input: &FrameInput) {
        if std::mem::take(&mut app.model.keep_text_focus) && input.click_edge {
            if let Some(ed) = app
                .model
                .diagnostics
                .as_ref()
                .and_then(|d| d.focus.as_ref())
                .filter(|n| n.role == AccessRole::TextInput)
            {
                app.set_focus_by_id(Some(ed.id));
            }
        }
        let resized = app.model.last_viewport.replace(app.viewport) != Some(app.viewport);
        let interacted = input.click_edge
            || input.scroll_y != 0.0
            || !input.text.is_empty()
            || input.backspace
            || input.paste.is_some()
            || input.ime_composition.is_some()
            || input.ime_commit.is_some()
            || input.key.is_some()
            || input.access_click.is_some();
        if resized || interacted {
            if let Some(frame) = app.flight_recorder().back().copied() {
                app.model.diagnostics = Some(Diagnostics {
                    frame,
                    focus: focused_widget(app),
                });
                app.wake_in(Duration::ZERO);
            }
        }
    }
}

fn focused_widget(app: &App<Demo>) -> Option<AccessNode> {
    let nodes = app.accessibility_tree();
    let mut focus = nodes.iter().find(|n| n.focused)?.clone();
    if focus.role == AccessRole::TextInput {
        let row = nodes
            .iter()
            .find(|n| n.label == "Scrollable list")
            .and_then(|list| {
                nodes
                    .iter()
                    .filter(|n| n.parent == Some(list.id) && n.role == AccessRole::TextInput)
                    .position(|n| n.id == focus.id)
            });
        focus.label = row.map_or_else(
            || "Name input".into(),
            |i| {
                format!(
                    "Row {}",
                    row_id(
                        app.model.scroll.first_visible_row() + i,
                        app.model.swap_pairs
                    )
                )
            },
        );
    }
    Some(focus)
}

fn workbench(m: &mut Gallery, ui: &mut Ui<'_, ()>, width: f32) {
    let inner = (width - 2.0 * PADDING).max(1.0);
    let text = m.text_style(TEXT_SIZE);
    let btn = m.control_style(text.clone().height(44.0));
    let half = btn.clone().width((inner - GAP).max(2.0) * 0.5);
    ui.label_styled("Component workbench", text.clone().font_size(24.0));
    ui.row(Style::default().gap(GAP), |ui| {
        ui.text_input(
            &mut m.draft,
            "Type a name",
            btn.clone().width((inner - 104.0).max(1.0)),
        );
        if ui
            .add(
                Button::new("Save")
                    .enabled(!m.draft.trim().is_empty())
                    .focusable(true)
                    .style(btn.clone().width(96.0)),
            )
            .clicked()
        {
            m.saved.clone_from(&m.draft);
        }
    });
    ui.label_fmt_styled(format_args!("Saved: {}", m.saved), text.clone());
    ui.row(Style::default().gap(GAP), |ui| {
        for (label, preset) in [
            ("Wide", PreviewWidth::Wide),
            ("Narrow", PreviewWidth::Narrow),
        ] {
            let s = if preset == m.preview_width {
                half.clone().bg(if m.high_contrast {
                    Color::rgb(37, 62, 90)
                } else {
                    ACCENT
                })
            } else {
                half.clone()
            };
            if ui
                .add(Button::new(label).enabled(true).focusable(true).style(s))
                .clicked()
            {
                m.preview_width = preset;
                m.keep_text_focus = true;
            }
        }
    });
    ui.row(Style::default().gap(GAP), |ui| {
        if ui
            .add(
                Button::new(if m.large_text {
                    "Standard text"
                } else {
                    "Large text"
                })
                .enabled(true)
                .focusable(true)
                .style(half.clone()),
            )
            .clicked()
        {
            m.large_text = !m.large_text;
            m.keep_text_focus = true;
        }
        if ui
            .add(
                Button::new("Reset scenario")
                    .enabled(true)
                    .focusable(true)
                    .style(half.clone()),
            )
            .clicked()
        {
            m.reset();
        }
    });
    ui.row(Style::default().gap(GAP), |ui| {
        if ui
            .add(
                Button::new("Move marker")
                    .enabled(true)
                    .focusable(true)
                    .style(half.clone()),
            )
            .clicked()
        {
            m.marker_at_end = !m.marker_at_end;
        }
        let lbl = if m.reduced_motion {
            "Reduce motion: On"
        } else {
            "Reduce motion: Off"
        };
        if ui
            .add(
                Button::new(lbl)
                    .enabled(true)
                    .focusable(true)
                    .style(half.clone()),
            )
            .clicked()
        {
            m.reduced_motion = !m.reduced_motion;
        }
    });

    let preview = m.preview_width.pixels().min(inner);
    ui.column(m.panel(preview, PREVIEW_BG), |ui| {
        let inside = (preview - 2.0 * PADDING).max(1.0);
        editable_list(m, ui, inside);
        let track = Style::default()
            .size(inside.min(230.0), 32.0)
            .justify(if m.marker_at_end {
                Justify::End
            } else {
                Justify::Start
            })
            .bg(if m.high_contrast {
                Color::BLACK
            } else {
                PANEL_BG
            })
            .radius(5.0);
        ui.row(track, |ui| {
            if !m.reduced_motion {
                ui.motion(1, Spring::critically_damped(0.0, 0.0, 16.0));
            }
            ui.label_styled(
                "Marker",
                text.clone()
                    .size(85.0, 32.0)
                    .padding(Edges::symmetric(12.0, 5.0))
                    .fg(if m.high_contrast {
                        Color::WHITE
                    } else {
                        Color::rgb(164, 207, 250)
                    }),
            );
        });
    });
}

fn editable_list(m: &mut Gallery, ui: &mut Ui<'_, ()>, width: f32) {
    let text = m.text_style(TEXT_SIZE * if m.large_text { LARGE_TEXT_SCALE } else { 1.0 });
    let field = m.control_style(text.clone().size(width, ROW_HEIGHT));
    ui.label_styled("Wheel or use Page Up/Down.", text.clone());
    ui.checkbox_styled(&mut m.swap_pairs, "Swap row pairs", text.clone());
    let page = ROW_HEIGHT * VISIBLE as f32;
    ui.row(Style::default().gap(GAP), |ui| {
        let btn = m.control_style(
            m.text_style(TEXT_SIZE)
                .size((width - GAP).max(2.0) * 0.5, 44.0),
        );
        if ui
            .add(
                Button::new("Earlier")
                    .enabled(true)
                    .focusable(true)
                    .style(btn.clone()),
            )
            .clicked()
        {
            m.scroll.scroll_by(-page);
        }
        if ui
            .add(
                Button::new("Later")
                    .enabled(true)
                    .focusable(true)
                    .style(btn),
            )
            .clicked()
        {
            m.scroll.scroll_by(page);
        }
    });
    let id_at = |i| row_id(i, m.swap_pairs);
    ui.virtual_scroll(
        &mut m.scroll,
        ROWS,
        page,
        |i| id_at(i) as u64,
        |id| Some(id_at(id as usize)),
        |ui, _, id| {
            let id = id as usize;
            let mut edit = m.edits.remove(&id).unwrap_or_default();
            ui.text_input(&mut edit, &format!("Row {id}"), field.clone());
            if !edit.is_empty() {
                m.edits.insert(id, edit);
            }
        },
    );
    let first = m.scroll.first_visible_row();
    ui.label_fmt_styled(
        format_args!("Rows {}-{} / 100,000", first + 1, first + VISIBLE),
        text,
    );
}

fn sidebar(m: &mut Gallery, ui: &mut Ui<'_, ()>) {
    let (text, snippet) = (m.text_style(TEXT_SIZE), m.text_style(14.0));
    let btn = m.control_style(text.clone().size(200.0, 44.0));
    let contrast = if m.high_contrast {
        "High contrast: On"
    } else {
        "High contrast: Off"
    };
    if ui
        .add(
            Button::new(contrast)
                .enabled(true)
                .focusable(true)
                .style(btn.clone()),
        )
        .clicked()
    {
        m.high_contrast = !m.high_contrast;
        m.keep_text_focus = true;
    }
    ui.label_styled("Last interaction", text.clone().font_size(20.0));
    if let Some(d) = &m.diagnostics {
        let lbl = d.focus.as_ref().map_or("None", |n| n.label.as_str());
        ui.label_fmt_styled(format_args!("Focus: {lbl}"), text.clone());
        ui.label_fmt_styled(
            format_args!(
                "CPU frame time: {:.2} ms",
                d.frame.duration_us as f64 / 1000.0
            ),
            text.clone(),
        );
        ui.label_fmt_styled(
            format_args!("Layout cache hits: {}", d.frame.layout_hits),
            text.clone(),
        );
        ui.label_fmt_styled(
            format_args!("Repaint area: {:.0} px^2", d.frame.damage_area),
            text.clone(),
        );
    }
    ui.label_styled("Widget patterns", text.clone().font_size(20.0));
    if let Some(clip) = &mut m.clipboard {
        if ui
            .add(
                Button::new("Copy Rust snippets")
                    .enabled(true)
                    .focusable(true)
                    .style(btn),
            )
            .clicked()
        {
            m.copy_status = if clip.set_text(PATTERNS) {
                "Copied"
            } else {
                "Copy failed"
            };
        }
        if !m.copy_status.is_empty() {
            ui.label_styled(m.copy_status, text.clone());
        }
    }
    for line in PATTERNS.lines().filter(|l| !l.is_empty()) {
        ui.label_styled(line, snippet.clone());
    }
}

#[cfg(feature = "window")]
fn main() {
    let model = Gallery {
        #[cfg(feature = "clipboard")]
        clipboard: ArboardClipboard::new().map(|c| Box::new(c) as Box<dyn Clipboard>),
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

    #[derive(Default)]
    struct TestClipboard(String);
    impl Clipboard for TestClipboard {
        fn get_text(&mut self) -> Option<String> {
            Some(self.0.clone())
        }
        fn set_text(&mut self, t: &str) -> bool {
            self.0 = t.into();
            true
        }
    }

    fn text_size(g: &TestHarness<Demo>, s: &str) -> f32 {
        g.app
            .scene()
            .iter()
            .find_map(|i| match i {
                DisplayItem::Text(t) if g.app.interner().resolve(t.text) == s => Some(t.size),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn focus_preview_contrast_motion_and_diagnostics() {
        let mut g = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        assert!(g.click_text("Row 1"));
        g.type_text("Row note");
        let focused = g.focused_access().unwrap();
        assert!(g.click_text("Narrow"));
        let narrow = g.focused_access().unwrap();
        assert!(narrow.id == focused.id && narrow.rect.w < focused.rect.w);
        let std_sz = text_size(&g, "Row note");
        assert!(g.click_text("Large text"));
        assert_eq!(
            (g.focused_access().unwrap().id, text_size(&g, "Row note")),
            (focused.id, std_sz * LARGE_TEXT_SCALE)
        );
        for sz in [Size::new(800.0, SIZE.h), Size::new(600.0, 1100.0)] {
            g.app.resize(sz);
            g.frame(&FrameInput::default());
            assert_eq!(g.focused_access().unwrap().id, focused.id);
        }
        assert!(g.click_text("Swap row pairs"));
        assert_eq!(g.focused_access().unwrap().id, focused.id);
        g.type_text(" stays");
        assert_eq!(
            g.app.model.edits.get(&1).map(String::as_str),
            Some("Row note stays")
        );
        assert!(!g.app.model.edits.contains_key(&0));
        assert!(g.click_text("Reset scenario"));
        assert!(
            g.app.model.edits.is_empty()
                && !g.app.model.swap_pairs
                && g.app.model.scroll.first_visible_row() == 0
        );
        assert!(g.app.find_rect("Row 1").unwrap().w > narrow.rect.w);

        // High contrast focus & ring
        let mut g = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        let btn = g
            .find_access(AccessRole::Button, "High contrast: Off")
            .unwrap();
        for _ in 0..20 {
            if g.focused_access().is_some_and(|n| n.id == btn.id) {
                break;
            }
            g.press(KeyAction::Tab);
        }
        let border_px = |g: &TestHarness<Demo>| {
            g.app.renderer.fb
                [btn.rect.y as usize * SIZE.w as usize + (btn.rect.x + btn.rect.w / 2.0) as usize]
        };
        let ring = Color::from_hex(0xffe080).to_argb();
        assert_eq!(
            (g.focused_access().unwrap().id, border_px(&g)),
            (btn.id, ring)
        );
        g.press(KeyAction::Space);
        g.frame(&FrameInput::default());
        let f = g.focused_access().unwrap();
        assert_eq!(
            (
                f.id,
                f.label.as_str(),
                f.rect,
                g.app.renderer.fb[0],
                border_px(&g)
            ),
            (
                btn.id,
                "High contrast: On",
                btn.rect,
                Color::BLACK.to_argb(),
                ring
            )
        );
        g.press(KeyAction::Tab);
        assert_eq!(border_px(&g), Color::WHITE.to_argb());
        assert!(g.click_text("Row 0"));
        g.type_text("Keep editing");
        let ed = g.focused_access().unwrap().id;
        assert!(
            g.click_text("High contrast: On")
                && !g.app.model.high_contrast
                && g.focused_access().unwrap().id == ed
        );
        g.type_text(" here");
        assert_eq!(
            (g.app.model.edits[&0].as_str(), g.app.renderer.fb[0]),
            ("Keep editing here", PAGE_BG.to_argb())
        );

        // Motion + reduced motion
        let mut g = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        let marker = |g: &TestHarness<Demo>| g.app.find_rect("Marker").unwrap().x;
        let start = marker(&g);
        assert!(g.click_text("Move marker"));
        let mid = marker(&g);
        assert!(g.app.wake_deadline().is_some());
        for _ in 0..120 {
            g.frame(&FrameInput::default());
        }
        let end = marker(&g);
        assert!(start < mid && mid < end);
        assert!(
            g.click_text("Reduce motion: Off")
                && g.click_text("Move marker")
                && (marker(&g) - start).abs() < 0.1
        );
        assert!(g.click_text("Move marker") && (marker(&g) - end).abs() < 0.1);
        assert!(
            g.click_text("Reduce motion: On") && g.click_text("Move marker") && marker(&g) > start
        );
        assert!(
            g.click_text("Reduce motion: Off")
                && (marker(&g) - start).abs() < 0.1
                && g.frame(&FrameInput::default()).skipped
        );

        // Diagnostics + idle
        let mut g = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        assert!(g.click_text("Row 0"));
        g.type_text("Diagnostic note");
        let rec = *g.app.flight_recorder().back().unwrap();
        assert!(rec.damage_area > 0.0);
        g.frame(&FrameInput::default());
        assert!(
            g.app.find_rect("Focus: Row 0").is_some()
                && g.app
                    .find_rect(&format!("Layout cache hits: {}", rec.layout_hits))
                    .is_some()
        );
        assert_eq!(
            g.app.model.diagnostics.as_ref().unwrap().frame.frame,
            rec.frame
        );
        assert!(
            g.frame(&FrameInput::default()).skipped && g.app.find_rect("Focus: Row 0").is_some()
        );
    }

    #[test]
    fn clipboard_save_virtual_scroll_and_wheel() {
        let mut g = TestHarness::<Demo>::new(
            Gallery {
                clipboard: Some(Box::new(TestClipboard::default())),
                ..Default::default()
            },
            SIZE,
        );
        for line in PATTERNS.lines().filter(|l| !l.is_empty()) {
            let r = g.app.find_rect(line).unwrap();
            assert!(r.right() <= SIZE.w && r.bottom() <= SIZE.h);
        }
        assert!(
            g.click_text("Copy Rust snippets")
                && g.app.find_rect("Copied").unwrap().bottom() <= SIZE.h
        );
        assert_eq!(
            g.app
                .model
                .clipboard
                .as_mut()
                .unwrap()
                .get_text()
                .as_deref(),
            Some(PATTERNS)
        );

        let mut g = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        let save = g.find_access(AccessRole::Button, "Save").unwrap();
        assert!(save.disabled && g.click_text("Save") && g.app.model.saved.is_empty());
        g.type_text("IRUI");
        let en = g.find_access(AccessRole::Button, "Save").unwrap();
        assert!(en.id == save.id && !en.disabled);
        g.press(KeyAction::Tab);
        assert!(g.find_access(AccessRole::Button, "Save").unwrap().focused);
        g.press(KeyAction::Enter);
        assert_eq!(g.app.model.saved, "IRUI");

        // Swap & paging
        let mut g = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        assert!(g.click_text("Row 0"));
        g.type_text("Row note");
        assert!(g.click_text("Swap row pairs"));
        assert!(g.app.find_rect("Row 1").unwrap().y < g.app.find_rect("Row note").unwrap().y);
        g.type_text(" stays");
        assert_eq!(g.app.model.edits[&0], "Row note stays");
        assert!(g.click_text("Reset scenario") && g.click_text("Row 0"));
        g.type_text("Keep me");
        assert!(
            g.click_text("Later")
                && g.app.model.scroll.first_visible_row() == VISIBLE
                && g.app.find_rect("Keep me").is_none()
        );
        g.press(KeyAction::Enter);
        assert_eq!(g.app.model.scroll.first_visible_row(), 2 * VISIBLE);
        g.press(KeyAction::BackTab);
        g.press(KeyAction::Space);
        g.press(KeyAction::Space);
        assert!(
            g.app.model.scroll.first_visible_row() == 0 && g.app.find_rect("Keep me").is_some()
        );

        // Page keys, scroll_to, wheel
        let mut g = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        g.press(KeyAction::PageDown);
        assert_eq!(g.app.model.scroll.first_visible_row(), 0);
        assert!(g.click_text("Row 0"));
        g.press(KeyAction::PageDown);
        let focus = g.focused_access().unwrap();
        assert!(
            g.app.model.scroll.first_visible_row() == VISIBLE
                && focus.label == "Scrollable list"
                && focus.focusable
        );
        g.press(KeyAction::PageDown);
        assert!(g.app.find_rect("Row 8").is_some() && g.app.find_rect("Row 12").is_none());
        g.press(KeyAction::PageUp);
        assert_eq!(g.app.model.scroll.first_visible_row(), VISIBLE);

        g.app.model.scroll.scroll_to_row(usize::MAX);
        g.frame(&FrameInput::default());
        assert!(
            g.app.model.scroll.first_visible_row() == ROWS - VISIBLE
                && g.app.find_rect("Row 99999").is_some()
        );
        g.app.model.scroll.scroll_to_row(1);
        g.frame(&FrameInput::default());
        assert!(g.click_text("Row 1"));
        let id = g.focused_access().unwrap().id;
        g.app.model.swap_pairs = true;
        g.frame(&FrameInput::default());
        assert_eq!(
            (
                g.app.model.scroll.first_visible_row(),
                g.focused_access().unwrap().id
            ),
            (0, id)
        );
        g.type_text("still focused");
        assert_eq!(g.app.model.edits[&1], "still focused");

        let mut g = TestHarness::<Demo>::new(Gallery::default(), SIZE);
        let pt = |g: &TestHarness<Demo>, l: &str| {
            let r = g.app.find_rect(l).unwrap();
            Point::new(r.x + 1.0, r.y + 1.0)
        };
        let wheel = |g: &mut TestHarness<Demo>, mouse: Point, scroll_y: f32| {
            g.frame(&FrameInput {
                mouse: Some(mouse),
                scroll_y,
                ..Default::default()
            });
        };
        let (outside, inside) = (pt(&g, "Saved: "), pt(&g, "Row 0"));
        wheel(&mut g, outside, ROW_HEIGHT);
        assert_eq!(g.app.model.scroll.first_visible_row(), 0);
        wheel(&mut g, inside, ROW_HEIGHT / 2.0);
        assert_eq!(g.app.model.scroll.first_visible_row(), 0);
        wheel(&mut g, inside, ROW_HEIGHT / 2.0);
        assert!(
            g.app.model.scroll.first_visible_row() == 1
                && g.app.find_rect("Row 0").is_none()
                && pt(&g, "Row 1").y == inside.y
        );
        wheel(&mut g, inside, f32::MAX);
        assert!(
            g.app.model.scroll.first_visible_row() == ROWS - VISIBLE
                && g.app.find_rect("Row 99999").is_some()
        );
        wheel(&mut g, inside, -f32::MAX);
        assert!(g.app.model.scroll.first_visible_row() == 0 && g.app.model.edits.is_empty());
    }
}
