//! `Ui::text_view` over a million-line document.
//! Run: cargo run --release --example bench_text_view
//!
//! Every frame builds only the rows on screen, so the numbers should not
//! change between 10 thousand and 1 million lines (the run prints both).
use irui::*;
use std::time::Instant;

struct View;
impl Program for View {
    type Model = TextView<Lines>;
    type Msg = ();
    fn update(_: &mut Self::Model, _: ()) -> irui::Command<()> {
        irui::Command::none()
    }
    fn view(tv: &mut Self::Model, ui: &mut Ui<'_, ()>) {
        ui.text_view(tv, Style::default().height(720.0));
    }
}

fn doc(lines: usize) -> Lines {
    let mut d = Lines::new();
    for i in 0..lines {
        d.push_line(&format!(
            "2026-12-09T12:00:{:02}.{:06}Z INFO request id={i} path=/api/items/{} status=200 took={}us",
            i % 60,
            i % 1_000_000,
            i % 4096,
            i % 997
        ));
    }
    d
}

/// Median microseconds per call over `n` calls.
fn median(n: usize, mut f: impl FnMut()) -> f64 {
    let mut t: Vec<f64> = (0..n)
        .map(|_| {
            let s = Instant::now();
            f();
            s.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    t.sort_by(f64::total_cmp);
    t[n / 2]
}

fn run(lines: usize, raster: bool) {
    let t = Instant::now();
    let d = doc(lines);
    let build_ms = t.elapsed().as_secs_f64() * 1e3;
    let mut app = App::<View>::new(TextView::log(d), Size::new(1200.0, 760.0));
    if !raster {
        // Measure the UI work alone: build, layout, scene, damage. A GPU
        // host never pays for the built-in software rasterizer.
        app.renderer.resize(1, 1);
    }
    let first = app.frame(&FrameInput::default());
    let mouse = Some(Point::new(300.0, 300.0));
    let idle = median(200, || {
        app.frame(&FrameInput::default());
    });
    let scroll = median(200, || {
        app.frame(&FrameInput {
            mouse,
            scroll_y: -54.0,
            ..Default::default()
        });
    });
    app.model.scroll_to_line(usize::MAX);
    app.frame(&FrameInput::default());
    let mut n = 0;
    let append = median(200, || {
        n += 1;
        app.model.doc.push_line(&format!("appended line {n}"));
        app.frame(&FrameInput::default());
    });
    // Editor: caret in the middle, type and page.
    app.model.editable = true;
    app.model.set_cursor(Pos::new(lines / 2, 10));
    app.frame(&FrameInput::default());
    let typing = median(200, || {
        app.frame(&FrameInput {
            text: "x".into(),
            ..Default::default()
        });
    });
    let enter = median(100, || {
        app.frame(&FrameInput {
            key: Some(KeyAction::Enter),
            ..Default::default()
        });
    });
    let page = median(200, || {
        app.frame(&FrameInput {
            key: Some(KeyAction::PageDown),
            ..Default::default()
        });
    });
    let jump = median(50, || {
        app.frame(&FrameInput {
            key: Some(KeyAction::Home),
            mods: KeyMods {
                shift: false,
                word: true,
            },
            ..Default::default()
        });
        app.frame(&FrameInput {
            key: Some(KeyAction::End),
            mods: KeyMods {
                shift: false,
                word: true,
            },
            ..Default::default()
        });
    }) / 2.0;
    assert_eq!(app.model.edit.cursor().line, app.model.doc.line_count() - 1);
    println!(
        "{:<9} {lines:>9} lines | build {build_ms:>7.1} ms | nodes/frame {:>3} | idle {idle:>6.1} us | wheel {scroll:>6.1} us | append+follow {append:>6.1} us | type {typing:>6.1} us | enter {enter:>7.1} us | page {page:>6.1} us | jump to end {jump:>6.1} us",
        if raster { "cpu-raster" } else { "ui-only" },
        first.nodes
    );
}

fn main() {
    for raster in [false, true] {
        for lines in [10_000, 1_000_000] {
            run(lines, raster);
        }
    }
}
