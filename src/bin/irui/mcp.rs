//! Bounded MCP stdio adapter for the built-in headless demo, not a remote
//! control surface for arbitrary local apps. Stdout is JSON-RPC only.

use super::cli::{
    demo_app, features, features_json, inspect_json, scene_texts, version, version_json,
};
use super::replay;
use serde_json::{json, Map, Value};
use std::io::{self, BufRead, Write};

const PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const BATCH_PROTOCOL: &str = "2025-03-26";
const MAX_BATCH_MESSAGES: usize = 64;
const MAX_REQUEST_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    New,
    Initializing,
    Ready,
}

struct Server {
    phase: Phase,
    protocol: &'static str,
    demo: Option<(String, String, Value)>,
}

impl Server {
    fn new() -> Self {
        Self {
            phase: Phase::New,
            protocol: PROTOCOLS[0],
            demo: None,
        }
    }

    fn handle(&mut self, bytes: &[u8]) -> Option<Value> {
        let Ok(req) = serde_json::from_slice::<Value>(bytes) else {
            return Some(rpc_error(&Value::Null, -32700, "Parse error"));
        };
        match req {
            Value::Array(batch) if self.protocol == BATCH_PROTOCOL => {
                if batch.is_empty() || batch.len() > MAX_BATCH_MESSAGES {
                    return Some(rpc_error(
                        &Value::Null,
                        -32600,
                        "Expected 1 to 64 batch messages",
                    ));
                }
                let res: Vec<_> = batch
                    .iter()
                    .filter_map(|r| self.handle_message(r))
                    .collect();
                (!res.is_empty()).then_some(Value::Array(res))
            }
            r => self.handle_message(&r),
        }
    }

    fn handle_message(&mut self, req: &Value) -> Option<Value> {
        let Some(obj) = req.as_object() else {
            return Some(rpc_error(
                &Value::Null,
                -32600,
                "Expected a JSON-RPC request object",
            ));
        };
        let id = obj.get("id");
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            return Some(rpc_error(&Value::Null, -32600, "Invalid JSON-RPC request"));
        };
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || id.is_some_and(|i| !(i.is_string() || i.is_i64() || i.is_u64()))
        {
            return Some(rpc_error(&Value::Null, -32600, "Invalid JSON-RPC request"));
        }
        let Some(id) = id else {
            if method == "notifications/initialized"
                && self.phase == Phase::Initializing
                && obj.get("params").is_none_or(Value::is_object)
            {
                self.phase = Phase::Ready;
            }
            return None;
        };
        let params = match obj.get("params") {
            None => None,
            Some(Value::Object(p)) => Some(p),
            _ => return Some(rpc_error(id, -32602, "Expected an object in params")),
        };
        let result = match method {
            "initialize" if self.phase != Phase::New => {
                return Some(rpc_error(id, -32600, "Server already initialized"))
            }
            "initialize" => {
                let req_v = match params.and_then(|p| p.get("protocolVersion")) {
                    None => "2024-11-05",
                    Some(Value::String(v)) => v.as_str(),
                    _ => return Some(rpc_error(id, -32602, "Expected string protocolVersion")),
                };
                self.protocol = PROTOCOLS
                    .iter()
                    .copied()
                    .find(|&v| v == req_v)
                    .unwrap_or(PROTOCOLS[0]);
                self.phase = Phase::Initializing;
                json!({"protocolVersion": self.protocol, "capabilities": {"tools": {}}, "serverInfo": {"name": "irui", "version": irui::VERSION}})
            }
            "ping" => json!({}),
            "tools/list" | "tools/call" if self.phase != Phase::Ready => {
                return Some(rpc_error(id, -32002, "Awaiting MCP initialization"))
            }
            "tools/list" => tools(),
            "tools/call" => match self.call(params) {
                Ok(v) => v,
                Err(m) => return Some(rpc_error(id, -32602, m)),
            },
            _ => return Some(rpc_error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    fn call(&mut self, params: Option<&Map<String, Value>>) -> Result<Value, &'static str> {
        let params = params.ok_or("Expected tools/call params")?;
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or("Expected tool name")?;
        let structured = self.protocol >= "2025-06-18";
        let args = match params.get("arguments") {
            None => None,
            Some(Value::Object(a)) => Some(a),
            _ => return Err("Expected an object in arguments"),
        };
        if name == "irui_render" {
            return Err("MCP is read-only; use irui render PATH for an explicit local export");
        }
        if name == "irui_replay" {
            let Some(events) = args.filter(|a| a.len() == 1).and_then(|a| a.get("events")) else {
                return Ok(tool_error(
                    "Provide only an events array, e.g. {\"events\":[{\"key\":\"Tab\"}]}",
                ));
            };
            return Ok(match replay::inspect_events(events) {
                Ok(s) => tool_result(s.to_string(), structured.then_some(s)),
                Err((_, m)) => tool_error(&m),
            });
        }
        if args.is_some_and(|a| !a.is_empty()) {
            return Err("This tool takes no arguments");
        }
        Ok(match name {
            "irui_version" => tool_result(version(), structured.then(version_json)),
            "irui_features" => tool_result(features(), structured.then(features_json)),
            "irui_scene_texts" | "irui_inspect" => {
                let (st, it, sum) = self.demo.get_or_insert_with(|| {
                    let app = demo_app(false);
                    let sum = inspect_json(&app);
                    (scene_texts(&app), sum.to_string(), sum)
                });
                tool_result(
                    if name == "irui_scene_texts" { st } else { it },
                    structured.then(|| sum.clone()),
                )
            }
            _ => return Err("Unknown tool"),
        })
    }
}

fn tool_result(text: impl AsRef<str>, structured: Option<Value>) -> Value {
    let mut r = json!({"content": [{"type": "text", "text": text.as_ref()}], "isError": false});
    if let Some(v) = structured {
        r["structuredContent"] = v;
    }
    r
}
fn tool_error(msg: &str) -> Value {
    json!({"content": [{"type": "text", "text": msg}], "isError": true})
}
fn rpc_error(id: &Value, code: i32, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

fn tools() -> Value {
    let mut list: Vec<Value> = [
        ("irui_version", "Report the IRUI version."),
        ("irui_features", "List enabled Cargo features."),
        (
            "irui_scene_texts",
            "Read the built-in counter demo texts and frame counts.",
        ),
        (
            "irui_inspect",
            "Inspect the built-in counter demo: viewport, texts and frame counts.",
        ),
    ]
    .into_iter()
    .map(|(n, d)| {
        json!({
            "name": n, "description": d,
            "inputSchema": {"type": "object", "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        })
    })
    .collect();
    list.push(json!({
        "name": "irui_replay",
        "description": "Replay inline events on a fresh built-in 400×300 counter. Returns the final accessibility tree; no files, pixels or host input.",
        "inputSchema": {
            "type": "object", "required": ["events"], "additionalProperties": false,
            "properties": {"events": {"type": "array", "maxItems": 256, "items": {"oneOf": [
                {"type": "object", "required": ["click"], "additionalProperties": false,
                 "properties": {"click": {"type": "array", "minItems": 2, "maxItems": 2,
                    "prefixItems": [{"type": "number", "minimum": 0, "exclusiveMaximum": 400},
                                    {"type": "number", "minimum": 0, "exclusiveMaximum": 300}]}}},
                {"type": "object", "required": ["key"], "additionalProperties": false,
                 "properties": {"key": {"enum": ["Tab", "BackTab", "Enter", "Space"]}}}
            ]}}}
        },
        "annotations": {"readOnlyHint": true, "openWorldHint": false}
    }));
    json!({"tools": list})
}

/// Read one message without letting a missing newline grow the buffer.
/// Drain an oversized record before resuming normal protocol operations.
fn read_frame(input: &mut impl BufRead, frame: &mut Vec<u8>) -> io::Result<Option<bool>> {
    frame.clear();
    let mut oversized = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Ok((oversized || !frame.is_empty()).then_some(oversized));
        }
        let nl = chunk.iter().position(|&b| b == b'\n');
        let len = nl.unwrap_or(chunk.len());
        if !oversized {
            if frame.len() + len > MAX_REQUEST_BYTES {
                oversized = true;
            } else {
                frame.extend_from_slice(&chunk[..len]);
            }
        }
        input.consume(len + usize::from(nl.is_some()));
        if nl.is_some() {
            return Ok(Some(oversized));
        }
    }
}

pub(crate) fn serve() -> io::Result<()> {
    let (mut server, mut stdin, mut stdout, mut frame) = (
        Server::new(),
        io::stdin().lock(),
        io::BufWriter::new(io::stdout().lock()),
        Vec::new(),
    );
    while let Some(oversized) = read_frame(&mut stdin, &mut frame)? {
        let res = if oversized {
            Some(rpc_error(&Value::Null, -32700, "Request exceeds 64 KiB"))
        } else if frame.iter().all(u8::is_ascii_whitespace) {
            None
        } else {
            server.handle(&frame)
        };
        if let Some(r) = res {
            serde_json::to_writer(&mut stdout, &r)?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framing_accepts_limit_and_drains_oversized_messages() {
        let mut bytes = vec![b' '; MAX_REQUEST_BYTES];
        bytes.push(b'\n');
        bytes.extend(std::iter::repeat_n(b'x', MAX_REQUEST_BYTES + 1));
        bytes.extend_from_slice(b"\n{}");
        let (mut reader, mut frame) = (io::BufReader::with_capacity(127, &bytes[..]), Vec::new());
        assert_eq!(read_frame(&mut reader, &mut frame).unwrap(), Some(false));
        assert_eq!(frame.len(), MAX_REQUEST_BYTES);
        assert_eq!(read_frame(&mut reader, &mut frame).unwrap(), Some(true));
        assert!(frame.len() <= MAX_REQUEST_BYTES);
        assert_eq!(read_frame(&mut reader, &mut frame).unwrap(), Some(false));
        assert_eq!(frame, b"{}");
        assert_eq!(read_frame(&mut reader, &mut frame).unwrap(), None);
    }
}
