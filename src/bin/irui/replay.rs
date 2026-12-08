//! Replay only the built-in, headless demo, with no host input or MCP changes.

use irui::{AccessRole, App, FrameInput, KeyAction, Point, Program, Size, Style, Ui};
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

const MAX_BYTES: u64 = 64 * 1024;
const MAX_EVENTS: usize = 256;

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

fn write_new_ppm(app: &App<ReplayCounter>, path: &Path) -> io::Result<()> {
    // Replays never overwrite existing data, including an aliased input path.
    let mut file = File::create_new(path)?;
    let renderer = &app.renderer;
    write!(file, "P6\n{} {}\n255\n", renderer.w, renderer.h)?;
    let mut row = Vec::with_capacity(renderer.w as usize * 3);
    for pixels in renderer.fb.chunks_exact(renderer.w as usize) {
        row.clear();
        for pixel in pixels {
            row.extend_from_slice(&pixel.to_be_bytes()[1..]);
        }
        file.write_all(&row)?;
    }
    Ok(())
}

pub(super) fn run(args: &[OsString]) -> Result<Value, (u8, String)> {
    let [input, image] = args else {
        return Err((2, "expected replay <trace.json> <new.ppm>".into()));
    };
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
    let events: Vec<Value> =
        serde_json::from_slice(&bytes).map_err(|e| (2, format!("invalid replay trace: {e}")))?;
    if events.len() > MAX_EVENTS {
        return Err((2, format!("replay trace exceeds {MAX_EVENTS} events")));
    }
    let mut app = App::<ReplayCounter>::new(0, Size::new(400.0, 300.0));
    app.frame(&FrameInput::default());
    let (width, height) = (app.renderer.w, app.renderer.h);
    for (index, input) in events.iter().enumerate() {
        let input = event(input, width, height)
            .ok_or_else(|| (2, format!("invalid replay event {}", index + 1)))?;
        app.frame(&input);
    }
    if !events.is_empty() {
        // The counter label is built before handling its button; paint the final count.
        app.frame(&FrameInput::default());
    }
    write_new_ppm(&app, Path::new(image))
        .map_err(|e| (1, format!("writing replay image {image:?}: {e}")))?;
    Ok(json!({
        "scene": "counter",
        "width": width,
        "height": height,
        "events": events.len(),
        "nodes": tree(&app),
    }))
}
