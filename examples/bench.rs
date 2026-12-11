//! Headless frame-cost benchmark (~250-node tree). Run: cargo run --release --example bench
use irui::*;
use std::time::Instant;
mod bench_support;
use bench_support::{configure_text, measure, report};

struct Model {
    tick: Signal<u64>,
    churn: bool,
}
type BenchApp = Immediate<Model>;
impl ImmediateApp for Model {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
        let t = self.tick.get();
        ui.column(
            Style::default()
                .bg(Color::from_hex(0x16161e))
                .padding_all(10.0)
                .gap(4.0)
                .grow(1.0),
            |ui| {
                ui.label(format!("frame tick {t}"));
                for i in 0..60 {
                    let lbl = if self.churn {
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

const WARMUP_FRAMES: usize = 20;
const IDLE_FRAMES: usize = 2_000;

fn main() {
    let start = Instant::now();
    let mut app = App::<BenchApp>::new(
        Model {
            tick: Signal::new(0),
            churn: false,
        },
        Size::new(900.0, 700.0),
    );
    configure_text(&mut app);
    let s = app.frame(&FrameInput::default());
    assert!(s.damage_area > 0.0);
    report(
        "first CPU paint including app setup",
        vec![start.elapsed().as_secs_f64() * 1e6],
    );
    println!(
        "tree: {} nodes, {} items, {} batches",
        s.nodes, s.items, s.batches
    );
    let (mut skipped, mut tick) = (0usize, 0u64);
    measure("idle frame (skipped)", WARMUP_FRAMES, IDLE_FRAMES, || {
        if app.frame(&FrameInput::default()).skipped {
            skipped += 1;
        }
    });
    let idle_attempts = IDLE_FRAMES + WARMUP_FRAMES;
    assert_eq!(skipped, idle_attempts);
    println!("  -> skipped {skipped} / {idle_attempts} (including warm-up)");
    measure("signal tick (local damage)", WARMUP_FRAMES, 2000, || {
        tick += 1;
        app.model.tick.set(tick);
        app.frame(&FrameInput::default());
    });
    measure(
        "signal tick (forced full repaint)",
        WARMUP_FRAMES,
        500,
        || {
            tick += 1;
            app.model.tick.set(tick);
            app.request_repaint(ROOT_ID);
            let frame = app.frame(&FrameInput::default());
            assert!(frame.damage_area >= 900.0 * 700.0);
        },
    );
    app.model.churn = true;
    measure("structural churn", WARMUP_FRAMES, 500, || {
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
