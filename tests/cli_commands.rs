#![cfg(feature = "mcp")]

use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::SystemTime,
};

fn irui() -> Command {
    Command::new(env!("CARGO_BIN_EXE_irui"))
}

fn stdout_json(args: &[&str]) -> Value {
    let out = irui().args(args).output().expect("run irui");
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    serde_json::from_slice(&out.stdout).expect("single JSON document on stdout")
}

#[test]
fn help_and_version_are_discoverable() {
    let out = irui().arg("--help").output().unwrap();
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    assert!(String::from_utf8(out.stdout).unwrap().contains("inspect"));

    let out = irui().arg("--version").output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        format!("irui {}", irui::VERSION)
    );
}

#[test]
fn metadata_and_scene_have_typed_json_fields() {
    assert_eq!(
        stdout_json(&["version", "--json"]),
        json!({"name": "irui", "version": irui::VERSION})
    );
    assert_eq!(
        stdout_json(&["features", "--json"]),
        json!({"features": irui::compiled_features()})
    );
    let scene = stdout_json(&["inspect", "--json"]);
    assert_eq!(scene["scene"], "counter");
    assert_eq!(scene["width"], 400);
    assert_eq!(scene["height"], 300);
    assert_eq!(scene["texts"], json!(["count: 0", "+"]));
    assert_eq!(scene["stats"]["frames"], 1);
    assert_eq!(scene["stats"]["skippedFrames"], 0);
    assert!(scene["stats"]["nodes"].as_u64().unwrap() > 0);
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        Self::new_at(SystemTime::now())
    }

    fn new_at(time: SystemTime) -> Self {
        static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);
        let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let stamp = time
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "irui-cli-{}-{stamp}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn temporary_directories_are_distinct_with_the_same_clock_tick() {
    let time = SystemTime::now();
    let first = TempDir::new_at(time);
    let second = TempDir::new_at(time);
    assert_ne!(first.0, second.0);
}

#[test]
fn render_writes_valid_ppm_and_returns_structured_stats() {
    let dir = TempDir::new();
    let path = "--preview é.ppm";
    let out = irui()
        .current_dir(&dir.0)
        .args(["render", "--json", "--", path])
        .output()
        .expect("run irui render");
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let rendered: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rendered["path"], path);
    assert_eq!(
        rendered["stats"],
        stdout_json(&["inspect", "--json"])["stats"]
    );
    let contents = fs::read(dir.0.join(path)).unwrap();
    let header = b"P6\n400 300\n255\n";
    assert!(contents.starts_with(header));
    assert_eq!(contents.len(), header.len() + 400 * 300 * 3);
}

#[test]
fn invalid_args_do_not_write_or_serve_and_io_errors_stay_off_stdout() {
    let dir = TempDir::new();
    for args in [
        &["version", "extra"][..],
        &["render", "unexpected.ppm", "extra"],
        &["render", "--unknown"],
        &["mcp", "extra"],
    ] {
        let out = irui().current_dir(&dir.0).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(!out.stderr.is_empty());
    }
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);

    let out = irui()
        .current_dir(&dir.0)
        .args(["render", "--json", "missing/preview.ppm"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("writing"));
}

#[test]
fn inspect_leaves_the_working_directory_untouched() {
    let dir = TempDir::new();
    let out = irui().current_dir(&dir.0).arg("inspect").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("count: 0"));
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn non_utf8_render_path_fails_without_panicking() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let dir = TempDir::new();
    let out = irui()
        .current_dir(&dir.0)
        .arg("render")
        .arg(OsStr::from_bytes(b"frame-\xff.ppm"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("must be valid UTF-8"));
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
fn replays_pointer_and_keyboard_into_byte_identical_exports() {
    let dir = TempDir::new();
    let replay = |image: &str| {
        let out = irui()
            .current_dir(&dir.0)
            .args(["replay", "trace.json", image])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        out.stdout
    };

    fs::write(dir.0.join("trace.json"), b"[]").unwrap();
    let baseline: Value = serde_json::from_slice(&replay("initial.ppm")).unwrap();
    let rect = &baseline["nodes"][1]["rect"];
    let x = rect[0].as_f64().unwrap() + rect[2].as_f64().unwrap() / 2.0;
    let y = rect[1].as_f64().unwrap() + rect[3].as_f64().unwrap() / 2.0;
    fs::write(
        dir.0.join("trace.json"),
        json!([{"click": [x, y]}, {"key": "Tab"}, {"key": "Enter"}]).to_string(),
    )
    .unwrap();

    let inspection = irui()
        .current_dir(&dir.0)
        .args(["inspect", "--trace", "trace.json"])
        .output()
        .unwrap();
    assert!(inspection.status.success(), "{inspection:?}");
    assert!(inspection.stderr.is_empty());
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    let output = replay("first.ppm");
    assert_eq!(inspection.stdout, output);
    assert_eq!(output, replay("second.ppm"));
    let report: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(report["scene"], "counter");
    assert_eq!(report["events"], 3);
    assert_eq!(report["nodes"][0]["id"], 0);
    assert_eq!(report["nodes"][0]["role"], "text");
    assert_eq!(report["nodes"][0]["label"], "count: 2");
    assert_eq!(report["nodes"][0]["parent"], Value::Null);
    assert_eq!(report["nodes"][1]["id"], 1);
    assert_eq!(report["nodes"][1]["role"], "button");
    assert_eq!(report["nodes"][1]["label"], "+");
    assert_eq!(report["nodes"][1]["parent"], Value::Null);
    assert_eq!(report["nodes"][1]["focused"], true);
    assert_eq!(report["nodes"].as_array().unwrap().len(), 2);

    let pixels = fs::read(dir.0.join("first.ppm")).unwrap();
    let header = b"P6\n400 300\n255\n";
    assert!(pixels.starts_with(header));
    assert_eq!(pixels.len(), header.len() + 400 * 300 * 3);
    assert_eq!(pixels, fs::read(dir.0.join("second.ppm")).unwrap());
    assert_ne!(pixels, fs::read(dir.0.join("initial.ppm")).unwrap());
}

#[test]
fn replay_bounds_input_and_never_overwrites_a_file() {
    let dir = TempDir::new();
    let trace = dir.0.join("trace.json");
    let image = dir.0.join("image.ppm");
    let replay = |output: &str| {
        irui()
            .current_dir(&dir.0)
            .args(["replay", "trace.json", output])
            .output()
            .unwrap()
    };
    for (bad, message) in [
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
        let out = replay("image.ppm");
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains(message));
        assert!(!image.exists());
        let inspected = irui()
            .current_dir(&dir.0)
            .args(["inspect", "--trace", "trace.json"])
            .output()
            .unwrap();
        assert_eq!(inspected.status, out.status);
        assert_eq!(inspected.stdout, out.stdout);
        assert_eq!(inspected.stderr, out.stderr);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }
    fs::write(&trace, b"[]").unwrap();
    fs::write(&image, b"previous image").unwrap();
    for target in ["trace.json", "image.ppm"] {
        let out = replay(target);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("writing replay image"));
    }
    assert_eq!(fs::read(&trace).unwrap(), b"[]");
    assert_eq!(fs::read(&image).unwrap(), b"previous image");
}

#[cfg(feature = "png-output")]
#[test]
fn png_matches_ppm_pixels_for_render_and_replay() {
    let dir = TempDir::new();
    fs::write(
        dir.0.join("trace.json"),
        r#"[{"key":"Tab"},{"key":"Enter"}]"#,
    )
    .unwrap();
    for args in [&["render", "--json"][..], &["replay", "trace.json"]] {
        let run = |name| {
            irui()
                .current_dir(&dir.0)
                .args(args)
                .arg(name)
                .output()
                .unwrap()
        };
        for name in ["frame.ppm", "frame.PNG"] {
            let out = run(name);
            assert!(out.status.success(), "{out:?}");
        }
        if args[0] == "replay" {
            assert_eq!(run("frame.PNG").status.code(), Some(1));
        }
        let ppm = fs::read(dir.0.join("frame.ppm")).unwrap();
        let decoder = png::Decoder::new(std::io::BufReader::new(
            fs::File::open(dir.0.join("frame.PNG")).unwrap(),
        ));
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((frame.width, frame.height), (400, 300));
        assert_eq!(frame.color_type, png::ColorType::Rgb);
        assert_eq!(
            &pixels[..frame.buffer_size()],
            ppm.strip_prefix(b"P6\n400 300\n255\n").unwrap()
        );
        for name in ["frame.ppm", "frame.PNG"] {
            fs::remove_file(dir.0.join(name)).unwrap();
        }
    }
}

#[cfg(not(feature = "png-output"))]
#[test]
fn png_path_requires_feature_and_does_not_touch_existing_file() {
    let dir = TempDir::new();
    let file = dir.0.join("frame.png");
    fs::write(&file, b"existing file").unwrap();
    let out = irui()
        .current_dir(&dir.0)
        .args(["render", "frame.png"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("requires the png-output"));
    assert_eq!(fs::read(file).unwrap(), b"existing file");
}
