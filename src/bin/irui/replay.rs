//! Replay only the built-in, headless demo, with no host input.

use super::image_output;
use irui::{AccessRole, App, FrameInput, KeyAction, Point, Program, Size, Style, Ui};
use serde_json::{json, Value};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::Read,
    path::Path,
};

const MAX_BYTES: u64 = 64 * 1024;
const MAX_EVENTS: usize = 256;
const VIEWPORT: Size = Size { w: 400.0, h: 300.0 };

struct ReplayCounter;

impl Program for ReplayCounter {
    type Model = u32;
    type Msg = ();

    fn update(_: &mut u32, _: ()) {}

    fn view(count: &mut u32, ui: &mut Ui<'_, ()>) {
        ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
            ui.label_fmt(format_args!("count: {count}"));
            if ui.button_enabled("+", true) {
                *count += 1;
            }
        });
    }
}

fn event(input: &Value, width: u32, height: u32) -> Option<FrameInput> {
    let object = input.as_object()?;
    if object.len() != 1 {
        return None;
    }
    if let Some(click) = object.get("click") {
        let [x, y] = click.as_array()?.as_slice() else {
            return None;
        };
        let (x, y) = (x.as_f64()?, y.as_f64()?);
        let point = Point::new(x as f32, y as f32);
        // Check the upper bounds after rounding to the coordinates IRUI uses.
        if x < 0.0
            || y < 0.0
            || f64::from(point.x) >= f64::from(width)
            || f64::from(point.y) >= f64::from(height)
        {
            return None;
        }
        return Some(FrameInput {
            mouse: Some(point),
            click_edge: true,
            mouse_down: true,
            ..FrameInput::default()
        });
    }
    let key = match object.get("key")?.as_str()? {
        "Tab" => KeyAction::Tab,
        "BackTab" => KeyAction::BackTab,
        "Enter" => KeyAction::Enter,
        "Space" => KeyAction::Space,
        _ => return None,
    };
    Some(FrameInput {
        key: Some(key),
        ..FrameInput::default()
    })
}

fn tree(app: &App<ReplayCounter>) -> Vec<Value> {
    let nodes = app.accessibility_tree();
    // Internal IDs include a call-site pointer and can differ between processes.
    // Use preorder ordinals for a stable snapshot, including parent links.
    nodes
        .iter()
        .enumerate()
        .map(|(id, node)| {
            let role = match node.role {
                AccessRole::Button => "button",
                AccessRole::Slider => "slider",
                AccessRole::TextInput => "textInput",
                AccessRole::ProgressBar => "progressBar",
                AccessRole::Text => "text",
                AccessRole::Generic => "generic",
            };
            let parent = node
                .parent
                .and_then(|p| nodes[..id].iter().position(|n| n.id == p));
            json!({
                "id": id,
                "parent": parent,
                "role": role,
                "label": node.label,
                "rect": [node.rect.x, node.rect.y, node.rect.w, node.rect.h],
                "focused": node.focused,
                "disabled": node.disabled,
                "focusable": node.focusable,
            })
        })
        .collect()
}

fn read_events(input: &OsStr) -> Result<Vec<Value>, (u8, String)> {
    let read_error = |e| (1, format!("reading trace {input:?}: {e}"));
    let mut bytes = Vec::new();
    File::open(input)
        .map_err(read_error)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(read_error)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err((2, "replay trace exceeds 64 KiB".into()));
    }
    serde_json::from_slice(&bytes).map_err(|e| (2, format!("invalid replay trace: {e}")))
}

fn replay(events: &[Value], render: bool) -> Result<App<ReplayCounter>, (u8, String)> {
    if events.len() > MAX_EVENTS {
        return Err((2, format!("replay trace exceeds {MAX_EVENTS} events")));
    }
    let framebuffer = if render { VIEWPORT } else { Size::ZERO };
    let mut app = App::<ReplayCounter>::new(0, framebuffer);
    app.viewport = VIEWPORT;
    app.frame(&FrameInput::default());
    for (index, input) in events.iter().enumerate() {
        let input = event(input, VIEWPORT.w as u32, VIEWPORT.h as u32).ok_or_else(|| {
            (
                2,
                format!(
                    "invalid replay event {}: expected one click [x,y] inside the 400×300 viewport or one key (Tab, BackTab, Enter, Space)",
                    index + 1
                ),
            )
        })?;
        app.frame(&input);
    }
    if !events.is_empty() {
        // The counter label is built before handling its button; show the final count.
        app.frame(&FrameInput::default());
    }
    Ok(app)
}

fn report(app: &App<ReplayCounter>, events: usize) -> Value {
    json!({
        "scene": "counter",
        "width": app.viewport.w as u32,
        "height": app.viewport.h as u32,
        "events": events,
        "nodes": tree(app),
    })
}

pub(super) fn run(args: &[OsString]) -> Result<Value, (u8, String)> {
    let [input, image] = args else {
        return Err((2, "expected replay <trace.json> <new-image>".into()));
    };
    let events = read_events(input)?;
    let app = replay(&events, true)?;
    image_output::write(&app, Path::new(image), true)
        .map_err(|e| (1, format!("writing replay image {image:?}: {e}")))?;
    Ok(report(&app, events.len()))
}

pub(super) fn inspect_file(input: &OsStr) -> Result<Value, (u8, String)> {
    let events = read_events(input)?;
    Ok(report(&replay(&events, false)?, events.len()))
}

/// Inspect inline events from a request already bounded by MCP's byte limit.
pub(super) fn inspect_events(events: &Value) -> Result<Value, (u8, String)> {
    let events = events
        .as_array()
        .ok_or_else(|| (2, "expected replay events as a JSON array".into()))?;
    Ok(report(&replay(events, false)?, events.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_inspection_never_allocates_or_writes_pixels() {
        let events = [json!({"key": "Tab"}), json!({"key": "Enter"})];
        let inspection = replay(&events, false).unwrap();
        let rendered = replay(&events, true).unwrap();
        assert_eq!(inspection.renderer.fb.capacity(), 0);
        assert_eq!(inspection.renderer.pixels_written, 0);
        assert!(!rendered.renderer.fb.is_empty());
        assert_eq!(
            report(&inspection, events.len()),
            report(&rendered, events.len())
        );
    }
}
