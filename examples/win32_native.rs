//! The quickstart counter on real Win32 controls (Windows only).
//! Run: cargo run --features win32 --example win32_native
#[cfg(target_os = "windows")]
use irui::*;

#[cfg(target_os = "windows")]
struct Form {
    count: i32,
    name: String,
    volume: f64,
}

#[cfg(target_os = "windows")]
impl ImmediateApp for Form {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
        ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
            ui.label(&format!("Clicked {} times", self.count));
            if ui.button("Click me") {
                self.count += 1;
            }
            ui.text_input(&mut self.name, "Your name", Style::default().width(200.0));
            let greeting = if self.name.is_empty() {
                "Hello!".to_owned()
            } else {
                format!("Hello, {}!", self.name)
            };
            ui.label(&greeting);
            let (changed, v) = ui.slider(self.volume, Style::default().width(200.0).height(24.0));
            if changed {
                self.volume = v;
            }
            ui.progress(self.volume, Style::default().width(200.0).height(16.0));
        });
    }
}

#[cfg(target_os = "windows")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let form = Form {
        count: 0,
        name: String::new(),
        volume: 0.5,
    };
    run_native::<Immediate<Form>>(form, "IRUI on Win32", Size::new(320.0, 260.0))?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("win32_native runs on Windows; try `cargo run --example quickstart`");
    std::process::exit(2);
}
