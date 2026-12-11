//! Headless `Table` scrolling with the same visible workload at three dataset sizes.
//! Run: cargo run --locked --release --no-default-features --example bench_table

use irui::prelude::*;
use std::time::Instant;
#[allow(dead_code)]
mod bench_support;
use bench_support::{configure_text, report};

const WARMUP_FRAMES: usize = 48;
const SAMPLED_FRAMES: usize = 480;

struct State {
    table: TableState,
    labels: Vec<String>,
    rows_built: usize,
}

fn view(state: &mut State, ui: &mut Ui<'_, NoMsg>) {
    state.rows_built = 0;
    CentralPanel::default().show(ui, |ui| {
        Table::new("benchmark")
            .columns([
                Column::fixed(105.0).header("Service"),
                Column::remainder().header("Status"),
            ])
            .show(ui, &mut state.table, state.labels.len(), |idx, row| {
                state.rows_built += 1;
                row.cell(|ui| ui.label(&state.labels[idx]));
                row.cell(|ui| ui.label("Ready"));
            });
    });
}

fn main() {
    for dataset_rows in [1_000, 10_000, 100_000] {
        let mut app = irui::app(
            State {
                table: TableState::new(),
                labels: (0..dataset_rows).map(|id| format!("svc-{id:05}")).collect(),
                rows_built: 0,
            },
            view,
        )
        .window_size((640.0, 420.0))
        .into_app();
        configure_text(&mut app);
        let mut samples = Vec::with_capacity(SAMPLED_FRAMES);
        let mut peak_rows = 0;
        for frame in 0..WARMUP_FRAMES + SAMPLED_FRAMES {
            let target_row = 32 + (frame % 48) * 17;
            app.model.state_mut().table.scroll_to_row(target_row);
            let start = Instant::now();
            let stats = app.frame(&FrameInput::default());
            let elapsed_us = start.elapsed().as_secs_f64() * 1e6;
            if frame >= WARMUP_FRAMES {
                let state = app.model.state();
                let first = state.table.first_visible_row();
                assert!(!stats.skipped);
                assert!((first..first + state.rows_built).contains(&target_row));
                assert!(state.rows_built <= 16);
                peak_rows = peak_rows.max(state.rows_built);
                samples.push(elapsed_us);
            }
        }
        report(&format!("{dataset_rows} logical rows"), samples);
        println!("rows={dataset_rows} peak_rows={peak_rows}");
    }
}
