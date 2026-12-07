# Changelog

All notable changes to IRUI, one entry per milestone.
Format follows [Keep a Changelog](https://keepachangelog.com/);
milestone labels (M0–M9) match `PLAN.md`.

## [Unreleased]

### Branding and migration

- The project is now IRUI (Immediate Rendering User Interface). Update Cargo dependencies and Rust imports
  from `fusion-ui` / `fusion_ui` to `irui`, and use the `irui` executable.
- Refresh MCP tooling to use the advertised `irui_*` names. Existing read-only
  tool call names still work; file export remains an explicit CLI action.
- Use `IRUI_SMOKE_SECONDS` for window smoke tests. The earlier environment
  variable and wake-event type remain compatibility aliases.

### Fixed

- IME preedit and commits follow the focused text field when click or Tab
  changes focus in the same frame. Multiline text areas display composition
  before it is committed.
- Clicking a button that became disabled since the last frame preserves the
  current keyboard focus.

- `Color::lerp_oklch` from or to a grey (white, black, any neutral) no longer
  swings through an unrelated hue: white→blue passed through green and
  white→red through orange, because a grey's hue is `atan2` of rounding noise.
  A grey now takes the other colour's hue, as CSS Color 4 does. Its alpha also
  rounds like `Color::lerp` (127 → 128 at the midpoint of 0→255).
- `TextEditor` no longer panics when the app shortens or clears its public
  `text` behind the cursor (for example a chat box cleared after send):
  Backspace, Delete, the arrows, Home and End sliced past the end. Every edit
  now starts from a cursor clamped into the text and onto a character boundary.
  IME previews tolerate stale byte offsets, and rope-backed edits handle multibyte text.

### Added

- GPU vello backend (feature `vello`): `VelloDevice` encodes the scene as a
  `vello::Scene` (kurbo shapes incl. rounded rects; vector glyph outlines
  via the new `TextSystem::glyph_outline` default method, implemented by
  cosmic-text) and renders to an offscreen wgpu texture; `for_surface`
  presents live windows via intermediate texture + `TextureBlitter`
  (vello's compute fine stage can't bind surface textures directly).
- tiny-skia CPU backend (feature `tiny-skia`): `TinySkiaDevice` with
  damage-scoped repaint (`render_damage` copies only damaged rows).
- `ui-events-winit` bridge (feature `ui-events-winit`): both winit runners
  reduce winit pointer events through `WindowEventReducer` into
  `UiEventsInput`; keyboard/IME stay on the direct path.
- kittest-style `TestHarness` accessibility queries: `find_access`,
  `click_access`, `click_role`, `a11y_snapshot`.

### Changed

- wgpu quad pipeline is now instanced (Glacex pattern): one shared unit
  quad + per-instance rect/color/uv/radius-kind expanded in the shader
  (one instance per quad instead of six expanded vertices).
- wgpu unified on 30 (downgraded from 31; vello 0.12 pins wgpu 30 and no
  wgpu-31 vello is released): one wgpu major in the tree, `VelloDevice`
  can share the quad pipeline's device via `new_with`. Only descriptor
  fields differed. Repo-local `.cargo/config.toml` caps build jobs at 2
  (this machine's paging file: parallel builds failed with os error 1455).
  Measured: fresh-target all-features test at `-j 8` fails (227s, corrupt
  rlibs); under the cap it passes (388s, 62/62) — see PERF.md.

### Changed

- Upgraded wgpu 26 → 31 (Surface `CurrentSurfaceTexture` enum, explicit
  `Queue::present`, new descriptor fields, `QueueDep` timestamp period);
  GPU timestamp profiling added (`enable_profiling`/`last_gpu_us`,
  measured 10.24µs for the smoke scene on GTX 1070).
- AccessKit is now fed live in the wgpu runner via `accesskit_winit`
  (initial tree + per-frame `TreeUpdate`s, Click/Focus actions mapped to
  clicks/focus) behind feature `accesskit-winit`.

### In progress — M6: whole-frame competitive benchmarks

- `compare-bench/`: same-program (tick + 60 rows) frame-cost comparison.
  IRUI vs egui 0.38 (layout+shapes+tessellation) published in `PERF.md`;
  Iced whole-frame (diff+layout+draw+tiny-skia paint) and Slint 1.19
  software-renderer rows are implemented and awaiting a clean run.
- Executor-lite (`Executor`, `App::spawn_task` stepped per frame),
  signal bindings + derived labels, keyboard focus model with Tab
  cycling, call-site widget identity, view-build memoization (`ui.motion`
  springs, `ui.memo`), generational arena handles, `geom.rs` extraction
  (first no_std-split step), 10k-node bench (`bench_large`, 18.9ms tick —
  persistent-arena prototype trigger recorded in PLAN M10).
- Blit blueprint adoption (ADR 0005): frame-to-frame rect motion springs
  (`ui.motion`), typed ambient context (`set_context`/`Ui::context`),
  derived text bindings (`label_derived`), external repaint requests,
  softbuffer damage-scoped present, terminal cell-diff present.
- Ecosystem breadth (M5): spring/easing/keyframe animation (`anim.rs`),
  ANSI terminal backend (`TerminalDevice`), equal-track grid layout
  (`ui.grid`) + full taffy backend (feature `taffy-layout`),
  uniform-grid spatial hit-testing (`SpatialIndex`),
  multi-line `text_area`/`text_editor` with cursor editing, IME
  composition/commit handling, clipboard paste (feature `clipboard`),
  rope-backed editor buffer (feature `rope`, ropey),
  AccessKit node conversion + live `accessibility_tree()` (feature
  `accesskit`), zero-GPU softbuffer window path (feature `softbuffer`),
  signal-bound retained widgets, keyboard focus model, and view-build
  memoization (`ui.memo`).
- Docs: added `AGENTS.md`, `CONVENTIONS.md`, `ARCHITECTURE.md`, `PLAN.md`,
  `PERF.md`, `GUIDE.md`, `TESTING.md`, `CONTRIBUTING.md`, `SECURITY.md`,
  ADRs under `docs/adr/`, and `llms.txt`.
- Tooling prep only (CLI/MCP themselves deferred to PLAN M9): public
  `VERSION` / `compiled_features()` entry points and a reserved empty
  `mcp` cargo feature, so a future `src/bin/irui.rs` is a small add.

## [M4] — 2026-12-06 — Execution-model hardening

### Fixed / changed (external architecture review)

- Signal wakeups: `register_wakeup` fires only on real value changes;
  `App::wake_in` schedules timer wakeups; winit runner sleeps in
  `Wait`/`WaitUntil` and wakes via a `IruiWake` user-event.
- Widget identity excludes dynamic display text (typing/label toggles no
  longer mint new ids); added `ui.key(k)` and `ui.scope(name, ..)`
  (keyed transparent container) for sibling-insertion stability.
- `CustomWidget` protocols: `damage_key()` repaint requests mixed into
  node own-hash, pointer capture (drag events outside rect until release),
  `accessibility()` hook collected via `App::accessibility()`.
- Documented ordering contract (msgs drain after the whole view; hit-test
  against last frame's rects) with regression tests; damage-propagation
  regression test for height-driven sibling reflow.
- 26 tests green across default/`window`/`shaped-text` feature sets.

## [M3] — 2026-12-06 — Real text shaping (`shaped-text`)

- `CosmicTextSystem` (cosmic-text 0.19 + swash): real measurement
  (proportional advances, font fallback) and glyph rasterization,
  installed via `App::set_text_system`; CPU renderer blits shaped
  coverage, wgpu atlas rebuilds from shaped glyphs (95-glyph ASCII atlas
  verified in `gpu_smoke`). Built-in 5×7 bitmap remains the fallback.

## [M2] — 2026-12-06 — Real window + GPU backend (`window`)

- `WgpuRenderer` over the batched scene (SDF rounded rects, glyph atlas,
  sRGB-linearized colours) + winit runner (`run_windowed`, `FrameInput`
  from OS events, `IRUI_SMOKE_SECONDS` auto-exit smoke mode).
- `gpu_smoke`: offscreen readback matches CPU pixels exactly on GTX 1070.
  `windowed` example verified by live run + desktop screenshot.

## [M1] — 2026-12-06 — Widgets & interactions

- Button/checkbox/slider/text-input/image widgets, hover states,
  virtualised lists (100k rows render a viewport of nodes).
- Integration tests drive simulated input (clicks/drags/typing) and assert
  model state, scene contents, damage area and framebuffer pixels.

## [M0] — 2026-12-06 — Unified headless core

- GPUI+CPUI+egui+Iced+Slint synthesis: Elm `Program`, immediate `Ui`,
  reactive `Signal`s, arena element tree, flex layout with structural-hash
  cache, own-hash diff/damage, pooled scene, CPU software rasterizer,
  frame-skip on identical view output, FM-style `FastMap` internals.
- Extension seams: `ImmediateApp`, `ViewProgram`, `CustomWidget`,
  `TextSystem`, `GpuDevice`.
