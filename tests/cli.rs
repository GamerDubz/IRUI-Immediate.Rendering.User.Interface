//! End-to-end CLI and MCP stdio tests for the `irui` binary.
#![cfg(feature = "mcp")]

use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::SystemTime,
};

fn irui() -> Command {
    Command::new(env!("CARGO_BIN_EXE_irui"))
}

fn run_in(dir: Option<&Path>, args: &[&str]) -> Output {
    let mut cmd = irui();
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    cmd.args(args).output().unwrap()
}

fn ok_out(dir: Option<&Path>, args: &[&str]) -> Vec<u8> {
    let out = run_in(dir, args);
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    out.stdout
}

fn stdout_json(args: &[&str]) -> Value {
    serde_json::from_slice(&ok_out(None, args)).unwrap()
}

fn mcp(dir: Option<&Path>, lines: &[&str]) -> Vec<Value> {
    let mut cmd = irui();
    cmd.arg("mcp");
    if let Some(p) = dir {
        cmd.current_dir(p);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for l in lines {
            writeln!(stdin, "{l}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        Self::new_at(SystemTime::now())
    }
    fn new_at(t: SystemTime) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let ns = t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let p = std::env::temp_dir().join(format!(
            "irui-cli-{}-{ns}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#;
const INITED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
const RENDER: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"irui_render","arguments":{"path":"demo.ppm"}}}"#;
const PPM_HDR: &[u8] = b"P6\n400 300\n255\n";

#[test]
fn cli_metadata_render_and_errors() {
    assert!(String::from_utf8(ok_out(None, &["--help"]))
        .unwrap()
        .contains("inspect"));
    assert_eq!(
        String::from_utf8(ok_out(None, &["--version"]))
            .unwrap()
            .trim(),
        format!("irui {}", irui::VERSION)
    );
    assert_eq!(
        stdout_json(&["version", "--json"]),
        json!({"name": "irui", "version": irui::VERSION})
    );
    assert_eq!(
        stdout_json(&["features", "--json"]),
        json!({"features": irui::compiled_features()})
    );
    let s = stdout_json(&["inspect", "--json"]);
    assert_eq!(
        (
            &s["scene"],
            &s["width"],
            &s["height"],
            &s["texts"],
            &s["stats"]["frames"],
            &s["stats"]["skippedFrames"]
        ),
        (
            &json!("counter"),
            &json!(400),
            &json!(300),
            &json!(["count: 0", "+"]),
            &json!(1),
            &json!(0)
        )
    );
    assert!(s["stats"]["nodes"].as_u64().unwrap() > 0);
    let t = SystemTime::now();
    assert_ne!(TempDir::new_at(t).0, TempDir::new_at(t).0);

    let dir = TempDir::new();
    let path = "--preview é.ppm";
    let r: Value =
        serde_json::from_slice(&ok_out(Some(&dir.0), &["render", "--json", "--", path])).unwrap();
    assert_eq!((&r["path"], &r["stats"]), (&json!(path), &s["stats"]));
    let data = fs::read(dir.0.join(path)).unwrap();
    assert!(data.starts_with(PPM_HDR) && data.len() == PPM_HDR.len() + 400 * 300 * 3);

    let dir = TempDir::new();
    for args in [
        &["version", "extra"][..],
        &["render", "unexpected.ppm", "extra"],
        &["render", "--unknown"],
        &["mcp", "extra"],
    ] {
        let out = run_in(Some(&dir.0), args);
        assert!(
            out.status.code() == Some(2) && out.stdout.is_empty() && !out.stderr.is_empty(),
            "{out:?}"
        );
    }
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
    let out = run_in(Some(&dir.0), &["render", "--json", "missing/preview.ppm"]);
    assert!(
        out.status.code() == Some(1)
            && out.stdout.is_empty()
            && String::from_utf8_lossy(&out.stderr).contains("writing")
    );
    assert!(String::from_utf8(ok_out(Some(&dir.0), &["inspect"]))
        .unwrap()
        .contains("count: 0"));
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);

    #[cfg(unix)]
    {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let out = irui()
            .current_dir(&dir.0)
            .arg("render")
            .arg(OsStr::from_bytes(b"frame-\xff.ppm"))
            .output()
            .unwrap();
        assert!(
            out.status.code() == Some(2)
                && out.stdout.is_empty()
                && String::from_utf8_lossy(&out.stderr).contains("must be valid UTF-8")
        );
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
    }
}

#[test]
fn cli_replay_bounds_and_image_formats() {
    let dir = TempDir::new();
    let replay = |img: &str| ok_out(Some(&dir.0), &["replay", "trace.json", img]);
    fs::write(dir.0.join("trace.json"), b"[]").unwrap();
    let base: Value = serde_json::from_slice(&replay("initial.ppm")).unwrap();
    let r = &base["nodes"][1]["rect"];
    let (x, y) = (
        r[0].as_f64().unwrap() + r[2].as_f64().unwrap() / 2.0,
        r[1].as_f64().unwrap() + r[3].as_f64().unwrap() / 2.0,
    );
    fs::write(
        dir.0.join("trace.json"),
        json!([{"click": [x, y]}, {"key": "Tab"}, {"key": "Enter"}]).to_string(),
    )
    .unwrap();

    let insp = ok_out(Some(&dir.0), &["inspect", "--trace", "trace.json"]);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    let out = replay("first.ppm");
    assert!(insp == out && out == replay("second.ppm"));
    let rep: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(
        (
            &rep["scene"],
            &rep["events"],
            rep["nodes"].as_array().unwrap().len()
        ),
        (&json!("counter"), &json!(3), 2)
    );
    assert_eq!(
        (
            &rep["nodes"][0]["id"],
            &rep["nodes"][0]["role"],
            &rep["nodes"][0]["label"],
            &rep["nodes"][0]["parent"]
        ),
        (&json!(0), &json!("text"), &json!("count: 2"), &Value::Null)
    );
    assert_eq!(
        (
            &rep["nodes"][1]["id"],
            &rep["nodes"][1]["role"],
            &rep["nodes"][1]["label"],
            &rep["nodes"][1]["parent"],
            &rep["nodes"][1]["focused"]
        ),
        (
            &json!(1),
            &json!("button"),
            &json!("+"),
            &Value::Null,
            &json!(true)
        )
    );
    let px = fs::read(dir.0.join("first.ppm")).unwrap();
    assert!(
        px.starts_with(PPM_HDR)
            && px.len() == PPM_HDR.len() + 400 * 300 * 3
            && px == fs::read(dir.0.join("second.ppm")).unwrap()
            && px != fs::read(dir.0.join("initial.ppm")).unwrap()
    );

    let dir = TempDir::new();
    let (trace, img) = (dir.0.join("trace.json"), dir.0.join("image.ppm"));
    for (bad, msg) in [
        ("[".into(), "invalid replay trace"),
        (
            r#"[{"key":"Tab"},{"click":[400,0]}]"#.into(),
            "invalid replay event 2",
        ),
        (
            r#"[{"click":[399.999999,0]}]"#.into(),
            "invalid replay event 1",
        ),
        (
            r#"[{"click":[0,299.999999]}]"#.into(),
            "invalid replay event 1",
        ),
        (
            json!(vec![json!({"key":"Space"}); 257]).to_string(),
            "256 events",
        ),
        (" ".repeat(64 * 1024 + 1), "64 KiB"),
    ] {
        fs::write(&trace, bad).unwrap();
        let out = run_in(Some(&dir.0), &["replay", "trace.json", "image.ppm"]);
        assert!(
            out.status.code() == Some(2)
                && out.stdout.is_empty()
                && String::from_utf8_lossy(&out.stderr).contains(msg)
                && !img.exists(),
            "{out:?}"
        );
        let i = run_in(Some(&dir.0), &["inspect", "--trace", "trace.json"]);
        assert_eq!(
            (i.status, i.stdout, i.stderr),
            (out.status, out.stdout, out.stderr)
        );
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }
    fs::write(&trace, b"[]").unwrap();
    fs::write(&img, b"previous image").unwrap();
    for target in ["trace.json", "image.ppm"] {
        let out = run_in(Some(&dir.0), &["replay", "trace.json", target]);
        assert!(
            out.status.code() == Some(1)
                && out.stdout.is_empty()
                && String::from_utf8_lossy(&out.stderr).contains("writing replay image")
        );
    }
    assert_eq!(
        (fs::read(&trace).unwrap(), fs::read(&img).unwrap()),
        (b"[]".to_vec(), b"previous image".to_vec())
    );

    #[cfg(feature = "png-output")]
    {
        let dir = TempDir::new();
        fs::write(
            dir.0.join("trace.json"),
            r#"[{"key":"Tab"},{"key":"Enter"}]"#,
        )
        .unwrap();
        for args in [&["render", "--json"][..], &["replay", "trace.json"]] {
            let run = |n| {
                irui()
                    .current_dir(&dir.0)
                    .args(args)
                    .arg(n)
                    .output()
                    .unwrap()
            };
            for n in ["frame.ppm", "frame.PNG"] {
                assert!(run(n).status.success());
            }
            if args[0] == "replay" {
                assert_eq!(run("frame.PNG").status.code(), Some(1));
            }
            let ppm = fs::read(dir.0.join("frame.ppm")).unwrap();
            let mut dec = png::Decoder::new(std::io::BufReader::new(
                fs::File::open(dir.0.join("frame.PNG")).unwrap(),
            ))
            .read_info()
            .unwrap();
            let mut buf = vec![0; dec.output_buffer_size().unwrap()];
            let f = dec.next_frame(&mut buf).unwrap();
            assert_eq!(
                (f.width, f.height, f.color_type, &buf[..f.buffer_size()]),
                (
                    400,
                    300,
                    png::ColorType::Rgb,
                    ppm.strip_prefix(PPM_HDR).unwrap()
                )
            );
            for n in ["frame.ppm", "frame.PNG"] {
                fs::remove_file(dir.0.join(n)).unwrap();
            }
        }
    }
    #[cfg(not(feature = "png-output"))]
    {
        let dir = TempDir::new();
        let file = dir.0.join("frame.png");
        fs::write(&file, b"existing file").unwrap();
        let out = run_in(Some(&dir.0), &["render", "frame.png"]);
        assert!(
            out.status.code() == Some(1)
                && String::from_utf8_lossy(&out.stderr).contains("requires the png-output")
                && fs::read(file).unwrap() == b"existing file"
        );
    }
}

#[test]
fn mcp_stdio_negotiation_errors_batches_and_replay() {
    let r = mcp(
        None,
        &[
            r#"{"jsonrpc":"2.0","id":"before","method":"tools/list"}"#,
            INIT,
            INITED,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"irui_version","arguments":{}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"irui_features"}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"irui_scene_texts"}}"#,
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"irui_inspect"}}"#,
            RENDER,
        ],
    );
    assert_eq!(
        (
            r.len(),
            &r[0]["error"]["code"],
            &r[1]["result"]["protocolVersion"],
            &r[1]["result"]["serverInfo"]["version"],
            &r[1]["result"]["serverInfo"]["name"]
        ),
        (
            8,
            &json!(-32002),
            &json!("2025-11-25"),
            &json!(irui::VERSION),
            &json!("irui")
        )
    );
    let tools = r[2]["result"]["tools"].as_array().unwrap();
    assert_eq!(
        tools
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "irui_version",
            "irui_features",
            "irui_scene_texts",
            "irui_inspect",
            "irui_replay",
            "irui_attach",
            "irui_detach",
            "irui_tree",
            "irui_stats",
            "irui_screenshot",
            "irui_click",
            "irui_focus",
            "irui_scroll",
            "irui_type",
            "irui_key"
        ]
    );
    // Reading tools are read-only; tools that send input to the app are not.
    for t in tools {
        let name = t["name"].as_str().unwrap();
        let reads = !matches!(
            name,
            "irui_attach"
                | "irui_detach"
                | "irui_click"
                | "irui_focus"
                | "irui_scroll"
                | "irui_type"
                | "irui_key"
        );
        assert_eq!(t["annotations"]["readOnlyHint"], reads, "{name}");
    }
    assert_eq!(
        r[3]["result"]["structuredContent"]["version"],
        irui::VERSION
    );
    assert!(r[4]["result"]["structuredContent"]["features"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f == "mcp"));
    assert!(r[5]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("count: 0"));
    let sc = &r[6]["result"]["structuredContent"];
    assert_eq!(
        (
            &sc["width"],
            &sc["height"],
            &sc["stats"]["frames"],
            &sc["texts"][0]
        ),
        (&json!(400), &json!(300), &json!(1), &json!("count: 0"))
    );
    assert!(
        r[7]["error"]["code"] == -32602
            && r[7]["error"]["message"]
                .as_str()
                .unwrap()
                .contains("irui render PATH")
    );

    let r = mcp(
        None,
        &[
            "{",
            "[]",
            r#"{"jsonrpc":"2.0","id":false,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":"a\"b\u00e9","params":{"id":null,"method":"initialize"},"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":12,"method":"initialize","params":{}}"#,
            INITED,
            r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"irui_scene_texts"}}"#,
            r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"irui_version","arguments":[1]}}"#,
            r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"irui_version"}}"#,
            r#"{"jsonrpc":"2.0","id":15,"method":"unknown"}"#,
        ],
    );
    assert_eq!(
        (
            r.len(),
            &r[0]["error"]["code"],
            &r[1]["error"]["code"],
            &r[2]["error"]["code"],
            &r[3]["id"],
            &r[3]["result"],
            &r[4]["result"]["protocolVersion"],
            &r[5]["error"]["code"],
            r[6]["result"]["structuredContent"].is_null(),
            &r[7]["error"]["code"]
        ),
        (
            8,
            &json!(-32700),
            &json!(-32600),
            &json!(-32600),
            &json!("a\"bé"),
            &json!({}),
            &json!("2024-11-05"),
            &json!(-32602),
            true,
            &json!(-32601)
        )
    );

    let dir = TempDir::new();
    fs::write(dir.0.join("existing.ppm"), b"keep").unwrap();
    let r = mcp(
        Some(&dir.0),
        &[
            INIT,
            INITED,
            RENDER,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"irui_render","arguments":{"path":"existing.ppm"}}}"#,
        ],
    );
    assert!(
        r[1..].iter().all(|v| v["error"]["code"] == -32602)
            && !dir.0.join("demo.ppm").exists()
            && fs::read(dir.0.join("existing.ppm")).unwrap() == b"keep"
    );

    let r = mcp(
        None,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#,
            INITED,
            r#"[{"jsonrpc":"2.0","id":2,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":999}},{"jsonrpc":"2.0","id":"second","method":"tools/call","params":{"name":"irui_version"}}]"#,
            r#"[{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":999}}]"#,
        ],
    );
    let b = r[1].as_array().unwrap();
    assert_eq!(
        (
            r.len(),
            &r[0]["result"]["protocolVersion"],
            b.len(),
            &b[0]["id"],
            &b[1]["id"],
            b[1]["result"]["structuredContent"].is_null()
        ),
        (
            2,
            &json!("2025-03-26"),
            2,
            &json!(2),
            &json!("second"),
            true
        )
    );

    let call = |id: u32, arguments: Value| {
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"irui_replay","arguments":arguments}}).to_string()
    };
    let trace = json!([{"key": "Tab"}, {"key": "Enter"}]);
    let (good, bad, extra, fresh, many) = (
        call(4, json!({"events": trace})),
        call(5, json!({"events": [{"key": "Tab"}, {"key": "Escape"}]})),
        call(6, json!({"events": [], "path": "never.ppm"})),
        call(7, json!({"events": []})),
        call(8, json!({"events": vec![json!({"key": "Tab"}); 257]})),
    );
    let r = mcp(None, &[INIT, INITED, &good, &bad, &extra, &fresh, &many]);
    let snap = &r[1]["result"]["structuredContent"];
    assert!(
        snap["events"] == 2
            && snap["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["label"] == "count: 1")
    );
    assert_eq!(
        serde_json::from_str::<Value>(r[1]["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap(),
        *snap
    );
    assert!([2, 3, 5]
        .into_iter()
        .all(|i| r[i]["result"]["isError"] == true));
    assert!(
        r[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("event 2")
            && r[5]["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("256")
    );
    assert!(r[4]["result"]["structuredContent"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["label"] == "count: 0"));

    let legacy = mcp(
        None,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            INITED,
            &good,
        ],
    );
    assert!(
        legacy[1]["result"]["content"] == r[1]["result"]["content"]
            && legacy[1]["result"].get("structuredContent").is_none()
    );
    let p = dir.0.join("replay.json");
    fs::write(&p, trace.to_string()).unwrap();
    let out = irui()
        .args(["inspect", "--trace"])
        .arg(&p)
        .output()
        .unwrap();
    assert!(out.status.success() && serde_json::from_slice::<Value>(&out.stdout).unwrap() == *snap);
}
