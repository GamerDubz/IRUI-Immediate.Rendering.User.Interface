//! `Ui::reactive` / `Ui::memo` skip view work for subtrees whose signals and
//! inputs did not change, without losing input, focus or accessibility.

use irui::*;
use std::{cell::Cell, rc::Rc};

fn click(p: Point) -> FrameInput {
    FrameInput {
        mouse: Some(p),
        click_edge: true,
        ..Default::default()
    }
}
fn center(r: Rect) -> Point {
    Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0)
}
fn idle() -> FrameInput {
    FrameInput::default()
}

struct Rows {
    cells: Vec<Signal<u32>>,
    builds: Vec<Rc<Cell<u32>>>,
    clicks: u32,
}
impl Rows {
    fn new(n: usize) -> Self {
        Self {
            cells: (0..n).map(|_| Signal::new(0)).collect(),
            builds: (0..n).map(|_| Rc::new(Cell::new(0))).collect(),
            clicks: 0,
        }
    }
    fn builds(&self) -> Vec<u32> {
        self.builds.iter().map(|b| b.get()).collect()
    }
}

#[derive(Clone)]
enum RowMsg {
    Clicked(usize),
}
struct RowsApp;
impl Program for RowsApp {
    type Model = Rows;
    type Msg = RowMsg;
    fn update(m: &mut Rows, msg: RowMsg) -> Command<Self::Msg> {
        let RowMsg::Clicked(i) = msg;
        m.clicks += 1;
        m.cells[i].update(|v| *v += 100);
        Command::none()
    }
    fn view(m: &mut Rows, ui: &mut Ui<'_, RowMsg>) {
        ui.column(Style::default().gap(2.0), |ui| {
            for (i, (cell, builds)) in m.cells.iter().zip(&m.builds).enumerate() {
                ui.reactive(i as u64, |ui| {
                    builds.set(builds.get() + 1);
                    ui.row(Style::default().gap(4.0), |ui| {
                        ui.label(&format!("row {i} = {}", cell.get()));
                        ui.button_msg(&format!("bump {i}"), RowMsg::Clicked(i));
                    });
                });
            }
        });
    }
}

#[test]
fn signal_change_rebuilds_only_the_regions_that_read_it() {
    let mut app = App::<RowsApp>::new(Rows::new(5), Size::new(400.0, 400.0));
    app.frame(&idle());
    assert_eq!(app.model.builds(), [1; 5]);
    assert_eq!((app.stats.memo_hits, app.stats.memo_misses), (0, 5));

    let s = app.frame(&idle());
    assert!(s.skipped, "nothing changed, so the frame is skipped");
    assert_eq!(app.model.builds(), [1; 5]);
    assert_eq!(app.stats.memo_hits, 5);

    app.model.cells[2].set(7);
    let s = app.frame(&idle());
    assert!(!s.skipped);
    assert_eq!(app.model.builds(), [1, 1, 2, 1, 1]);
    assert_eq!((app.stats.memo_hits, app.stats.memo_misses), (9, 6));
    let texts = app.scene_texts();
    assert!(texts.iter().any(|t| t == "row 2 = 7"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "row 4 = 0"), "{texts:?}");

    // Same value again is not a change.
    app.model.cells[2].set(7);
    app.frame(&idle());
    assert_eq!(app.model.builds(), [1, 1, 2, 1, 1]);
}

#[test]
fn clicks_reach_buttons_inside_reused_regions() {
    let mut app = App::<RowsApp>::new(Rows::new(3), Size::new(400.0, 300.0));
    app.frame(&idle());
    app.frame(&idle());
    let r = app.find_rect("bump 1").unwrap();
    app.frame(&click(center(r)));
    assert_eq!(app.model.clicks, 1);
    // Only the clicked row reran (input), then again for its signal change.
    assert_eq!(app.model.builds(), [1, 2, 1]);
    app.frame(&idle());
    assert_eq!(app.model.builds(), [1, 3, 1]);
    assert!(app.find_rect("row 1 = 100").is_some());

    // A click on empty space reruns nothing.
    app.frame(&click(Point::new(395.0, 295.0)));
    assert_eq!(app.model.builds(), [1, 3, 1]);
}

#[test]
fn accessibility_survives_reuse() {
    let mut app = App::<RowsApp>::new(Rows::new(3), Size::new(400.0, 300.0));
    app.frame(&idle());
    let built = app.accessibility_tree();
    app.model.cells[0].set(1);
    app.frame(&idle());
    let reused = app.accessibility_tree();
    let labels = |t: &[AccessNode]| {
        t.iter()
            .filter(|n| n.role == AccessRole::Button)
            .map(|n| n.label.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(&built), labels(&reused));
    assert_eq!(labels(&reused).len(), 3);
    // An accessibility click lands on a button in a reused region.
    let id = reused
        .iter()
        .find(|n| n.label == "bump 2")
        .map(|n| n.id)
        .unwrap();
    app.frame(&FrameInput {
        access_click: Some(id),
        ..Default::default()
    });
    assert_eq!(app.model.clicks, 1);
}

struct Form {
    name: TextEditor,
    other: TextEditor,
    builds: Rc<Cell<u32>>,
}
struct FormApp;
impl Program for FormApp {
    type Model = Form;
    type Msg = ();
    fn update(_: &mut Form, _: ()) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(m: &mut Form, ui: &mut Ui<'_, ()>) {
        ui.column(Style::default().gap(4.0), |ui| {
            ui.text_editor(&mut m.other, "other", Style::default().width(200.0));
            let b = &m.builds;
            let name = &mut m.name;
            ui.reactive(1, |ui| {
                b.set(b.get() + 1);
                ui.text_editor(name, "name", Style::default().width(200.0));
            });
        });
    }
}

#[test]
fn keyboard_and_focus_reach_reused_regions() {
    let mut app = App::<FormApp>::new(
        Form {
            name: TextEditor::default(),
            other: TextEditor::default(),
            builds: Rc::new(Cell::new(0)),
        },
        Size::new(300.0, 200.0),
    );
    app.frame(&idle());
    app.frame(&idle());
    let b0 = app.model.builds.get();
    // Focus sits on the first editor; typing there does not touch the region.
    app.frame(&FrameInput {
        text: "a".into(),
        ..Default::default()
    });
    assert_eq!(
        (app.model.other.text.as_str(), app.model.builds.get()),
        ("a", b0)
    );
    // Tab moves focus into the region, which must rebuild to take it.
    app.frame(&FrameInput {
        key: Some(KeyAction::Tab),
        ..Default::default()
    });
    assert!(app.model.builds.get() > b0);
    app.frame(&FrameInput {
        text: "z".into(),
        ..Default::default()
    });
    assert_eq!(app.model.name.text, "z");
    assert_eq!(app.model.other.text, "a");
}

struct Nested {
    outer: Signal<u32>,
    inner: [Signal<u32>; 2],
    builds: [Rc<Cell<u32>>; 3],
}
struct NestedApp;
impl Program for NestedApp {
    type Model = Nested;
    type Msg = ();
    fn update(_: &mut Nested, _: ()) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(m: &mut Nested, ui: &mut Ui<'_, ()>) {
        let m = &*m;
        ui.reactive(10, |ui| {
            m.builds[0].set(m.builds[0].get() + 1);
            ui.label(&format!("outer {}", m.outer.get()));
            for i in 0..2 {
                ui.reactive(i, |ui| {
                    m.builds[i as usize + 1].set(m.builds[i as usize + 1].get() + 1);
                    ui.label(&format!("inner {i} {}", m.inner[i as usize].get()));
                });
            }
        });
    }
}

#[test]
fn nested_regions_skip_and_rebuild_independently() {
    let mut app = App::<NestedApp>::new(
        Nested {
            outer: Signal::new(0),
            inner: [Signal::new(0), Signal::new(0)],
            builds: Default::default(),
        },
        Size::new(300.0, 200.0),
    );
    let builds = |a: &App<NestedApp>| a.model.builds.each_ref().map(|b| b.get());
    app.frame(&idle());
    assert_eq!(builds(&app), [1, 1, 1]);
    for _ in 0..3 {
        app.frame(&idle());
    }
    assert_eq!(builds(&app), [1, 1, 1]);
    assert_eq!(app.memo_cache().len(), 3, "inner regions stay cached");

    app.model.inner[1].set(5);
    app.frame(&idle());
    assert_eq!(builds(&app), [2, 1, 2]);
    assert!(app.scene_texts().iter().any(|t| t == "inner 1 5"));

    app.model.outer.set(1);
    app.frame(&idle());
    assert_eq!(builds(&app), [3, 1, 2]);
    assert!(app.scene_texts().iter().any(|t| t == "outer 1"));
    app.model.inner[0].set(7);
    app.frame(&idle());
    assert_eq!(builds(&app), [4, 2, 2]);
    assert!(app.scene_texts().iter().any(|t| t == "inner 0 7"));
}

struct Toggle {
    show: bool,
    inputs: u64,
    builds: Rc<Cell<u32>>,
    bound: Signal<String>,
}
struct ToggleApp;
impl Program for ToggleApp {
    type Model = Toggle;
    type Msg = ();
    fn update(_: &mut Toggle, _: ()) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(m: &mut Toggle, ui: &mut Ui<'_, ()>) {
        if m.show {
            let (b, bound) = (&m.builds, &m.bound);
            ui.memo(3, m.inputs, |ui| {
                b.set(b.get() + 1);
                ui.label_signal(bound);
                ui.label(&format!("size {:?}", ui.viewport().map(|v| v.w)));
            });
        }
    }
}

#[test]
fn inputs_viewport_bindings_and_pruning() {
    let mut app = App::<ToggleApp>::new(
        Toggle {
            show: true,
            inputs: 1,
            builds: Rc::new(Cell::new(0)),
            bound: Signal::new("first".into()),
        },
        Size::new(300.0, 200.0),
    );
    app.frame(&idle());
    app.frame(&idle());
    assert_eq!(app.model.builds.get(), 1);
    // `label_signal` peeks, so the region is reused but the binding still
    // updates the retained label.
    app.model.bound.set("second".into());
    app.frame(&idle());
    assert_eq!(app.model.builds.get(), 1);
    assert!(app.scene_texts().iter().any(|t| t == "second"));
    app.model.inputs = 2;
    app.frame(&idle());
    assert_eq!(app.model.builds.get(), 2);
    app.resize(Size::new(320.0, 200.0));
    app.frame(&idle());
    assert_eq!(app.model.builds.get(), 3);
    assert!(app.scene_texts().iter().any(|t| t == "size Some(320.0)"));
    app.model.show = false;
    app.frame(&idle());
    assert!(app.memo_cache().is_empty(), "unused regions are dropped");
}
