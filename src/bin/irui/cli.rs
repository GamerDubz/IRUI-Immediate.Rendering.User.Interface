use super::{mcp, replay};
use irui::{App, Button, FrameInput, Program, Size, Style, Task, Ui};
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
    process::ExitCode,
};

const USAGE: &str = "usage: irui <command>

  version [--json]            Print the IRUI version
  features [--json]           List the compiled features
  inspect [--json]            Inspect the built-in counter scene without writing a file
  inspect --trace <trace.json> Replay a trace; print its accessibility tree without rendering
  render [--json] [--] [path]  Write the counter scene (default: irui.ppm)
  replay <trace.json> <new-image> Replay the built-in counter; print its accessibility tree as JSON
  mcp [--attach <addr>]       Run the MCP server over stdio; --attach drives a running
                              app started with IRUI_AUTOMATION=1 (prints its address)
  -h, --help                  Show this help
  -V, --version               Alias for version

Use a .png output path with the png-output Cargo feature.

Replay trace: a JSON array of up to 256 events (64 KiB maximum).
Events: {\"click\":[x,y]} in viewport pixels, or {\"key\":\"Tab\"} (also BackTab, Enter, Space).";

pub(super) const VIEWPORT: Size = Size { w: 400.0, h: 300.0 };

#[derive(Clone)]
pub(super) enum Msg {
    Inc,
}
pub(super) struct CounterApp;
impl Program for CounterApp {
    type Model = i32;
    type Msg = Msg;
    fn update(m: &mut i32, _: Msg) -> Task<Self::Msg> {
        *m += 1;
        Task::none()
    }
    fn view(m: &mut i32, ui: &mut Ui<'_, Msg>) {
        ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
            ui.label(&format!("count: {m}"));
            ui.add(Button::new("+").on_press(Msg::Inc));
        });
    }
}

pub(super) fn demo_app(render: bool) -> App<CounterApp> {
    let mut app = App::<CounterApp>::new(0, if render { VIEWPORT } else { Size::ZERO });
    app.viewport = VIEWPORT;
    app.frame(&FrameInput::default());
    app
}
pub(super) fn version() -> String {
    format!("irui {}", irui::VERSION)
}
pub(super) fn features() -> String {
    irui::compiled_features().join(", ")
}
pub(super) fn version_json() -> Value {
    json!({"name": "irui", "version": irui::VERSION})
}
pub(super) fn features_json() -> Value {
    json!({"features": irui::compiled_features()})
}
pub(super) fn stats_line(app: &App<CounterApp>) -> String {
    let s = &app.stats;
    format!(
        "nodes={} items={} batches={} frames={} skipped_frames={}",
        s.nodes_total, s.items_total, s.batches_total, s.frames, s.skipped_frames
    )
}
pub(super) fn stats_json(app: &App<CounterApp>) -> Value {
    let s = &app.stats;
    json!({"nodes": s.nodes_total, "items": s.items_total, "batches": s.batches_total, "frames": s.frames, "skippedFrames": s.skipped_frames})
}
pub(super) fn scene_texts(app: &App<CounterApp>) -> String {
    format!("{}\n---\n{}", app.scene_texts().join("\n"), stats_line(app))
}
pub(super) fn inspect_json(app: &App<CounterApp>) -> Value {
    json!({"scene": "counter", "width": app.viewport.w as u32, "height": app.viewport.h as u32, "texts": app.scene_texts(), "stats": stats_json(app)})
}

pub(super) fn write_image<P: Program>(app: &App<P>, path: &Path, new_only: bool) -> io::Result<()> {
    let is_png = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if is_png && !cfg!(feature = "png-output") {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "PNG requires the png-output Cargo feature",
        ));
    }
    let mut file = BufWriter::new(if new_only {
        File::create_new(path)?
    } else {
        File::create(path)?
    });
    let r = &app.renderer;
    let write_rows = |out: &mut dyn Write| -> io::Result<()> {
        let mut row = Vec::with_capacity(r.w as usize * 3);
        for px in r.fb.chunks_exact(r.w as usize) {
            row.clear();
            for p in px {
                row.extend_from_slice(&p.to_be_bytes()[1..]);
            }
            out.write_all(&row)?;
        }
        Ok(())
    };
    #[cfg(feature = "png-output")]
    if is_png {
        let mut enc = png::Encoder::new(&mut file, r.w, r.h);
        enc.set_color(png::ColorType::Rgb);
        let mut png = enc.write_header().map_err(io::Error::other)?;
        let mut stream = png.stream_writer().map_err(io::Error::other)?;
        write_rows(&mut stream)?;
        stream.finish().map_err(io::Error::other)?;
        png.finish().map_err(io::Error::other)?;
        return file.flush();
    }
    write!(file, "P6\n{} {}\n255\n", r.w, r.h)?;
    write_rows(&mut file)?;
    file.flush()
}

fn json_option(args: &[OsString]) -> Result<bool, String> {
    match args {
        [] => Ok(false),
        [flag] if flag == "--json" => Ok(true),
        _ => Err("expected only the optional --json flag".into()),
    }
}

fn render_options(args: &[OsString]) -> Result<(bool, &str), String> {
    let (mut json, mut literal, mut path) = (false, false, None);
    for arg in args {
        if !literal && arg == "--" {
            literal = true;
        } else if !literal && arg == "--json" && !json {
            json = true;
        } else if !literal && arg.to_str().is_some_and(|a| a.starts_with('-')) {
            return Err(format!(
                "unexpected render option {arg:?}; use -- before a dash-prefixed path"
            ));
        } else {
            let a = arg.to_str().ok_or("the render path must be valid UTF-8")?;
            if path.replace(a).is_some() {
                return Err("render accepts only one output path".into());
            }
        }
    }
    Ok((json, path.unwrap_or("irui.ppm")))
}

fn output(msg: impl std::fmt::Display) -> Result<(), (u8, String)> {
    writeln!(io::stdout().lock(), "{msg}").map_err(|e| (1, e.to_string()))
}

fn dispatch(args: &[OsString]) -> Result<(), (u8, String)> {
    let Some((cmd, args)) = args.split_first() else {
        return Err((2, "a command is required".into()));
    };
    let cmd = cmd
        .to_str()
        .ok_or_else(|| (2, "command name must be valid UTF-8".into()))?;
    match cmd {
        "help" | "-h" | "--help" if args.is_empty() => output(USAGE),
        "version" | "-V" | "--version" => {
            if json_option(args).map_err(|m| (2, m))? {
                output(version_json())
            } else {
                output(version())
            }
        }
        "features" => {
            if json_option(args).map_err(|m| (2, m))? {
                output(features_json())
            } else {
                output(features())
            }
        }
        "inspect" => match args {
            [] => output(scene_texts(&demo_app(false))),
            [f] if f == "--json" => output(inspect_json(&demo_app(false))),
            [f, p] if f == "--trace" => output(replay::inspect_file(p)?),
            _ => Err((
                2,
                "expected inspect [--json] or inspect --trace <trace.json>".into(),
            )),
        },
        "render" => {
            let (json, path) = render_options(args).map_err(|m| (2, m))?;
            let app = demo_app(true);
            write_image(&app, Path::new(path), false)
                .map_err(|e| (1, format!("writing {path:?}: {e}")))?;
            if json {
                output(json!({"path": path, "stats": stats_json(&app)}))
            } else {
                output(format_args!("wrote {path}\n{}", stats_line(&app)))
            }
        }
        "replay" => output(replay::run(args)?),
        "mcp" => {
            let attach = match args {
                [] => None,
                [f, a] if f == "--attach" => Some(
                    a.to_str()
                        .ok_or_else(|| (2, "the attach address must be valid UTF-8".into()))?,
                ),
                _ => return Err((2, "expected mcp [--attach <addr>]".into())),
            };
            mcp::serve(attach).map_err(|e| (1, format!("mcp server: {e}")))
        }
        "help" | "-h" | "--help" => Err((2, format!("{cmd} does not accept arguments"))),
        _ => Err((2, format!("unknown command {cmd:?}"))),
    }
}

pub(super) fn run() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match dispatch(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, msg)) => {
            let mut err = io::stderr().lock();
            let _ = writeln!(err, "irui: {msg}");
            if code == 2 {
                let _ = writeln!(err, "{USAGE}");
            }
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_inspection_skips_pixels_without_changing_the_scene() {
        let (insp, rend) = (demo_app(false), demo_app(true));
        assert_eq!(
            (insp.renderer.fb.capacity(), insp.renderer.pixels_written),
            (0, 0)
        );
        assert!(!rend.renderer.fb.is_empty() && inspect_json(&insp) == inspect_json(&rend));
        for t in insp.scene_texts() {
            assert_eq!(insp.find_rect(&t), rend.find_rect(&t));
        }
    }
}
