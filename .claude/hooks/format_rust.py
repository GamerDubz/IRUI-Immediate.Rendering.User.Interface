"""PostToolUse for Edit/Write: rustfmt the edited .rs file (the `cargo fmt` gate, per file).

Formatting failures (usually a syntax error mid-change) are reported, not swallowed:
exit 1 shows the rustfmt output without blocking the edit.
"""

import json
import subprocess
import sys
from pathlib import Path

PROJECT_ROOT = Path(__file__).resolve().parents[2]  # .claude/hooks/ -> repo root
TOOLCHAIN = "stable-x86_64-pc-windows-msvc"  # default gnullvm has no linker (AGENTS.md)
RUSTFMT_TIMEOUT_SECONDS = 30


def main() -> None:
    event = json.load(sys.stdin)
    raw_path = event.get("tool_input", {}).get("file_path")
    if not raw_path or not raw_path.endswith(".rs"):
        return
    path = Path(raw_path).resolve()
    if PROJECT_ROOT not in path.parents or "target" in path.relative_to(PROJECT_ROOT).parts:
        return
    try:
        result = subprocess.run(
            ["rustup", "run", TOOLCHAIN, "rustfmt", "--edition", "2021", str(path)],
            capture_output=True,
            text=True,
            timeout=RUSTFMT_TIMEOUT_SECONDS,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        print(f"rustfmt could not run on {path.name}: {error}", file=sys.stderr)
        sys.exit(1)
    if result.returncode != 0:
        print(f"rustfmt failed on {path.name}:\n{result.stderr.strip()}", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
