//! Exercise the real MCP server across stdio, not just its request handler.

#![cfg(feature = "mcp")]

use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn mcp(path: Option<&Path>, lines: &[&str]) -> Vec<Value> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_irui"));
    command.arg("mcp");
    if let Some(path) = path {
        command.current_dir(path);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn irui mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    for line in lines {
        writeln!(stdin, "{line}").expect("write request");
    }
    drop(stdin);
    let out = child.wait_with_output().expect("wait for irui mcp");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).expect("stdout is UTF-8");
    stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("stdout contains only JSON-RPC"))
        .collect()
}

const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#;
const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
const LIST: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
const RENDER: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"irui_render","arguments":{"path":"demo.ppm"}}}"#;

#[test]
fn mcp_stdio_negotiates_and_inspects_without_writing_by_default() {
    let responses = mcp(
        None,
        &[
            r#"{"jsonrpc":"2.0","id":"before","method":"tools/list"}"#,
            INITIALIZE,
            INITIALIZED,
            LIST,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"irui_version","arguments":{}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"irui_features"}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"irui_scene_texts"}}"#,
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"irui_inspect"}}"#,
            RENDER,
        ],
    );
    assert_eq!(responses.len(), 8, "initialized is a notification");
    assert_eq!(responses[0]["error"]["code"], -32002);
    let handshake = &responses[1]["result"];
    assert_eq!(handshake["protocolVersion"], "2025-11-25");
    assert_eq!(handshake["serverInfo"]["version"], irui::VERSION);
    assert_eq!(handshake["serverInfo"]["name"], "irui");
    let tools = responses[2]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 5);
    assert_eq!(
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "irui_version",
            "irui_features",
            "irui_scene_texts",
            "irui_inspect",
            "irui_replay"
        ]
    );
    assert!(tools
        .iter()
        .all(|tool| tool["annotations"]["readOnlyHint"] == true));
    assert_eq!(
        responses[3]["result"]["structuredContent"]["version"],
        irui::VERSION
    );
    let features = responses[4]["result"]["structuredContent"]["features"]
        .as_array()
        .unwrap();
    assert!(features.iter().any(|feature| feature == "mcp"));
    assert!(responses[5]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("count: 0"));
    let scene = &responses[6]["result"]["structuredContent"];
    assert_eq!(scene["width"], 400);
    assert_eq!(scene["height"], 300);
    assert_eq!(scene["stats"]["frames"], 1);
    assert_eq!(scene["texts"][0], "count: 0");
    assert_eq!(responses[7]["error"]["code"], -32602);
    assert!(responses[7]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("irui render PATH"));
}

#[test]
fn mcp_stdio_handles_malformed_requests_and_preserves_ids() {
    let responses = mcp(
        None,
        &[
            "{",
            r#"[]"#,
            r#"{"jsonrpc":"2.0","id":false,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":"a\"b\u00e9","params":{"id":null,"method":"initialize"},"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":12,"method":"initialize","params":{}}"#,
            INITIALIZED,
            r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"irui_scene_texts"}}"#,
            r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"irui_version","arguments":[1]}}"#,
            r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"irui_version"}}"#,
            r#"{"jsonrpc":"2.0","id":15,"method":"unknown"}"#,
        ],
    );
    assert_eq!(responses.len(), 8);
    assert_eq!(responses[0]["error"]["code"], -32700);
    assert_eq!(responses[1]["error"]["code"], -32600);
    assert_eq!(responses[2]["error"]["code"], -32600);
    assert_eq!(responses[3]["id"], "a\"bé");
    assert_eq!(responses[3]["result"], json!({}));
    assert_eq!(responses[4]["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(responses[5]["error"]["code"], -32602);
    assert!(responses[6]["result"]["structuredContent"].is_null());
    assert_eq!(responses[7]["error"]["code"], -32601);
}

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let name = format!("irui-mcp-test-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir(&path).expect("new temp directory");
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn mcp_rejects_render_calls_without_creating_or_replacing_files() {
    let dir = TempDir::new();
    std::fs::write(dir.0.join("existing.ppm"), b"keep").unwrap();
    let existing = r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"irui_render","arguments":{"path":"existing.ppm"}}}"#;
    let responses = mcp(Some(&dir.0), &[INITIALIZE, INITIALIZED, RENDER, existing]);
    for response in &responses[1..] {
        assert_eq!(response["error"]["code"], -32602);
    }
    assert!(!dir.0.join("demo.ppm").exists());
    assert_eq!(std::fs::read(dir.0.join("existing.ppm")).unwrap(), b"keep");
}

#[test]
fn mcp_2025_03_26_handles_batch_requests() {
    let initialize = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#;
    let batch = r#"[{"jsonrpc":"2.0","id":2,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":999}},{"jsonrpc":"2.0","id":"second","method":"tools/call","params":{"name":"irui_version"}}]"#;
    let notifications_only =
        r#"[{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":999}}]"#;
    let responses = mcp(None, &[initialize, INITIALIZED, batch, notifications_only]);
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["result"]["protocolVersion"], "2025-03-26");
    let batch = responses[1].as_array().unwrap();
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0]["id"], 2);
    assert_eq!(batch[1]["id"], "second");
    assert!(batch[1]["result"]["structuredContent"].is_null());
}

#[test]
fn mcp_inline_replay_matches_cli_and_reports_fixable_errors() {
    let replay = |id: u32, arguments: Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": "irui_replay", "arguments": arguments}})
        .to_string()
    };
    let trace = json!([{"key": "Tab"}, {"key": "Enter"}]);
    let good = replay(4, json!({"events": trace}));
    let bad = replay(5, json!({"events": [{"key": "Tab"}, {"key": "Escape"}]}));
    let extra = replay(6, json!({"events": [], "path": "never.ppm"}));
    let fresh = replay(7, json!({"events": []}));
    let too_many = replay(8, json!({"events": vec![json!({"key": "Tab"}); 257]}));
    let result = mcp(
        None,
        &[
            INITIALIZE,
            INITIALIZED,
            &good,
            &bad,
            &extra,
            &fresh,
            &too_many,
        ],
    );
    let snapshot = &result[1]["result"]["structuredContent"];
    assert_eq!(snapshot["events"], 2);
    assert!(snapshot["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|node| node["label"] == "count: 1"));
    assert_eq!(
        serde_json::from_str::<Value>(result[1]["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap(),
        *snapshot
    );
    for i in [2, 3, 5] {
        assert_eq!(result[i]["result"]["isError"], true);
    }
    assert!(result[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("event 2"));
    assert!(result[5]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("256"));
    assert!(result[4]["result"]["structuredContent"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|node| node["label"] == "count: 0"));
    let legacy_init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let legacy = mcp(None, &[legacy_init, INITIALIZED, &good]);
    assert_eq!(
        legacy[1]["result"]["content"],
        result[1]["result"]["content"]
    );
    assert!(legacy[1]["result"].get("structuredContent").is_none());
    let path = std::env::temp_dir().join(format!("irui-mcp-replay-{}.json", std::process::id()));
    std::fs::write(&path, trace.to_string()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_irui"))
        .args(["inspect", "--trace"])
        .arg(&path)
        .output()
        .unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(output.status.success(), "{:?}", output);
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        *snapshot
    );
}
