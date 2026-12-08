# Developing IRUI

Install Python 3.11+ and stable Rust with Clippy and rustfmt. Use the MSVC
toolchain on Windows. Install both cross-check targets for that toolchain:
`wasm32-unknown-unknown` and `thumbv7em-none-eabi`.

Run `python scripts/check.py` from the repository root. The same command
runs in CI. [Testing](TESTING.md) covers the headless harness and smoke runs.
List in-tree path dependencies in the root manifest's `workspace.members`.

The Windows workflow runs the all-feature GPU crate suite on Server 2022
with an adapter required for readback tests. Both jobs must pass. The other
workspace checks run on `windows-latest`. The local check command above
runs the GPU suite alongside the workspace tests.

For a bug report, include a small reproduction, expected and actual
behavior, and enabled Cargo features. A headless screenshot from
`app.write_ppm` helps diagnose rendering defects.

Architectural decisions are recorded in [ADRs](docs/adr). Report
vulnerabilities using [the security policy](SECURITY.md).
