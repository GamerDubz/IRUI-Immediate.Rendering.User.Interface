"""Run the same fail-fast gates locally and in CI."""

import argparse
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
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--separate-gpu-job", action="store_true",
                        help="Run the all-feature GPU crate suite in a separate required job.")
    args = parser.parse_args()
    roadmap = (ROOT / "ROADMAP.md").read_text(encoding="utf-8")
    next_items = [line for line in roadmap.splitlines() if line.startswith("### \u23ed ")]
    if len(next_items) != 1:
        raise SystemExit(f"ROADMAP.md needs one next-item heading, found {len(next_items)}")
    cargo = ["cargo", *TOOLCHAIN]
    run(sys.executable, "scripts/check_manifests.py")
    run(sys.executable, ".claude/hooks/test_hooks.py")
    for target in ("wasm32-unknown-unknown", "thumbv7em-none-eabi"):
        run(*cargo, "check", "--locked", "-p", "irui-core", "-p", "irui-backend-web",
            "-p", "irui-backend-baremetal", "--no-default-features", "--target", target)
    run(*cargo, "test", "--locked", "--workspace")
    for feature in ("window", "shaped-text", "kasuari-layout", "grapheme"):
        run(*cargo, "test", "--locked", "-p", "irui", "--features", feature)
    run(*cargo, "check", "--locked", "-p", "irui", "--no-default-features",
        "--features", "window,shaped-text,clipboard", "--all-targets")
    run(*cargo, "test", "--locked", "-p", "irui", "--no-default-features",
        "--features", "png-output,svg-icons")
    # GPU-less renderer tests (WGSL validation, instancing): GPU-dependent
    # tests skip themselves unless IRUI_REQUIRE_GPU is set (separate job).
    run(*cargo, "test", "--locked", "-p", "irui-backend-gpu", "--features", "renderer,shaped-text,etagere,glyphon-eval")
    all_features = ["--workspace", "--all-features"]
    if args.separate_gpu_job:
        all_features.extend(["--exclude", "irui-backend-gpu"])
    run(*cargo, "test", "--locked", *all_features)
    run(*cargo, "clippy", "--locked", "--workspace", "--all-targets", "--all-features",
        "--", "-D", "warnings")
    run(*cargo, "fmt", "--all", "--", "--check")


if __name__ == "__main__":
    main()
