#![cfg(feature = "mcp")]

use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command, time::SystemTime};

fn unui() -> Command {
    Command::new(env!("CARGO_BIN_EXE_unui"))
}

fn stdout_json(args: &[&str]) -> Value {
    let out = unui().args(args).output().expect("run unui");
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    serde_json::from_slice(&out.stdout).expect("single JSON document on stdout")
}

#[test]
fn help_and_version_are_discoverable() {
    let out = unui().arg("--help").output().unwrap();
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    assert!(String::from_utf8(out.stdout).unwrap().contains("inspect"));

    let out = unui().arg("--version").output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        format!("unui {}", unui::VERSION)
    );
}

#[test]
fn metadata_and_scene_have_typed_json_fields() {
    assert_eq!(
        stdout_json(&["version", "--json"]),
        json!({"name": "unui", "version": unui::VERSION})
    );
    assert_eq!(
        stdout_json(&["features", "--json"]),
        json!({"features": unui::compiled_features()})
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
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("unui-cli-{}-{stamp}", std::process::id()));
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
fn render_writes_valid_ppm_and_returns_structured_stats() {
    let dir = TempDir::new();
    let path = "--preview é.ppm";
    let out = unui()
        .current_dir(&dir.0)
        .args(["render", "--json", "--", path])
        .output()
        .expect("run unui render");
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
        let out = unui().current_dir(&dir.0).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(!out.stderr.is_empty());
    }
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);

    let out = unui()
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
    let out = unui().current_dir(&dir.0).arg("inspect").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("count: 0"));
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn non_utf8_render_path_fails_without_panicking() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let dir = TempDir::new();
    let out = unui()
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
