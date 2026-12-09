//! `Ui::text_view`: the virtualized editor / log viewer.

use irui::*;

macro_rules! view_app {
    ($name:ident, $model:ty, |$m:pat_param, $ui:ident| $body:expr) => {
        struct $name;
        impl Program for $name {
            type Model = $model;
            type Msg = ();
            fn update(_: &mut $model, _: ()) -> irui::Command<()> {
                irui::Command::none()
            }
            fn view($m: &mut $model, $ui: &mut Ui<'_, ()>) {
                $body
            }
        }
    };
}

view_app!(View, TextView<Lines>, |m, ui| {
    ui.text_view(m, Style::default().height(202.0));
});

const SHIFT: KeyMods = KeyMods {
    shift: true,
    word: false,
};

fn harness(tv: TextView<Lines>) -> TestHarness<View> {
    let mut h = TestHarness::<View>::new(tv, Size::new(600.0, 240.0));
    h.frame(&FrameInput::default());
    h
}

fn million() -> Lines {
    let mut doc = Lines::new();
    for i in 0..1_000_000 {
        doc.push_line(&format!("[{i:07}] request handled in {}us", i % 997));
    }
    doc
}

fn view_rect(h: &TestHarness<View>) -> Rect {
    let id = h
        .access_nodes()
        .into_iter()
        .find(|n| n.label.ends_with(" lines"))
        .unwrap()
        .id;
    h.app.rect_of(id).unwrap()
}

#[test]
fn million_line_log_builds_only_visible_rows_and_follows_tail() {
    let mut h = harness(TextView::log(million()));
    let s = h.frame(&FrameInput {
        scroll_y: 1.0,
        mouse: Some(Point::new(1.0, 1.0)),
        ..Default::default()
    });
    // 202px / 18px rows = 11 rows: a handful of nodes, not a million.
    assert!(s.nodes < 60, "nodes per frame: {}", s.nodes);
    let texts = h.texts();
    assert!(
        texts.iter().any(|t| t.starts_with("[0999999]")),
        "tail shown: {texts:?}"
    );
    assert!(texts.contains(&"1000001".to_string()), "line numbers");

    // New lines keep the tail in view.
    h.app.model.doc.push_line("[1000000] fresh");
    h.frame(&FrameInput::default());
    assert!(
        h.texts().iter().any(|t| t.starts_with("[1000000] fresh")),
        "{:?} first={}",
        h.texts(),
        h.app.model.first_visible_line()
    );

    // Scrolling up stops following.
    let r = view_rect(&h);
    let mid = Point::new(r.x + 50.0, r.y + 50.0);
    h.frame(&FrameInput {
        mouse: Some(mid),
        scroll_y: -18.0 * 100.0,
        ..Default::default()
    });
    let first = h.app.model.first_visible_line();
    h.app.model.doc.push_line("[1000001] later");
    h.frame(&FrameInput::default());
    assert_eq!(h.app.model.first_visible_line(), first);
    assert!(!h.texts().iter().any(|t| t.starts_with("[1000001]")));

    // Read-only: typing does nothing, but select + copy works.
    h.press(KeyAction::Home);
    h.type_text("zzz");
    assert_eq!(h.app.model.doc.line_count(), 1_000_003);
    h.press_with(KeyAction::Down, SHIFT);
    h.command(EditCommand::Copy);
    let copied = h.app.take_copied_text().unwrap();
    assert!(
        copied.ends_with('\n') && copied.starts_with('['),
        "{copied:?}"
    );
    // Idle frames are skipped.
    assert!(h.frame(&FrameInput::default()).skipped);
}

#[test]
fn page_and_jump_through_a_million_lines() {
    let mut h = harness(TextView::editor(million()));
    h.press_with(
        KeyAction::End,
        KeyMods {
            shift: false,
            word: true,
        },
    );
    assert_eq!(h.app.model.edit.cursor().line, 1_000_000);
    assert!(h.app.model.first_visible_line() > 999_980);
    h.press_with(
        KeyAction::Home,
        KeyMods {
            shift: false,
            word: true,
        },
    );
    assert_eq!(
        (h.app.model.edit.cursor(), h.app.model.first_visible_line()),
        (Pos::new(0, 0), 0)
    );
    h.press(KeyAction::PageDown);
    h.press(KeyAction::PageDown);
    assert_eq!(h.app.model.edit.cursor().line, 20);
    assert!(h.texts().iter().any(|t| t.starts_with("[0000020]")));
    h.app.model.set_cursor(Pos::new(654_321, 3));
    h.frame(&FrameInput::default());
    assert!(h.texts().iter().any(|t| t.starts_with("[0654321]")));
}

#[test]
fn editor_typing_indent_undo_and_pointer() {
    let doc = Lines::from_text("fn main() {\n    let x = 1;\n}");
    let mut h = harness(TextView::editor(doc));
    h.app.model.set_cursor(Pos::new(1, 14));
    h.frame(&FrameInput::default());
    h.press(KeyAction::Enter);
    h.type_text("x");
    assert_eq!(
        h.app.model.doc.text(),
        "fn main() {\n    let x = 1;\n    x\n}"
    );
    h.backspace();
    h.type_text("y += 2;");
    h.command(EditCommand::Undo);
    h.command(EditCommand::Undo);
    h.command(EditCommand::Undo);
    assert_eq!(h.app.model.doc.text(), "fn main() {\n    let x = 1;\n}");
    h.command(EditCommand::Redo);
    assert_eq!(h.app.model.doc.line_count(), 4);

    // Click on row 2 near the start of "let", then drag to row 3.
    let r = view_rect(&h);
    let texts = h.texts();
    assert!(texts.contains(&"    let x = 1;".to_string()));
    let let_rect = h.app.find_rect("    let x = 1;").unwrap();
    let y = |row: f32| r.y + 1.0 + row * 18.0 + 9.0;
    h.click_at(Point::new(let_rect.x + 1.0, y(1.0)));
    h.hover(Point::new(let_rect.x + 1.0, y(1.0)));
    assert_eq!(h.app.model.edit.cursor(), Pos::new(1, 0));
    h.drag(
        Point::new(let_rect.x + 1.0, y(0.0)),
        Point::new(let_rect.x + 1.0, y(1.0)),
    );
    h.command(EditCommand::Cut);
    assert_eq!(h.app.take_copied_text().as_deref(), Some("fn main() {\n"));
    assert!(h.app.model.doc.text().starts_with("    let x"));
    // The selection is drawn: one highlighted row while selecting.
    h.press_with(KeyAction::End, SHIFT);
    let sel = h
        .app
        .scene()
        .iter()
        .filter(|i| matches!(i, DisplayItem::Rect { color, .. } if color.a == 110))
        .count();
    assert_eq!(sel, 1);
}

#[test]
fn capped_log_keeps_numbering_and_caret() {
    let mut doc = Lines::new().with_max_lines(50);
    for i in 0..40 {
        doc.push_line(&format!("line {i}"));
    }
    let mut h = harness(TextView::log(doc));
    h.app.model.set_cursor(Pos::new(30, 0));
    h.app.model.scroll_to_line(20); // away from the tail: no following
    h.frame(&FrameInput::default());
    for i in 40..60 {
        h.app.model.doc.push_line(&format!("line {i}"));
    }
    h.frame(&FrameInput::default());
    // 11 lines dropped: the caret stays on "line 30", now at index 19.
    assert_eq!(h.app.model.edit.cursor().line, 19);
    assert_eq!(h.app.model.doc.line(19), "line 30");
    // The view stays on the same text, numbered from the first line ever.
    let t = h.texts();
    let i = t.iter().position(|s| s == "line 30").unwrap();
    assert_eq!(t[i - 1], "31", "{t:?}");
    h.press_with(
        KeyAction::End,
        KeyMods {
            shift: false,
            word: true,
        },
    );
    assert!(h.texts().contains(&"61".to_string()), "{:?}", h.texts());
}

#[test]
fn long_lines_are_windowed_around_the_caret() {
    let long = (0..400)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect::<String>();
    let mut h = harness(TextView::editor(Lines::from_text(&long)));
    h.press(KeyAction::End);
    let shown = h
        .texts()
        .into_iter()
        .find(|t| long.contains(t.as_str()) && t.len() > 5)
        .unwrap();
    assert!(
        long.ends_with(&shown) && shown.len() < long.len(),
        "{shown}"
    );
    h.press(KeyAction::Home);
    let shown = h
        .texts()
        .into_iter()
        .find(|t| long.contains(t.as_str()) && t.len() > 5)
        .unwrap();
    assert!(
        long.starts_with(&shown) && shown.len() < long.len(),
        "{shown}"
    );
}

#[test]
fn interner_is_rebuilt_before_it_grows_without_bound() {
    view_app!(Ticker, u64, |n, ui| {
        *n += 1;
        ui.label(&format!("{n}:{}", "x".repeat(1 << 20)));
    });
    let mut app = App::<Ticker>::new(0, Size::new(200.0, 100.0));
    for _ in 0..40 {
        app.frame(&FrameInput {
            mouse: Some(Point::new(1.0, 1.0)),
            click_edge: true,
            ..Default::default()
        });
    }
    assert!(app.stats.interner_compactions >= 1);
    assert!(app.interner().byte_len() <= INTERNER_COMPACT_BYTES + (2 << 20));
    assert!(app.scene_texts().iter().any(|t| t.starts_with("40:x")));
}

#[cfg(feature = "rope")]
#[test]
fn rope_backed_editor() {
    view_app!(RopeView, TextView<RopeEditor>, |m, ui| {
        ui.text_view(m, Style::default().height(202.0));
    });
    let text = (0..200_000)
        .map(|i| format!("row {i}\n"))
        .collect::<String>();
    let mut h = TestHarness::<RopeView>::new(
        TextView::editor(RopeEditor::new(text)),
        Size::new(600.0, 240.0),
    );
    h.frame(&FrameInput::default());
    h.app.model.set_cursor(Pos::new(150_000, 3));
    h.frame(&FrameInput::default());
    h.type_text("!");
    assert_eq!(h.app.model.doc.line(150_000), "row! 150000");
    h.command(EditCommand::Undo);
    assert_eq!(h.app.model.doc.line(150_000), "row 150000");
}
