use std::time::Instant;

const WARMUP: usize = 300;
const SAMPLES: usize = 600;

pub struct Trial {
    pub frame: usize,
    pub large: bool,
    pub table: bool,
    last_frame: Instant,
    intervals: Vec<f64>,
}

impl Trial {
    pub fn new() -> Self {
        Self {
            frame: 0,
            large: std::env::args().any(|arg| arg == "--large"),
            table: std::env::args().any(|arg| arg == "--table"),
            last_frame: Instant::now(),
            intervals: Vec::with_capacity(SAMPLES),
        }
    }

    pub fn record_frame(&mut self) {
        let now = Instant::now();
        if self.frame >= WARMUP {
            self.intervals
                .push((now - self.last_frame).as_secs_f64() * 1e6);
            if self.intervals.len() == SAMPLES {
                self.intervals.sort_unstable_by(f64::total_cmp);
                let p = |percent| self.intervals[(SAMPLES * percent / 100) - 1];
                let mean = self.intervals.iter().sum::<f64>() / SAMPLES as f64;
                println!(
                    "bench\t{}\t{SAMPLES}\t{mean:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}",
                    if self.table {
                        "table"
                    } else if self.large {
                        "large"
                    } else {
                        "small"
                    },
                    p(50usize),
                    p(95),
                    p(99),
                    p(100)
                );
                std::process::exit(0);
            }
        }
        self.frame += 1;
        self.last_frame = now;
    }

    pub fn background(&self) -> [u8; 3] {
        if self.large && !self.frame.is_multiple_of(2) {
            [58, 42, 42]
        } else {
            [26, 34, 48]
        }
    }

    pub fn visible_rows(&self) -> std::ops::Range<usize> {
        let first = 32 + (self.frame % 48) * 31;
        first..first + 26
    }
}
