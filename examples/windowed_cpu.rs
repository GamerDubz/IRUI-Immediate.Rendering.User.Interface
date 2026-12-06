//! Zero-GPU window: same app as `windowed`, blitted via softbuffer.
//! Run: cargo run --release --features window,softbuffer --example windowed_cpu
#[cfg(all(feature = "window", feature = "softbuffer"))]
fn main() {
    use fusion_ui::*;

    struct Model {
        count: i32,
    }
    #[derive(Clone)]
    enum Msg {
        Inc,
        Dec,
    }
    struct CounterApp;
    impl Program for CounterApp {
        type Model = Model;
        type Msg = Msg;
        fn update(m: &mut Model, msg: Msg) {
            match msg {
                Msg::Inc => m.count += 1,
                Msg::Dec => m.count -= 1,
            }
        }
        fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
            ui.window("CPU window", Style::default().grow(1.0), |ui| {
                ui.label(&format!("count: {}", m.count));
                ui.row(Style::default().gap(8.0), |ui| {
                    ui.button_msg("-", Msg::Dec);
                    ui.button_msg("+", Msg::Inc);
                });
                ui.label("softbuffer · no GPU · Esc closes");
            });
        }
    }

    run_windowed_cpu::<CounterApp>(
        Model { count: 0 },
        "Fusion UI — CPU window (softbuffer)",
        Size::new(460.0, 280.0),
    )
    .expect("cpu windowed run");
}

#[cfg(not(all(feature = "window", feature = "softbuffer")))]
fn main() {
    eprintln!("windowed_cpu needs: --features window,softbuffer");
    std::process::exit(2);
}
