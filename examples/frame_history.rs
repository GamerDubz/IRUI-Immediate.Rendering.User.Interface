//! Inspect a saved IRUI Perfetto capture. Run: cargo run --features mcp,window --example frame_history -- trace.json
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
    for ev in events
        .iter()
        .filter(|e| e["cat"] == "IRUI" && e["ph"] == "X")
    {
        let name = ev["name"].as_str().ok_or("missing IRUI event name")?;
        let phase = PHASES.iter().position(|&l| l == name);
        if name != "Frame" && phase.is_none() {
            continue;
        }
        let (id, dur) = (
            ev["args"]["frame"].as_u64().ok_or("invalid frame ID")?,
            ev["dur"].as_u64().ok_or("invalid duration")?,
        );
        if let Some(p) = phase {
            let f = frames
                .last_mut()
                .filter(|f| f.id == id)
                .ok_or("orphan phase")?;
            if dur > f.total || f.phases[p].replace(dur).is_some() {
                return Err("invalid or duplicate phase");
            }
        } else {
            if frames.len() == 256 || frames.last().is_some_and(|f| f.id >= id) {
                return Err("expected up to 256 ordered IRUI frames");
            }
            frames.push(Frame {
                id,
                total: dur,
                skipped: ev["args"]["skipped"]
                    .as_bool()
                    .ok_or("missing skip status")?,
                phases: [None; 3],
            });
        }
    }
    if frames.is_empty() {
        Err("no captured IRUI frames")
    } else {
        Ok(frames)
    }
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
    fn paint(&self, r: Rect, out: &mut Vec<DisplayItem>) {
        let step = r.w / self.frames.len() as f32;
        for (i, f) in self.frames.iter().enumerate() {
            let h = ((f.total as f64 / self.peak.max(1) as f64) as f32 * r.h).clamp(1.0, r.h);
            out.push(DisplayItem::Rect {
                rect: Rect::new(r.x + i as f32 * step, r.bottom() - h, step * 0.9, h),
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
    fn on_event(&self, r: Rect, ev: &WidgetEvent) -> bool {
        if let Some(p) = ev.mouse.filter(|_| ev.clicked && r.w > 0.0) {
            self.selected.set(
                (((p.x - r.x) / r.w * self.frames.len() as f32) as usize)
                    .min(self.frames.len() - 1),
            );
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
    fn update(_: &mut Chart, _: ()) -> Task<Self::Msg> {
        Task::none()
    }
    fn view(c: &mut Chart, ui: &mut Ui<'_, ()>) {
        ui.root_style(
            Style::default()
                .bg(Color::from_hex(0x151e29))
                .padding_all(16.0)
                .gap(8.0),
        );
        ui.label("Frame History - CPU timings");
        ui.label_fmt(format_args!(
            "{} frames | peak {} us",
            c.frames.len(),
            c.peak
        ));
        ui.row(Style::default().gap(8.0), |ui| {
            let (i, nav) = (c.selected.get(), Style::default().height(44.0));
            if ui
                .add(
                    Button::new("Previous frame")
                        .enabled(i > 0)
                        .focusable(true)
                        .style(nav.clone()),
                )
                .clicked()
            {
                c.selected.set(i - 1);
            }
            if ui
                .add(
                    Button::new("Next frame")
                        .enabled(i + 1 < c.frames.len())
                        .focusable(true)
                        .style(nav),
                )
                .clicked()
            {
                c.selected.set(i + 1);
            }
        });
        ui.custom(Box::new(c.clone()), Style::default().height(144.0));
        let f = &c.frames[c.selected.get()];
        ui.label_fmt(format_args!(
            "Frame {}: {} us{}",
            f.id,
            f.total,
            if f.skipped { " (skipped)" } else { "" }
        ));
        for (name, dur) in PHASES.into_iter().zip(f.phases) {
            if let Some(us) = dur {
                ui.label_fmt(format_args!("{name}: {us} us"));
            } else {
                ui.label_fmt(format_args!("{name}: not recorded"));
            }
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: frame_history TRACE.json")?;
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
    fn parse_export_and_interaction() {
        for bad in [b"{".as_slice(), b"{\"traceEvents\":[]}", b"{}"] {
            assert!(parse(bad).is_err());
        }
        assert!(parse(&vec![b' '; LIMIT as usize + 1]).is_err());
        let orphan = std::str::from_utf8(TRACE)
            .unwrap()
            .replace("\"frame\":14}}", "\"frame\":12}}");
        assert_eq!(parse(orphan.as_bytes()).unwrap_err(), "orphan phase");

        let mut app = App::<History>::new(
            Chart {
                frames: parse(TRACE).unwrap().into(),
                selected: Rc::new(Cell::new(0)),
                peak: 51,
            },
            Size::new(860.0, 400.0),
        );
        app.enable_perfetto_trace();
        app.frame(&FrameInput::default());
        assert!(app.frame(&FrameInput::default()).skipped);
        let mut json = Vec::new();
        app.write_perfetto_trace(&mut json).unwrap();
        let frames = parse(&json).unwrap();
        assert!(
            frames.len() == 2
                && frames[0].phases.iter().all(Option::is_some)
                && frames[1].skipped
                && frames[1].phases == [None; 3]
        );

        let mut host = TestHarness::<History>::new(
            Chart {
                frames: parse(TRACE).unwrap().into(),
                selected: Rc::new(Cell::new(1)),
                peak: 51,
            },
            Size::new(860.0, 400.0),
        );
        assert!(host.app.find_rect("Frame 15: 3 us (skipped)").is_some());
        let r = host
            .find_access(AccessRole::Generic, "Frame duration chart")
            .unwrap()
            .rect;
        host.click_at(Point::new(r.x + r.w / 4.0, r.y + r.h / 2.0));
        assert!(
            host.app.find_rect("Frame 14: 51 us").is_some()
                && host.app.find_rect("Layout + damage: 12 us").is_some()
        );
        host.frame(&FrameInput::default());
        let next = host.find_access(AccessRole::Button, "Next frame").unwrap();
        assert!(next.rect.w >= 44.0 && next.rect.h >= 44.0);
        host.app.set_focus_by_id(Some(next.id));
        host.press(KeyAction::Enter);
        assert!(
            host.app.find_rect("Frame 15: 3 us (skipped)").is_some()
                && host
                    .app
                    .find_rect("Layout + damage: not recorded")
                    .is_some()
        );
    }
}
