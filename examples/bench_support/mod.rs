use irui::{App, Program};
use std::time::Instant;

pub fn configure_text<P: Program>(app: &mut App<P>) {
    #[cfg(feature = "shaped-text")]
    app.set_text_system(std::rc::Rc::new(irui::CosmicTextSystem::new()));
    #[cfg(not(feature = "shaped-text"))]
    let _ = app;
}

pub fn measure(name: &str, warmup: usize, frames: usize, mut frame: impl FnMut()) -> f64 {
    for _ in 0..warmup {
        frame();
    }
    let samples = (0..frames)
        .map(|_| {
            let start = Instant::now();
            frame();
            start.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    report(name, samples)
}

pub fn report(name: &str, mut samples: Vec<f64>) -> f64 {
    let count = samples.len();
    let mean = samples.iter().sum::<f64>() / count as f64;
    samples.sort_unstable_by(f64::total_cmp);
    let percentile = |percent: usize| samples[(count * percent).div_ceil(100) - 1];
    let p50 = percentile(50);
    let p95 = percentile(95);
    let p99 = percentile(99);
    let max = samples[count - 1];
    println!("bench\t{name}\t{count}\t{mean:.3}\t{p50:.3}\t{p95:.3}\t{p99:.3}\t{max:.3}");
    p50
}
