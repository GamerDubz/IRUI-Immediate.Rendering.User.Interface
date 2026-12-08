use irui::*;

// ------------------------------------------------------------- Elm counter

struct Counter {
    count: i32,
    tick: Signal<u64>,
}
#[derive(Clone, PartialEq, Debug)]
enum Msg {
    Inc,
    Dec,
}
struct CounterApp;
impl Program for CounterApp {
    type Model = Counter;
    type Msg = Msg;
    fn update(m: &mut Counter, msg: Msg) {
        match msg {
            Msg::Inc => m.count += 1,
            Msg::Dec => m.count -= 1,
        }
    }
    fn view(m: &mut Counter, ui: &mut Ui<'_, Msg>) {
        let t = m.tick.get(); // signal dependency: changing it must repaint
        ui.column(
            Style::default()
                .bg(Color::from_hex(0x1a1a24))
                .padding_all(16.0)
                .gap(8.0)
                .grow(1.0),
            |ui| {
                ui.label(&format!("count: {}", m.count));
                ui.label(&format!("tick: {t}"));
                ui.row(Style::default().gap(8.0), |ui| {
                    ui.button_msg("-", Msg::Dec);
                    ui.button_msg("+", Msg::Inc);
                });
            },
        );
    }
}

fn click_at(app: &mut App<CounterApp>, text: &str) {
    let r = app.find_rect(text).expect("button rect");
    let c = Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
    app.frame(&FrameInput {
        mouse: Some(c),
        click_edge: true,
        ..Default::default()
    });
}

#[test]
fn elm_counter_click_and_message_flow() {
    let mut app = App::<CounterApp>::new(
        Counter {
            count: 0,
            tick: Signal::new(0),
        },
        Size::new(400.0, 300.0),
    );
    let s1 = app.frame(&FrameInput::default());
    assert!(!s1.skipped && s1.nodes > 3 && s1.items > 0);
    assert!(
        app.scene_texts().iter().any(|t| t == "count: 0"),
        "texts: {:?}",
        app.scene_texts()
    );

    // Immediate identity: button rects exist for hit testing.
    let plus = app.find_rect("+").expect("+ button laid out");
    assert!(plus.w > 0.0 && plus.h >= 30.0);

    // Click "+": message is drained into update() after this frame's view,
    // so the *next* frame shows count: 1 (Iced semantics).
    click_at(&mut app, "+");
    app.frame(&FrameInput::default());
    assert!(
        app.scene_texts().iter().any(|t| t == "count: 1"),
        "after +: {:?}",
        app.scene_texts()
    );

    click_at(&mut app, "-");
    app.frame(&FrameInput::default());
    assert!(app.scene_texts().iter().any(|t| t == "count: 0"));

    // Direct dispatch path.
    app.dispatch(Msg::Inc);
    app.dispatch(Msg::Inc);
    let s = app.frame(&FrameInput::default());
    assert!(!s.skipped);
    assert!(app.scene_texts().iter().any(|t| t == "count: 2"));
}

#[test]
fn skipped_layout_and_paint_still_run_the_view() {
    struct ViewCounter;
    impl Program for ViewCounter {
        type Model = usize;
        type Msg = ();

        fn update(_: &mut usize, _: ()) {}

        fn view(count: &mut usize, ui: &mut Ui<'_, ()>) {
            *count += 1;
            ui.label("unchanged");
        }
    }

    let mut app = App::<ViewCounter>::new(0, Size::new(200.0, 100.0));
    assert!(!app.frame(&FrameInput::default()).skipped);
    for count in 2..=4 {
        assert!(app.frame(&FrameInput::default()).skipped);
        assert_eq!(app.model, count);
    }
}

#[test]
fn unchanged_frame_is_skipped_and_signal_change_forces_repaint() {
    let mut app = App::<CounterApp>::new(
        Counter {
            count: 5,
            tick: Signal::new(0),
        },
        Size::new(400.0, 300.0),
    );
    app.frame(&FrameInput::default());
    let s = app.frame(&FrameInput::default());
    assert!(
        s.skipped,
        "identical frame with no signal change must skip layout+paint"
    );
    assert_eq!(app.stats.skipped_frames, 1);

    app.model.tick.set(7);
    let s = app.frame(&FrameInput::default());
    assert!(!s.skipped, "signal change must invalidate the tracked view");
    assert!(app.scene_texts().iter().any(|t| t == "tick: 7"));

    // Setting the same value again is a no-op (Slint binding semantics).
    app.model.tick.set(7);
    let s = app.frame(&FrameInput::default());
    assert!(s.skipped);
}

#[test]
fn small_change_produces_small_damage() {
    let mut app = App::<CounterApp>::new(
        Counter {
            count: 0,
            tick: Signal::new(0),
        },
        Size::new(400.0, 300.0),
    );
    app.frame(&FrameInput::default());
    app.dispatch(Msg::Inc);
    let s = app.frame(&FrameInput::default());
    assert!(!s.skipped);
    assert!(s.damage_rects >= 1);
    // Damage must be far smaller than the whole 400x300 viewport: only the
    // label line changed, not a full-screen repaint.
    assert!(
        s.damage_area < 400.0 * 300.0 * 0.5,
        "damage area {} too large",
        s.damage_area
    );
}

#[test]
fn cpu_pixels_match_scene() {
    let mut app = App::<CounterApp>::new(
        Counter {
            count: 0,
            tick: Signal::new(0),
        },
        Size::new(120.0, 90.0),
    );
    app.frame(&FrameInput::default());
    // Root column bg fills the viewport (grow in column root, stretched).
    let center = app.renderer.pixel(60, 45);
    assert_eq!(center, Color::from_hex(0x1a1a24), "container bg pixel");
    let btn = app.find_rect("+").unwrap();
    let bp = app
        .renderer
        .pixel((btn.x + 2.0) as u32, (btn.y + 2.0) as u32);
    assert_eq!(bp, Color::from_hex(0x2e8bff), "button bg pixel");
}

// ------------------------------------------------------------- widgets

struct Widgets {
    agree: bool,
    volume: f64,
    name: String,
}
#[derive(Clone)]
#[allow(dead_code)]
enum WMsg {
    None,
}
struct WidgetApp;
impl Program for WidgetApp {
    type Model = Widgets;
    type Msg = WMsg;
    fn update(_m: &mut Widgets, _msg: WMsg) {}
    fn view(m: &mut Widgets, ui: &mut Ui<'_, WMsg>) {
        ui.column(
            Style::default().padding_all(12.0).gap(10.0).grow(1.0),
            |ui| {
                ui.checkbox("agree", &mut m.agree);
                let (changed, v) = ui.slider(m.volume, Style::default().width(200.0));
                if changed {
                    m.volume = v;
                }
                ui.label(&format!("volume: {:.2}", m.volume));
                ui.text_input(&mut m.name, "your name", Style::default());
                ui.label(&format!(
                    "hello {}",
                    if m.name.is_empty() { "?" } else { &m.name }
                ));
            },
        );
    }
}

#[test]
fn widgets_checkbox_slider_textinput() {
    let mut app = App::<WidgetApp>::new(
        Widgets {
            agree: false,
            volume: 0.25,
            name: String::new(),
        },
        Size::new(300.0, 240.0),
    );
    app.frame(&FrameInput::default());
    assert!(
        app.scene_texts().iter().any(|t| t == "your name"),
        "placeholder shown: {:?}",
        app.scene_texts()
    );

    // Checkbox click toggles.
    let r = app.find_rect("agree").unwrap();
    app.frame(&FrameInput {
        mouse: Some(Point::new(r.x + 5.0, r.y + 5.0)),
        click_edge: true,
        ..Default::default()
    });
    assert!(app.model.agree, "checkbox toggled on click");
    app.frame(&FrameInput::default());
    assert!(app.model.agree);

    // Slider drag to ~75%.
    let sr = app
        .retained()
        .order
        .iter()
        .rev()
        .find_map(|id| {
            let (kind, _) = *app.retained().info.get(id)?;
            if kind == Kind::Slider {
                app.rect_of(*id)
            } else {
                None
            }
        })
        .expect("slider rect");
    app.frame(&FrameInput {
        mouse: Some(Point::new(sr.x + sr.w * 0.75, sr.y + sr.h / 2.0)),
        mouse_down: true,
        ..Default::default()
    });
    assert!(
        (app.model.volume - 0.75).abs() < 0.02,
        "slider volume {}",
        app.model.volume
    );
    app.frame(&FrameInput::default());
    assert!(
        app.scene_texts().iter().any(|t| t == "volume: 0.75"),
        "{:?}",
        app.scene_texts()
    );

    // Typing into the text input.
    app.frame(&FrameInput {
        text: "ada".to_owned(),
        ..Default::default()
    });
    assert_eq!(app.model.name, "ada");
    app.frame(&FrameInput {
        backspace: true,
        ..Default::default()
    });
    assert_eq!(app.model.name, "ad");
}

// ------------------------------------------------------------- layout via app

struct LayoutApp;
#[derive(Clone)]
#[allow(dead_code)]
enum LMsg {
    None,
}
struct LModel;
impl Program for LayoutApp {
    type Model = LModel;
    type Msg = LMsg;
    fn update(_m: &mut LModel, _msg: LMsg) {}
    fn view(_m: &mut LModel, ui: &mut Ui<'_, LMsg>) {
        ui.row(
            Style::default().gap(10.0).size(300.0, 50.0).grow(1.0),
            |ui| {
                ui.spacer(Style::default().width(50.0));
                ui.spacer(Style::default().grow(1.0));
            },
        );
    }
}

#[test]
fn row_grow_layout_through_app() {
    let mut app = App::<LayoutApp>::new(LModel, Size::new(300.0, 50.0));
    app.frame(&FrameInput::default());
    let rects: Vec<Rect> = app
        .retained()
        .order
        .iter()
        .filter_map(|id| app.rect_of(*id))
        .collect();
    // root row (300x50), fixed spacer x=0 w=50, growing spacer x=60 w=240
    assert!(
        rects.contains(&Rect::new(0.0, 0.0, 50.0, 50.0)),
        "fixed: {:?}",
        rects
    );
    assert!(
        rects.contains(&Rect::new(60.0, 0.0, 240.0, 50.0)),
        "grown: {:?}",
        rects
    );
}

// ------------------------------------------------------------- grid layout

struct GridApp;
#[derive(Clone)]
#[allow(dead_code)]
enum GridMsg {
    None,
}
struct GridModel;
impl Program for GridApp {
    type Model = GridModel;
    type Msg = GridMsg;
    fn update(_m: &mut GridModel, _msg: GridMsg) {}
    fn view(_m: &mut GridModel, ui: &mut Ui<'_, GridMsg>) {
        ui.grid(2, Style::default().gap(10.0).width(210.0), |ui| {
            for _ in 0..3 {
                ui.spacer(Style::default().height(20.0));
            }
        });
    }
}

#[test]
fn grid_layout_places_cells_row_major() {
    let mut app = App::<GridApp>::new(GridModel, Size::new(300.0, 200.0));
    app.frame(&FrameInput::default());
    let rects: Vec<Rect> = app
        .retained()
        .order
        .iter()
        .filter_map(|id| app.rect_of(*id))
        .collect();
    // Solver-relative expectations (built-in solver stretches the grid to
    // the 300px viewport; taffy honours the explicit 210px width — both
    // are acceptable, cells must flow row-major with a 10px gap):
    let mut cells: Vec<Rect> = rects
        .iter()
        .copied()
        .filter(|r| r.h == 20.0 && r.w > 50.0)
        .collect();
    cells.sort_by(|a, b| (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap());
    assert_eq!(cells.len(), 3, "cells: {rects:?}");
    assert_eq!((cells[0].x, cells[0].y), (0.0, 0.0), "cell 0: {rects:?}");
    assert_eq!(
        cells[1].x,
        cells[0].w + 10.0,
        "cell 1 right of cell 0 + gap: {rects:?}"
    );
    assert_eq!(cells[1].y, 0.0, "cell 1 same row: {rects:?}");
    assert_eq!(cells[2].x, 0.0, "cell 2 wraps to column 0: {rects:?}");
    assert_eq!(
        cells[2].y,
        cells[0].h + 10.0,
        "cell 2 row 2 below + gap: {rects:?}"
    );
}

// ------------------------------------------------------------- text area + paste

struct AreaModel {
    buf: String,
}
#[derive(Clone)]
#[allow(dead_code)]
enum AreaMsg {
    None,
}
struct AreaApp;
impl Program for AreaApp {
    type Model = AreaModel;
    type Msg = AreaMsg;
    fn update(_m: &mut AreaModel, _msg: AreaMsg) {}
    fn view(m: &mut AreaModel, ui: &mut Ui<'_, AreaMsg>) {
        ui.column(Style::default().grow(1.0), |ui| {
            ui.text_area(&mut m.buf, "type…", Style::default().height(80.0));
        });
    }
}

#[test]
fn text_area_multiline_and_paste() {
    let mut app = App::<AreaApp>::new(AreaModel { buf: String::new() }, Size::new(300.0, 200.0));
    app.frame(&FrameInput::default());
    app.frame(&FrameInput {
        text: "alpha\nbeta".to_owned(),
        ..Default::default()
    });
    assert_eq!(app.model.buf, "alpha\nbeta");
    let texts = app.scene_texts();
    assert!(
        texts.iter().any(|t| t == "alpha") && texts.iter().any(|t| t == "beta"),
        "lines split: {texts:?}"
    );
    app.frame(&FrameInput {
        paste: Some("XYZ".to_owned()),
        ..Default::default()
    });
    assert!(
        app.model.buf.ends_with("XYZ"),
        "paste appended: {:?}",
        app.model.buf
    );
}

// ------------------------------------------------------------- signal bindings

struct BindModel {
    label: Signal<String>,
    vol: Signal<f64>,
    on: Signal<bool>,
}
#[derive(Clone)]
#[allow(dead_code)]
enum BindMsg {
    None,
}
struct BindApp;
impl Program for BindApp {
    type Model = BindModel;
    type Msg = BindMsg;
    fn update(_m: &mut BindModel, _msg: BindMsg) {}
    fn view(m: &mut BindModel, ui: &mut Ui<'_, BindMsg>) {
        // NOTE: view never reads the signals with get() — bindings mutate
        // the retained nodes in place after the view.
        ui.column(Style::default().grow(1.0).gap(4.0), |ui| {
            ui.label_signal(&m.label);
            ui.checkbox_signal("enabled", &m.on);
            ui.slider_signal(&m.vol, Style::default().width(160.0));
            ui.label("static");
        });
    }
}

#[test]
fn signal_bindings_mutate_retained_nodes_without_view_reads() {
    let mut app = App::<BindApp>::new(
        BindModel {
            label: Signal::new("initial".to_owned()),
            vol: Signal::new(0.25),
            on: Signal::new(false),
        },
        Size::new(300.0, 200.0),
    );
    app.frame(&FrameInput::default());
    assert!(app.scene_texts().iter().any(|t| t == "initial"));
    app.model.label.set("changed externally".to_owned());
    app.model.on.set(true);
    let s = app.frame(&FrameInput::default());
    assert!(!s.skipped, "binding-only change must not be frame-skipped");
    assert!(
        app.scene_texts().iter().any(|t| t == "changed externally"),
        "{:?}",
        app.scene_texts()
    );
    // Checkbox bound node reflects signal: find its rect, click toggles signal back.
    let r = app.find_rect("enabled").unwrap();
    app.frame(&FrameInput {
        mouse: Some(Point::new(r.x + 2.0, r.y + 2.0)),
        click_edge: true,
        ..Default::default()
    });
    assert!(
        !app.model.on.peek(),
        "checkbox_signal writes back to the signal"
    );
}

// ------------------------------------------------------------- motion/context/derived

#[test]
fn motion_spring_interpolates_rect_between_frames() {
    struct M {
        wide: bool,
    }
    #[derive(Clone)]
    #[allow(dead_code)]
    enum MsgM {
        None,
    }
    struct AM;
    impl Program for AM {
        type Model = M;
        type Msg = MsgM;
        fn update(_m: &mut M, _msg: MsgM) {}
        fn view(m: &mut M, ui: &mut Ui<'_, MsgM>) {
            ui.column(Style::default().grow(1.0), |ui| {
                ui.motion(1, Spring::critically_damped(0.0, 0.0, 6.0));
                ui.spacer(
                    Style::default()
                        .width(if m.wide { 120.0 } else { 40.0 })
                        .height(20.0),
                );
                ui.label("below");
            });
        }
    }
    let mut app = App::<AM>::new(M { wide: false }, Size::new(300.0, 160.0));
    app.frame(&FrameInput::default());
    let r0 = app
        .retained()
        .rects
        .values()
        .copied()
        .find(|r| r.h == 20.0)
        .unwrap();
    assert_eq!(r0.w, 40.0);
    app.wake_in(std::time::Duration::from_secs(60));
    let timer = app.wake_deadline().unwrap();
    app.model.wide = true;
    app.frame(&FrameInput::default());
    assert!(app.wake_deadline().unwrap() < timer);
    let r1 = app
        .retained()
        .rects
        .values()
        .copied()
        .find(|r| r.h == 20.0)
        .unwrap();
    assert!(
        r1.w > 40.0 && r1.w < 120.0,
        "mid-spring width interpolated: {}",
        r1.w
    );
    for _ in 0..240 {
        app.frame(&FrameInput::default());
    }
    let r2 = app
        .retained()
        .rects
        .values()
        .copied()
        .find(|r| r.h == 20.0)
        .unwrap();
    assert!(
        (r2.w - 120.0).abs() < 1.0,
        "spring settles at target: {}",
        r2.w
    );
    assert_eq!(app.wake_deadline(), Some(timer));
}

#[test]
fn context_and_derived_label_and_request_repaint() {
    struct Theme {
        accent: u32,
    }
    struct M {
        count: Signal<i32>,
    }
    #[derive(Clone)]
    #[allow(dead_code)]
    enum MsgC {
        None,
    }
    struct AC;
    impl Program for AC {
        type Model = M;
        type Msg = MsgC;
        fn update(_m: &mut M, _msg: MsgC) {}
        fn view(m: &mut M, ui: &mut Ui<'_, MsgC>) {
            let accent = ui.context::<Theme>().map(|t| t.accent).unwrap_or(0);
            let count = m.count.clone();
            ui.column(Style::default().grow(1.0), |ui| {
                ui.label(&format!("accent={accent}"));
                ui.label_derived(move || format!("derived {}", count.peek()));
            });
        }
    }
    let mut app = App::<AC>::new(
        M {
            count: Signal::new(1),
        },
        Size::new(300.0, 160.0),
    );
    app.set_context(Theme { accent: 7 });
    app.frame(&FrameInput::default());
    assert!(
        app.scene_texts().iter().any(|t| t == "accent=7"),
        "{:?}",
        app.scene_texts()
    );
    assert!(app.scene_texts().iter().any(|t| t == "derived 1"));
    app.model.count.set(2);
    let s = app.frame(&FrameInput::default());
    assert!(!s.skipped, "derived binding change must repaint");
    assert!(
        app.scene_texts().iter().any(|t| t == "derived 2"),
        "{:?}",
        app.scene_texts()
    );
    // External repaint request on the derived label node.
    let id = app
        .retained()
        .order
        .iter()
        .copied()
        .find(|id| {
            app.retained()
                .info
                .get(id)
                .is_some_and(|(k, _)| *k == Kind::Label)
        })
        .unwrap();
    app.request_repaint(id);
    let s = app.frame(&FrameInput::default());
    assert!(s.damage_rects >= 1, "request_repaint damages the node");
    assert!(!app.last_damage_rects().is_empty());
}

// ------------------------------------------------------------- wrap + editor

#[test]
fn wrapped_label_height_and_lines() {
    struct M {
        t: Signal<String>,
    }
    #[derive(Clone)]
    #[allow(dead_code)]
    enum Msg3 {
        None,
    }
    struct A3;
    impl Program for A3 {
        type Model = M;
        type Msg = Msg3;
        fn update(_m: &mut M, _msg: Msg3) {}
        fn view(m: &mut M, ui: &mut Ui<'_, Msg3>) {
            let t = m.t.get();
            ui.column(Style::default().grow(1.0).width(120.0), |ui| {
                ui.label(&t);
                ui.label("after");
            });
        }
    }
    let mut app = App::<A3>::new(
        M {
            t: Signal::new("OK".into()),
        },
        Size::new(300.0, 200.0),
    );
    app.frame(&FrameInput::default());
    let after_before = app.find_rect("after").unwrap();
    app.model
        .t
        .set("alpha beta gamma delta epsilon zeta".into());
    let s = app.frame(&FrameInput::default());
    let after_after = app.find_rect("after").unwrap();
    assert!(!s.skipped);
    assert!(
        after_after.y > after_before.y + 10.0,
        "wrapped label pushes sibling down: {after_before:?} -> {after_after:?}"
    );
    assert!(
        app.scene_texts().iter().any(|t| t.contains("alpha")),
        "wrapped line 1 rendered: {:?}",
        app.scene_texts()
    );
}

#[test]
fn text_editor_cursor_ime_and_keys() {
    struct M {
        ed: TextEditor,
    }
    #[derive(Clone)]
    #[allow(dead_code)]
    enum Msg4 {
        None,
    }
    struct A4;
    impl Program for A4 {
        type Model = M;
        type Msg = Msg4;
        fn update(_m: &mut M, _msg: Msg4) {}
        fn view(m: &mut M, ui: &mut Ui<'_, Msg4>) {
            ui.column(Style::default().grow(1.0), |ui| {
                ui.text_editor(&mut m.ed, "type", Style::default().height(60.0));
            });
        }
    }
    let mut app = App::<A4>::new(
        M {
            ed: TextEditor::new("hello".into()),
        },
        Size::new(300.0, 160.0),
    );
    app.frame(&FrameInput::default());
    // Left, Left, insert X -> "helXlo"
    app.frame(&FrameInput {
        key: Some(KeyAction::Left),
        ..Default::default()
    });
    app.frame(&FrameInput {
        key: Some(KeyAction::Left),
        ..Default::default()
    });
    app.frame(&FrameInput {
        text: "X".into(),
        ..Default::default()
    });
    assert_eq!(app.model.ed.text, "helXlo");
    // IME composition displays but does not mutate; commit inserts.
    app.frame(&FrameInput {
        ime_composition: Some("仕".into()),
        ..Default::default()
    });
    assert_eq!(
        app.model.ed.text, "helXlo",
        "composition must not mutate buffer"
    );
    app.frame(&FrameInput {
        ime_commit: Some("仕".into()),
        ..Default::default()
    });
    assert!(
        app.model.ed.text.contains('仕'),
        "commit inserts: {:?}",
        app.model.ed.text
    );
    // Home + Delete removes first char.
    app.frame(&FrameInput {
        key: Some(KeyAction::Home),
        ..Default::default()
    });
    app.frame(&FrameInput {
        key: Some(KeyAction::Delete),
        ..Default::default()
    });
    assert!(!app.model.ed.text.starts_with('h'));
    app.model.ed.text = "é!".into();
    app.model.ed.cursor = 1;
    app.frame(&FrameInput {
        ime_composition: Some("X".into()),
        ..Default::default()
    });
    assert!(app.scene_texts().iter().any(|s| s == "Xé!"));
}

// ------------------------------------------------------------- focus + memo

#[test]
fn ime_preedit_and_commit_follow_focus_between_text_fields() {
    struct Form;
    impl Program for Form {
        type Model = (TextEditor, String);
        type Msg = ();

        fn update(_: &mut Self::Model, _: ()) {}

        fn view(model: &mut Self::Model, ui: &mut Ui<'_, ()>) {
            ui.key(1);
            ui.text_editor(&mut model.0, "first", Style::default());
            ui.key(2);
            ui.text_area(&mut model.1, "second", Style::default());
        }
    }

    let mut app = App::<Form>::new(
        (TextEditor::new("aé".into()), String::new()),
        Size::new(240.0, 160.0),
    );
    app.model.0.cursor = 1;
    app.frame(&FrameInput::default());
    let composition = FrameInput {
        ime_composition: Some("水".into()),
        ..FrameInput::default()
    };
    app.frame(&composition);
    assert!(app.find_rect("a水é").is_some());
    assert!(app.find_rect("second").is_some());
    assert_eq!(
        app.model.0,
        TextEditor {
            text: "aé".into(),
            cursor: 1
        }
    );

    app.frame(&FrameInput {
        key: Some(KeyAction::Tab),
        ..composition
    });
    let second = app.find_rect("水").unwrap();
    assert!(app.find_rect("aé").is_some());
    assert!(app.model.1.is_empty());

    app.frame(&FrameInput {
        key: Some(KeyAction::BackTab),
        mouse: Some(Point::new(
            second.x + second.w / 2.0,
            second.y + second.h / 2.0,
        )),
        click_edge: true,
        ime_commit: Some("水".into()),
        ..FrameInput::default()
    });
    assert_eq!(app.model.0.text, "aé");
    assert_eq!(app.model.1, "水");
}

#[test]
fn direct_ui_resolves_click_and_commit_from_previous_focusables() {
    let mut arena = Arena::default();
    let mut interner = Interner::new();
    let mut previous_rects = FastMap::default();
    let mut focus = None;
    let mut focusables = Vec::new();
    let mut first = String::new();
    let mut second = String::new();

    for input in [
        FrameInput::default(),
        FrameInput {
            mouse: Some(Point::new(75.0, 10.0)),
            click_edge: true,
            ime_commit: Some("水".into()),
            ..FrameInput::default()
        },
    ] {
        arena.reset();
        let root = arena.alloc(Node::new(1, Kind::Container));
        let mut customs = WidgetRegistry::default();
        let mut access = FastMap::default();
        let mut capture = None;
        let mut bindings = Vec::new();
        let mut motions = Vec::new();
        let mut memo_templates = FastMap::default();
        let mut memo_hits = 0;
        let mut memo_misses = 0;
        let mut ui = Ui::<()>::new(
            &mut arena,
            &mut interner,
            &previous_rects,
            &input,
            &mut customs,
            &mut access,
            &mut capture,
            &mut bindings,
            &mut motions,
            &None,
            &mut focus,
            &mut focusables,
            &mut memo_templates,
            &mut memo_hits,
            &mut memo_misses,
            root,
        );
        ui.key(1);
        ui.text_input(&mut first, "", Style::default());
        ui.key(2);
        ui.text_input(&mut second, "", Style::default());
        if !input.click_edge {
            for (index, id) in focusables.iter().enumerate() {
                previous_rects.insert(*id, Rect::new(index as f32 * 50.0, 0.0, 50.0, 20.0));
            }
        }
    }
    assert_eq!(first, "");
    assert_eq!(second, "水");
    assert_eq!(focusables.len(), 2);
    assert_eq!(focus, Some(focusables[1]));
}

#[test]
fn focus_routes_editing_and_tab_cycles() {
    struct M {
        a: String,
        b: String,
    }
    #[derive(Clone)]
    #[allow(dead_code)]
    enum Msg5 {
        None,
    }
    struct A5;
    impl Program for A5 {
        type Model = M;
        type Msg = Msg5;
        fn update(_m: &mut M, _msg: Msg5) {}
        fn view(m: &mut M, ui: &mut Ui<'_, Msg5>) {
            ui.column(Style::default().grow(1.0).gap(4.0), |ui| {
                ui.text_input(&mut m.a, "A", Style::default());
                ui.text_input(&mut m.b, "B", Style::default());
            });
        }
    }
    let mut app = App::<A5>::new(
        M {
            a: String::new(),
            b: String::new(),
        },
        Size::new(300.0, 160.0),
    );
    app.frame(&FrameInput::default());
    // First focusable auto-focuses.
    app.frame(&FrameInput {
        text: "1".into(),
        ..Default::default()
    });
    assert_eq!(app.model.a, "1");
    assert_eq!(app.model.b, "");
    // Click B, type -> only B changes.
    let rb = app.find_rect("B").unwrap();
    app.frame(&FrameInput {
        mouse: Some(Point::new(rb.x + 3.0, rb.y + 3.0)),
        click_edge: true,
        ..Default::default()
    });
    app.frame(&FrameInput {
        text: "2".into(),
        ..Default::default()
    });
    assert_eq!(app.model.a, "1");
    assert_eq!(app.model.b, "2");
    // Tab cycles back to A.
    app.frame(&FrameInput {
        key: Some(KeyAction::Tab),
        ..Default::default()
    });
    app.frame(&FrameInput {
        text: "3".into(),
        ..Default::default()
    });
    assert_eq!(app.model.a, "13");
    assert_eq!(app.model.b, "2");
    // Accessibility tree carries focus + button/label roles.
    let tree = app.accessibility_tree();
    assert!(
        tree.iter()
            .any(|n| n.focused && n.role == AccessRole::TextInput),
        "focused node: {tree:?}"
    );
}

#[test]
fn memo_skips_rebuilding_unchanged_subtree() {
    struct M {
        inputs: u64,
        builds: u32,
    }
    #[derive(Clone)]
    #[allow(dead_code)]
    enum Msg6 {
        None,
    }
    struct A6;
    impl Program for A6 {
        type Model = M;
        type Msg = Msg6;
        fn update(_m: &mut M, _msg: Msg6) {}
        fn view(m: &mut M, ui: &mut Ui<'_, Msg6>) {
            let mut builds = 0u32;
            let inputs = m.inputs;
            ui.column(Style::default().grow(1.0), |ui| {
                ui.memo(7, inputs, |ui| {
                    builds += 1;
                    ui.label("memoized subtree");
                });
                ui.label("tail");
            });
            m.builds = builds;
        }
    }
    let mut app = App::<A6>::new(
        M {
            inputs: 1,
            builds: 0,
        },
        Size::new(300.0, 160.0),
    );
    app.frame(&FrameInput::default());
    assert_eq!(app.model.builds, 1);
    assert_eq!(app.stats.memo_misses, 1);
    app.frame(&FrameInput::default());
    assert_eq!(app.model.builds, 0, "memo hit must not run the closure");
    assert_eq!(app.stats.memo_hits, 1);
    assert!(
        app.scene_texts().iter().any(|t| t == "memoized subtree"),
        "cloned template still renders: texts={:?} stats={:?} tree=\n{}",
        app.scene_texts(),
        app.stats,
        app.debug_tree()
    );
    app.model.inputs = 2;
    app.frame(&FrameInput::default());
    assert_eq!(app.model.builds, 1, "changed inputs rebuild");
}

// ------------------------------------------------------------- harness/window/debug

#[test]
fn test_harness_drives_program_and_debug_tree() {
    struct M {
        n: i32,
        name: String,
    }
    #[derive(Clone)]
    enum Msg7 {
        Inc,
    }
    struct A7;
    impl Program for A7 {
        type Model = M;
        type Msg = Msg7;
        fn update(m: &mut M, msg: Msg7) {
            match msg {
                Msg7::Inc => m.n += 1,
            }
        }
        fn view(m: &mut M, ui: &mut Ui<'_, Msg7>) {
            ui.window("Harness Window", Style::default(), |ui| {
                ui.label(&format!("n={}", m.n));
                ui.button_msg("inc", Msg7::Inc);
                ui.text_input(&mut m.name, "name", Style::default());
            });
        }
    }
    let mut h = TestHarness::<A7>::new(
        M {
            n: 0,
            name: String::new(),
        },
        Size::new(300.0, 200.0),
    );
    assert!(
        h.texts().iter().any(|t| t == "Harness Window"),
        "window title: {:?}",
        h.texts()
    );
    assert!(h.click_text("inc"));
    assert_eq!(h.app.model.n, 1);
    h.type_text("ada");
    assert_eq!(h.app.model.name, "ada");
    let dump = h.app.debug_tree();
    assert!(dump.contains("Harness Window"), "debug tree:\n{dump}");
    assert!(dump.contains("Button"), "debug tree kinds:\n{dump}");
}

#[test]
fn harness_kittest_style_access_queries() {
    #[derive(Default)]
    struct M {
        n: i32,
    }
    #[derive(Clone)]
    enum Msg {
        Inc,
    }
    struct A;
    impl Program for A {
        type Model = M;
        type Msg = Msg;
        fn update(m: &mut M, msg: Msg) {
            match msg {
                Msg::Inc => m.n += 1,
            }
        }
        fn view(m: &mut M, ui: &mut Ui<'_, Msg>) {
            ui.column(Style::default(), |ui| {
                ui.label(&format!("n={}", m.n));
                ui.button_msg("inc", Msg::Inc);
            });
        }
    }
    let mut h = TestHarness::<A>::new(M::default(), Size::new(300.0, 200.0));
    let node = h
        .find_access(AccessRole::Button, "inc")
        .expect("button in a11y tree");
    assert!(h.click_access(node.id), "click by a11y node id");
    assert_eq!(h.app.model.n, 1);
    assert!(
        h.click_role(AccessRole::Button, "inc"),
        "click by role+label"
    );
    assert_eq!(h.app.model.n, 2);
    assert!(!h.click_role(AccessRole::Button, "missing"));
    let snap = h.a11y_snapshot();
    assert!(snap.contains("Button \"inc\""), "snapshot:\n{snap}");
    assert!(snap.contains("Text \"n=2\""), "snapshot:\n{snap}");
}

#[cfg(feature = "accesskit")]
#[test]
fn accesskit_tree_update_has_root_and_nodes() {
    // Reuses the Elm counter from elm_counter test via a fresh minimal app.
    struct M {
        n: i32,
    }
    #[derive(Clone)]
    #[allow(dead_code)]
    enum Msg8 {
        None,
    }
    struct A8;
    impl Program for A8 {
        type Model = M;
        type Msg = Msg8;
        fn update(_m: &mut M, _msg: Msg8) {}
        fn view(m: &mut M, ui: &mut Ui<'_, Msg8>) {
            ui.column(Style::default().grow(1.0), |ui| {
                ui.label(&format!("count: {}", m.n));
                ui.button("go");
            });
        }
    }
    let mut app = App::<A8>::new(M { n: 3 }, Size::new(240.0, 160.0));
    app.frame(&FrameInput::default());
    let upd = build_accesskit_tree_update(&app);
    assert!(upd.tree.is_some());
    assert!(
        upd.nodes.len() >= 3,
        "root + label + button: {}",
        upd.nodes.len()
    );
    assert_eq!(upd.nodes[0].1.role(), accesskit::Role::Window);
    assert!(
        upd.nodes.iter().any(|(id, _)| *id == upd.focus),
        "focus id must reference a node in the update"
    );
}

// ------------------------------------------------------------- executor

#[test]
fn executor_tasks_step_each_frame_and_drive_signals() {
    struct M {
        n: Signal<i32>,
    }
    #[derive(Clone)]
    #[allow(dead_code)]
    enum MsgE {
        None,
    }
    struct AE;
    impl Program for AE {
        type Model = M;
        type Msg = MsgE;
        fn update(_m: &mut M, _msg: MsgE) {}
        fn view(m: &mut M, ui: &mut Ui<'_, MsgE>) {
            let n = m.n.get();
            ui.label(&format!("n={n}"));
        }
    }
    let mut app = App::<AE>::new(M { n: Signal::new(0) }, Size::new(200.0, 100.0));
    app.frame(&FrameInput::default());
    let sig = app.model.n.clone();
    app.spawn_task("count-to-3", move || {
        let v = sig.peek() + 1;
        sig.set(v);
        v >= 3
    });
    app.frame(&FrameInput::default());
    assert_eq!(app.model.n.peek(), 1);
    app.frame(&FrameInput::default());
    app.frame(&FrameInput::default());
    assert_eq!(app.model.n.peek(), 3);
    assert_eq!(app.executor().active_count(), 0);
    assert_eq!(app.executor().completed_names(), ["count-to-3"]);
    assert!(
        app.scene_texts().iter().any(|t| t == "n=3"),
        "{:?}",
        app.scene_texts()
    );
}

// ------------------------------------------------------------- virtual list

struct VList {
    scroll: f32,
}
#[derive(Clone)]
#[allow(dead_code)]
enum VMsg {
    None,
}
struct VListApp;
impl Program for VListApp {
    type Model = VList;
    type Msg = VMsg;
    fn update(_m: &mut VList, _msg: VMsg) {}
    fn view(m: &mut VList, ui: &mut Ui<'_, VMsg>) {
        ui.column(Style::default().grow(1.0), |ui| {
            ui.virtual_list(100_000, 20.0, m.scroll, 200.0, |ui, i| {
                ui.label_styled(&format!("row {i}"), Style::default().height(20.0));
            });
        });
    }
}

// ------------------------------------------------------------- custom widget

struct Dial {
    on: std::cell::Cell<bool>,
    outside: std::rc::Rc<std::cell::Cell<bool>>,
}
impl CustomWidget for Dial {
    fn measure(&self, _avail: Size) -> Size {
        Size::new(48.0, 48.0)
    }
    fn paint(&self, rect: Rect, out: &mut Vec<DisplayItem>) {
        let color = if self.on.get() {
            Color::from_hex(0x22cc66)
        } else {
            Color::from_hex(0xcc3344)
        };
        out.push(DisplayItem::Rect {
            rect,
            color,
            radius: 8.0,
            border: None,
        });
    }
    fn on_event(&self, rect: Rect, ev: &WidgetEvent) -> bool {
        if ev.clicked {
            self.on.set(!self.on.get());
            true
        } else if ev.dragging && ev.mouse.is_some_and(|m| !rect.contains(m)) {
            self.outside.set(true);
            true
        } else {
            false
        }
    }
    fn damage_key(&self) -> u64 {
        self.on.get() as u64
    }
    fn accessibility(&self) -> Option<AccessInfo> {
        Some(AccessInfo {
            role: AccessRole::Button,
            label: "dial".to_owned(),
        })
    }
}

struct DialModel {
    on: bool,
    outside: std::rc::Rc<std::cell::Cell<bool>>,
}
#[derive(Clone)]
#[allow(dead_code)]
enum DialMsg {
    None,
}
struct DialApp;
impl Program for DialApp {
    type Model = DialModel;
    type Msg = DialMsg;
    fn update(_m: &mut DialModel, _msg: DialMsg) {}
    fn view(m: &mut DialModel, ui: &mut Ui<'_, DialMsg>) {
        ui.column(Style::default().grow(1.0).gap(6.0), |ui| {
            ui.label(if m.on { "dial on" } else { "dial off" });
            let handled = ui.custom(
                Box::new(Dial {
                    on: std::cell::Cell::new(m.on),
                    outside: m.outside.clone(),
                }),
                Style::default(),
            );
            if handled {
                m.on = !m.on;
            }
        });
    }
}

#[test]
fn custom_widget_measures_paints_and_handles_events() {
    let mut app = App::<DialApp>::new(
        DialModel {
            on: false,
            outside: std::rc::Rc::new(std::cell::Cell::new(false)),
        },
        Size::new(200.0, 160.0),
    );
    app.frame(&FrameInput::default());
    let has_color = |app: &App<DialApp>, hex: u32| {
        app.scene()
            .iter()
            .any(|i| matches!(i, DisplayItem::Rect { color, .. } if *color == Color::from_hex(hex)))
    };
    assert!(
        has_color(&app, 0xcc3344),
        "off dial paints red: {:?}",
        app.scene()
    );

    // Click the dial (find its rect via the label below it: dial is 48 tall
    // under the label; click centre of the painted dial by scanning scene).
    let dial_rect = app
        .scene()
        .iter()
        .find_map(|i| match i {
            DisplayItem::Rect { rect, color, .. } if *color == Color::from_hex(0xcc3344) => {
                Some(*rect)
            }
            _ => None,
        })
        .expect("dial painted");
    assert_eq!(dial_rect.h, 48.0, "custom measure() drives layout height");
    app.frame(&FrameInput {
        mouse: Some(Point::new(dial_rect.x + 4.0, dial_rect.y + 4.0)),
        click_edge: true,
        ..Default::default()
    });
    assert!(app.model.on, "custom on_event consumed the click");
    assert!(
        has_color(&app, 0x22cc66),
        "handled widget forced repaint in green: {:?}",
        app.scene()
    );

    // Accessibility hook is collected by node id.
    assert!(
        app.accessibility()
            .values()
            .any(|a| a.label == "dial" && a.role == AccessRole::Button),
        "accessibility info missing: {:?}",
        app.accessibility()
    );

    // Pointer capture: press inside, then drag far outside — the widget
    // still receives dragging events until release.
    app.frame(&FrameInput {
        mouse: Some(Point::new(dial_rect.x + 4.0, dial_rect.y + 4.0)),
        click_edge: true,
        mouse_down: true,
        ..Default::default()
    });
    app.frame(&FrameInput {
        mouse: Some(Point::new(dial_rect.x + 500.0, dial_rect.y + 4.0)),
        mouse_down: true,
        ..Default::default()
    });
    assert!(
        app.model.outside.get(),
        "captured widget sees drags outside its rect"
    );
    app.frame(&FrameInput::default()); // released

    // Damage key: external state flips repaint the widget with no event.
    // (The capture press above toggled it off; flip it on externally now.)
    app.model.on = true;
    app.frame(&FrameInput::default());
    assert!(
        has_color(&app, 0x22cc66),
        "damage_key change repaints dial green without any event: {:?}",
        app.scene()
    );
    app.model.on = false;
    app.frame(&FrameInput::default());
    assert!(
        has_color(&app, 0xcc3344),
        "damage_key change repaints dial red without any event: {:?}",
        app.scene()
    );
}

#[test]
fn virtual_list_renders_only_visible_rows_of_100k() {
    let mut app = App::<VListApp>::new(VList { scroll: 500_000.0 }, Size::new(400.0, 200.0));
    let s = app.frame(&FrameInput::default());
    let texts = app.scene_texts();
    assert!(
        s.nodes < 40,
        "100k rows must virtualise to a viewport of nodes, got {}",
        s.nodes
    );
    assert!(
        texts.iter().any(|t| t == "row 25000"),
        "first visible row: {:?}",
        &texts[..texts.len().min(4)]
    );
    assert!(
        !texts.iter().any(|t| t == "row 0"),
        "off-screen rows must not be built"
    );
    let r = app.find_rect("row 25000").expect("visible row rect");
    assert!(
        r.y >= 499_999.0 && r.y < 500_001.0 + 20.0,
        "row 25000 at scroll offset, y={}",
        r.y
    );
}

// ------------------------------------------------------------- identity

fn id_of_kind<P: Program>(app: &App<P>, kind: Kind) -> NodeId {
    app.retained()
        .order
        .iter()
        .copied()
        .find(|id| app.retained().info.get(id).map(|(k, _)| *k) == Some(kind))
        .expect("kind present")
}

struct IdModel {
    text: String,
    btn: &'static str,
    banner: bool,
    name: String,
}
#[derive(Clone)]
#[allow(dead_code)]
enum IdMsg {
    None,
}
struct IdApp;
impl Program for IdApp {
    type Model = IdModel;
    type Msg = IdMsg;
    fn update(_m: &mut IdModel, _msg: IdMsg) {}
    fn view(m: &mut IdModel, ui: &mut Ui<'_, IdMsg>) {
        ui.column(Style::default().grow(1.0).gap(4.0), |ui| {
            if m.banner {
                ui.label("banner");
            }
            ui.label(&m.text);
            ui.button(m.btn);
            ui.scope("form", |ui| {
                ui.text_input(&mut m.name, "name", Style::default());
            });
        });
    }
}

#[test]
fn identity_stable_across_text_and_sibling_changes() {
    let mut app = App::<IdApp>::new(
        IdModel {
            text: "OK".into(),
            btn: "Connect",
            banner: false,
            name: String::new(),
        },
        Size::new(300.0, 200.0),
    );
    app.frame(&FrameInput::default());
    let label_id = id_of_kind(&app, Kind::Label);
    let btn_id = id_of_kind(&app, Kind::Button);
    let input_id = id_of_kind(&app, Kind::TextInput);

    // Dynamic text changes must not mint new identities.
    app.model.text = "Confirm Operation".into();
    app.model.btn = "Disconnect";
    app.frame(&FrameInput::default());
    assert_eq!(
        id_of_kind(&app, Kind::Button),
        btn_id,
        "button identity survives label toggle"
    );
    assert_eq!(
        id_of_kind(&app, Kind::TextInput),
        input_id,
        "input identity survives sibling text changes"
    );

    // Banner appears before the scoped form: scoped input keeps identity.
    app.model.banner = true;
    app.frame(&FrameInput::default());
    assert_eq!(
        id_of_kind(&app, Kind::TextInput),
        input_id,
        "scoped input identity survives sibling insertion above it"
    );
    // Call-site identity: even the unscoped button keeps its id when a
    // sibling above it appears (its call site did not move).
    assert_eq!(
        id_of_kind(&app, Kind::Button),
        btn_id,
        "call-site button identity survives sibling insertion above it"
    );
    let _ = label_id;
}

#[test]
fn keyed_widget_identity_survives_sibling_insertion() {
    struct M {
        shift: bool,
    }
    #[derive(Clone)]
    #[allow(dead_code)]
    enum Msg2 {
        None,
    }
    struct A2;
    impl Program for A2 {
        type Model = M;
        type Msg = Msg2;
        fn update(_m: &mut M, _msg: Msg2) {}
        fn view(m: &mut M, ui: &mut Ui<'_, Msg2>) {
            ui.column(Style::default().grow(1.0), |ui| {
                if m.shift {
                    ui.label("inserted");
                }
                ui.key(42);
                ui.button("target");
            });
        }
    }
    let mut app = App::<A2>::new(M { shift: false }, Size::new(200.0, 120.0));
    app.frame(&FrameInput::default());
    let id = id_of_kind(&app, Kind::Button);
    app.model.shift = true;
    app.frame(&FrameInput::default());
    assert_eq!(
        id_of_kind(&app, Kind::Button),
        id,
        "key(42) widget keeps identity after insertion"
    );
}

// ------------------------------------------------------------- damage propagation

struct GrowModel {
    long: Signal<bool>,
}
#[derive(Clone)]
#[allow(dead_code)]
enum GrowMsg {
    None,
}
struct GrowApp;
impl Program for GrowApp {
    type Model = GrowModel;
    type Msg = GrowMsg;
    fn update(_m: &mut GrowModel, _msg: GrowMsg) {}
    fn view(m: &mut GrowModel, ui: &mut Ui<'_, GrowMsg>) {
        let long = m.long.get();
        ui.column(Style::default().grow(1.0), |ui| {
            // Height-driven growth (font size): the leaf's rect expands
            // vertically, reflowing the sibling below it.
            ui.label_styled(
                if long { "Confirm Operation" } else { "OK" },
                Style::default().font_size(if long { 28.0 } else { 14.0 }),
            );
            ui.label("below");
        });
    }
}

#[test]
fn leaf_growth_damages_reflowed_siblings() {
    let mut app = App::<GrowApp>::new(
        GrowModel {
            long: Signal::new(false),
        },
        Size::new(400.0, 200.0),
    );
    app.frame(&FrameInput::default());
    let below_before = app.find_rect("below").unwrap();
    app.model.long.set(true);
    let s = app.frame(&FrameInput::default());
    let below_after = app.find_rect("below").unwrap();
    let label_after = app.find_rect("Confirm Operation").unwrap();
    // The leaf grew taller, so the sibling below reflowed downward; damage
    // must cover the union of old/new rects for both (propagation beyond the
    // changed leaf itself).
    assert!(!s.skipped && s.damage_rects >= 1);
    assert!(
        below_after.y > below_before.y,
        "sibling must reflow down: {below_before:?} -> {below_after:?}"
    );
    assert!(
        s.damage_area >= below_after.union(label_after).area() * 0.99,
        "damage bounds {:?} must cover reflowed sibling {:?} and grown label {:?}",
        s.damage_area,
        below_after,
        label_after
    );
    let mut fresh = App::<GrowApp>::new(
        GrowModel {
            long: Signal::new(true),
        },
        Size::new(400.0, 200.0),
    );
    fresh.frame(&FrameInput::default());
    assert!(
        app.renderer.fb == fresh.renderer.fb,
        "reflowed pixels differ from a fresh render"
    );
}

// ------------------------------------------------------------- ordering semantics

struct OrderModel {
    name: String,
    saved: String,
}
#[derive(Clone)]
enum OrderMsg {
    Save,
}
struct OrderApp;
impl Program for OrderApp {
    type Model = OrderModel;
    type Msg = OrderMsg;
    fn update(m: &mut OrderModel, msg: OrderMsg) {
        match msg {
            OrderMsg::Save => m.saved = m.name.clone(),
        }
    }
    fn view(m: &mut OrderModel, ui: &mut Ui<'_, OrderMsg>) {
        ui.column(Style::default().grow(1.0).gap(4.0), |ui| {
            ui.button_msg("save", OrderMsg::Save);
            ui.text_input(&mut m.name, "name", Style::default());
        });
    }
}

#[test]
fn queued_msgs_run_after_view_and_see_inline_mutations() {
    let mut app = App::<OrderApp>::new(
        OrderModel {
            name: String::new(),
            saved: String::new(),
        },
        Size::new(300.0, 160.0),
    );
    app.frame(&FrameInput::default());
    let save = app.find_rect("save").unwrap();
    // Same frame: click Save AND type "x". The button queues Save during the
    // view; text_input then mutates name inline; update(Save) runs after the
    // whole view, so it must observe name == "x" (documented ordering).
    app.frame(&FrameInput {
        mouse: Some(Point::new(save.x + 3.0, save.y + 3.0)),
        click_edge: true,
        text: "x".to_owned(),
        ..Default::default()
    });
    assert_eq!(app.model.name, "x");
    assert_eq!(
        app.model.saved, "x",
        "update() runs after view; inline mutation is visible"
    );
}

#[test]
fn file_dialog_seam_delegates_and_defaults_none() {
    struct FakeDialog;
    impl FileDialog for FakeDialog {
        fn open_file(&self, title: &str) -> Option<std::path::PathBuf> {
            assert_eq!(title, "Pick a file");
            Some(std::path::PathBuf::from("picked.txt"))
        }
        fn save_file(&self, _title: &str) -> Option<std::path::PathBuf> {
            None // user cancelled
        }
        fn open_folder(&self, _title: &str) -> Option<std::path::PathBuf> {
            Some(std::path::PathBuf::from("some/folder"))
        }
    }
    let mut app = App::<CounterApp>::new(
        Counter {
            count: 0,
            tick: Signal::new(0),
        },
        Size::new(400.0, 300.0),
    );
    // No dialog installed: every pick returns None (never panics/blocks).
    assert_eq!(app.pick_open_file("Pick a file"), None);
    app.set_file_dialog(Box::new(FakeDialog));
    assert_eq!(
        app.pick_open_file("Pick a file"),
        Some(std::path::PathBuf::from("picked.txt"))
    );
    assert_eq!(app.pick_save_file("Save"), None);
    assert_eq!(
        app.pick_folder("Folder"),
        Some(std::path::PathBuf::from("some/folder"))
    );
}

#[test]
fn flight_recorder_logs_every_frame() {
    let mut app = App::<CounterApp>::new(
        Counter {
            count: 0,
            tick: Signal::new(0),
        },
        Size::new(400.0, 300.0),
    );
    app.frame(&FrameInput::default()); // full first frame
    app.frame(&FrameInput::default()); // idle: skipped
    app.model.tick.set(1);
    app.frame(&FrameInput::default()); // signal tick: full frame

    let flight = app.flight_recorder();
    assert_eq!(flight.len(), 3);
    let frames: Vec<u64> = flight.iter().map(|r| r.frame).collect();
    assert_eq!(frames, vec![1, 2, 3]);
    assert!(!flight[0].skipped && flight[0].nodes > 0 && flight[0].items > 0);
    assert!(flight[1].skipped, "second identical frame must be skipped");
    assert!(!flight[2].skipped && flight[2].damage_rects > 0);
}

#[test]
fn resize_repaints_even_when_view_output_is_unchanged() {
    let mut app = App::<CounterApp>::new(
        Counter {
            count: 0,
            tick: Signal::new(0),
        },
        Size::new(400.0, 300.0),
    );
    let input = FrameInput::default();
    app.frame(&input);
    assert!(app.frame(&input).skipped);

    app.resize(Size::new(420.0, 320.0));
    let frame = app.frame(&input);
    assert!(!frame.skipped && frame.damage_rects > 0);
    assert_eq!((app.renderer.w, app.renderer.h), (420, 320));
    assert!(app.find_rect("+").is_some());

    let mut fresh = App::<CounterApp>::new(app.model, Size::new(420.0, 320.0));
    fresh.frame(&input);
    assert_eq!(app.renderer.fb, fresh.renderer.fb);
}

struct ProgressApp;
struct ProgressModel {
    frac: f64,
}
impl Program for ProgressApp {
    type Model = ProgressModel;
    type Msg = NoMsg;
    fn update(_m: &mut ProgressModel, _msg: NoMsg) {}
    fn view(m: &mut ProgressModel, ui: &mut Ui<'_, NoMsg>) {
        ui.column(Style::default(), |ui| {
            ui.progress(m.frac, Style::default().width(200.0));
        });
    }
}

#[test]
fn progress_bar_paints_fill_and_damages_on_change() {
    let mut app = App::<ProgressApp>::new(ProgressModel { frac: 0.25 }, Size::new(300.0, 100.0));
    app.frame(&FrameInput::default());
    let rect = app
        .retained()
        .order
        .iter()
        .rev()
        .find_map(|id| {
            let (kind, _) = *app.retained().info.get(id)?;
            if kind == Kind::Progress {
                app.rect_of(*id)
            } else {
                None
            }
        })
        .expect("progress rect");
    assert_eq!(rect.h, 12.0);
    let px =
        |app: &App<ProgressApp>, x: f32, y: f32| app.renderer.fb[(y as usize) * 300 + x as usize];
    let cy = rect.y + rect.h / 2.0;
    assert_eq!(
        px(&app, rect.x + 4.0, cy),
        Color::from_hex(0x2e8bff).to_argb(),
        "fill colour at 25%"
    );
    assert_eq!(
        px(&app, rect.x + rect.w - 4.0, cy),
        Color::from_hex(0x3c3c48).to_argb(),
        "track colour past the fill"
    );
    // Fraction change repaints (not skipped); unchanged frame skips.
    let skipped = app.stats.skipped_frames;
    app.model.frac = 1.0;
    app.frame(&FrameInput::default());
    assert_eq!(app.stats.skipped_frames, skipped, "change must not skip");
    assert_eq!(
        px(&app, rect.x + rect.w - 4.0, cy),
        Color::from_hex(0x2e8bff).to_argb(),
        "fill reaches the end at 100%"
    );
    app.frame(&FrameInput::default());
    assert_eq!(app.stats.skipped_frames, skipped + 1);
}

#[test]
fn harness_kittest_style_surface() {
    let mut h = TestHarness::<WidgetApp>::new(
        Widgets {
            agree: false,
            volume: 0.25,
            name: String::new(),
        },
        Size::new(300.0, 240.0),
    );
    // Find-all by role: the checkbox surfaces as the only Button, the
    // slider as the only Slider.
    assert_eq!(h.find_all_access(AccessRole::Button).len(), 1);
    assert_eq!(h.find_all_access(AccessRole::Slider).len(), 1);
    assert!(h.find_access(AccessRole::Button, "agree").is_some());
    assert!(!h.layout_snapshot().is_empty());
    assert!(
        h.layout_snapshot().contains("agree"),
        "layout snapshot: {}",
        h.layout_snapshot()
    );

    // Drag the slider thumb to ~75% (press → move → release).
    let sr = h
        .app
        .retained()
        .order
        .iter()
        .rev()
        .find_map(|id| {
            let (kind, _) = *h.app.retained().info.get(id)?;
            if kind == Kind::Slider {
                h.app.rect_of(*id)
            } else {
                None
            }
        })
        .expect("slider rect");
    let y = sr.y + sr.h / 2.0;
    h.drag(
        Point::new(sr.x + sr.w * 0.25, y),
        Point::new(sr.x + sr.w * 0.75, y),
    );
    assert!(
        (h.app.model.volume - 0.75).abs() < 0.02,
        "dragged volume {}",
        h.app.model.volume
    );

    // Click the text input: it takes focus (a11y query), then typing
    // routes into it (focus-gated editing through the harness).
    let tr = h
        .app
        .retained()
        .order
        .iter()
        .rev()
        .find_map(|id| {
            let (kind, _) = *h.app.retained().info.get(id)?;
            if kind == Kind::TextInput {
                h.app.rect_of(*id)
            } else {
                None
            }
        })
        .expect("text input rect");
    h.click_at(Point::new(tr.x + 5.0, tr.y + 5.0));
    let focused = h.focused_access().expect("a node holds focus after click");
    assert_eq!(focused.role, AccessRole::TextInput);
    h.type_text("ada");
    assert_eq!(h.app.model.name, "ada");
    assert!(h.a11y_snapshot().contains("[focused]"));
}

#[test]
fn arena_snapshot_walks_the_retained_tree() {
    let mut app = App::<WidgetApp>::new(
        Widgets {
            agree: false,
            volume: 0.25,
            name: String::new(),
        },
        Size::new(300.0, 240.0),
    );
    app.frame(&FrameInput::default());
    let snap = app.arena_snapshot();
    assert!(!snap.is_empty(), "snapshot after first frame");
    let root = snap[0].clone();
    assert_eq!(root.parent, None, "DFS root has no parent");
    assert_eq!(root.kind, Kind::Container);
    let agree = snap
        .iter()
        .find(|n| n.kind == Kind::Checkbox)
        .expect("checkbox node in snapshot");
    assert_eq!(agree.text, "agree");
    // Parent-link integrity: every non-root parent is itself in the snapshot.
    for n in &snap {
        if let Some(p) = n.parent {
            assert!(
                snap.iter().any(|m| m.id == p),
                "parent {p} of {} present",
                n.id
            );
        }
    }
    assert!(snap.iter().any(|n| n.kind == Kind::Slider));
    assert!(snap.iter().all(|n| n.rect.w >= 0.0 && n.rect.h >= 0.0));
}

#[test]
fn terminal_device_remains_available_through_render_module() {
    let _device = irui::render::TerminalDevice::new(Vec::<u8>::new(), 1, 1);
}

#[test]
fn incremental_arrange_and_scene_patch_match_fresh_render() {
    struct DynModel {
        tick: u64,
        extra: bool,
    }
    struct DynApp;
    impl Program for DynApp {
        type Model = DynModel;
        type Msg = NoMsg;
        fn update(_: &mut DynModel, _: NoMsg) {}
        fn view(m: &mut DynModel, ui: &mut Ui<'_, NoMsg>) {
            ui.column(
                Style::default()
                    .bg(Color::from_hex(0x16161e))
                    .padding_all(8.0)
                    .gap(4.0)
                    .grow(1.0),
                |ui| {
                    ui.label(&format!("tick {}", m.tick));
                    if m.extra {
                        ui.label("banner");
                    }
                    for i in 0..4 {
                        ui.row(Style::default().gap(6.0), |ui| {
                            ui.label(&format!("row {i}"));
                            ui.button("go");
                        });
                    }
                },
            );
        }
    }
    let vp = Size::new(260.0, 200.0);
    let input = FrameInput::default();
    let mut app = App::<DynApp>::new(
        DynModel {
            tick: 0,
            extra: false,
        },
        vp,
    );
    app.frame(&input);
    assert!(!app.hit_test(Point::new(10.0, 10.0)).is_empty());
    // Build slot ranges, then change the leaf again to exercise in-place patching.
    app.model.tick = 21;
    app.frame(&input);
    app.model.tick = 42;
    let s = app.frame(&input);
    assert!(!s.skipped && s.damage_rects >= 1);
    let mut fresh = App::<DynApp>::new(
        DynModel {
            tick: 42,
            extra: false,
        },
        vp,
    );
    fresh.frame(&input);
    assert_eq!(app.renderer.fb, fresh.renderer.fb);
    // Structural insertion + removal (falls back cleanly to full arrange/diff).
    app.model.extra = true;
    app.frame(&input);
    app.model.extra = false;
    app.model.tick = 99;
    app.frame(&input);
    let mut fresh2 = App::<DynApp>::new(
        DynModel {
            tick: 99,
            extra: false,
        },
        vp,
    );
    fresh2.frame(&input);
    assert_eq!(app.renderer.fb, fresh2.renderer.fb);
}

#[test]
fn label_fmt_matches_label_output() {
    struct FmtApp;
    impl Program for FmtApp {
        type Model = u64;
        type Msg = NoMsg;
        fn update(_: &mut u64, _: NoMsg) {}
        fn view(m: &mut u64, ui: &mut Ui<'_, NoMsg>) {
            ui.column(Style::default().gap(4.0).grow(1.0), |ui| {
                ui.label_fmt(format_args!("tick {}", *m));
                ui.label_fmt_styled(
                    format_args!("val {}", *m * 2),
                    Style::default().fg(Color::WHITE),
                );
            });
        }
    }
    struct StrApp;
    impl Program for StrApp {
        type Model = u64;
        type Msg = NoMsg;
        fn update(_: &mut u64, _: NoMsg) {}
        fn view(m: &mut u64, ui: &mut Ui<'_, NoMsg>) {
            ui.column(Style::default().gap(4.0).grow(1.0), |ui| {
                ui.label(&format!("tick {}", *m));
                ui.label_styled(
                    &format!("val {}", *m * 2),
                    Style::default().fg(Color::WHITE),
                );
            });
        }
    }
    let vp = Size::new(200.0, 80.0);
    let mut a = App::<FmtApp>::new(7, vp);
    let mut b = App::<StrApp>::new(7, vp);
    a.frame(&FrameInput::default());
    b.frame(&FrameInput::default());
    assert_eq!(a.scene_texts(), b.scene_texts());
    assert_eq!(a.renderer.fb, b.renderer.fb);
}

#[test]
fn direct_ui_constructor_builds_a_label() {
    let mut arena = Arena::default();
    let root = arena.alloc(Node::new(ROOT_ID, Kind::Container));
    let mut interner = Interner::new();
    Ui::<NoMsg>::new(
        &mut arena,
        &mut interner,
        &Default::default(),
        &FrameInput::default(),
        &mut Default::default(),
        &mut Default::default(),
        &mut None,
        &mut vec![],
        &mut vec![],
        &None,
        &mut None,
        &mut vec![],
        &mut Default::default(),
        &mut 0,
        &mut 0,
        root,
    )
    .label_fmt(format_args!("direct {}", 42));
    assert_eq!(arena.alive(), 2);
    assert!(interner.find("direct 42").is_some());
}

#[cfg(feature = "mcp")]
#[test]
fn perfetto_trace_separates_phases_and_bounds_retained_frames() {
    use serde_json::Value;

    let mut app = App::<CounterApp>::new(
        Counter {
            count: 0,
            tick: Signal::new(0),
        },
        Size::new(80.0, 80.0),
    );
    let mut buffer = Vec::new();
    assert_eq!(
        app.write_perfetto_trace(&mut buffer).unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput,
    );
    assert!(buffer.is_empty());

    let events = |app: &App<CounterApp>| {
        let mut buffer = Vec::new();
        app.write_perfetto_trace(&mut buffer).unwrap();
        serde_json::from_slice::<Value>(&buffer).unwrap()["traceEvents"]
            .as_array()
            .unwrap()
            .clone()
    };
    app.enable_perfetto_trace();
    assert!(events(&app).is_empty());
    app.frame(&FrameInput::default());
    app.frame(&FrameInput {
        key: Some(KeyAction::Home),
        ..FrameInput::default()
    });
    assert!(app.frame(&FrameInput::default()).skipped);

    let capture = events(&app);
    let phases = |frame| capture.iter().filter(move |e| e["args"]["frame"] == frame);
    assert_eq!(
        phases(1)
            .map(|e| e["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "Frame",
            "Layout + damage",
            "Scene + batching",
            "Device draw (CPU)"
        ]
    );
    assert_eq!(
        phases(2)
            .map(|e| e["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Frame", "Layout + damage"]
    );
    assert_eq!(phases(3).count(), 1);
    assert_eq!(phases(3).next().unwrap()["args"]["skipped"], true);
    for frame in 1..=3 {
        let mut group = phases(frame);
        let parent = group.next().unwrap();
        let start = parent["ts"].as_u64().unwrap();
        let end = start + parent["dur"].as_u64().unwrap();
        for event in group {
            assert_eq!(event["ph"], "X");
            let ts = event["ts"].as_u64().unwrap();
            assert!(ts >= start && ts + event["dur"].as_u64().unwrap() <= end);
        }
    }

    for _ in 0..260 {
        app.frame(&FrameInput::default());
    }
    let capture = events(&app);
    assert_eq!(capture.len(), 256); // Idle frames emit only a frame span.
    assert_eq!(capture[0]["args"]["frame"], 8);
    assert_eq!(capture.last().unwrap()["args"]["frame"], 263);
    app.enable_perfetto_trace();
    assert!(events(&app).is_empty());
}
