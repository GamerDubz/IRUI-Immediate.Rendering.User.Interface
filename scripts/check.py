"""Run the same fail-fast gates locally and in CI."""

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TOOLCHAIN = ["+stable-x86_64-pc-windows-msvc"] if sys.platform == "win32" else ["+stable"]


def run(*command: str) -> None:
    print(" ".join(command), flush=True)
    result = subprocess.run(command, cwd=ROOT)
    if result.returncode:
        raise SystemExit(result.returncode)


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
        # Hosted Windows intermittently exits in the GPU test process.
        # Try serial device tests without dropping coverage or slowing the other crates.
        run(*cargo, "test", "--locked", "--workspace", "--all-features",
            "--exclude", "irui-backend-gpu")
        run(*cargo, "test", "--locked", "-p", "irui-backend-gpu", "--all-features",
            "--", "--test-threads=1", "--nocapture")
    else:
        run(*cargo, "test", "--locked", "--workspace", "--all-features")
    run(*cargo, "clippy", "--locked", "--workspace", "--all-targets", "--all-features",
        "--", "-D", "warnings")
    run(*cargo, "fmt", "--all", "--", "--check")


if __name__ == "__main__":
    main()
