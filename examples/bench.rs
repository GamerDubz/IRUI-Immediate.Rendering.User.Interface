//! Headless frame-cost benchmark (~250-node tree). Run: cargo run --release --example bench
use irui::*;
use std::time::Instant;

struct Model {
    tick: Signal<u64>,
    churn: bool,
}
struct BenchApp;
impl Program for BenchApp {
    type Model = Model;
    type Msg = ();
    fn update(_: &mut Model, _: ()) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(m: &mut Model, ui: &mut Ui<'_, ()>) {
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
                    let lbl = if m.churn {
                        format!("row {i} value {}", t * 1000 + i as u64)
                    } else {
                        format!("row {i}")
                    };
                    ui.row(Style::default().gap(6.0), |ui| {
                        ui.label(&lbl);
                        ui.button("open");
                        ui.label("ready");
                        ui.spacer(Style::default().grow(1.0));
                    });
                }
            },
        );
    }
}

fn timeit(name: &str, iters: u32, mut f: impl FnMut()) {
    for _ in 0..20 {
        f();
    }
    let t0 = Instant::now();
    for _ in 0..iters {
        f();
    }
    let el = t0.elapsed();
    println!(
        "{name:<38} {:>10.1} us/frame  ({iters} frames in {:.2}s)",
        el.as_secs_f64() * 1e6 / iters as f64,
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
        "tree: {} nodes, {} items, {} batches",
        s.nodes, s.items, s.batches
    );
    let (mut skipped, mut tick) = (0u32, 0u64);
    timeit("idle frame (skipped)", 2000, || {
        if app.frame(&FrameInput::default()).skipped {
            skipped += 1;
        }
    });
    println!("  -> skipped {skipped} / 2000");
    timeit("signal tick (local damage)", 2000, || {
        tick += 1;
        app.model.tick.set(tick);
        app.frame(&FrameInput::default());
    });
    app.model.churn = true;
    timeit("structural churn (worst case)", 500, || {
        tick += 1;
        app.model.tick.set(tick);
        app.frame(&FrameInput::default());
    });
    println!(
        "layout={}/{} text={}/{} interned={} stats={:?}",
        app.layout_cache().hits,
        app.layout_cache().misses,
        app.text_cache().hits,
        app.text_cache().misses,
        app.interner().len(),
        app.stats
    );
}
