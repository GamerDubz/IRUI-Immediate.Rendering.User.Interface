//! Zero-GPU window via softbuffer. Run: cargo run --features window,softbuffer --example windowed_cpu
#[cfg(all(feature = "window", feature = "softbuffer"))]
fn main() {
    use irui::*;
    #[derive(Clone)]
    enum Msg {
        Inc,
        Dec,
    }
    struct CounterApp;
    impl Program for CounterApp {
        type Model = i32;
        type Msg = Msg;
        fn update(m: &mut i32, msg: Msg) -> Task<Self::Msg> {
            match msg {
                Msg::Inc => *m += 1,
                Msg::Dec => *m -= 1,
            }
            Task::none()
        }
        fn view(m: &mut i32, ui: &mut Ui<'_, Msg>) {
            ui.window("CPU window", Style::default().grow(1.0), |ui| {
                ui.label(&format!("count: {m}"));
                ui.row(Style::default().gap(8.0), |ui| {
                    ui.add(Button::new("-").on_press(Msg::Dec));
                    ui.add(Button::new("+").on_press(Msg::Inc));
                });
                ui.label("softbuffer · no GPU · Esc closes");
            });
        }
    }
    run_windowed_cpu::<CounterApp>(0, "IRUI — CPU window (softbuffer)", Size::new(460.0, 280.0))
        .expect("cpu windowed");
}

#[cfg(not(all(feature = "window", feature = "softbuffer")))]
fn main() {
    eprintln!("windowed_cpu needs --features window,softbuffer");
    std::process::exit(2);
}
