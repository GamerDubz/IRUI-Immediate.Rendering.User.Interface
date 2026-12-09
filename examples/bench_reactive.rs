//! Fine-grained signals: what `Ui::reactive` saves when one row of a big list
//! changes. Run: cargo run --release --example bench_reactive
//!
//! Both apps draw the same 2,000 rows (label, progress bar, button), each row
//! reading its own `Signal`. `plain` rebuilds every row on every frame and
//! leaves the work-skipping to the structural hash; `reactive` wraps each row
//! in `ui.reactive`, so only rows whose signal changed run their closure.
//!
//! Instructions per frame under `valgrind --tool=callgrind` (2026-12-09,
//! Linux x86-64, release, 50 frames each), steadier than wall time:
//!
//! | Frame | plain | reactive |
//! |---|---|---|
//! | nothing changed | 16.8 M | 3.4 M (4.9x fewer) |
//! | one row changed | 23.8 M | 12.1 M (2.0x fewer) |
//! | every row changed | 42.0 M | 49.1 M (17% more) |
//!
//! With one row changed, most of what remains is layout, hashing and
//! painting over all 10,000 nodes, which still run every changed frame.
use irui::*;
use std::time::Instant;

const ROWS: usize = 2_000;

struct Model {
    cells: Vec<Signal<u32>>,
}

fn row(ui: &mut Ui<'_, ()>, i: usize, cell: &Signal<u32>) {
    let v = cell.get();
    ui.row(Style::default().gap(6.0), |ui| {
        ui.label(&format!("row {i}: value {v}"));
        ui.progress(f64::from(v % 100) / 100.0, Style::default().width(80.0));
        ui.button(&format!("bump {i}"));
    });
}

struct Plain;
impl Program for Plain {
    type Model = Model;
    type Msg = ();
    fn update(_: &mut Model, _: ()) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(m: &mut Model, ui: &mut Ui<'_, ()>) {
        ui.column(Style::default(), |ui| {
            for (i, c) in m.cells.iter().enumerate() {
                row(ui, i, c);
            }
        });
    }
}

struct Reactive;
impl Program for Reactive {
    type Model = Model;
    type Msg = ();
    fn update(_: &mut Model, _: ()) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(m: &mut Model, ui: &mut Ui<'_, ()>) {
        ui.column(Style::default(), |ui| {
            for (i, c) in m.cells.iter().enumerate() {
                ui.reactive(i as u64, |ui| row(ui, i, c));
            }
        });
    }
}

fn model() -> Model {
    Model {
        cells: (0..ROWS).map(|_| Signal::new(0)).collect(),
    }
}

/// Median microseconds per call over `iters` calls, after a warm-up.
fn median_us(iters: usize, mut f: impl FnMut()) -> f64 {
    for _ in 0..5 {
        f();
    }
    let mut t: Vec<f64> = (0..iters)
        .map(|_| {
            let t0 = Instant::now();
            f();
            t0.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    t.sort_by(f64::total_cmp);
    t[t.len() / 2]
}

fn run<P: Program<Model = Model>>(name: &str) -> (f64, f64, f64) {
    let mut app = App::<P>::new(model(), Size::new(600.0, 1_000.0));
    let s = app.frame(&FrameInput::default());
    let idle = median_us(200, || {
        app.frame(&FrameInput::default());
    });
    let mut tick = 0u32;
    let one = median_us(200, || {
        tick += 1;
        app.model.cells[(tick as usize * 7) % ROWS].set(tick);
        app.frame(&FrameInput::default());
    });
    let all = median_us(20, || {
        tick += 1;
        for c in &app.model.cells {
            c.set(tick);
        }
        app.frame(&FrameInput::default());
    });
    println!(
        "{name:<9} nodes={:<6} idle {idle:>8.1} us   one row changed {one:>8.1} us   all rows changed {all:>9.1} us",
        s.nodes
    );
    (idle, one, all)
}

fn main() {
    let p = run::<Plain>("plain");
    let r = run::<Reactive>("reactive");
    println!(
        "speedup   idle {:.1}x   one row {:.1}x   all rows {:.2}x",
        p.0 / r.0,
        p.1 / r.1,
        p.2 / r.2
    );
}
