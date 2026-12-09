//! The README quickstart: a real window with a clickable button.
//! Run: cargo run --example quickstart
#[cfg(feature = "window")]
use irui::*;

#[cfg(feature = "window")]
struct Counter {
    count: i32,
}

#[cfg(feature = "window")]
impl ImmediateApp for Counter {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
        ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
            ui.label(&format!("Clicked {} times", self.count));
            if ui.button("Click me") {
                self.count += 1;
            }
        });
    }
}

#[cfg(feature = "window")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    run::<Immediate<Counter>>(Counter { count: 0 }, "Counter", Size::new(320.0, 160.0))
}

#[cfg(not(feature = "window"))]
fn main() {
    eprintln!("quickstart needs the default `window` feature");
    std::process::exit(2);
}
