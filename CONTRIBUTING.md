# CONTRIBUTING.md — developing Fusion UI

Human counterpart to `AGENTS.md` (the agent-oriented version). Both point at
`CONVENTIONS.md` for style and `ARCHITECTURE.md` for design; this file only
covers setup and expectations.

## Setup

- Rust stable. On this Windows machine the default `gnullvm` toolchain has
  no linker — use MSVC explicitly:
  `cargo +stable-x86_64-pc-windows-msvc …` (see `AGENTS.md`).
- No other setup: the default build is dependency-free. Optional features
  pull `wgpu`/`winit`/`pollster` (`window`), `cosmic-text` (`shaped-text`),
  or `serde` (`mcp`) from crates.io on first build.

## Gates (must pass before merging)

```sh
cargo +stable-x86_64-pc-windows-msvc test
cargo +stable-x86_64-pc-windows-msvc test --features window
cargo +stable-x86_64-pc-windows-msvc test --features shaped-text
cargo +stable-x86_64-pc-windows-msvc clippy --all-targets --features window  # zero warnings
cargo +stable-x86_64-pc-windows-msvc fmt
```

`compare-bench/` is a separate crate with its own lockfile — never add its
dependencies (egui/iced/slint) to the main crate.

## Expectations

- Every bug fix gets a regression test that would have caught it
  (`tests/integration.rs` for behaviour, module tests for units).
  See `TESTING.md` for the headless harness patterns.
- Behaviour changes update `CHANGELOG.md` (Unreleased) and, when they touch
  a milestone, `PLAN.md`. Performance claims go in `PERF.md` only with a
  completed run behind them (ranges + methodology).
- Architectural changes get an ADR in `docs/adr/` (copy the format of an
  existing one) and an `ARCHITECTURE.md` update.
- Commits: `type(scope): plain-English behaviour change`, one logical
  change per commit.

## Questions / bugs

Open an issue with: reproduction (smallest `examples/`-style program),
expected vs actual, and `cargo tree` features enabled. For UI bugs a PPM
screenshot from a headless run (`app.write_ppm`) is ideal.
