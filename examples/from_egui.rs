//! egui's `hello_world` example, ported to IRUI line for line.
//! See docs/migrating/from-egui.md for the side-by-side walkthrough.
//!
//! Headless (clicks "Increment" and prints the result):
//!   cargo run --example from_egui
//! In a window:
//!   cargo run --features window --example from_egui -- --window
use irui::prelude::*;

// egui: `struct MyApp { name: String, age: u32 }` + `impl Default`. Unchanged.
struct MyApp {
    name: String,
    age: u32,
}

impl Default for MyApp {
    fn default() -> Self {
        Self {
            name: "Arthur".to_owned(),
            age: 42,
        }
    }
}

// egui: `impl eframe::App for MyApp { fn ui(&mut self, ui: &mut egui::Ui, _frame) { .. } }`
impl ImmediateApp for MyApp {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
        // egui: `egui::CentralPanel::default().show(ui, |ui| { .. })`
        ui.column(Style::default().padding_all(8.0).gap(8.0).grow(1.0), |ui| {
            ui.heading("My egui Application");
            ui.horizontal(|ui| {
                ui.label("Your name: ");
                ui.text_edit_singleline(&mut self.name);
            });
            ui.add(
                Slider::new(&mut self.age, 0..=120)
                    .text("age")
                    .style(Style::default().width(160.0)),
            );
            if ui.add(Button::new("Increment")).clicked() {
                self.age += 1;
            }
            ui.label(&format!("Hello '{}', age {}", self.name, self.age));
        });
    }
}

fn main() {
    let size = Size::new(320.0, 240.0);

    #[cfg(feature = "window")]
    if std::env::args().any(|a| a == "--window") {
        // egui: `eframe::run_native("My egui App", options, Box::new(|_cc| Ok(Box::<MyApp>::default())))`
        irui::run::<Immediate<MyApp>>(MyApp::default(), "My egui App", size).unwrap();
        return;
    }

    let mut h = TestHarness::<Immediate<MyApp>>::new(MyApp::default(), size);
    h.click_text("Increment");
    h.frame(&FrameInput::default());
    let line = h
        .texts()
        .into_iter()
        .find(|t| t.starts_with("Hello"))
        .unwrap();
    println!("{line}");
    assert_eq!(line, "Hello 'Arthur', age 43");
}
