mod trial;

use eframe::egui;
use trial::Trial;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 700.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    let mut trial = Trial::new();
    eframe::run_ui_native("GPU comparison (egui)", options, move |ui, frame| {
        if trial.frame == 0 {
            let info = frame
                .wgpu_render_state()
                .expect("wgpu render state")
                .adapter
                .get_info();
            println!("adapter={} backend={:?}", info.name, info.backend);
        }
        trial.record_frame();
        let [red, green, blue] = trial.background();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(egui::Color32::from_rgb(red, green, blue)))
            .show(ui, |ui| {
                if trial.table {
                    egui::Grid::new("table")
                        .min_col_width(160.0)
                        .spacing([0.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Service");
                            ui.label("Status");
                            ui.end_row();
                            for row in trial.visible_rows() {
                                ui.label(format!("Service {row:05}"));
                                ui.label("Ready");
                                ui.end_row();
                            }
                        });
                    return;
                }
                ui.label(format!("Frame {}", trial.frame));
                egui::Grid::new("rows").spacing([6.0, 6.0]).show(ui, |ui| {
                    for row in 0..60 {
                        ui.horizontal(|ui| {
                            ui.label(format!("Service {row:02}"));
                            let _ = ui.button("Details");
                        });
                        if row % 4 == 3 {
                            ui.end_row();
                        }
                    }
                });
            });
        ui.ctx().request_repaint();
    })
}
