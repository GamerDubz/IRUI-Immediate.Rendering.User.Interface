//! Idiomatic fast-path benchmark: same 60-row dashboard using `ui.label_fmt`
//! (zero per-label String allocations) plus a 10,000-row virtualized list
//! (`ui.virtual_list` + `ui.label_fmt`) to compare against `bench` / `bench_large`.
//! Run: cargo run --release --example bench_fast
use irui::*;
use std::time::Instant;

struct DashModel {
    tick: Signal<u64>,
    churn: bool,
}
struct DashFastApp;
impl Program for DashFastApp {
    type Model = DashModel;
    type Msg = NoMsg;
    fn update(_: &mut DashModel, _: NoMsg) {}
    fn view(m: &mut DashModel, ui: &mut Ui<'_, NoMsg>) {
        let t = m.tick.get();
        ui.column(
            Style::default()
                .bg(Color::from_hex(0x16161e))
                .padding_all(10.0)
                .gap(4.0)
                .grow(1.0),
            |ui| {
                ui.label_fmt(format_args!("frame tick {t}"));
                for i in 0..60 {
                    ui.row(Style::default().gap(6.0), |ui| {
                        if m.churn {
                            ui.label_fmt(format_args!("row {i} value {}", t * 1000 + i as u64));
                        } else {
                            ui.label_fmt(format_args!("row {i}"));
                        }
                        ui.button("open");
                        ui.label("ready");
                        ui.spacer(Style::default().grow(1.0));
                    });
                }
            },
        );
    }
}

struct VirtModel {
    tick: Signal<u64>,
}
struct Virt10kApp;
impl Program for Virt10kApp {
    type Model = VirtModel;
    type Msg = NoMsg;
    fn update(_: &mut VirtModel, _: NoMsg) {}
    fn view(m: &mut VirtModel, ui: &mut Ui<'_, NoMsg>) {
        let t = m.tick.get();
        ui.column(Style::default().grow(1.0), |ui| {
            ui.label_fmt(format_args!("tick {t}"));
            ui.virtual_list(10_000, 17.5, 0.0, 700.0, |ui, i| {
                ui.label_fmt(format_args!("row {i}"));
            });
        });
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
        "{name:<40} {:>9.2} us/frame  ({iters} frames)",
        el.as_secs_f64() * 1e6 / iters as f64,
    );
}

fn main() {
    let mut app = App::<DashFastApp>::new(
        DashModel {
            tick: Signal::new(0),
            churn: false,
        },
        Size::new(900.0, 700.0),
    );
    app.frame(&FrameInput::default());
    timeit("dash (label_fmt) idle", 2000, || {
        app.frame(&FrameInput::default());
    });
    let mut tick = 0u64;
    timeit("dash (label_fmt) signal tick", 2000, || {
        tick += 1;
        app.model.tick.set(tick);
        app.frame(&FrameInput::default());
    });
    app.model.churn = true;
    timeit("dash (label_fmt) structural churn", 500, || {
        tick += 1;
        app.model.tick.set(tick);
        app.frame(&FrameInput::default());
    });

    let mut vapp = App::<Virt10kApp>::new(
        VirtModel {
            tick: Signal::new(0),
        },
        Size::new(600.0, 700.0),
    );
    let s = vapp.frame(&FrameInput::default());
    println!("virtual 10k rows: {} live nodes", s.nodes);
    timeit("10k rows (virtual_list+label_fmt) idle", 2000, || {
        vapp.frame(&FrameInput::default());
    });
    timeit("10k rows (virtual_list+label_fmt) tick", 2000, || {
        tick += 1;
        vapp.model.tick.set(tick);
        vapp.frame(&FrameInput::default());
    });
}
