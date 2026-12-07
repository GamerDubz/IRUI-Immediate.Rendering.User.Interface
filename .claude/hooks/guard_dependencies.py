"""Reject manual lockfile edits and run the shared manifest policy before Edit/Write."""

import json
import sys
import tomllib
from pathlib import Path

PROJECT_ROOT = Path(__file__).resolve().parents[2]
sys.dont_write_bytecode = True
sys.path.insert(0, str(PROJECT_ROOT / "scripts"))

from check_manifests import FACADE, violations, workspace_members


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


def main() -> None:
    event = json.load(sys.stdin)
    tool_input = event.get("tool_input", {})
    raw_path = tool_input.get("file_path")
    if not raw_path:
        return
    path = Path(raw_path).resolve()
    if path.name == "Cargo.lock":
        block("Blocked: Cargo.lock is managed by cargo. Change Cargo.toml and let cargo update it.")
    if path.name != "Cargo.toml" or PROJECT_ROOT not in path.parents:
        return

    facade_text = (
        resulting_text(event.get("tool_name", ""), tool_input, path)
        if path == FACADE
        else FACADE.read_text(encoding="utf-8")
    )
    try:
        if facade_text is None:
            return
        facade = tomllib.loads(facade_text)
        members = workspace_members(facade)
        if path == FACADE:
            manifest = facade
        elif path.parent in members:
            text = resulting_text(event.get("tool_name", ""), tool_input, path)
            if text is None:
                return
            manifest = tomllib.loads(text)
        else:
            return
    except tomllib.TOMLDecodeError:
        # Cargo reports malformed TOML during verification.
        return
    errors = violations(path, manifest, members, facade["workspace"].get("dependencies", {}))
    if errors:
        block("\n".join(errors))


if __name__ == "__main__":
    main()
