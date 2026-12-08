//! Opt-in CPU frame spans in the Chrome Trace JSON format that Perfetto reads.

use crate::ui::FlightRecord;
use std::{
    collections::VecDeque,
    io::{self, Write},
    time::Instant,
};

pub(crate) type Marks = [Option<u64>; 4];

pub(crate) struct Trace {
    start: Instant,
    frames: VecDeque<Span>,
}

struct Span {
    start_us: u64,
    frame: FlightRecord,
    marks: Marks,
}

impl Trace {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            start: Instant::now(),
            frames: VecDeque::with_capacity(capacity),
        }
    }

    pub(crate) fn push(
        &mut self,
        started: Instant,
        frame: FlightRecord,
        marks: Marks,
        limit: usize,
    ) {
        if self.frames.len() == limit {
            self.frames.pop_front();
        }
        self.frames.push_back(Span {
            start_us: started.duration_since(self.start).as_micros() as u64,
            frame,
            marks,
        });
    }

    pub(crate) fn write(&self, mut out: impl Write) -> io::Result<()> {
        out.write_all(b"{\"traceEvents\":[")?;
        let pid = std::process::id();
        let mut separator = "";
        for span in &self.frames {
            let f = span.frame;
            let [layout, scene, draw, drawn] = span.marks;
            // All names are fixed literals; the remaining fields are integers or booleans.
            for (name, start, end) in [
                ("Frame", Some(0), f.duration_us),
                ("Layout + damage", layout, scene.unwrap_or(f.duration_us)),
                ("Scene + batching", scene, draw.unwrap_or(f.duration_us)),
                ("Device draw (CPU)", draw, drawn.unwrap_or(f.duration_us)),
            ] {
                if let Some(start) = start {
                    write!(
                        out,
                        r#"{separator}{{"name":"{name}","cat":"IRUI","ph":"X","pid":{pid},"tid":1,"ts":{},"dur":{},"args":{{"frame":{},"skipped":{},"nodes":{},"damage_rects":{}}}}}"#,
                        span.start_us + start,
                        end - start,
                        f.frame,
                        f.skipped,
                        f.nodes,
                        f.damage_rects
                    )?;
                    separator = ",";
                }
            }
        }
        out.write_all(b"]}\n")
    }
}
