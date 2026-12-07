"""PreToolUse guard for Edit/Write: keeps the core crate dependency-free.

Blocks (exit 2, reason on stderr, which Claude sees):
- any hand edit of a Cargo.lock (cargo owns it);
- a root Cargo.toml whose result has a non-optional [dependencies] entry
  (AGENTS.md invariant 1) or any egui/eframe/iced/slint dependency
  (those belong in compare-bench/ only).
"""

import json
import sys
import tomllib
from pathlib import Path

PROJECT_ROOT = Path(__file__).resolve().parents[2]  # .claude/hooks/ -> repo root
FORBIDDEN_CRATES ={"egui", "eframe", "iced", "slint"}
DEPENDENCY_TABLES = ("dependencies", "dev-dependencies", "build-dependencies")


def block(reason: str) -> None:
    print(reason, file=sys.stderr)
    sys.exit(2)


def resulting_text(tool_name: str, tool_input: dict, path: Path) -> str | None:
    if tool_name == "Write":
        return tool_input.get("content", "")
    current = path.read_text(encoding="utf-8")
    old, new = tool_input.get("old_string", ""), tool_input.get("new_string", "")
    if tool_input.get("replace_all"):
        return current.replace(old, new)
    # A non-unique or missing old_string will be rejected by Edit itself.
    return current.replace(old, new, 1) if old in current else None


def dependency_tables(manifest: dict):
    """Yield (label, table, must_be_optional) for every dependency table."""
    for name in DEPENDENCY_TABLES:
        yield name, manifest.get(name, {}), name == "dependencies"
    for target, section in manifest.get("target", {}).items():
        for name in DEPENDENCY_TABLES:
            yield f"target.{target}.{name}", section.get(name, {}), name == "dependencies"


def check_manifest(text: str) -> None:
    try:
        manifest = tomllib.loads(text)
    except tomllib.TOMLDecodeError:
        # shortcut: malformed TOML is left for cargo to reject at the gates.
        return
    for label, table, must_be_optional in dependency_tables(manifest):
        for name, spec in table.items():
            crate = spec.get("package", name) if isinstance(spec, dict) else name
            if crate in FORBIDDEN_CRATES:
                block(
                    f"Blocked: '{crate}' in [{label}] of the root Cargo.toml. "
                    "Comparison frameworks live in compare-bench/ only (AGENTS.md)."
                )
            # The facade's path deps on the workspace irui-core/irui-layout
            # members are the non-optional entries allowed: irui-core's own
            # manifest has no dependencies at all (dependency-free core).
            if (
                must_be_optional
                and name
                not in (
                    "irui-core",
                    "irui-layout",
                    "irui-frontends",
                    "irui-backend-gpu",
                    "irui-backend-cpu",
                    "irui-backend-tui",
                    "irui-backend-web",
                    "irui-backend-os",
                )
                and not (isinstance(spec, dict) and spec.get("optional") is True)
            ):
                block(
                    f"Blocked: [{label}] '{name}' is not `optional = true`. The core crate "
                    "must stay dependency-free; put it behind a feature (AGENTS.md invariant 1)."
                )


def main() -> None:
    event = json.load(sys.stdin)
    tool_input = event.get("tool_input", {})
    raw_path = tool_input.get("file_path")
    if not raw_path:
        return
    path = Path(raw_path).resolve()
    root = PROJECT_ROOT

    if path.name == "Cargo.lock":
        block("Blocked: Cargo.lock is managed by cargo. Change Cargo.toml and let cargo update it.")
    if path == root / "Cargo.toml":
        text = resulting_text(event.get("tool_name", ""), tool_input, path)
        if text is not None:
            check_manifest(text)


if __name__ == "__main__":
    main()
