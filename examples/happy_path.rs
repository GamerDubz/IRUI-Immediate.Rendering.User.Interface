//! Happy path (P1.6): the minimal windowed app — `irui::run` only.
//! Run: cargo run --release --features window,softbuffer --example happy_path

#[cfg(feature = "window")]
fn main() {
    use irui::*;

    #[derive(Clone)]
    enum Msg {
        Inc,
        Dec,
    }
    struct Model {
        count: i32,
    }
    struct Counter;

    impl Program for Counter {
        type Model = Model;
        type Msg = Msg;
        fn update(m: &mut Model, msg: Msg) {
            match msg {
                Msg::Inc => m.count += 1,
                Msg::Dec => m.count -= 1,
            }
        }
        fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
            ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
                ui.label(&format!("count: {}", m.count));
                ui.row(Style::default().gap(8.0), |ui| {
                    ui.button_msg("-", Msg::Dec);
                    ui.button_msg("+", Msg::Inc);
                });
                ui.progress(m.count as f64 / 10.0, Style::default().width(200.0));
            });
        }
    }

    irui::run::<Counter>(Model { count: 0 }, "Counter", Size::new(320.0, 180.0)).unwrap();
}

#[cfg(not(feature = "window"))]
fn main() {
    eprintln!("happy_path needs the window feature: cargo run --features window,softbuffer --example happy_path");
    std::process::exit(2);
}
