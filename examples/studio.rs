//! IRUI Studio: a realistic desktop developer tool showcasing the ergonomic
//! Rust API.
//!
//! Demonstrates `irui::app`, `TopBottomPanel`, resizable `SidePanel`,
//! `CentralPanel`, `SplitPane`, virtualized sortable/resizable 10,000-row
//! `Table`, auto-state `ScrollArea`, `Response::on_hover_text`, and
//! `TableResponse::row_context_menu`.
//!
//! ```text
//! cargo run --example studio                    # open a window
//! cargo run --no-default-features --example studio  # headless verification
//! cargo run --example studio -- --headless          # headless verification
//! cargo run --example studio -- --screenshots       # capture both themes
//! ```

use irui::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Severity {
    All,
    Healthy,
    Warning,
    Critical,
}

#[derive(Clone)]
struct Service {
    id: usize,
    name: String,
    latency_ms: u32,
    severity: Severity,
    notes: String,
}

impl Service {
    fn status_label(&self) -> &'static str {
        match self.severity {
            Severity::Healthy | Severity::All => "Healthy",
            Severity::Warning => "Warning",
            Severity::Critical => "Critical",
        }
    }
}

struct Studio {
    services: Vec<Service>,
    order: Vec<usize>,
    filter_text: String,
    severity: Severity,
    table: TableState,
    light: bool,
    status: String,
}

impl Default for Studio {
    fn default() -> Self {
        let services: Vec<Service> = (1..=10_000)
            .map(|id| {
                let severity = match id % 13 {
                    0 => Severity::Critical,
                    1..=3 => Severity::Warning,
                    _ => Severity::Healthy,
                };
                Service {
                    id,
                    name: format!("svc-{:05}", id),
                    latency_ms: 8 + ((id * 37) % 420) as u32,
                    severity,
                    notes: format!("Instance #{id} telemetry notes."),
                }
            })
            .collect();
        let order = (0..services.len()).collect();
        let mut table = TableState::new();
        table.select(Some(0));
        Self {
            services,
            order,
            filter_text: String::new(),
            severity: Severity::All,
            table,
            light: false,
            status: "Ready — right-click any row for actions".into(),
        }
    }
}

impl Studio {
    fn visible_indices(&self) -> Vec<usize> {
        let needle = self.filter_text.to_ascii_lowercase();
        self.order
            .iter()
            .copied()
            .filter(|&idx| {
                let s = &self.services[idx];
                (self.severity == Severity::All || s.severity == self.severity)
                    && (needle.is_empty() || s.name.contains(&needle))
            })
            .collect()
    }

    fn sort_by(&mut self, col: usize, order: SortOrder) {
        let services = &self.services;
        self.order.sort_unstable_by(|&a, &b| {
            let cmp = match col {
                0 => services[a].id.cmp(&services[b].id),
                1 => services[a].name.cmp(&services[b].name),
                2 => services[a].latency_ms.cmp(&services[b].latency_ms),
                _ => services[a].status_label().cmp(services[b].status_label()),
            };
            if order == SortOrder::Descending {
                cmp.reverse()
            } else {
                cmp
            }
        });
    }
}

fn view(studio: &mut Studio, ui: &mut Ui<'_, NoMsg>) {
    TopBottomPanel::top("studio-toolbar").show(ui, |ui| {
        ui.heading("IRUI Studio");
        ui.add(
            TextEdit::singleline(&mut studio.filter_text)
                .hint_text("Filter 10,000 services...")
                .style(Style::default().width(220.0)),
        );
        if ui
            .add(Button::new(if studio.light { "Dark" } else { "Light" }))
            .on_hover_text(ui, "Switch between light and dark theme")
            .clicked()
        {
            studio.light = !studio.light;
            ui.set_theme(if studio.light {
                Theme::light()
            } else {
                Theme::dark()
            });
        }
    });

    let visible = studio.visible_indices();

    ui.fill_row(|ui| {
        SidePanel::left("studio-nav")
            .default_width(190.0)
            .width_range(140.0..=320.0)
            .resizable(true)
            .show(ui, |ui| {
                ui.label("Severity Filter");
                ui.separator();
                ui.radio_value(&mut studio.severity, Severity::All, "All services");
                ui.radio_value(&mut studio.severity, Severity::Healthy, "Healthy");
                ui.radio_value(&mut studio.severity, Severity::Warning, "Warning");
                ui.radio_value(&mut studio.severity, Severity::Critical, "Critical");
                ui.separator();
                ui.label(format!(
                    "Showing {} / {}",
                    visible.len(),
                    studio.services.len()
                ));
            });

        CentralPanel::default().show(ui, |ui| {
            SplitPane::horizontal("studio-split")
                .default_ratio(0.68)
                .show_mut(
                    ui,
                    studio,
                    |studio, ui| {
                        let resp = Table::new("studio-services")
                            .columns([
                                Column::initial(72.0).header("ID").sortable(true),
                                Column::remainder().header("Service").sortable(true),
                                Column::initial(110.0).header("Latency (ms)").sortable(true),
                                Column::fixed(96.0).header("Status").sortable(true),
                            ])
                            .show(ui, &mut studio.table, visible.len(), |row_idx, row| {
                                let svc = &studio.services[visible[row_idx]];
                                row.cell(|ui| ui.label(svc.id.to_string()));
                                row.cell(|ui| ui.label(&svc.name));
                                row.cell(|ui| ui.label(format!("{} ms", svc.latency_ms)));
                                row.cell(|ui| ui.label(svc.status_label()));
                            });

                        if let Some((col, ord)) = resp.sort_changed {
                            studio.sort_by(col, ord);
                            studio.status = format!("Sorted column {col} ({ord:?})");
                        }

                        resp.row_context_menu(ui, |row_idx, ui| {
                            if let Some(&svc_idx) = visible.get(row_idx) {
                                if ui.menu_item("Mark Healthy") {
                                    studio.services[svc_idx].severity = Severity::Healthy;
                                    studio.status =
                                        format!("Marked {} Healthy", studio.services[svc_idx].name);
                                }
                                if ui.menu_item("Escalate to Critical") {
                                    studio.services[svc_idx].severity = Severity::Critical;
                                    studio.status = format!(
                                        "Escalated {} to Critical",
                                        studio.services[svc_idx].name
                                    );
                                }
                            }
                        });
                    },
                    |studio, ui| {
                        ScrollArea::vertical().show(ui, |ui| {
                            ui.heading("Inspector");
                            ui.separator();
                            if let Some(&svc_idx) =
                                studio.table.selected().and_then(|r| visible.get(r))
                            {
                                let svc = &mut studio.services[svc_idx];
                                ui.label(format!("Service: {}", svc.name));
                                ui.label(format!("Status: {}", svc.status_label()));
                                ui.label(format!("Latency: {} ms", svc.latency_ms));
                                ui.add_space(6.0);
                                ui.label("Operator notes:");
                                ui.add(
                                    TextEdit::multiline(&mut svc.notes)
                                        .style(Style::default().height(90.0)),
                                );
                            } else {
                                ui.label("Select a service row to inspect details.");
                            }
                        });
                    },
                );
        });
    });

    TopBottomPanel::bottom("studio-status")
        .exact_height(28.0)
        .show(ui, |ui| {
            ui.label(&studio.status);
        });
}

fn build_app() -> ImmediateApplication<Studio, fn(&mut Studio, &mut Ui<'_, NoMsg>)> {
    irui::app(
        Studio::default(),
        view as fn(&mut Studio, &mut Ui<'_, NoMsg>),
    )
    .title("IRUI Studio")
    .window_size((1024.0, 640.0))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let screenshots = std::env::args().any(|arg| arg == "--screenshots");
    #[cfg(feature = "window")]
    if !screenshots && !std::env::args().any(|arg| arg == "--headless") {
        return build_app().run();
    }

    let mut h = build_app().into_harness();
    if screenshots {
        std::fs::create_dir_all("target")?;
        #[cfg(feature = "shaped-text")]
        h.app
            .set_text_system(std::rc::Rc::new(irui::CosmicTextSystem::new()));
        h.app.set_scale_factor(2.0);
    }
    h.frame(&FrameInput::default());

    // Verify sorting, row actions, and the idle skip gate.
    assert!(h.click_text("Latency (ms)"));
    assert_eq!(
        h.app.model.state().table.sort(),
        Some((2, SortOrder::Ascending))
    );
    let first_svc = h
        .texts()
        .into_iter()
        .find(|t| t.starts_with("svc-"))
        .expect("visible service row");
    assert!(h.right_click_text(&first_svc));
    assert!(h.texts().iter().any(|t| t == "Mark Healthy"));
    if screenshots {
        h.app.write_ppm("target/studio-dark.ppm")?;
    }
    assert!(h.click_text("Mark Healthy"));
    h.frame(&FrameInput::default());
    let idle = h.frame(&FrameInput::default());
    assert!(
        idle.skipped,
        "studio must hit zero-idle skip gate when idle"
    );
    if screenshots {
        assert!(h.click_text("Light"));
        h.frame(&FrameInput::default());
        assert!(!h.app.theme().is_dark());
        h.app.write_ppm("target/studio-light.ppm")?;
    }
    println!(
        "IRUI Studio headless check passed: {} services, status={:?}, idle_skipped={}",
        h.app.model.state().services.len(),
        h.app.model.state().status,
        idle.skipped
    );
    Ok(())
}
