//! Bounded MCP stdio adapter for the built-in headless demo, not a remote
//! control surface for arbitrary local apps. Stdout is JSON-RPC only.

use super::demo::{
    demo_app, features, features_json, inspect_json, scene_texts, version, version_json,
};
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
    demo: Option<(String, Value)>,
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
        let request: Value = match serde_json::from_slice(bytes) {
            Ok(value) => value,
            Err(_) => return Some(rpc_error(&Value::Null, -32700, "Parse error")),
        };
        match request {
            Value::Array(batch) if self.protocol == BATCH_PROTOCOL => {
                if batch.is_empty() || batch.len() > MAX_BATCH_MESSAGES {
                    return Some(rpc_error(
                        &Value::Null,
                        -32600,
                        "Expected 1 to 64 batch messages",
                    ));
                }
                let responses: Vec<_> = batch
                    .iter()
                    .filter_map(|request| self.handle_message(request))
                    .collect();
                (!responses.is_empty()).then_some(Value::Array(responses))
            }
            request => self.handle_message(&request),
        }
    }

    fn handle_message(&mut self, request: &Value) -> Option<Value> {
        let Some(request) = request.as_object() else {
            return Some(rpc_error(
                &Value::Null,
                -32600,
                "Expected a JSON-RPC request object",
            ));
        };
        let id = request.get("id");
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            return Some(rpc_error(&Value::Null, -32600, "Invalid JSON-RPC request"));
        };
        if request.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || id.is_some_and(|id| !valid_id(id))
        {
            return Some(rpc_error(&Value::Null, -32600, "Invalid JSON-RPC request"));
        }
        let Some(id) = id else {
            if method == "notifications/initialized"
                && self.phase == Phase::Initializing
                && request.get("params").is_none_or(Value::is_object)
            {
                self.phase = Phase::Ready;
            }
            return None;
        };
        let params = match request.get("params") {
            None => None,
            Some(Value::Object(params)) => Some(params),
            _ => return Some(rpc_error(id, -32602, "Expected an object in params")),
        };
        let result = match method {
            "initialize" if self.phase != Phase::New => {
                return Some(rpc_error(id, -32600, "Server already initialized"))
            }
            "initialize" => {
                // Accept the previous IRUI client's empty initialize as the
                // legacy version; otherwise negotiate only known revisions.
                let requested = match params.and_then(|p| p.get("protocolVersion")) {
                    None => "2024-11-05",
                    Some(Value::String(version)) => version.as_str(),
                    _ => return Some(rpc_error(id, -32602, "Expected string protocolVersion")),
                };
                self.protocol = PROTOCOLS
                    .iter()
                    .copied()
                    .find(|&v| v == requested)
                    .unwrap_or(PROTOCOLS[0]);
                self.phase = Phase::Initializing;
                json!({
                    "protocolVersion": self.protocol,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "irui", "version": irui::VERSION}
                })
            }
            "ping" => json!({}),
            "tools/list" | "tools/call" if self.phase != Phase::Ready => {
                return Some(rpc_error(id, -32002, "Awaiting MCP initialization"));
            }
            "tools/list" => tools(),
            "tools/call" => match self.call(params) {
                Ok(value) => value,
                Err(message) => return Some(rpc_error(id, -32602, message)),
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
        let args = match params.get("arguments") {
            None => None,
            Some(Value::Object(args)) => Some(args),
            _ => return Err("Expected an object in arguments"),
        };
        if matches!(name, "irui_render" | "fusion_render") {
            return Err("MCP is read-only; use irui render PATH for an explicit local export");
        }
        if args.is_some_and(|args| !args.is_empty()) {
            return Err("This tool takes no arguments");
        }
        let (text, structured) = match name {
            "irui_version" | "fusion_version" => (version(), version_json()),
            "irui_features" | "fusion_features" => (features(), features_json()),
            "irui_scene_texts" | "irui_inspect" | "fusion_scene_texts" | "fusion_inspect" => {
                // The demo has no inputs or external state. Build it once
                // and serve snapshots without rerunning layout or paint.
                let (legacy_text, summary) = self.demo.get_or_insert_with(|| {
                    let app = demo_app();
                    (scene_texts(&app), inspect_json(&app))
                });
                let text = if matches!(name, "irui_scene_texts" | "fusion_scene_texts") {
                    legacy_text.clone()
                } else {
                    summary.to_string()
                };
                (text, summary.clone())
            }
            _ => return Err("Unknown tool"),
        };
        let mut result = json!({"content": [{"type": "text", "text": text}], "isError": false});
        if self.protocol >= "2025-06-18" {
            result["structuredContent"] = structured;
        }
        Ok(result)
    }
}

fn valid_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}

fn rpc_error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn tools() -> Value {
    const TOOLS: [(&str, &str); 4] = [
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
    ];
    let tools = TOOLS.map(|(name, description)| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {"type": "object", "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        })
    });
    json!({"tools": tools})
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
        let newline = chunk.iter().position(|&b| b == b'\n');
        let len = newline.unwrap_or(chunk.len());
        if !oversized {
            if frame.len() + len > MAX_REQUEST_BYTES {
                oversized = true;
            } else {
                frame.extend_from_slice(&chunk[..len]);
            }
        }
        input.consume(len + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(Some(oversized));
        }
    }
}

pub(crate) fn serve() -> io::Result<()> {
    let mut server = Server::new();
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let mut frame = Vec::new();
    while let Some(oversized) = read_frame(&mut stdin, &mut frame)? {
        let response = if oversized {
            Some(rpc_error(&Value::Null, -32700, "Request exceeds 64 KiB"))
        } else if frame.iter().all(u8::is_ascii_whitespace) {
            None
        } else {
            server.handle(&frame)
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut stdout, &response)?;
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
        let mut reader = io::BufReader::with_capacity(127, &bytes[..]);
        let mut frame = Vec::new();
        assert_eq!(read_frame(&mut reader, &mut frame).unwrap(), Some(false));
        assert_eq!(frame.len(), MAX_REQUEST_BYTES);
        assert_eq!(read_frame(&mut reader, &mut frame).unwrap(), Some(true));
        assert!(frame.len() <= MAX_REQUEST_BYTES);
        assert_eq!(read_frame(&mut reader, &mut frame).unwrap(), Some(false));
        assert_eq!(frame, b"{}");
        assert_eq!(read_frame(&mut reader, &mut frame).unwrap(), None);
    }
}
