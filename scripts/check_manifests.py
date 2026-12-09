"""Enforce dependency boundaries in every IRUI workspace manifest."""

import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CORE = ROOT / "crates" / "irui-core" / "Cargo.toml"
FACADE = ROOT / "Cargo.toml"
FORBIDDEN_CRATES = {"egui", "eframe", "iced", "slint"}
DEPENDENCY_TABLES = ("dependencies", "dev-dependencies", "build-dependencies")


def workspace_members(facade: dict) -> set[Path]:
    workspace = facade["workspace"]
    excluded = {path.resolve() for pattern in workspace.get("exclude", []) for path in ROOT.glob(pattern)}
    return {
        path.resolve()
        for pattern in workspace["members"]
        for path in ROOT.glob(pattern)
        if path.is_dir() and path.resolve() not in excluded
    }


def dependency_tables(manifest: dict):
    for name in DEPENDENCY_TABLES:
        yield name, manifest.get(name, {}), name == "dependencies"
    for target, section in manifest.get("target", {}).items():
        for name in DEPENDENCY_TABLES:
            yield f"target.{target}.{name}", section.get(name, {}), name == "dependencies"


def violations(path: Path, manifest: dict, members: set[Path], shared: dict) -> list[str]:
    errors = []
    relative_path = path.relative_to(ROOT)
    if any("bench" in member.relative_to(ROOT).parts for member in members):
        errors.append("bench/ must remain outside the IRUI workspace")
    for table, entries, is_runtime in dependency_tables(manifest):
        for name, spec in entries.items():
            spec = spec if isinstance(spec, dict) else {}
            resolved = shared.get(name) if spec.get("workspace") else spec
            resolved = resolved if isinstance(resolved, dict) else {}
            crate = resolved.get("package", name)
            location = f"{relative_path} [{table}] {name}"
            local_path = resolved.get("path")
            dependency_dir = None
            if isinstance(local_path, str):
                base = ROOT if spec.get("workspace") else path.parent
                dependency_dir = (base / local_path).resolve()
                if (dependency_dir != ROOT and dependency_dir.is_relative_to(ROOT)
                        and dependency_dir not in members):
                    errors.append(f"{location}: list in-tree path dependencies in workspace.members")
            if path == CORE:
                errors.append(f"{location}: irui-core is dependency-free")
            if crate in FORBIDDEN_CRATES:
                errors.append(f"{location}: {crate} belongs in the IRUI-compare-bench repository")
            if path == FACADE and is_runtime and not spec.get("optional") and dependency_dir not in members:
                errors.append(f"{location}: facade runtime dependencies outside the workspace must be optional")
    return errors


def main() -> None:
    facade = tomllib.loads(FACADE.read_text(encoding="utf-8"))
    members = workspace_members(facade)
    shared = facade["workspace"].get("dependencies", {})
    errors = violations(FACADE, facade, members, shared)
    for member in sorted(members):
        manifest = member / "Cargo.toml"
        errors.extend(violations(manifest, tomllib.loads(manifest.read_text(encoding="utf-8")), members, shared))
    if errors:
        sys.exit("\n".join(dict.fromkeys(errors)))


if __name__ == "__main__":
    main()
