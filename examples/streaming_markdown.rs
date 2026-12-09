//! Optional, dependency-free transcript demo, not a CommonMark parser.
//! Supports single-line headings, bullets and triple-backtick fences.
//! Inline syntax and HTML stay literal. The view follows the latest lines.
//! Run: cargo run --features softbuffer --example streaming_markdown -- --window
//! Headless: cargo run --example streaming_markdown -- output.ppm
use irui::*;

const DEMO: &str = "# Build report\n- Compiled the example\n- Ran the replay checks\n\n## Output\n```text\ntest chunk_boundaries ... ok\ntest final_render ... ok\n2 passed; 0 failed\n```\n\n## Result\nNo extra runtime dependencies.\nRésumé: streaming finished.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Heading,
    Bullet,
    Code,
}

fn line<'a>(raw: &'a str, fenced: &mut bool) -> Option<(Kind, &'a str)> {
    let raw = raw.strip_suffix('\r').unwrap_or(raw);
    let fence = raw.strip_prefix("```");
    if fence.is_some_and(|rest| {
        if *fenced {
            rest.trim().is_empty()
        } else {
            !rest.contains('`')
        }
    }) {
        *fenced = !*fenced;
        None
    } else if *fenced {
        Some((Kind::Code, raw))
    } else if let Some(text) = raw.strip_prefix("# ").or_else(|| raw.strip_prefix("## ")) {
        Some((Kind::Heading, text))
    } else if let Some(text) = raw.strip_prefix("- ") {
        Some((Kind::Bullet, text))
    } else {
        Some((Kind::Text, raw))
    }
}

#[derive(Default)]
struct Transcript {
    rows: Vec<(Kind, String)>,
    tail: String,
    fenced: bool,
}

impl Transcript {
    fn push(&mut self, mut chunk: &str) {
        while let Some((head, rest)) = chunk.split_once('\n') {
            self.tail.push_str(head);
            if let Some((kind, text)) = line(&self.tail, &mut self.fenced) {
                self.rows.push((kind, text.to_owned()));
            }
            self.tail.clear();
            chunk = rest;
        }
        self.tail.push_str(chunk);
    }

    fn preview(&self) -> Option<(Kind, &str)> {
        if self.tail.is_empty() {
            return None;
        }
        let mut fenced = self.fenced;
        line(&self.tail, &mut fenced)
    }
}

#[derive(Default)]
struct Model {
    transcript: Transcript,
    cursor: usize,
    paused: bool,
}

impl Model {
    fn advance(&mut self) {
        let end = DEMO.ceil_char_boundary((self.cursor + 5).min(DEMO.len()));
        self.transcript.push(&DEMO[self.cursor..end]);
        self.cursor = end;
    }
}

#[derive(Clone)]
enum Msg {
    Toggle,
    Restart,
}

struct Demo;
impl Program for Demo {
    type Model = Model;
    type Msg = Msg;

    fn update(model: &mut Model, msg: Msg) -> Task<Self::Msg> {
        match msg {
            Msg::Toggle => model.paused = !model.paused,
            Msg::Restart => *model = Model::default(),
        }
        Task::none()
    }

    fn view(model: &mut Model, ui: &mut Ui<'_, Msg>) {
        ui.root_style(Style::default().bg(Color::from_hex(0x131820)));
        let max_rows = ui
            .viewport()
            .map_or(16, |size| ((size.h - 90.0) / 23.0).max(0.0) as usize);
        ui.column(Style::default().padding_all(14.0).gap(6.0), |ui| {
            ui.row(Style::default().gap(8.0), |ui| {
                ui.add(Button::new("Restart").on_press(Msg::Restart));
                ui.add(
                    Button::new(if model.paused { "Resume" } else { "Pause" })
                        .on_press(Msg::Toggle),
                );
                ui.label(if model.cursor == DEMO.len() {
                    "Complete"
                } else if model.paused {
                    "Paused"
                } else {
                    "Streaming…"
                });
            });
            if max_rows == 0 {
                return;
            }
            let preview = model.transcript.preview();
            let rows = &model.transcript.rows;
            let start = (rows.len() + usize::from(preview.is_some())).saturating_sub(max_rows);
            for (i, (kind, text)) in rows[start..]
                .iter()
                .map(|(kind, text)| (*kind, text.as_str()))
                .chain(preview)
                .enumerate()
            {
                ui.key((start + i) as u64);
                let (color, size) = match kind {
                    Kind::Heading => (0x97d7ff, 17.0),
                    Kind::Bullet => (0xa0e3b5, 13.0),
                    Kind::Code => (0xffd188, 13.0),
                    Kind::Text => (0xe6ebf2, 13.0),
                };
                let style = Style::default()
                    .fg(Color::from_hex(color))
                    .font_size(size)
                    .height(17.0);
                if kind == Kind::Bullet {
                    ui.label_styled(&format!("• {text}"), style);
                } else {
                    ui.label_styled(text, style);
                }
            }
        });
    }

    fn after_frame(app: &mut App<Self>, _: &FrameInput) {
        if !app.model.paused && app.model.cursor < DEMO.len() {
            app.model.advance();
            app.wake_in(std::time::Duration::from_millis(75));
        }
    }
}

fn main() {
    let size = Size::new(560.0, 470.0);
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "transcript.ppm".into());
    if path == "--window" {
        #[cfg(feature = "softbuffer")]
        {
            run_windowed_cpu::<Demo>(Model::default(), "IRUI streaming Markdown", size)
                .expect("transcript window");
            return;
        }
        #[cfg(not(feature = "softbuffer"))]
        {
            eprintln!("--window requires --features softbuffer");
            std::process::exit(2);
        }
    }
    let mut app = App::<Demo>::new(Model::default(), size);
    while app.model.cursor < DEMO.len() {
        app.frame(&FrameInput::default());
    }
    app.frame(&FrameInput::default());
    app.write_ppm(&path).expect("write transcript");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(text: &str) -> Vec<(Kind, String)> {
        let mut fenced = false;
        text.lines()
            .filter_map(|raw| line(raw, &mut fenced))
            .map(|(kind, text)| (kind, text.to_owned()))
            .collect()
    }

    fn snapshot(t: &Transcript) -> Vec<(Kind, String)> {
        t.rows
            .iter()
            .cloned()
            .chain(t.preview().map(|(kind, text)| (kind, text.to_owned())))
            .collect()
    }

    #[test]
    fn chunk_boundaries_match_full_parse() {
        let source = "# Résumé\r\n- café\n```rs\r\n# literal\n```not-close\n```\r\nlast";
        for (split, _) in source.char_indices().chain([(source.len(), '\0')]) {
            let mut t = Transcript::default();
            t.push(&source[..split]);
            assert_eq!(snapshot(&t), reference(&source[..split]));
            t.push(&source[split..]);
            assert_eq!(snapshot(&t), reference(source));
        }
        assert_eq!(
            reference(source).iter().map(|x| x.0).collect::<Vec<_>>(),
            [
                Kind::Heading,
                Kind::Bullet,
                Kind::Code,
                Kind::Code,
                Kind::Text
            ]
        );
    }

    #[test]
    fn short_view_keeps_pending_line_for_resize() {
        let mut model = Model {
            paused: true,
            ..Model::default()
        };
        model.advance();
        let mut app = App::<Demo>::new(model, Size::new(560.0, 100.0));
        app.frame(&FrameInput::default());
        assert!(app.find_rect("Resume").is_some());
        assert!(app.find_rect("Bui").is_none());
        app.resize(Size::new(560.0, 125.0));
        app.frame(&FrameInput::default());
        assert!(app.find_rect("Bui").is_some());
    }

    #[test]
    fn final_render_matches_one_shot() {
        let size = Size::new(560.0, 470.0);
        let mut streamed = App::<Demo>::new(Model::default(), size);
        while streamed.model.cursor < DEMO.len() {
            streamed.frame(&FrameInput::default());
        }
        streamed.frame(&FrameInput::default());
        let mut model = Model {
            cursor: DEMO.len(),
            ..Model::default()
        };
        model.transcript.push(DEMO);
        let mut full = App::<Demo>::new(model, size);
        full.frame(&FrameInput::default());
        assert_eq!(streamed.renderer.fb, full.renderer.fb);
    }

    #[test]
    #[ignore = "release parser benchmark"]
    fn replay_guide() {
        use std::{hint::black_box, time::Instant};
        let source = include_str!("../GUIDE.md");
        let ends: Vec<_> = (48..source.len())
            .step_by(48)
            .map(|i| source.ceil_char_boundary(i))
            .chain([source.len()])
            .collect();
        let mut t = Transcript::default();
        let mut start = 0;
        for &end in &ends {
            t.push(&source[start..end]);
            assert_eq!(snapshot(&t), reference(&source[..end]), "prefix {end}");
            start = end;
        }
        let measure = |incremental| {
            let timer = Instant::now();
            let mut t = Transcript::default();
            let mut start = 0;
            for &end in &ends {
                if incremental {
                    t.push(black_box(&source[start..end]));
                    black_box((&t.rows, t.preview()));
                    start = end;
                } else {
                    black_box(reference(black_box(&source[..end])));
                }
            }
            timer.elapsed().as_nanos()
        };
        let mut samples = [Vec::new(), Vec::new()];
        for run in 0..20 {
            for arm in [run % 2, 1 - run % 2] {
                samples[arm].push(measure(arm == 1));
            }
        }
        println!(
            "{} bytes, {} updates; parser only",
            source.len(),
            ends.len()
        );
        for (name, times) in ["full", "incremental"].into_iter().zip(&mut samples) {
            times.sort_unstable();
            println!("{name}: p50={} ns, p95={} ns", times[9], times[18]);
        }
    }
}
