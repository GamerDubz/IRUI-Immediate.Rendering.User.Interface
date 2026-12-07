//! Terminal counter (P2.2): the Elm loop over crossterm + ANSI cells.
//! Run in a real terminal: cargo run --release --features tui --example tui_counter
//! (Esc/Ctrl-C quits. Not run headlessly in CI; the runner's event
//! mapping is unit-tested in irui-backend-tui.)

#[cfg(feature = "tui")]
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

    irui::run_tui::<Counter>(Model { count: 0 }).unwrap();
}

#[cfg(not(feature = "tui"))]
fn main() {
    eprintln!("tui_counter needs the tui feature: cargo run --features tui --example tui_counter");
    std::process::exit(2);
}
