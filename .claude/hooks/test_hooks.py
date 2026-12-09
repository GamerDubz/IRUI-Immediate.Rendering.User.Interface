"""Self-check for the project hooks: `python .claude/hooks/test_hooks.py`."""

import json
import subprocess
import sys
from pathlib import Path

HOOKS = Path(__file__).resolve().parent
ROOT = HOOKS.parents[1]
MANIFEST = ROOT / "Cargo.toml"


def run(script: str, event: dict) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(HOOKS / script)],
        input=json.dumps(event),
        capture_output=True,
        text=True,
        timeout=60,
    )


def guard(tool_name: str, tool_input: dict) -> int:
    return run("guard_dependencies.py", {"tool_name": tool_name, "tool_input": tool_input}).returncode


def edit_manifest(old: str, new: str) -> int:
    return guard("Edit", {"file_path": str(MANIFEST), "old_string": old, "new_string": new})


def main() -> None:
    manifest = MANIFEST.read_text(encoding="utf-8")
    anchor = "[dependencies]"

    assert edit_manifest(anchor, anchor + '\nitoa = { version = "1", optional = true }') == 0
    assert edit_manifest(anchor, anchor + '\nitoa = "1"') == 2, "non-optional dep must be blocked"
    assert edit_manifest(anchor, anchor + '\negui = { version = "0.38", optional = true }') == 2
    dev_heading = "[dev-dependencies]"
    dev_anchor = dev_heading if dev_heading in manifest.splitlines() else "[profile.release]"
    dev_suffix = "" if dev_anchor == dev_heading else "\n\n" + dev_anchor
    assert edit_manifest(dev_anchor, f'{dev_heading}\niced = "0.14"{dev_suffix}') == 2
    assert edit_manifest(dev_anchor, f'{dev_heading}\nproptest = "1"{dev_suffix}') == 0, (
        "dev-dependencies may be non-optional"
    )
    assert guard("Write", {"file_path": str(MANIFEST), "content": manifest + '\n[dependencies.foo]\nversion = "1"\n'}) == 2
    assert edit_manifest(
        anchor, anchor + '\nrenamed = { package = "iced", version = "1", optional = true }'
    ) == 2
    core_dependency = next(line for line in manifest.splitlines() if line.startswith("irui-core = "))
    assert edit_manifest(
        core_dependency,
        'irui-core = { package = "serde", version = "1" }',
    ) == 2
    core = ROOT / "crates" / "irui-core" / "Cargo.toml"
    assert guard("Write", {
        "file_path": str(core),
        "content": core.read_text(encoding="utf-8")
        + '\n[target.\'cfg(windows)\'.dev-dependencies]\nfoo = "1"\n',
    }) == 2, "core is dependency-free in every target and build mode"
    backend = ROOT / "crates" / "irui-backend-cpu" / "Cargo.toml"
    assert guard("Write", {
        "file_path": str(backend),
        "content": backend.read_text(encoding="utf-8")
        + '\n[target.\'cfg(windows)\'.dependencies]\nui = { package = "eframe", version = "1" }\n',
    }) == 2
    implicit_member = run("guard_dependencies.py", {
        "tool_name": "Write",
        "tool_input": {
            "file_path": str(backend),
            "content": backend.read_text(encoding="utf-8")
            + '\n[target.\'cfg(windows)\'.dev-dependencies]\nhelper = { path = "../helper" }\n',
        },
    })
    assert implicit_member.returncode == 2 and "workspace.members" in implicit_member.stderr
    assert guard("Edit", {"file_path": str(ROOT / "Cargo.lock"), "old_string": "a", "new_string": "b"}) == 2
    assert guard("Edit", {"file_path": str(ROOT / "bench" / "glyph-atlas" / "Cargo.toml"), "old_string": "a", "new_string": "egui = \"1\""}) == 0
    assert guard("Write", {"file_path": str(ROOT / "README.md"), "content": "egui = \"1\""}) == 0

    sample = ROOT / ".claude" / "hooks" / "_format_probe.rs"
    try:
        sample.write_text("fn  main( ){let x=1;}\n", encoding="utf-8")
        assert run("format_rust.py", {"tool_input": {"file_path": str(sample)}}).returncode == 0
        assert sample.read_text(encoding="utf-8") == "fn main() {\n    let x = 1;\n}\n", "rustfmt did not format"
        sample.write_text("fn main( {\n", encoding="utf-8")
        assert run("format_rust.py", {"tool_input": {"file_path": str(sample)}}).returncode == 1, (
            "syntax errors must be reported, not swallowed"
        )
    finally:
        sample.unlink(missing_ok=True)
    assert run("format_rust.py", {"tool_input": {"file_path": str(ROOT / "README.md")}}).returncode == 0

    print("hooks: all checks passed")


if __name__ == "__main__":
    main()
