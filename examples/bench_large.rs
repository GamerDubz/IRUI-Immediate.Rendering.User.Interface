//! Large-tree ceiling measurement (10,000 flat labels). Run: cargo run --release --example bench_large
use irui::*;
mod bench_support;
use bench_support::{configure_text, measure};

struct LargeApp;
impl Program for LargeApp {
    type Model = Signal<u64>;
    type Msg = ();
    fn update(_: &mut Signal<u64>, _: ()) -> Task<Self::Msg> {
        Task::none()
    }
    fn view(tick: &mut Signal<u64>, ui: &mut Ui<'_, ()>) {
        let t = tick.get();
        ui.column(Style::default().grow(1.0), |ui| {
            ui.label(format!("tick {t}"));
            for i in 0..10_000 {
                ui.label(format!("row {i}"));
            }
        });
    }
}

fn main() {
    let mut app = App::<LargeApp>::new(Signal::new(0), Size::new(600.0, 4000.0));
    configure_text(&mut app);
    let s = app.frame(&FrameInput::default());
    println!("tree: {} nodes, damage_area={:.0}", s.nodes, s.damage_area);
    measure("idle (skipped view+hash)", 3, 200, || {
        app.frame(&FrameInput::default());
    });
    let mut tick = 0u64;
    measure("tick (full layout+paint)", 3, 50, || {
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
