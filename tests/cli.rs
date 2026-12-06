//! `fusion` CLI + MCP stdio server (feature `mcp`, PLAN M9): spawns the
//! real binary and speaks newline-delimited JSON-RPC to it.

#![cfg(feature = "mcp")]

use std::io::Write;
use std::process::{Command, Stdio};

fn fusion(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_fusion"))
        .args(args)
        .output()
        .expect("run fusion binary")
}

#[test]
fn cli_version_and_features() {
    let out = fusion(&["version"]);
    assert!(out.status.success(), "version exit: {:?}", out.status);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("fusion-ui"), "version output: {text}");

    let out = fusion(&["features"]);
    assert!(out.status.success(), "features exit: {:?}", out.status);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("mcp"), "features output: {text}");

    let out = fusion(&["nonsense"]);
    assert_eq!(out.status.code(), Some(2), "unknown subcommand exits 2");
}

#[test]
fn mcp_stdio_only_exposes_read_only_tools() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fusion"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn fusion mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    for line in [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"fusion_version","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"fusion_scene_texts","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"fusion_render","arguments":{}}}"#,
    ] {
        writeln!(stdin, "{line}").expect("write request");
    }
    drop(stdin); // EOF: server exits after answering
    let out = child.wait_with_output().expect("wait for fusion mcp");
    assert!(out.status.success(), "mcp exit: {:?}", out.status);
    let text = String::from_utf8_lossy(&out.stdout);

    // Five responses (the notification gets none), ids echoed in order.
    let responses: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(responses.len(), 5, "responses: {text}");
    for (resp, id) in responses.iter().zip([1, 2, 3, 4, 5]) {
        assert!(
            resp.contains(&format!("\"id\":{id}")),
            "response for id {id}: {resp}"
        );
    }
    assert!(
        text.contains("\"protocolVersion\":\"2024-11-05\""),
        "{text}"
    );
    assert!(!responses[1].contains("fusion_render"), "{}", responses[1]);
    assert!(
        responses[4].contains(r#""code":-32602"#),
        "{}",
        responses[4]
    );
    assert!(text.contains("fusion_version"), "{text}");
    assert!(text.contains("fusion_scene_texts"), "{text}");
    assert!(text.contains("count: 0"), "demo scene texts: {text}");
    assert!(text.contains("fusion-ui"), "version tool result: {text}");
}

#[test]
fn cli_can_render_to_an_explicit_output_path() {
    let dir = std::env::temp_dir().join(format!(
        "fusion-cli-render-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("preview.ppm");
    let out = fusion(&["render", path.to_str().unwrap()]);
    let preview = std::fs::read(&path);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
    assert!(preview.unwrap().starts_with(b"P6\n400 300\n255\n"));
}
