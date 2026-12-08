//! Compare retained editing against a rebuilt scene and full CPU redraw.
//!
//! Optional stage timings (Linux example):
//! `cargo test --locked --release --features shaped-text --test text_damage text_damage_timings -- --ignored --nocapture`
use irui::{
    App, Batch, Color, CpuRenderer, DisplayItem, FrameInput, GlyphImage, GpuDevice, Interner,
    KeyAction, Program, Size, Style, TextEditor, TextSystem, Ui,
};
#[cfg(feature = "shaped-text")]
use irui::{Damage, Rect};
use std::rc::Rc;

const BACKGROUND: Color = Color::rgb(20, 20, 26);
const FONT: f32 = 16.0;
const ROW: f32 = 26.0;
const SIZES: [(u32, u32); 2] = [(1920, 1080), (3840, 2160)];

struct Model {
    editor: TextEditor,
    query: String,
    log: Vec<String>,
    editing: bool,
    width: f32,
    height: f32,
}

impl Model {
    fn new(w: u32, h: u32) -> Self {
        let lines = ((h - 144) as f32 / ROW) as usize;
        let editor = (0..lines)
            .map(|i| format!("  fn checkpoint_{i:03}(value: u32) -> u32 {{ value + {i} }}"))
            .collect::<Vec<_>>()
            .join("\n");
        Self {
            editor: TextEditor::new(editor),
            query: String::new(),
            log: (0..lines)
                .map(|i| {
                    format!(
                        "{i:03}  INFO   checkpoint completed | updates: {:06} | checksum verified | save available",
                        i * 37
                    )
                })
                .collect(),
            editing: true,
            width: w as f32,
            height: h as f32,
        }
    }
}

struct Editor;
impl Program for Editor {
    type Model = Model;
    type Msg = ();

    fn update(_: &mut Model, _: ()) {}

    fn view(m: &mut Model, ui: &mut Ui<'_, ()>) {
        ui.root_style(Style::default().bg(BACKGROUND));
        let label = Style::default().font_size(FONT).height(ROW);
        let pane = Style::default().width((m.width - 72.0) / 2.0);
        ui.row(Style::default().padding_all(24.0).gap(24.0), |ui| {
            ui.column(pane.clone().gap(4.0), |ui| {
                ui.label_styled("Editor", label.clone());
                ui.text_editor(
                    &mut m.editor,
                    "New document",
                    label.clone().height(m.height - 150.0).border(if m.editing {
                        Color::from_hex(0x6aa9ff)
                    } else {
                        Color::from_hex(0x55555f)
                    }),
                );
                // The fixture draws its own cursor indicator; text_editor stores
                // a cursor but does not paint a native caret yet.
                ui.label_fmt_styled(
                    format_args!("Byte cursor: {:06}", m.editor.cursor),
                    label.clone(),
                );
                ui.text_input(&mut m.query, "Find in log", label.clone());
            });
            ui.column(pane, |ui| {
                ui.label_styled("Execution log", label.clone());
                for (i, line) in m.log.iter().enumerate() {
                    ui.key(i as u64);
                    ui.label_styled(line, label.clone());
                }
            });
        });
    }
}

// Every step changes exactly one aspect (or explicitly idles). No wall clock,
// external input device, or screenshot tolerance is involved.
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

fn input(model: &mut Model, step: usize) -> FrameInput {
    let key = |key| FrameInput {
        key: Some(key),
        ..Default::default()
    };
    match step {
        2 => key(KeyAction::Left),
        3 => FrameInput {
            text: "_".into(),
            ..Default::default()
        },
        4 => {
            model.editing = false;
            key(KeyAction::Tab)
        }
        5 => FrameInput {
            text: "save".into(),
            ..Default::default()
        },
        6 => {
            model.editing = true;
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
            model.log[2] = "002  WARN   checkpoint superseded".into();
            FrameInput::default()
        }
        _ => FrameInput::default(),
    }
}

fn assert_pixels_equal(w: u32, h: u32, step: &str, left: &CpuRenderer, right: &CpuRenderer) {
    if left.fb != right.fb {
        let (i, (old, full)) = left
            .fb
            .iter()
            .zip(&right.fb)
            .enumerate()
            .find(|(_, (a, b))| a != b)
            .expect("framebuffers have equal lengths");
        panic!(
            "{w}×{h} {step}: first differing pixel ({}, {}): retained={old:#010x}, full={full:#010x}",
            i as u32 % w,
            i as u32 / w
        );
    }
}

#[derive(Default)]
struct DrawCalls(usize);

impl GpuDevice for DrawCalls {
    fn draw(&mut self, _: &[Batch], _: &[DisplayItem], _: &Interner) {
        self.0 += 1;
    }
}

fn verify_editor(w: u32, h: u32, text: Option<Rc<dyn TextSystem>>) {
    let size = Size::new(w as f32, h as f32);
    let mut retained = App::<Editor>::new(Model::new(w, h), size);
    let mut full = App::<Editor>::new(Model::new(w, h), size);
    if let Some(text) = text {
        retained.set_text_system(text.clone());
        full.set_text_system(text);
    }
    let initial_cursor = retained.model.editor.cursor;
    let mut device = DrawCalls::default();
    for (step, name) in STEPS.into_iter().enumerate() {
        let change = input(&mut retained.model, step);
        let previous_calls = device.0;
        let stats = retained.frame_with(&change, &mut device);
        // Reset retained layout/scene state before replaying the same input.
        // This trace uses keyboard focus; no hit test relies on stale rects.
        full.resize(size);
        let change = input(&mut full.model, step);
        let oracle = full.frame(&change);
        assert_eq!(oracle.damage_area, w as f32 * h as f32);
        assert_pixels_equal(w, h, name, &retained.renderer, &full.renderer);
        let retained_focus = retained
            .accessibility_tree()
            .into_iter()
            .find(|n| n.focused);
        let full_focus = full.accessibility_tree().into_iter().find(|n| n.focused);
        assert!(retained_focus.is_some(), "{w}×{h} {name}: no focus");
        assert_eq!(retained_focus, full_focus, "{w}×{h} {name}: focus differs");
        if matches!(step, 0 | 3) {
            assert_eq!(
                device.0 - previous_calls,
                1,
                "{w}×{h} {name}: expected a draw"
            );
        }
        match step {
            1 | 11 => {
                assert!(stats.skipped, "{w}×{h} {name} should skip");
                assert_eq!(device.0, previous_calls, "{w}×{h} {name}: unexpected draw");
            }
            2 => assert_eq!(retained.model.editor.cursor, initial_cursor - 1),
            3 => assert_eq!(
                retained.model.editor.text.as_bytes()[initial_cursor - 1],
                b'_'
            ),
            5 => assert_eq!(retained.model.query, "save"),
            7 => assert!(!retained.model.editor.text.contains('é')),
            8 => assert!(retained.model.editor.text.contains('é')),
            9 => assert!(!retained.model.editor.text.contains('é')),
            _ => {}
        }
    }
}

#[test]
fn text_editor_damage_matches_full_redraw() {
    for (w, h) in SIZES {
        verify_editor(w, h, None);
    }
}

struct Overhang;
impl TextSystem for Overhang {
    fn measure(&self, text: &str, font_size: f32) -> Size {
        Size::new(text.chars().count() as f32 * 10.0, font_size * 1.25)
    }

    fn glyph(&self, ch: char, _: f32) -> Option<GlyphImage> {
        // At the 20 px test size this glyph inks 2 px left of its pen and 5 px
        // above its nominal line. A font shipped by the OS isn't required.
        (ch == 'ƒ').then(|| GlyphImage {
            width: 14,
            height: 12,
            left: -2,
            top: 23,
            advance: 10.0,
            alpha: vec![255; 14 * 12],
        })
    }
}

struct ChangingLabel;
impl Program for ChangingLabel {
    type Model = Option<&'static str>;
    type Msg = ();

    fn update(_: &mut Self::Model, _: ()) {}

    fn view(text: &mut Self::Model, ui: &mut Ui<'_, ()>) {
        ui.root_style(Style::default().bg(BACKGROUND).padding_all(40.0));
        if let Some(text) = text {
            ui.label_styled(text, Style::default().font_size(20.0).height(25.0));
        }
    }
}

#[test]
fn removing_shaped_text_clears_ink_outside_its_layout_rect() {
    for (w, h) in SIZES {
        let size = Size::new(w as f32, h as f32);
        let mut retained = App::<ChangingLabel>::new(Some("ƒ"), size);
        retained.set_text_system(Rc::new(Overhang));
        retained.frame(&FrameInput::default());
        let rect = retained.find_rect("ƒ").unwrap();
        assert!(!rect.contains(irui::Point::new(38.0, 36.0)));
        assert_ne!(retained.renderer.pixel(38, 36), BACKGROUND);

        for (name, value) in [
            ("replace overhang", Some(" ")),
            ("restore overhang", Some("ƒ")),
            ("remove label", None),
        ] {
            retained.model = value;
            retained.frame(&FrameInput::default());
            let mut full = App::<ChangingLabel>::new(value, size);
            full.set_text_system(Rc::new(Overhang));
            full.frame(&FrameInput::default());
            assert_pixels_equal(w, h, name, &retained.renderer, &full.renderer);
        }
    }
}

#[cfg(feature = "shaped-text")]
#[test]
fn shaped_text_editor_damage_matches_full_redraw() {
    for (w, h) in SIZES {
        verify_editor(w, h, Some(Rc::new(irui::CosmicTextSystem::new())));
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
        let text = Rc::new(irui::CosmicTextSystem::new());
        let mut app = App::<Editor>::new(Model::new(w, h), Size::new(w as f32, h as f32));
        app.set_text_system(text.clone());
        let mut full = CpuRenderer::new(w, h, BACKGROUND);
        let all = Damage {
            rects: vec![Rect::new(0.0, 0.0, w as f32, h as f32)],
        };
        let mut samples = Vec::new();
        for trial in 0..7 {
            app.model = Model::new(w, h);
            for (step, name) in STEPS.into_iter().enumerate() {
                let change = input(&mut app.model, step);
                let mut marker = BeforeRaster::default();
                let start = Instant::now();
                app.frame_with(&change, &mut marker);
                let end = Instant::now();

                let draw_start = Instant::now();
                full.render_with_sys(app.scene(), app.interner(), &all, Some(&*text));
                let full_draw = draw_start.elapsed();
                assert_pixels_equal(w, h, name, &app.renderer, &full);

                // Time the real application pipeline rather than disabling the
                // framebuffer, which would also disable CPU ink tracking.
                if let Some(before_raster) = marker.0.filter(|_| trial > 0 && step > 0) {
                    samples.push([before_raster - start, end - before_raster, full_draw]);
                }
            }
        }
        for (i, label) in ["prepare", "incremental draw + finalize", "full draw"]
            .into_iter()
            .enumerate()
        {
            let mut timings = samples.iter().map(|row| row[i]).collect::<Vec<_>>();
            timings.sort_unstable();
            let p50 = timings[timings.len() / 2].as_secs_f64() * 1e3;
            let p95 = timings[(timings.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e3;
            eprintln!(
                "{w}×{h} {label}: {p50:.3}/{p95:.3} ms p50/p95 (n={})",
                timings.len()
            );
        }
    }
}
