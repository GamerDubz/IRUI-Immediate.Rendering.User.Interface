//! Fast-path benchmark using `label_fmt` and `virtual_list`. Run: cargo run --release --example bench_fast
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
    fn update(_: &mut DashModel, _: NoMsg) -> Command<Self::Msg> {
        Command::none()
    }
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

struct Virt10kApp;
impl Program for Virt10kApp {
    type Model = Signal<u64>;
    type Msg = NoMsg;
    fn update(_: &mut Signal<u64>, _: NoMsg) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(tick: &mut Signal<u64>, ui: &mut Ui<'_, NoMsg>) {
        let t = tick.get();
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
    println!(
        "{name:<40} {:>9.2} us/frame  ({iters} frames)",
        t0.elapsed().as_secs_f64() * 1e6 / iters as f64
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

    let mut vapp = App::<Virt10kApp>::new(Signal::new(0), Size::new(600.0, 700.0));
    println!(
        "virtual 10k rows: {} live nodes",
        vapp.frame(&FrameInput::default()).nodes
    );
    timeit("10k rows (virtual_list+label_fmt) idle", 2000, || {
        vapp.frame(&FrameInput::default());
    });
    timeit("10k rows (virtual_list+label_fmt) tick", 2000, || {
        tick += 1;
        vapp.model.set(tick);
        vapp.frame(&FrameInput::default());
    });
}
