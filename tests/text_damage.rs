//! Compare retained editing against a rebuilt scene and full CPU redraw.
use irui::*;
use std::rc::Rc;

const BG: Color = Color::rgb(20, 20, 26);
const ROW: f32 = 26.0;
const SIZES: [(u32, u32); 2] = [(1920, 1080), (3840, 2160)];
const STEPS: [&str; 12] = [
    "initial",
    "idle",
    "cursor left",
    "insert in editor",
    "focus search",
    "edit search",
    "return focus",
    "IME composition",
    "IME commit",
    "delete character",
    "update log row",
    "idle after edits",
];

struct Model {
    editor: TextEditor,
    query: String,
    log: Vec<String>,
    editing: bool,
    w: f32,
    h: f32,
}
impl Model {
    fn new(w: u32, h: u32) -> Self {
        let n = ((h - 144) as f32 / ROW) as usize;
        Self {
            editor: TextEditor::new((0..n).map(|i| format!("  fn checkpoint_{i:03}(value: u32) -> u32 {{ value + {i} }}")).collect::<Vec<_>>().join("\n")),
            query: String::new(),
            log: (0..n).map(|i| format!("{i:03}  INFO   checkpoint completed | updates: {:06} | checksum verified | save available", i * 37)).collect(),
            editing: true, w: w as f32, h: h as f32,
        }
    }
}

struct Editor;
impl Program for Editor {
    type Model = Model;
    type Msg = ();
    fn update(_: &mut Model, _: ()) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(m: &mut Model, ui: &mut Ui<'_, ()>) {
        ui.root_style(Style::default().bg(BG));
        let (lbl, pane) = (
            Style::default().font_size(16.0).height(ROW),
            Style::default().width((m.w - 72.0) / 2.0),
        );
        ui.row(Style::default().padding_all(24.0).gap(24.0), |ui| {
            ui.column(pane.clone().gap(4.0), |ui| {
                ui.label_styled("Editor", lbl.clone());
                ui.text_editor(
                    &mut m.editor,
                    "New document",
                    lbl.clone()
                        .height(m.h - 150.0)
                        .border(Color::from_hex(if m.editing { 0x6aa9ff } else { 0x55555f })),
                );
                ui.label_fmt_styled(
                    format_args!("Byte cursor: {:06}", m.editor.cursor),
                    lbl.clone(),
                );
                ui.text_input(&mut m.query, "Find in log", lbl.clone());
            });
            ui.column(pane, |ui| {
                ui.label_styled("Execution log", lbl.clone());
                for (i, line) in m.log.iter().enumerate() {
                    ui.key(i as u64);
                    ui.label_styled(line, lbl.clone());
                }
            });
        });
    }
}

fn input(m: &mut Model, step: usize) -> FrameInput {
    let key = |k| FrameInput {
        key: Some(k),
        ..Default::default()
    };
    match step {
        2 => key(KeyAction::Left),
        3 => FrameInput {
            text: "_".into(),
            ..Default::default()
        },
        4 => {
            m.editing = false;
            key(KeyAction::Tab)
        }
        5 => FrameInput {
            text: "save".into(),
            ..Default::default()
        },
        6 => {
            m.editing = true;
            key(KeyAction::BackTab)
        }
        7 => FrameInput {
            ime_composition: Some("é".into()),
            ..Default::default()
        },
        8 => FrameInput {
            ime_commit: Some("é".into()),
            ..Default::default()
        },
        9 => FrameInput {
            backspace: true,
            ..Default::default()
        },
        10 => {
            m.log[2] = "002  WARN   checkpoint superseded".into();
            FrameInput::default()
        }
        _ => FrameInput::default(),
    }
}

fn assert_pixels_equal(w: u32, h: u32, step: &str, l: &CpuRenderer, r: &CpuRenderer) {
    if let Some((i, (a, b))) =
        l.fb.iter()
            .zip(&r.fb)
            .enumerate()
            .find(|(_, (a, b))| a != b)
    {
        panic!(
            "{w}×{h} {step}: first diff ({}, {}): retained={a:#010x}, full={b:#010x}",
            i as u32 % w,
            i as u32 / w
        );
    }
}

fn verify_editor(w: u32, h: u32, text: Option<Rc<dyn TextSystem>>) {
    let sz = Size::new(w as f32, h as f32);
    let (mut ret, mut full) = (
        App::<Editor>::new(Model::new(w, h), sz),
        App::<Editor>::new(Model::new(w, h), sz),
    );
    if let Some(t) = text {
        ret.set_text_system(t.clone());
        full.set_text_system(t);
    }
    let c0 = ret.model.editor.cursor;
    for (step, name) in STEPS.into_iter().enumerate() {
        let (prev, inp) = (ret.gpu.draw_calls, input(&mut ret.model, step));
        let st = ret.frame(&inp);
        full.resize(sz);
        let inp2 = input(&mut full.model, step);
        assert_eq!(full.frame(&inp2).damage_area, w as f32 * h as f32);
        assert_pixels_equal(w, h, name, &ret.renderer, &full.renderer);
        let rf = ret.accessibility_tree().into_iter().find(|n| n.focused);
        assert!(
            rf.is_some() && rf == full.accessibility_tree().into_iter().find(|n| n.focused),
            "{w}×{h} {name}"
        );
        if matches!(step, 0 | 3) {
            assert_eq!(ret.gpu.draw_calls - prev, 1);
        }
        match step {
            1 | 11 => assert!(st.skipped && ret.gpu.draw_calls == prev),
            2 => assert_eq!(ret.model.editor.cursor, c0 - 1),
            3 => assert_eq!(ret.model.editor.text.as_bytes()[c0 - 1], b'_'),
            5 => assert_eq!(ret.model.query, "save"),
            7 => assert!(!ret.model.editor.text.contains('é')),
            8 => assert!(ret.model.editor.text.contains('é')),
            9 => assert!(!ret.model.editor.text.contains('é')),
            _ => {}
        }
    }
}

#[test]
fn text_editor_and_overhang_damage_match_full_redraw() {
    for (w, h) in SIZES {
        verify_editor(w, h, None);
    }

    struct Overhang;
    impl TextSystem for Overhang {
        fn measure(&self, t: &str, fs: f32) -> Size {
            Size::new(t.chars().count() as f32 * 10.0, fs * 1.25)
        }
        fn glyph(&self, ch: char, _: f32) -> Option<GlyphImage> {
            (ch == 'ƒ').then(|| GlyphImage {
                width: 14,
                height: 12,
                left: -2,
                top: 23,
                advance: 10.0,
                alpha: vec![255; 168],
            })
        }
    }
    struct ChangingLabel;
    impl Program for ChangingLabel {
        type Model = Option<&'static str>;
        type Msg = ();
        fn update(_: &mut Self::Model, _: ()) -> Command<Self::Msg> {
            Command::none()
        }
        fn view(t: &mut Self::Model, ui: &mut Ui<'_, ()>) {
            ui.root_style(Style::default().bg(BG).padding_all(40.0));
            if let Some(t) = t {
                ui.label_styled(t, Style::default().font_size(20.0).height(25.0));
            }
        }
    }
    let inp = FrameInput::default();
    for (w, h) in SIZES {
        let sz = Size::new(w as f32, h as f32);
        let mut ret = App::<ChangingLabel>::new(Some("ƒ"), sz);
        ret.set_text_system(Rc::new(Overhang));
        ret.frame(&inp);
        assert!(
            !ret.find_rect("ƒ").unwrap().contains(Point::new(38.0, 36.0))
                && ret.renderer.pixel(38, 36) != BG
        );
        for (name, val) in [
            ("replace overhang", Some(" ")),
            ("restore overhang", Some("ƒ")),
            ("remove label", None),
        ] {
            ret.model = val;
            ret.frame(&inp);
            let mut full = App::<ChangingLabel>::new(val, sz);
            full.set_text_system(Rc::new(Overhang));
            full.frame(&inp);
            assert_pixels_equal(w, h, name, &ret.renderer, &full.renderer);
        }
    }
}

#[cfg(feature = "shaped-text")]
#[test]
fn shaped_text_editor_damage_matches_full_redraw() {
    for (w, h) in SIZES {
        verify_editor(w, h, Some(Rc::new(CosmicTextSystem::new())));
    }
}

#[cfg(feature = "shaped-text")]
#[test]
#[ignore = "optional release benchmark; timings are informational"]
fn text_damage_timings() {
    use std::time::Instant;
    #[derive(Default)]
    struct BeforeRaster(Option<Instant>);
    impl GpuDevice for BeforeRaster {
        fn draw(&mut self, _: &[Batch], _: &[DisplayItem], _: &Interner) {
            self.0 = Some(Instant::now());
        }
    }
    for (w, h) in SIZES {
        let text = Rc::new(CosmicTextSystem::new());
        let mut app = App::<Editor>::new(Model::new(w, h), Size::new(w as f32, h as f32));
        app.set_text_system(text.clone());
        let (mut full, all, mut samples) = (
            CpuRenderer::new(w, h, BG),
            Damage {
                rects: vec![Rect::new(0.0, 0.0, w as f32, h as f32)],
            },
            Vec::new(),
        );
        for trial in 0..7 {
            app.model = Model::new(w, h);
            for (step, name) in STEPS.into_iter().enumerate() {
                let (change, mut marker, start) = (
                    input(&mut app.model, step),
                    BeforeRaster::default(),
                    Instant::now(),
                );
                app.frame_with(&change, &mut marker);
                let (end, ds) = (Instant::now(), Instant::now());
                full.render_with_sys(app.scene(), app.interner(), &all, Some(&*text));
                let fd = ds.elapsed();
                assert_pixels_equal(w, h, name, &app.renderer, &full);
                if let Some(br) = marker.0.filter(|_| trial > 0 && step > 0) {
                    samples.push([br - start, end - br, fd]);
                }
            }
        }
        for (i, label) in ["prepare", "incremental draw + finalize", "full draw"]
            .into_iter()
            .enumerate()
        {
            let mut t: Vec<_> = samples.iter().map(|r| r[i]).collect();
            t.sort_unstable();
            eprintln!(
                "{w}×{h} {label}: {:.3}/{:.3} ms p50/p95 (n={})",
                t[t.len() / 2].as_secs_f64() * 1e3,
                t[(t.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e3,
                t.len()
            );
        }
    }
}
