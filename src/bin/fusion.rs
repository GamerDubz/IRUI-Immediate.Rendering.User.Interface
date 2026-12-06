//! `fusion` CLI + MCP stdio server (feature `mcp`, PLAN M9).
//!
//! Std-only on purpose: the `mcp` feature pulls no dependencies, so the
//! binary wraps the stable entry APIs (`VERSION`, `compiled_features`,
//! `App::stats`, `App::write_ppm`, `App::scene_texts`) with a hand-rolled
//! JSON-RPC loop. Subcommands:
//!
//! ```text
//! fusion version          print crate name + version
//! fusion features         print features compiled into this build
//! fusion render [path]    render the demo counter scene to a PPM
//!                          (default: fusion.ppm) and print frame stats
//! fusion mcp              serve MCP tools over stdio (initialize,
//!                          tools/list, tools/call, ping)
//! ```

use fusion_ui::*;
use std::io::{BufRead, Write};

// ---------------------------------------------------------------- demo app

#[derive(Clone)]
enum Msg {
    Inc,
}
struct CounterApp;
impl Program for CounterApp {
    type Model = i32;
    type Msg = Msg;
    fn update(m: &mut Self::Model, _msg: Msg) {
        *m += 1;
    }
    fn view(m: &mut Self::Model, ui: &mut Ui<'_, Msg>) {
        ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
            ui.label(&format!("count: {m}"));
            ui.button_msg("+", Msg::Inc);
        });
    }
}

fn demo_app() -> App<CounterApp> {
    let mut app = App::<CounterApp>::new(0, Size::new(400.0, 300.0));
    app.frame(&FrameInput::default());
    app
}

fn stats_line(app: &App<CounterApp>) -> String {
    let s = &app.stats;
    format!(
        "nodes={} items={} batches={} frames={} skipped_frames={}",
        s.nodes_total, s.items_total, s.batches_total, s.frames, s.skipped_frames
    )
}

// ------------------------------------------------------------------- tools

fn tool_version() -> String {
    format!("fusion-ui {}", fusion_ui::VERSION)
}

fn tool_features() -> String {
    fusion_ui::compiled_features().join(", ")
}

fn tool_scene_texts() -> String {
    let app = demo_app();
    let mut out = app.scene_texts().join("\n");
    out.push_str(&format!("\n---\n{}", stats_line(&app)));
    out
}

fn tool_render(path: &str) -> String {
    let app = demo_app();
    match app.write_ppm(path) {
        Ok(()) => format!("wrote {path}\n{}", stats_line(&app)),
        Err(e) => format!("error writing {path}: {e}"),
    }
}

// ------------------------------------------------------------ minimal JSON

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Value of a string field `"key": "..."` (prototype-grade extraction:
/// first occurrence wins; sufficient for MCP request shapes we accept).
fn string_field(json: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let start = json.find(&pat)? + pat.len();
    let rest = json[start..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let mut chars = rest.chars();
    if chars.next()? != '"' {
        return None;
    }
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                other => {
                    out.push(other);
                }
            },
            c => out.push(c),
        }
    }
    None
}

/// Raw `id` token (number or string literal) preserved verbatim, or `null`.
fn id_token(json: &str) -> String {
    let Some(start) = json.find("\"id\"") else {
        return "null".to_string();
    };
    let rest = json[start + 4..].trim_start();
    let Some(rest) = rest.strip_prefix(':') else {
        return "null".to_string();
    };
    let rest = rest.trim_start();
    if let Some(s) = rest.strip_prefix('"') {
        match s.find('"') {
            Some(end) => format!("\"{}\"", &s[..end]),
            None => "null".to_string(),
        }
    } else {
        let tok: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '.')
            .collect();
        if tok.is_empty() {
            "null".to_string()
        } else {
            tok
        }
    }
}

fn rpc_result(id: &str, result_json: &str) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result_json}}}")
}

fn rpc_error(id: &str, code: i32, message: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":{code},\"message\":\"{}\"}}}}",
        json_escape(message)
    )
}

fn text_content(text: &str) -> String {
    format!(
        "{{\"content\":[{{\"type\":\"text\",\"text\":\"{}\"}}],\"isError\":false}}",
        json_escape(text)
    )
}

// Single-line: MCP stdio framing is newline-delimited.
const TOOLS_JSON: &str = r#"{"tools":[{"name":"fusion_version","description":"Print the fusion-ui crate version.","inputSchema":{"type":"object","properties":{}}},{"name":"fusion_features","description":"List cargo features compiled into the fusion binary.","inputSchema":{"type":"object","properties":{}}},{"name":"fusion_scene_texts","description":"Render the built-in demo counter scene headlessly and return its texts plus frame stats.","inputSchema":{"type":"object","properties":{}}},{"name":"fusion_render","description":"Render the built-in demo counter scene to a PPM file.","inputSchema":{"type":"object","properties":{"path":{"type":"string","description":"Output PPM path (default fusion.ppm)."}}}}]}"#;

/// Handle one JSON-RPC line; returns the response line, if any (notifications
/// get none).
fn handle_line(line: &str) -> Option<String> {
    let method = string_field(line, "method")?;
    let id = id_token(line);
    let is_notification = !line.contains("\"id\"");
    let respond = |s: String| if is_notification { None } else { Some(s) };
    match method.as_str() {
        "initialize" => respond(rpc_result(
            &id,
            r#"{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"fusion","version":"0.1.0"}}"#,
        )),
        "ping" => respond(rpc_result(&id, "{}")),
        "tools/list" => respond(rpc_result(&id, TOOLS_JSON)),
        "tools/call" => {
            let name = string_field(line, "name").unwrap_or_default();
            let text = match name.as_str() {
                "fusion_version" => tool_version(),
                "fusion_features" => tool_features(),
                "fusion_scene_texts" => tool_scene_texts(),
                "fusion_render" => {
                    let path =
                        string_field(line, "path").unwrap_or_else(|| "fusion.ppm".to_string());
                    tool_render(&path)
                }
                other => return respond(rpc_error(&id, -32602, &format!("unknown tool: {other}"))),
            };
            respond(rpc_result(&id, &text_content(&text)))
        }
        _ => respond(rpc_error(
            &id,
            -32601,
            &format!("method not found: {method}"),
        )),
    }
}

fn serve_mcp() -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(resp) = handle_line(&line) {
            writeln!(stdout, "{resp}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

// --------------------------------------------------------------------- CLI

const USAGE: &str = "usage: fusion <version|features|render [path]|mcp>";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("version") => {
            println!("{}", tool_version());
            0
        }
        Some("features") => {
            println!("{}", tool_features());
            0
        }
        Some("render") => {
            let path = args.get(1).map(String::as_str).unwrap_or("fusion.ppm");
            let app = demo_app();
            match app.write_ppm(path) {
                Ok(()) => {
                    println!("wrote {path}\n{}", stats_line(&app));
                    0
                }
                Err(e) => {
                    eprintln!("fusion: writing {path}: {e}");
                    1
                }
            }
        }
        Some("mcp") => match serve_mcp() {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("fusion: mcp server: {e}");
                1
            }
        },
        _ => {
            eprintln!("{USAGE}");
            2
        }
    };
    std::process::exit(code);
}
