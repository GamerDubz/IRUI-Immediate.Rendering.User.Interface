//! Headless frame-cost benchmark. Three regimes on a ~250-node tree:
//! idle (identical view -> skipped), signal tick (small damaged repaint),
//! and structural change every frame (new text everywhere).
//! Run: cargo run --release --example bench
use fusion_ui::*;
use std::time::Instant;

struct Model {
    tick: Signal<u64>,
    churn: bool,
}
#[derive(Clone)]
enum Msg {
    #[allow(dead_code)]
    None,
}
struct BenchApp;
impl Program for BenchApp {
    type Model = Model;
    type Msg = Msg;
    fn update(_m: &mut Model, _msg: Msg) {}
    fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
        let t = m.tick.get();
        ui.column(
            Style::default()
                .bg(Color::from_hex(0x16161e))
                .padding_all(10.0)
                .gap(4.0)
                .grow(1.0),
            |ui| {
                ui.label(&format!("frame tick {t}"));
                for i in 0..60 {
                    let label = if m.churn {
                        format!("row {i} value {}", t * 1000 + i as u64)
                    } else {
                        format!("row {i}")
                    };
                    ui.row(Style::default().gap(6.0), |ui| {
                        ui.label(&label);
                        ui.button("open");
                        ui.label("ready");
                        ui.spacer(Style::default().grow(1.0));
                    });
                }
            },
        );
    }
}

fn timeit<F: FnMut()>(name: &str, iters: u32, mut f: F) {
    for _ in 0..20 {
        f(); // warm caches/arenas
    }
    let t0 = Instant::now();
    for _ in 0..iters {
        f();
    }
    let el = t0.elapsed();
    println!(
        "{name:<38} {:>10.1} us/frame  ({} frames in {:.2}s)",
        el.as_secs_f64() * 1e6 / iters as f64,
        iters,
        el.as_secs_f64()
    );
}

fn main() {
    let mut app = App::<BenchApp>::new(
        Model {
            tick: Signal::new(0),
            churn: false,
        },
        Size::new(900.0, 700.0),
    );
    let s = app.frame(&FrameInput::default());
    println!(
        "tree: {} nodes, {} scene items, {} batches (viewport 900x700)",
        s.nodes, s.items, s.batches
    );

    // 1) Idle: view re-runs + hashes, everything else skipped.
    let mut skipped = 0u32;
    timeit("idle frame (skipped)", 2000, || {
        if app.frame(&FrameInput::default()).skipped {
            skipped += 1;
        }
    });
    println!("  -> skipped {} / 2000", skipped);

    // 2) Signal tick: one label changes per frame -> local damage repaint.
    let mut tick = 0u64;
    timeit("signal tick (local damage)", 2000, || {
        tick += 1;
        app.model.tick.set(tick);
        app.frame(&FrameInput::default());
    });

    // 3) Churn: every row label re-interns + remeasures each frame (worst case).
    app.model.churn = true;
    timeit("structural churn (worst case)", 500, || {
        tick += 1;
        app.model.tick.set(tick);
        app.frame(&FrameInput::default());
    });

    println!(
        "layout cache: hits={} misses={} (hit rate {:.1}%)",
        app.layout_cache().hits,
        app.layout_cache().misses,
        100.0 * app.layout_cache().hits as f64
            / (app.layout_cache().hits + app.layout_cache().misses).max(1) as f64
    );
    println!(
        "text cache:   hits={} misses={} (hit rate {:.1}%)",
        app.text_cache().hits,
        app.text_cache().misses,
        100.0 * app.text_cache().hits as f64
            / (app.text_cache().hits + app.text_cache().misses).max(1) as f64
    );
    println!(
        "interned strings (bounded by distinct texts): {}",
        app.interner().len()
    );
    println!("accumulated stats: {:?}", app.stats);
}
