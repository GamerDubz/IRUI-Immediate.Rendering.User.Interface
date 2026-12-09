//! Terminal counter over crossterm + ANSI cells. Run: cargo run --features tui --example tui_counter
#[cfg(feature = "tui")]
fn main() {
    use irui::*;
    #[derive(Clone)]
    enum Msg {
        Inc,
        Dec,
    }
    struct Counter;
    impl Program for Counter {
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
            ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
                ui.label(&format!("count: {m}"));
                ui.row(Style::default().gap(8.0), |ui| {
                    ui.add(Button::new("-").on_press(Msg::Dec));
                    ui.add(Button::new("+").on_press(Msg::Inc));
                });
                ui.progress(*m as f64 / 10.0, Style::default().width(200.0));
            });
        }
    }
    irui::run_tui::<Counter>(0).unwrap();
}

#[cfg(not(feature = "tui"))]
fn main() {
    eprintln!("tui_counter needs --features tui");
    std::process::exit(2);
}
