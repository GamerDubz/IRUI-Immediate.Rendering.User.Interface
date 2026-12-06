//! Large-tree ceiling measurement (Blit persistent-arena question):
//! a flat column of 10,000 labels (no virtualization) — what do idle
//! (hash-only) and tick (full layout + damage paint) frames cost?
//! Run: cargo run --release --example bench_large
use fusion_ui::*;
use std::time::Instant;

struct Model {
    tick: Signal<u64>,
}
#[derive(Clone)]
#[allow(dead_code)]
enum Msg {
    None,
}
struct LargeApp;
impl Program for LargeApp {
    type Model = Model;
    type Msg = Msg;
    fn update(_m: &mut Model, _msg: Msg) {}
    fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
        let t = m.tick.get();
        ui.column(Style::default().grow(1.0), |ui| {
            ui.label(&format!("tick {t}"));
            for i in 0..10_000 {
                ui.label(&format!("row {i}"));
            }
        });
    }
}

fn timeit(name: &str, iters: u32, mut f: impl FnMut()) {
    for _ in 0..3 {
        f();
    }
    let t0 = Instant::now();
    for _ in 0..iters {
        f();
    }
    let el = t0.elapsed();
    println!(
        "{name:<28} {:>10.1} us/frame ({} frames)",
        el.as_secs_f64() * 1e6 / iters as f64,
        iters
    );
}

fn main() {
    let mut app = App::<LargeApp>::new(
        Model {
            tick: Signal::new(0),
        },
        Size::new(600.0, 4000.0),
    );
    let s = app.frame(&FrameInput::default());
    println!(
        "tree: {} nodes (10k labels), first frame damage_area={:.0}",
        s.nodes, s.damage_area
    );
    timeit("idle (skipped view+hash)", 200, || {
        app.frame(&FrameInput::default());
    });
    let mut tick = 0u64;
    timeit("tick (full layout+paint)", 50, || {
        tick += 1;
        app.model.tick.set(tick);
        app.frame(&FrameInput::default());
    });
    println!(
        "layout cache hits={} misses={}",
        app.layout_cache().hits,
        app.layout_cache().misses
    );
}
