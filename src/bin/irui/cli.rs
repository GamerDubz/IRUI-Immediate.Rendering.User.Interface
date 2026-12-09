use super::{demo, image_output, mcp, replay};
use serde_json::json;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: irui <command>

  version [--json]            Print the IRUI version
  features [--json]           List the compiled features
  inspect [--json]            Inspect the built-in counter scene without writing a file
  inspect --trace <trace.json> Replay a trace; print its accessibility tree without rendering
  render [--json] [--] [path]  Write the counter scene (default: irui.ppm)
  replay <trace.json> <new-image> Replay the built-in counter; print its accessibility tree as JSON
  mcp                         Run the read-only MCP server over stdio
  -h, --help                  Show this help
  -V, --version               Alias for version

Use a .png output path with the png-output Cargo feature.

Replay trace: a JSON array of up to 256 events (64 KiB maximum).
Events: {\"click\":[x,y]} in viewport pixels, or {\"key\":\"Tab\"} (also BackTab, Enter, Space).";

fn json_option(args: &[OsString]) -> Result<bool, String> {
    match args {
        [] => Ok(false),
        [flag] if flag == "--json" => Ok(true),
        _ => Err("expected only the optional --json flag".into()),
    }
}

fn render_options(args: &[OsString]) -> Result<(bool, &str), String> {
    let mut json = false;
    let mut literal = false;
    let mut path = None;
    for arg in args {
        if !literal && arg == "--" {
            literal = true;
        } else if !literal && arg == "--json" && !json {
            json = true;
        } else if !literal && arg.to_str().is_some_and(|arg| arg.starts_with('-')) {
            return Err(format!(
                "unexpected render option {arg:?}; use -- before a dash-prefixed path"
            ));
        } else {
            let arg = arg.to_str().ok_or("the render path must be valid UTF-8")?;
            if path.replace(arg).is_some() {
                return Err("render accepts only one output path".into());
            }
        }
    }
    Ok((json, path.unwrap_or("irui.ppm")))
}

fn output(message: impl std::fmt::Display) -> Result<(), (u8, String)> {
    writeln!(io::stdout().lock(), "{message}").map_err(|e| (1, e.to_string()))
}

fn dispatch(args: &[OsString]) -> Result<(), (u8, String)> {
    let Some((command, args)) = args.split_first() else {
        return Err((2, "a command is required".into()));
    };
    let usage_error = |msg: String| (2, msg);
    let command = command
        .to_str()
        .ok_or_else(|| (2, "command name must be valid UTF-8".to_owned()))?;
    match command {
        "help" | "-h" | "--help" if args.is_empty() => output(USAGE),
        "version" | "-V" | "--version" => {
            if json_option(args).map_err(usage_error)? {
                output(demo::version_json())
            } else {
                output(demo::version())
            }
        }
        "features" => {
            if json_option(args).map_err(usage_error)? {
                output(demo::features_json())
            } else {
                output(demo::features())
            }
        }
        "inspect" => match args {
            [] => output(demo::scene_texts(&demo::demo_app())),
            [flag] if flag == "--json" => output(demo::inspect_json(&demo::demo_app())),
            [flag, path] if flag == "--trace" => output(replay::inspect_file(path)?),
            _ => Err((
                2,
                "expected inspect [--json] or inspect --trace <trace.json>".into(),
            )),
        },
        "render" => {
            let (json, path) = render_options(args).map_err(usage_error)?;
            let app = demo::rendered_demo_app();
            image_output::write(&app, Path::new(path), false)
                .map_err(|e| (1, format!("writing {path:?}: {e}")))?;
            if json {
                output(json!({"path": path, "stats": demo::stats_json(&app)}))
            } else {
                output(format_args!("wrote {path}\n{}", demo::stats_line(&app)))
            }
        }
        "replay" => output(replay::run(args)?),
        "mcp" if args.is_empty() => mcp::serve().map_err(|e| (1, format!("mcp server: {e}"))),
        "mcp" | "help" | "-h" | "--help" => {
            Err((2, format!("{command} does not accept arguments")))
        }
        _ => Err((2, format!("unknown command {command:?}"))),
    }
}

pub(super) fn run() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match dispatch(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, message)) => {
            let mut err = io::stderr().lock();
            let _ = writeln!(err, "irui: {message}");
            if code == 2 {
                let _ = writeln!(err, "{USAGE}");
            }
            ExitCode::from(code)
        }
    }
}
