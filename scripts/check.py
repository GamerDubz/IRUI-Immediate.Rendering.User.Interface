"""Run the same fail-fast gates locally and in CI."""

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TOOLCHAIN = ["+stable-x86_64-pc-windows-msvc"] if sys.platform == "win32" else ["+stable"]


def exit_code(*command: str) -> int:
    print(" ".join(command), flush=True)
    return subprocess.run(command, cwd=ROOT).returncode


def run(*command: str) -> None:
    if code := exit_code(*command):
        raise SystemExit(code)


def check_windows_gpu(cargo: list[str]) -> None:
    tests = (
        "vello_gpu_backend::tests::irui_backend_renders_offscreen_frame",
        "vello_gpu_backend::tests::vello_gpu_shares_quad_pipeline_device",
    )
    command = [*cargo, "test", "--locked", "-p", "irui-backend-gpu", "--all-features"]
    harness = ["--test-threads=1", "--nocapture"]
    # Diagnose each offscreen case in a fresh process, even if another case crashes.
    results = [exit_code(*command, "--lib", test, "--", "--exact", *harness) for test in tests]
    results.append(exit_code(*command, "--", *harness, "--skip", tests[0], "--skip", tests[1]))
    if any(results):
        raise SystemExit(1)


def main() -> None:
    roadmap = (ROOT / "ROADMAP.md").read_text(encoding="utf-8")
    next_items = [line for line in roadmap.splitlines() if line.startswith("### \u23ed ")]
    if len(next_items) != 1:
        raise SystemExit(f"ROADMAP.md needs one next-item heading, found {len(next_items)}")
    cargo = ["cargo", *TOOLCHAIN]
    run(sys.executable, "scripts/check_manifests.py")
    run(sys.executable, ".claude/hooks/test_hooks.py")
    for target in ("wasm32-unknown-unknown", "thumbv7em-none-eabi"):
        run(*cargo, "check", "--locked", "-p", "irui-core", "-p", "irui-backend-web",
            "--no-default-features", "--target", target)
    run(*cargo, "test", "--locked", "--workspace")
    for feature in ("window", "shaped-text"):
        run(*cargo, "test", "--locked", "-p", "irui", "--features", feature)
    if sys.platform == "win32":
        run(*cargo, "test", "--locked", "--workspace", "--all-features",
            "--exclude", "irui-backend-gpu")
        check_windows_gpu(cargo)
    else:
        run(*cargo, "test", "--locked", "--workspace", "--all-features")
    run(*cargo, "clippy", "--locked", "--workspace", "--all-targets", "--all-features",
        "--", "-D", "warnings")
    run(*cargo, "fmt", "--all", "--", "--check")


if __name__ == "__main__":
    main()
