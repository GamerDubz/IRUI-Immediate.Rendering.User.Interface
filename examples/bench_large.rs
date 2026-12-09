//! Large-tree ceiling measurement (10,000 flat labels). Run: cargo run --release --example bench_large
use irui::*;
use std::time::Instant;

struct LargeApp;
impl Program for LargeApp {
    type Model = Signal<u64>;
    type Msg = ();
    fn update(_: &mut Signal<u64>, _: ()) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(tick: &mut Signal<u64>, ui: &mut Ui<'_, ()>) {
        let t = tick.get();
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
    println!(
        "{name:<28} {:>10.1} us/frame ({iters} frames)",
        t0.elapsed().as_secs_f64() * 1e6 / iters as f64
    );
}

fn main() {
    let mut app = App::<LargeApp>::new(Signal::new(0), Size::new(600.0, 4000.0));
    let s = app.frame(&FrameInput::default());
    println!("tree: {} nodes, damage_area={:.0}", s.nodes, s.damage_area);
    timeit("idle (skipped view+hash)", 200, || {
        app.frame(&FrameInput::default());
    });
    let mut tick = 0u64;
    timeit("tick (full layout+paint)", 50, || {
        tick += 1;
        app.model.set(tick);
        app.frame(&FrameInput::default());
    });
    println!(
        "layout cache hits={} misses={}",
        app.layout_cache().hits,
        app.layout_cache().misses
    );
}
