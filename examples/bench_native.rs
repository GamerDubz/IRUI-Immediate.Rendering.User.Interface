//! Timer-driven start-to-start frame cadence through the native winit runner.
//! Use `-- --cpu --large` with the `softbuffer` feature for large CPU redraws.
#[allow(dead_code)]
mod bench_support;

use irui::*;
use std::time::{Duration, Instant};

const WARMUP: usize = 300;
const SAMPLES: usize = 600;

struct Model {
    large: bool,
    tick: u64,
    last_tick: u64,
    last_view: Instant,
    frames: usize,
    intervals: Vec<f64>,
}

struct Benchmark;

impl Program for Benchmark {
    type Model = Model;
    type Msg = ();

    fn update(model: &mut Model, _: ()) -> Task<()> {
        model.tick += 1;
        Task::none()
    }

    fn subscription(_: &Model) -> Subscription<()> {
        Subscription::every(Duration::from_millis(1), ())
    }

    fn view(model: &mut Model, ui: &mut Ui<'_, ()>) {
        if model.tick != model.last_tick {
            let now = Instant::now();
            if model.frames >= WARMUP {
                model
                    .intervals
                    .push((now - model.last_view).as_secs_f64() * 1e6);
                if model.intervals.len() == SAMPLES {
                    let name = if model.large {
                        "native large redraw cadence"
                    } else {
                        "native small update cadence"
                    };
                    bench_support::report(name, std::mem::take(&mut model.intervals));
                    std::process::exit(0);
                }
            }
            model.frames += 1;
            model.last_view = now;
            model.last_tick = model.tick;
        }
        let bg = if model.large && !model.frames.is_multiple_of(2) {
            Color::rgb(58, 42, 42)
        } else {
            Color::rgb(26, 34, 48)
        };
        ui.root_style(Style::default().bg(bg));
        ui.label(format!("Frame {}", model.tick));
        ui.grid(4, Style::default().gap(6.0), |ui| {
            for row in 0..60 {
                ui.row(Style::default().gap(5.0), |ui| {
                    ui.label(format!("Service {row:02}"));
                    ui.button("Details");
                });
            }
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let model = Model {
        large: std::env::args().any(|arg| arg == "--large"),
        tick: 0,
        last_tick: 0,
        last_view: Instant::now(),
        frames: 0,
        intervals: Vec::with_capacity(SAMPLES),
    };
    let size = Size::new(900.0, 700.0);
    if std::env::args().any(|arg| arg == "--cpu") {
        #[cfg(feature = "softbuffer")]
        return irui::gpu::run_windowed_cpu::<Benchmark>(model, "IRUI native benchmark", size);
        #[cfg(not(feature = "softbuffer"))]
        return Err("--cpu requires the softbuffer feature".into());
    }
    run_windowed::<Benchmark>(model, "IRUI native benchmark", size)
}
