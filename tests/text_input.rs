//! End-to-end tests for the text widgets: keyboard navigation, selection,
//! clipboard, undo/redo, pointer, IME and what the scene draws for them.

use irui::core::measure_text_size;
use irui::text_edit::FieldGeom;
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

view_app!(Field, String, |m, ui| {
    ui.text_input(m, "name", Style::default().width(400.0));
});
view_app!(Area, String, |m, ui| {
    ui.text_area(m, "notes", Style::default().width(400.0));
});
view_app!(Editor, TextEditor, |m, ui| {
    ui.text_editor(m, "code", Style::default().width(400.0));
});
view_app!(Narrow, String, |m, ui| {
    ui.text_input(m, "", Style::default().width(120.0));
});

const SHIFT: KeyMods = KeyMods {
    shift: true,
    word: false,
};
const WORD: KeyMods = KeyMods {
    shift: false,
    word: true,
};
const SHIFT_WORD: KeyMods = KeyMods {
    shift: true,
    word: true,
};

fn field(text: &str) -> TestHarness<Field> {
    let mut h = TestHarness::<Field>::new(text.into(), Size::new(480.0, 120.0));
    h.frame(&FrameInput::default());
    h
}

fn text_rect<P: Program>(h: &TestHarness<P>) -> Rect {
    let id = h.find_all_access(AccessRole::TextInput)[0].id;
    h.app.rect_of(id).unwrap()
}

/// The caret node as the scene builder sees it.
fn caret<P: Program>(h: &TestHarness<P>) -> Option<TextCaret> {
    h.app.text_caret()
}

#[test]
fn keyboard_navigation_and_selection() {
    let mut h = field("hello brave world");
    h.press_with(KeyAction::Left, WORD);
    h.press_with(KeyAction::Left, SHIFT_WORD); // "brave " (word starts, like Ctrl+Left)
    h.type_text("new ");
    assert_eq!(h.app.model, "hello new world");
    h.press(KeyAction::Home);
    h.press_with(KeyAction::Right, SHIFT);
    h.press_with(KeyAction::Right, SHIFT);
    h.type_text("J");
    assert_eq!(h.app.model, "Jllo new world");
    h.press_with(KeyAction::End, SHIFT);
    assert!(caret(&h).is_some_and(|c| c.anchor == 1 && c.cursor == 14));
    h.press(KeyAction::Left); // collapses to the selection start
    h.type_text("e");
    assert_eq!(h.app.model, "Jello new world");
    // Up/Down in a single-line field jump to the ends.
    h.press(KeyAction::Up);
    h.type_text(">");
    h.press(KeyAction::Down);
    h.type_text("<");
    assert_eq!(h.app.model, ">Jello new world<");
    // Word delete both ways.
    let word_back = FrameInput {
        backspace: true,
        mods: WORD,
        ..Default::default()
    };
    h.frame(&word_back);
    assert_eq!(
        h.app.model, ">Jello new world",
        "punctuation is its own word"
    );
    h.frame(&word_back);
    assert_eq!(h.app.model, ">Jello new ");
    h.press(KeyAction::Home);
    h.press_with(KeyAction::Delete, WORD);
    assert_eq!(h.app.model, "Jello new ");
}

#[test]
fn clipboard_cut_copy_paste_and_select_all() {
    let mut h = field("copy me");
    h.command(EditCommand::SelectAll);
    h.command(EditCommand::Copy);
    assert_eq!(h.app.take_copied_text().as_deref(), Some("copy me"));
    assert_eq!(h.app.take_copied_text(), None);
    h.press(KeyAction::End);
    h.press_with(KeyAction::Left, SHIFT_WORD);
    h.command(EditCommand::Cut);
    let copied = h.app.take_copied_text();
    assert_eq!(
        (h.app.model.as_str(), copied.as_deref()),
        ("copy ", Some("me"))
    );
    // Copy with nothing selected copies nothing.
    h.command(EditCommand::Copy);
    assert_eq!(h.app.take_copied_text(), None);
    h.command(EditCommand::SelectAll);
    h.paste("line one\r\nline two\u{7}");
    assert_eq!(h.app.model, "line one line two");

    // An installed Clipboard receives the text directly.
    #[derive(Clone, Default)]
    struct Mem(std::sync::Arc<std::sync::Mutex<String>>);
    impl Clipboard for Mem {
        fn get_text(&mut self) -> Option<String> {
            Some(self.0.lock().unwrap().clone())
        }
        fn set_text(&mut self, t: &str) -> bool {
            *self.0.lock().unwrap() = t.into();
            true
        }
    }
    let mem = Mem::default();
    h.app.set_clipboard(Box::new(mem.clone()));
    h.command(EditCommand::SelectAll);
    h.command(EditCommand::Copy);
    assert_eq!(*mem.0.lock().unwrap(), "line one line two");
    assert_eq!(h.app.take_copied_text(), None);
}

#[test]
fn undo_redo_through_the_widget() {
    let mut h = field("");
    h.type_text("h");
    h.type_text("i");
    h.type_text(" there");
    h.paste("!!");
    assert_eq!(h.app.model, "hi there!!");
    h.command(EditCommand::Undo);
    assert_eq!(h.app.model, "hi there");
    h.command(EditCommand::Undo);
    assert_eq!(h.app.model, "hi");
    h.command(EditCommand::Redo);
    assert_eq!(h.app.model, "hi there");
    h.backspace();
    h.backspace();
    h.command(EditCommand::Undo);
    assert_eq!(h.app.model, "hi there");
    // The app replaced the text: history no longer applies, nothing panics.
    h.app.model = "x".into();
    h.command(EditCommand::Undo);
    assert_eq!(h.app.model, "x");
    h.type_text("y");
    assert_eq!(h.app.model, "xy");
}

#[test]
fn pointer_places_caret_and_drag_selects() {
    let mut h = field("abcdefghij");
    let r = text_rect(&h);
    let style = Style::default().width(400.0);
    let m = |s: &str| measure_text_size(s, 14.0);
    let g = FieldGeom::new(r, &style, "abcdefghij", Some(10), &m);
    let x_of = |i: usize| g.x + m(&"abcdefghij"[..i]).w;
    let y = r.y + r.h / 2.0;
    h.click_at(Point::new(x_of(3) + 1.0, y));
    h.hover(Point::new(x_of(3) + 1.0, y));
    h.type_text("_");
    assert_eq!(h.app.model, "abc_defghij");
    h.drag(Point::new(x_of(1), y), Point::new(x_of(5), y));
    assert!(caret(&h).is_some_and(|c| (c.anchor, c.cursor) == (1, 5)));
    h.type_text("Z");
    assert_eq!(h.app.model, "aZefghij");
    // Shift-click extends from the caret.
    h.frame(&FrameInput {
        mouse: Some(Point::new(x_of(7), y)),
        click_edge: true,
        mouse_down: true,
        mods: SHIFT,
        ..Default::default()
    });
    h.hover(Point::new(x_of(7), y));
    assert!(caret(&h).is_some_and(|c| (c.anchor, c.cursor) == (2, 7)));
}

#[test]
fn ime_preedit_commit_and_candidate_area() {
    let mut h = field("ab");
    let r = text_rect(&h);
    h.click_at(Point::new(r.x + r.w - 4.0, r.y + r.h / 2.0));
    h.hover(Point::new(0.0, 0.0));
    let area = h
        .app
        .ime_cursor_area()
        .expect("focused field reports caret area");
    assert!(r.contains(Point::new(area.x, area.y + 1.0)));
    h.press_with(KeyAction::Left, SHIFT);
    h.ime_preedit("にほ");
    assert!(
        h.texts().contains(&"aにほ".to_string()),
        "preedit replaces the selection"
    );
    assert_eq!(h.app.model, "ab", "composition never touches the model");
    let c = caret(&h).unwrap();
    assert_eq!((c.preedit_start, c.preedit_end, c.cursor), (1, 7, 7));
    // Keys belong to the IME while composing.
    h.frame(&FrameInput {
        ime_composition: Some("にほ".into()),
        backspace: true,
        key: Some(KeyAction::Left),
        text: "x".into(),
        ..Default::default()
    });
    assert_eq!(h.app.model, "ab");
    h.ime_commit("日本");
    assert_eq!(h.app.model, "a日本");
    h.command(EditCommand::Undo);
    assert_eq!(h.app.model, "ab");
}

#[test]
fn text_area_and_editor_are_multiline() {
    let mut h = TestHarness::<Area>::new(String::new(), Size::new(480.0, 200.0));
    h.frame(&FrameInput::default());
    h.type_text("first");
    h.press(KeyAction::Enter);
    h.paste("second\r\nthird");
    assert_eq!(h.app.model, "first\nsecond\nthird");
    h.press(KeyAction::Up);
    h.press(KeyAction::Up);
    h.press(KeyAction::Home);
    h.press_with(KeyAction::Down, SHIFT);
    h.command(EditCommand::Cut);
    assert_eq!(h.app.model, "second\nthird");
    assert_eq!(h.app.take_copied_text().as_deref(), Some("first\n"));

    let mut e =
        TestHarness::<Editor>::new(TextEditor::new("ab\ncd".into()), Size::new(480.0, 200.0));
    e.frame(&FrameInput::default());
    e.press(KeyAction::Up);
    assert_eq!(e.app.model.cursor, 2);
    e.press_with(KeyAction::Home, SHIFT);
    e.command(EditCommand::Copy);
    assert_eq!(e.app.take_copied_text().as_deref(), Some("ab"));
    // The app moving the cursor drops the selection instead of extending it.
    e.app.model.cursor = 5;
    e.type_text("!");
    assert_eq!(e.app.model.text, "ab\ncd!");
    e.command(EditCommand::Undo);
    assert_eq!(
        (e.app.model.text.as_str(), e.app.model.cursor),
        ("ab\ncd", 5)
    );
}

#[test]
fn scene_draws_caret_selection_and_scrolls_long_text() {
    let mut h = field("hello");
    let rects = |h: &TestHarness<Field>| {
        h.app
            .scene()
            .iter()
            .filter(|i| matches!(i, DisplayItem::Rect { .. }))
            .count()
    };
    // The only field takes focus, so box + caret are drawn.
    assert!(caret(&h).is_some());
    let base = rects(&h);
    h.press_with(KeyAction::Left, SHIFT);
    assert_eq!(rects(&h), base + 1, "selection");
    // Caret moves repaint: the frame is not skipped.
    let s = h.app.frame(&FrameInput {
        key: Some(KeyAction::Home),
        ..Default::default()
    });
    assert!(!s.skipped);

    let mut n = TestHarness::<Narrow>::new(String::new(), Size::new(480.0, 120.0));
    n.frame(&FrameInput::default());
    let r = text_rect(&n);
    n.click_at(Point::new(r.x + 10.0, r.y + r.h / 2.0));
    let long = "0123456789abcdefghijklmnopqrstuvwxyz";
    n.type_text(long);
    let shown = n
        .texts()
        .into_iter()
        .find(|t| long.contains(t.as_str()))
        .unwrap();
    assert!(
        shown.len() < long.len() && long.ends_with(&shown),
        "tail visible: {shown}"
    );
    n.press(KeyAction::Home);
    let shown = n
        .texts()
        .into_iter()
        .find(|t| long.contains(t.as_str()))
        .unwrap();
    assert!(
        long.starts_with(&shown) && shown.len() < long.len(),
        "head visible: {shown}"
    );
    for item in n.app.scene() {
        if let DisplayItem::Text(t) = item {
            assert!(t.origin.x >= r.x, "text stays inside the box");
        }
    }
}

#[test]
fn only_the_focused_field_has_a_caret() {
    view_app!(Two, (String, String), |m, ui| {
        ui.text_input(&mut m.0, "a", Style::default());
        ui.text_input(&mut m.1, "b", Style::default());
    });
    let mut h = TestHarness::<Two>::new(Default::default(), Size::new(300.0, 120.0));
    h.frame(&FrameInput::default());
    h.type_text("1");
    h.press(KeyAction::Tab);
    h.type_text("2");
    assert_eq!(h.app.model, ("1".into(), "2".into()));
    let carets = h
        .app
        .scene()
        .iter()
        .filter(|i| matches!(i, DisplayItem::Rect { rect, .. } if rect.w == 1.5))
        .count();
    assert_eq!(carets, 1);
}

#[test]
fn edit_state_is_dropped_with_the_field() {
    view_app!(Toggle, (bool, String), |m, ui| {
        if m.0 {
            ui.text_input(&mut m.1, "", Style::default());
        }
    });
    let mut h = TestHarness::<Toggle>::new((true, String::new()), Size::new(300.0, 100.0));
    h.frame(&FrameInput::default());
    h.type_text("abc");
    h.app.model.0 = false;
    h.frame(&FrameInput::default());
    h.app.model.0 = true;
    h.frame(&FrameInput::default());
    h.command(EditCommand::Undo);
    assert_eq!(
        h.app.model.1, "abc",
        "a field that left the UI starts with fresh history"
    );
}
