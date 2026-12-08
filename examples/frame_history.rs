//! Inspect a saved IRUI Perfetto capture (inspired by Argus's history view).
//! Record: IRUI_TRACE_FILE=trace.json cargo run --features window --example windowed
//! View: cargo run --features mcp,window --example frame_history -- trace.json
//! Without `window` the same command validates the capture and prints a summary.
use irui::*;
use serde_json::Value;
use std::{cell::Cell, fs::File, io::Read, rc::Rc};

const LIMIT: u64 = 512 * 1024;
const PHASES: [&str; 3] = ["Layout + damage", "Scene + batching", "Device draw (CPU)"];

#[derive(Debug)]
struct Frame {
    id: u64,
    total: u64,
    skipped: bool,
    phases: [Option<u64>; 3],
}

fn parse(bytes: &[u8]) -> Result<Vec<Frame>, &'static str> {
    if bytes.len() as u64 > LIMIT {
        return Err("capture exceeds 512 KiB");
    }
    let trace: Value = serde_json::from_slice(bytes).map_err(|_| "invalid trace JSON")?;
    let events = trace["traceEvents"]
        .as_array()
        .ok_or("missing traceEvents")?;
    let mut frames: Vec<Frame> = Vec::new();
    for event in events {
        if event["cat"] != "IRUI" || event["ph"] != "X" {
            continue;
        }
        let name = event["name"].as_str().ok_or("missing IRUI event name")?;
        let phase = PHASES.iter().position(|&label| label == name);
        if name != "Frame" && phase.is_none() {
            continue;
        }
        let id = event["args"]["frame"].as_u64().ok_or("invalid frame ID")?;
        let duration = event["dur"].as_u64().ok_or("invalid duration")?;
        if let Some(phase) = phase {
            let frame = frames
                .last_mut()
                .filter(|f| f.id == id)
                .ok_or("orphan phase")?;
            if duration > frame.total || frame.phases[phase].replace(duration).is_some() {
                return Err("invalid or duplicate phase");
            }
        } else {
            if frames.len() == 256 || frames.last().is_some_and(|f| f.id >= id) {
                return Err("expected up to 256 ordered IRUI frames");
            }
            frames.push(Frame {
                id,
                total: duration,
                skipped: event["args"]["skipped"]
                    .as_bool()
                    .ok_or("missing skip status")?,
                phases: [None; 3],
            });
        }
    }
    if frames.is_empty() {
        return Err("no captured IRUI frames");
    }
    Ok(frames)
}

#[derive(Clone)]
struct Chart {
    frames: Rc<[Frame]>,
    selected: Rc<Cell<usize>>,
    peak: u64,
}

impl CustomWidget for Chart {
    fn measure(&self, avail: Size) -> Size {
        Size::new(avail.w, 144.0)
    }

    fn paint(&self, rect: Rect, out: &mut Vec<DisplayItem>) {
        let step = rect.w / self.frames.len() as f32;
        for (i, frame) in self.frames.iter().enumerate() {
            let h = ((frame.total as f64 / self.peak.max(1) as f64) as f32 * rect.h)
                .max(1.0)
                .min(rect.h);
            out.push(DisplayItem::Rect {
                rect: Rect::new(rect.x + i as f32 * step, rect.bottom() - h, step * 0.9, h),
                color: Color::from_hex(if i == self.selected.get() {
                    0xffc66d
                } else {
                    0x66b4e8
                }),
                radius: 0.0,
                border: None,
            });
        }
    }

    fn on_event(&self, rect: Rect, event: &WidgetEvent) -> bool {
        if let Some(pointer) = event.mouse.filter(|_| event.clicked && rect.w > 0.0) {
            let i = ((pointer.x - rect.x) / rect.w * self.frames.len() as f32) as usize;
            self.selected.set(i.min(self.frames.len() - 1));
            return true;
        }
        false
    }

    fn damage_key(&self) -> u64 {
        self.selected.get() as u64
    }

    fn accessibility(&self) -> Option<AccessInfo> {
        Some(AccessInfo {
            role: AccessRole::Generic,
            label: "Frame duration chart".into(),
        })
    }
}

enum History {}
impl Program for History {
    type Model = Chart;
    type Msg = ();

    fn update(_: &mut Chart, _: ()) {}

    fn view(chart: &mut Chart, ui: &mut Ui<'_, ()>) {
        ui.root_style(
            Style::default()
                .bg(Color::from_hex(0x151e29))
                .padding_all(16.0)
                .gap(8.0),
        );
        ui.label("Frame History - CPU timings");
        ui.label_fmt(format_args!(
            "{} frames | peak {} us",
            chart.frames.len(),
            chart.peak
        ));
        ui.row(Style::default().gap(8.0), |ui| {
            let i = chart.selected.get();
            let navigation = Style::default().height(44.0);
            if ui.button_enabled_styled("Previous frame", i > 0, navigation.clone()) {
                chart.selected.set(i - 1);
            }
            if ui.button_enabled_styled("Next frame", i + 1 < chart.frames.len(), navigation) {
                chart.selected.set(i + 1);
            }
        });
        ui.custom(Box::new(chart.clone()), Style::default().height(144.0));
        let frame = &chart.frames[chart.selected.get()];
        let state = if frame.skipped { " (skipped)" } else { "" };
        ui.label_fmt(format_args!(
            "Frame {}: {} us{state}",
            frame.id, frame.total
        ));
        for (name, duration) in PHASES.into_iter().zip(frame.phases) {
            if let Some(us) = duration {
                ui.label_fmt(format_args!("{name}: {us} us"));
            } else {
                ui.label_fmt(format_args!("{name}: not recorded"));
            }
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(path) = std::env::args_os().nth(1) else {
        return Err("usage: frame_history TRACE.json".into());
    };
    let mut bytes = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    let frames = parse(&bytes)?;
    let peak = frames.iter().map(|f| f.total).max().unwrap();
    let chart = Chart {
        selected: Rc::new(Cell::new(frames.len() - 1)),
        frames: frames.into(),
        peak,
    };
    let size = Size::new(860.0, 400.0);
    #[cfg(feature = "window")]
    run_windowed::<History>(chart, "IRUI Frame History", size)?;
    #[cfg(not(feature = "window"))]
    {
        let mut app = App::<History>::new(chart, size);
        app.frame(&FrameInput::default());
        println!("{} frames; peak {peak} us", app.model.frames.len());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACE: &[u8] = br#"{"traceEvents":[
        {"name":"Frame","cat":"IRUI","ph":"X","dur":51,"args":{"frame":14,"skipped":false}},
        {"name":"Layout + damage","cat":"IRUI","ph":"X","dur":12,"args":{"frame":14}},
        {"name":"Frame","cat":"IRUI","ph":"X","dur":3,"args":{"frame":15,"skipped":true}}
    ]}"#;

    #[test]
    fn rejects_bad_captures() {
        for bad in [b"{".as_slice(), b"{\"traceEvents\":[]}", b"{}"] {
            assert!(parse(bad).is_err());
        }
        assert!(parse(&vec![b' '; LIMIT as usize + 1]).is_err());
        let orphan = std::str::from_utf8(TRACE)
            .unwrap()
            .replace("\"frame\":14}}", "\"frame\":12}}");
        assert_eq!(parse(orphan.as_bytes()).unwrap_err(), "orphan phase");
    }

    #[test]
    fn reads_the_real_exporter_output() {
        let source = Chart {
            frames: parse(TRACE).unwrap().into(),
            selected: Rc::new(Cell::new(0)),
            peak: 51,
        };
        let mut app = App::<History>::new(source, Size::new(860.0, 400.0));
        app.enable_perfetto_trace();
        app.frame(&FrameInput::default());
        assert!(app.frame(&FrameInput::default()).skipped);
        let mut json = Vec::new();
        app.write_perfetto_trace(&mut json).unwrap();
        let frames = parse(&json).unwrap();
        assert_eq!(frames.len(), 2);
        assert!(frames[0].phases.iter().all(Option::is_some));
        assert!(frames[1].skipped);
        assert_eq!(frames[1].phases, [None; 3]);
    }

    #[test]
    fn click_and_keyboard_show_the_selected_frame() {
        let frames = parse(TRACE).unwrap();
        let chart = Chart {
            frames: frames.into(),
            selected: Rc::new(Cell::new(1)),
            peak: 51,
        };
        let mut app = TestHarness::<History>::new(chart, Size::new(860.0, 400.0));
        assert!(app.app.find_rect("Frame 15: 3 us (skipped)").is_some());
        let rect = app
            .find_access(AccessRole::Generic, "Frame duration chart")
            .unwrap()
            .rect;
        app.click_at(Point::new(rect.x + rect.w / 4.0, rect.y + rect.h / 2.0));
        assert!(app.app.find_rect("Frame 14: 51 us").is_some());
        assert!(app.app.find_rect("Layout + damage: 12 us").is_some());
        app.frame(&FrameInput::default()); // Release the chart click.
        let next = app.find_access(AccessRole::Button, "Next frame").unwrap();
        assert!(next.rect.w >= 44.0 && next.rect.h >= 44.0);
        app.app.set_focus_by_id(Some(next.id));
        app.press(KeyAction::Enter);
        assert!(app.app.find_rect("Frame 15: 3 us (skipped)").is_some());
        assert!(app.app.find_rect("Layout + damage: not recorded").is_some());
    }
}
