//! Environment diagnostics for `irui doctor`.

use serde_json::json;
use std::ffi::OsString;
use std::io::{self, Write};
use std::process::Command;

const MSRV: (u32, u32) = (1, 96);

fn tool_version(bin: &str) -> Option<String> {
    let out = Command::new(bin).arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn parse_rustc_minor(version_line: &str) -> Option<(u32, u32)> {
    let ver = version_line.split_whitespace().nth(1)?;
    let mut parts = ver.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

fn probe_gpu() -> Option<bool> {
    #[cfg(feature = "window")]
    {
        Some(irui::WgpuRenderer::probe_offscreen_device().is_ok())
    }
    #[cfg(not(feature = "window"))]
    {
        None
    }
}

pub(super) fn run(args: &[OsString]) -> Result<(), (u8, String)> {
    let as_json = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return Err((2, "expected only the optional --json flag".into())),
    };

    let rustc = tool_version("rustc");
    let cargo = tool_version("cargo");
    let rustc_ver = rustc.as_deref().and_then(parse_rustc_minor);
    let msrv_ok = rustc_ver.is_some_and(|v| v >= MSRV);
    let gpu_adapter = probe_gpu();
    let features = irui::compiled_features();
    let healthy = rustc.is_some() && cargo.is_some() && msrv_ok;

    let mut out = io::stdout().lock();
    if as_json {
        let payload = json!({
            "version": irui::VERSION,
            "msrv": format!("{}.{}", MSRV.0, MSRV.1),
            "msrvOk": msrv_ok,
            "rustc": rustc,
            "cargo": cargo,
            "features": features,
            "gpuAdapter": gpu_adapter,
            "healthy": healthy,
        });
        writeln!(out, "{payload}").map_err(|e| (1, e.to_string()))?;
    } else {
        let mark = |ok: bool| if ok { "[ok]" } else { "[!!]" };
        writeln!(out, "irui {} doctor", irui::VERSION).map_err(|e| (1, e.to_string()))?;
        writeln!(
            out,
            "  {} rustc: {} (MSRV {}.{})",
            mark(msrv_ok),
            rustc.as_deref().unwrap_or("not found"),
            MSRV.0,
            MSRV.1
        )
        .map_err(|e| (1, e.to_string()))?;
        writeln!(
            out,
            "  {} cargo: {}",
            mark(cargo.is_some()),
            cargo.as_deref().unwrap_or("not found")
        )
        .map_err(|e| (1, e.to_string()))?;
        writeln!(
            out,
            "  [ok] features: {}",
            if features.is_empty() {
                "(none)".to_owned()
            } else {
                features.join(", ")
            }
        )
        .map_err(|e| (1, e.to_string()))?;
        match gpu_adapter {
            Some(true) => writeln!(out, "  [ok] gpu adapter: detected"),
            Some(false) => writeln!(
                out,
                "  [--] gpu adapter: none detected (use --features softbuffer for CPU fallback)"
            ),
            None => writeln!(
                out,
                "  [--] gpu adapter: skipped (window feature not compiled into this CLI build)"
            ),
        }
        .map_err(|e| (1, e.to_string()))?;
    }

    if healthy {
        Ok(())
    } else {
        Err((1, "toolchain check failed".into()))
    }
}
