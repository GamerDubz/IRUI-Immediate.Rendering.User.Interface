# AGENTS.md — working on IRUI

IRUI is an immediate-mode Rust UI that sleeps when nothing changes and
renders on CPU or GPU from one scene. It borrows one idea each from GPUI, CPUI,
egui, Iced and Slint; it is not compatible with them (see `ARCHITECTURE.md` for how, and `PLAN.md` for where we
are). Read those two files before changing the core.

## Build & gates

The default toolchain on this machine (`gnullvm`) has no linker. Use MSVC.
A `rustup override` on this directory makes plain `cargo` use MSVC here (it's
machine-local, not a `rust-toolchain.toml`, so other platforms are unaffected).
`bash .claude/skills/gates/gates.sh` (`/gates`) runs all of these, stopping
at the first failure, with clippy at `-D warnings`:

```sh
cargo +stable-x86_64-pc-windows-msvc test --workspace
cargo +stable-x86_64-pc-windows-msvc test -p irui --features window
cargo +stable-x86_64-pc-windows-msvc test -p irui --features shaped-text
cargo +stable-x86_64-pc-windows-msvc clippy --workspace --all-targets --all-features -- -D warnings   # zero warnings
cargo +stable-x86_64-pc-windows-msvc fmt --all
```

Examples: `counter`, `dashboard`, `bench` (headless), `gpu_smoke`
(offscreen GPU proof, needs `--features window`), `windowed` (real window;
set `IRUI_SMOKE_SECONDS=8` for a self-terminating smoke run).
Comparisons live in the separate `compare-bench/` crate — it has its own
target dir and lockfile; never add egui/iced/slint deps to the main crate.

Claude Code tooling in `.claude/`:
- **Hooks:** `guard_dependencies.py` blocks hand edits to `Cargo.lock`, a
  non-optional `[dependencies]` entry, and egui/eframe/iced/slint in the root
  `Cargo.toml`. `format_rust.py` runs rustfmt on each edited `.rs` file.
  Their self-check is `python .claude/hooks/test_hooks.py`.
- **Skills:** `/gates`, `/irui-perf-review` (review a performance PR or diagnose and fix a regression), and
  `/perf-run` (repeated release bench runs, then
  proposed `PERF.md` ranges; it asks before editing).
- **Agent:** `invariant-reviewer` checks a core change against the
  invariants below.

## Architecture invariants (do not break)

1. **Core crate is dependency-free and `#![no_std]`+alloc.** `wgpu`/`winit`/
   `pollster` sit behind the `window` feature; `cosmic-text` behind
   `shaped-text`. Core's default `std` feature gates only thread-local
   signal registries, `FileDialog`, PPM/terminal io and the OKLab libm
   fns; `--no-default-features` must keep compiling (check target:
   `wasm32-unknown-unknown`). Default builds must work anywhere with
   std only.
2. **Immediate view execution is the primary model.** The view closure runs
   every frame. Skipping happens at layout/scene/paint level via the
   structural-hash gate — never by skipping view logic (inline hit handling
   would break). Signals are wakeup triggers + dependency records, not the
   skip gate. `Signal::set` with an equal value is a no-op (no version bump,
   no wakeup).
3. **Ordering contract.** Queued `Msg`s drain into `update` *after the whole
   view completes*, in order; inline mutations during the view are visible to
   `update` in the same frame. Widget hit-testing uses last frame's rects
   (known before the view runs). Documented on `Program` in `crates/irui-frontends/src/ui.rs` and
   covered by `queued_msgs_run_after_view_and_see_inline_mutations`.
4. **Identity excludes dynamic text.** Node id = `hash(parent, kind, sibling
   index)` or `hash(parent, kind, key)` when keyed. Never hash display text
   or widget content into identity (focus/hover/capture must survive typing
   and label toggles). Text changes are detected by own-hash diffing.
   `ui.scope(name, ..)` wraps a subtree in a keyed container;
   `ui.key(k)` keys the next widget. `node_id_peek` must mirror `push_node`.
5. **Damage correctness over cleverness.** Diff compares per-node own-hash
   *and* rect; damage = union of old∪new rects for every changed/moved node,
   plus old rects of removed nodes, plus `force_damage` ids. A cache miss is
   acceptable; a stale pixel is not.
6. **Custom widgets** (`CustomWidget`): `measure` drives layout,
   `damage_key()` is the repaint-request protocol (mixed into own-hash),
   pointer capture delivers drags outside the rect until release, and
   `accessibility()` should be implemented for interactive widgets.
7. **Internal maps use `FastMap`** (FxHash-style, `crates/irui-core/src/core.rs`) — SipHash on
   integer keys was measured in the hot path. Not for untrusted input.

## Where things live

| Area | File |
|---|---|
| Geometry, style, arena, interner, signals, text cache/system | `crates/irui-core/src/core.rs` (+ `geom.rs`) |
| Element tree, flex layout + cache, diff/damage, scene build, `CustomWidget` | `crates/irui-core/src/tree.rs` |
| Scene items, batching, `GpuDevice`, CPU rasterizer (+5×7 font) | `crates/irui-core/src/render.rs` |
| Animation springs/easing, task executor | `crates/irui-core/src/anim.rs`, `executor.rs` |
| `Ui` + widgets, `Program`, `App` frame pipeline, stats | `crates/irui-frontends/src/ui.rs` |
| App-shape adapters (`ImmediateApp`, `ViewProgram`), AccessKit builders, normalized input | `crates/irui-frontends/src/extend.rs`, `input.rs` |
| cosmic-text shaping, parley measurement, ropey buffer, taffy solver | `crates/irui-layout/src/shaping.rs`, `parley_text.rs`, `rope_editor.rs`, `taffy_layout.rs` |
| wgpu renderer + winit runner, signal wakeup user-event | `crates/irui-backend-gpu/src/gpu.rs`, `runner.rs` (feature `window`) |
| softbuffer CPU runner, tiny-skia/vello_cpu devices | `crates/irui-backend-cpu/src/softbuffer_runner.rs`, `tiny_skia_backend.rs`, `vello_backend.rs` |
| vello GPU scene backend | `crates/irui-backend-gpu/src/vello_gpu_backend.rs` (feature `vello`) |
| ANSI terminal device + crossterm runner | `crates/irui-backend-tui/src/terminal.rs`, `runner.rs` |
| Binary arena-patch protocol (web) | `crates/irui-backend-web/src/lib.rs` |
| Native OS projector + Win32 host | `crates/irui-backend-os/src/lib.rs`, `windows_host.rs` |

## Roadmap convention

`ROADMAP.md` is the ordered backlog after PLAN M0–M10; the executing plan
lives in `PLAN.md`'s "Current step" section (milestone history stays below
it). When the user says "we doing the next thing on
the roadmap" (or names a roadmap item, e.g. P1.3), follow the **Trigger protocol** in
`ROADMAP.md` exactly: write the item's plan into `PLAN.md`'s "Current step"
section first, then follow it in the same turn. Exactly one ⏭ item exists
at a time in `ROADMAP.md`.

## Rules of engagement

- Every bug fix gets a regression test that would have caught it
  (see `leaf_growth_damages_reflowed_siblings`, the wakeup test).
- Numbers in `PERF.md` must come from an actual run on this machine, quoted
  as ranges across repetitions with methodology. Never copy another
  project's numbers without attribution (CPUI's table is cited as theirs).
- Keep `PLAN.md` milestone statuses truthful: a row is "done" only when its
  tests/commands were run. Update it in the same change that completes work.
- Commits: `type(scope): plain-English behaviour change`, e.g.
  `fix(diff): damage reflowed siblings when a leaf grows`.
