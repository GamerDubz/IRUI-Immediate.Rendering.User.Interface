# PLAN.md — IRUI milestones

Status legend: ✅ done (tests/commands run) · 🔨 in progress · ⏭ next ·
💡 deferred idea (see ARCHITECTURE.md). Update this file in the same change
that completes a step. Measurements live in `PERF.md`, never from memory.

## Current step

### 🔨 P3.2 — `irui-backend-os`: native OS projector (slice 1 landed)

Slice 1 (2026-12-07): platform-neutral projector + Win32 host.
- `NodeSnapshot` gained `value`/`checked`; backend-web wire v1
  extended in lockstep (round-trip tests still exact).
- `crates/irui-backend-os`: `NativeHost` trait + `Projector<H>`
  over `backend_web::diff` (host called only for diffed nodes;
  mock-host test asserts create/update/remove call counts).
- Win32 host (feature `windows`, windows-rs 0.62.2, verified
  in-plan: MIT OR Apache-2.0): top-level window + child controls
  per kind (BUTTON/STATIC/EDIT/trackbar/progress), text/rect/
  check/pos updates on upsert, destroy on remove, class +
  common-controls registered once. Real-window test in this
  session: create → same-HWND text update → remove destroys.

Remaining P3.2 slices: native event back-channel (WM_COMMAND etc.
→ `FrameInput`), IME + menus (muda 0.22.2 verified, deferred),
macOS host (objc2 0.6.5 verified MIT — cannot build/test on this
Windows machine), GTK4 host (same constraint). Item stays 🔨
until those land; no ⏭ moves yet.

Verified for slice 1 (2026-12-07): `--workspace` default, `-p irui`
window + shaped-text, `--workspace --all-features` (pulls windows
crate; every block `ok`, exit 0), clippy `-D warnings`, `fmt
--check`, hook self-check, wasm core check clean,
`counter`/`dashboard`/`gpu_smoke` green.

### Handoff snapshot (for a fresh session — updated 2026-12-07)

- Read in order: `llms.txt` → `AGENTS.md` → this file (Current step
  first) → `ARCHITECTURE.md` → `GUIDE.md`. ADRs in `docs/adr/`
  (0001 skip gate · 0002 identity · 0003 seams · 0004 own-hash diffing
  · 0005 blit study · 0006 layers above core may host DOM/native/FFI/wasm).
- Toolchain: `cargo +stable-x86_64-pc-windows-msvc …` (gnullvm default
  has no linker on this machine). Gates: `test --workspace`,
  `-p irui --features window|shaped-text`,
  `--workspace --all-features`, clippy `-D warnings`, `fmt --all`,
  hook self-check `python .claude/hooks/test_hooks.py`.
- Workspace (Phase 1 complete, Phase 2 complete, P3.2 slice 1):
  `irui` facade (root, re-exports everything at original paths) ·
  `irui-core` (`#![no_std]`+alloc, zero deps; default `std` feature
  gates thread-locals/FileDialog/PPM+terminal io/OKLab libm;
  `IRUIBackend` trait + `Frame` in `backend.rs`) · `irui-layout`
  (taffy/cosmic/parley/rope plugins, `arrange` seam) ·
  `irui-frontends` (`Ui`/`Program`/`App`, 12 core widgets incl.
  progress, `TestHarness`, `App::arena_snapshot()`) ·
  `irui-backend-gpu` (wgpu quad renderer behind `IRUIBackend`,
  windowless `renderer` feature, vello device) ·
  `irui-backend-cpu` (tiny-skia/vello_cpu/`CpuRenderer` behind the
  trait, softbuffer runner; facade `FallbackDevice` +
  `run_windowed_auto` + `irui::run` happy path) ·
  `irui-backend-tui` (`TerminalDevice` + UAX#14 wrap, crossterm
  `run_tui`) · `irui-backend-web` (binary arena-patch protocol v1,
  pure no_std) · `irui-backend-os` (neutral projector + Win32 host
  behind feature `windows`; events/IME/menus/macOS/GTK remain).
- Facade features: `window`, `shaped-text`, `clipboard`, `accesskit`
  + `accesskit-winit`, `rope`, `taffy-layout`, `softbuffer`,
  `ui-events` + `ui-events-winit`, `parley-text`, `vello-cpu`,
  `vello`, `tiny-skia`, `persistent-arena`, `mcp` (CLI+MCP stdio),
  `file-dialog`, `tui` (crossterm runner).
- Verified state (2026-12-07): all-features suite green (every block
  `ok`), clippy `-D warnings` clean, fmt clean;
  `cargo check -p irui-core --no-default-features --target
  wasm32-unknown-unknown` clean (also `-p irui-backend-web`);
  `gpu_smoke` pixel parity (GTX 1070); PERF.md refresh 2026-12-07.
- Current step: P3.2 slice 2+ (native event back-channel, IME/menus
  via muda, macOS/GTK hosts — see Current step above). Then P3.3
  (MCU), P3.4 (HTML/CSS), P3.5 (kasuari/CAD), P3.6 (shader/XR),
  💡 LiveView-full/FFI trigger-based.
- Known remaining gaps (honest): GPUI never benchmarked on this
  machine (CPUI's published M4 numbers cited instead); bidi is
  implicit-level visual ordering only (no explicit embeddings/
  bracket mirroring/Arabic contextual forms — needs a shaped
  glyph-run seam); colour emoji are tinted monochrome; no IME
  candidate window (composition/commit consumed, platform draws
  it); `poll_events` is a no-op on all current `IRUIBackend`
  impls (events flow via push-based runners/`App`); `RunnerEvent`
  duplicated between backend-gpu/cpu runners (unify when runners
  sit behind the trait); taffy rebuilds its tree per solved frame.
- Compare-bench methodology caveats live in PERF.md — do not quote
  its Iced hand-driven whole-frame number without the caveat.

## Milestones

### ✅ M0 — Headless core
`Program` (Elm) + immediate `Ui` + `Signal`, arena tree, flex layout,
structural-hash skip, own-hash diff/damage, CPU renderer, PPM export.
17 tests. (Superseded counts below.)

### ✅ M1 — Widgets & interactions
Button/checkbox/slider/text-input/image, hover, virtual lists (100k rows),
simulated-input integration tests (clicks, drags, typing), pixel tests.

### ✅ M2 — Real GPU/window backend (`window` feature)
wgpu renderer over the batched scene (SDF rects, glyph atlas, exact CPU
pixel parity offscreen on GTX 1070 via `gpu_smoke`), winit runner proven
by a live windowed run + desktop screenshot (auto-exit smoke mode:
`IRUI_SMOKE_SECONDS`).

### ✅ M3 — Real text shaping (`shaped-text` feature)
cosmic-text measurement (proportional advances, font fallback) + swash
rasterization wired into the CPU renderer and the wgpu atlas
(95-glyph shaped atlas installed in `gpu_smoke`; shaped dashboard PPM
visually verified). Bitmap font remains the no-feature fallback.

### ✅ M4 — Execution-model hardening (external review fixes)
- Signal wakeups (`register_wakeup`, fired only on real change) + timer
  wakeups (`App::wake_in` → runner `WaitUntil`), so idle loops sleep
  instead of evaluating view+hash at refresh rate.
- Identity excludes dynamic text; `ui.key(k)` and `ui.scope(name, ..)`
  (keyed transparent container) stabilise identity under sibling edits.
- `CustomWidget` protocols: `damage_key()` repaint requests, pointer
  capture with drag/release events, `accessibility()` hook surfaced via
  `App::accessibility()`.
- Documented ordering contract (msgs drain after whole view; hit-test
  against last frame's rects) with regression tests; damage propagation
  regression test (height growth damages reflowed siblings).
- 26 tests green (default + `window` + `shaped-text`), clippy clean.

### ✅ M5 — Ecosystem breadth (from the full Rust GUI survey)
Implemented from the wider ecosystem list, each behing existing seams:
- Animation: `src/anim.rs` springs/easing/keyframes (Floem/Rosin-style),
  driven by `App::wake_in`; `examples/animation.rs`.
- Terminal backend: `TerminalDevice` ANSI `GpuDevice` (Ratatui-style).
- Grid layout: `Style::grid_cols` + `ui.grid(..)` equal tracks
  (Taffy/Floem/Bevy parity, simplified; full CSS grid deferred).
- Spatial hit-testing: uniform-grid `SpatialIndex` (rstar-style),
  used for hover on >256-node trees; `App::hit_test` public.
- Multi-line `ui.text_area(..)` + clipboard paste (`FrameInput::paste`,
  Ctrl+V in winit runner under feature `clipboard`, arboard).
- AccessKit conversion (`to_accesskit_node`, feature `accesskit`).
- Signal bindings: retained nodes mutated in place from signals
  (`label_signal`/`checkbox_signal`/`slider_signal`, applied pre-hash).
- Text: word wrapping (layout + render, cosmic `Wrap::Word` when shaped),
  IME composition/commit display + insert, cursor `TextEditor`,
  rope-backed `RopeEditor` (feature `rope`, ropey).
- Focus model: click-to-focus, Tab/BackTab cycling, first-focusable
  auto-focus, editing gated on focus; live `accessibility_tree()` data.
- View-build memoization: `ui.memo(key, inputs, f)` clones unchanged
  subtrees from template without running the closure.
- Softbuffer CPU window path (`run_windowed_cpu`, feature `softbuffer`),
  screenshot-verified; taffy layout backend (feature `taffy-layout`).
- Blit blueprint study (ADR 0005): frame-to-frame rect motion springs
  (`ui.motion`), typed ambient context (`App::set_context`/`Ui::context`),
  derived signal bindings (`label_derived`), external repaint requests
  (`App::request_repaint`), damage-scoped softbuffer present, terminal
  cell-diff present. Tests: 48 green across all features.

### ✅ M6 — Whole-frame competitive benchmarks

- egui: layout+shapes+tessellation, same program — done (see PERF.md).
- Iced: view-build lower bound — done. Whole-frame (diff+layout+draw+
  tiny-skia paint into pixmap, driven by hand through its runtime
  sequence) — measured ~117–144 ms/frame with that drive method (fresh
  element tree/frame; bypasses runtime caching — see PERF.md caveat).
- Slint 1.19: software-renderer whole-frame via `MinimalSoftwareWindow`
  in `compare-bench` — done: ~215–416µs/frame (latest clean ~224µs;
  required explicit `WindowSize::Physical` + trait `request_redraw`).
- GPUI: not benchmarked on this machine (no stable crates.io whole-frame
  headless path); rely on CPUI's published M4 comparison, cited as such.

### ✅ M7 — Text completeness
Wrapping done (layout + render, cosmic `Wrap::Word` when shaped);
rope-backed editing done (feature `rope`); bidi *visual ordering* done:
`visual_order` (core, implicit-level UBA: paragraph direction, neutral
resolution, level reversal; `Cow` fast path for pure LTR) applied at all
per-char draw sites (CPU, terminal, wgpu atlas, vello) —
`visual_order_bidi_cases` test. Documented limits of the per-char
`TextSystem::glyph` seam: no explicit embeddings/overrides or bracket
mirroring, Arabic contextual forms need shaped glyph runs, bitmap font
has no RTL glyphs (order visible with `shaped-text`). Emoji policy:
colour glyphs synthesise monochrome coverage from the max RGBA channel
and render tinted by the text colour (`shaping.rs`); ZWJ sequences draw
per codepoint. Full colour + joined forms wait on a shaped glyph-run
text seam (trigger: a user needing them).

### ✅ M8 — Accessibility & platform services
Done: clipboard (`arboard`, Ctrl+V), focus model (auto-first, click,
Tab/BackTab, focus-gated editing), live AccessKit feeding in both the
wgpu and softbuffer CPU runners via `accesskit_winit` (initial tree +
per-frame updates + Click/Focus actions; softbuffer path smoke-verified
with `windowed_cpu` + `IRUI_SMOKE_SECONDS=3`), native file dialogs
(`FileDialog` core trait + rfd impl behind feature `file-dialog`,
`App::set_file_dialog`/`pick_open_file`/`pick_save_file`/`pick_folder`;
blocking calls, invoke from `update` not `view`). Closed out:
IME candidate-window plumbing is the platform's (composition/commit
events are consumed; the platform draws the candidate window — nothing
for IRUI to build), tray is closed as no-trigger (add a `tray-icon`
impl behind a feature when a user actually needs a tray icon; no widget
needs it today).

### ✅ M10 — Persistent-arena prototype (trigger met at 10k nodes)
bench_large measured: 10,003 unvirtualized nodes → idle 2.75ms,
tick 18.9ms (over 60fps). Prototype built behind feature
`persistent-arena`: `build_scene_persistent` reuses retained scene-item
ranges for subtrees whose hash+rect are unchanged (buttons excluded
under hover, `Custom` never skipped; regression test
`persistent_scene_matches_fresh_build_after_leaf_change`). Measured
(PERF.md): tick ~5% better at 10k nodes (17.0–17.4ms vs 17.7–19.6ms),
~8% at 303 nodes, no idle/churn regression — but still over 60fps at
10k because arrange/collect/diff/render walks dominate, not scene
build. Verdict: keep opt-in behind the feature; not adopted always-on.
Mitigations remain virtual lists, ui.memo.

### 💡 M9+ — Deferred evaluations (trigger-based, see ARCHITECTURE.md)
✅ CLI/MCP tooling shipped: the `irui` binary behind feature `mcp`.
The CLI provides `version`, `features`, `inspect`, and `render` with
structured JSON output. The read-only MCP server exposes demo inspection
and runtime metadata; explicit local image export remains a CLI operation.
Both are integration-tested by invoking the real binary.
✅ Flight-recorder tracing shipped (minimal): `App::flight_recorder()`
keeps the last 256 frames' stats + duration in a ring buffer
(`FlightRecord`, re-exported at the crate root), recorded at every
`frame_with` exit — attach to bug reports.

Closed out (evaluated, deliberately not built — no trigger met):
- **vello GPU backend**: ✅ shipped (supersedes the earlier close-out) —
  `VelloDevice` (feature `vello`) encodes the scene as a `vello::Scene`
  (kurbo shapes, vector glyph outlines via `TextSystem::glyph_outline`)
  to an offscreen texture; the tree pins one wgpu major (30, vello 0.12's
  pin) so it can share the quad pipeline's device via `new_with`.
  Live surface present works via intermediate texture + blit
  (`for_surface`, `examples/vello_windowed.rs` smoke-run verified).
- **Hot reload**: closed — a dev-tooling layer above `Program`, not core
  (ARCHITECTURE.md rejected/deferred list); trigger would be a concrete
  editor workflow needing it.
- **Docking/plot widgets**: closed — no user need on record; the
  `CustomWidget` seam hosts them when one appears (composite widgets
  built from built-ins + canvas painting, per ARCHITECTURE.md).
Implemented since the first draft of this list: taffy backend, generational
arena handles, parley backend, spatial hit-index, AccessKit live feeding,
tiny-skia damage backend, ui-events-winit bridge, instanced wgpu quads,
kittest-style TestHarness a11y queries.

## Non-goals (reaffirmed)

No webview/DOM/JS runtime, OS-native widget bindings as the rendering
model, or hot-reload machinery **in `irui-core`** (ADR 0006 rescopes
the older blanket bans to the core; ROADMAP Layers 1/4 above the core
may host DOM, native-OS, FFI and wasm backends, sequenced in ROADMAP
Phases 2–3); no ECS-as-core; no five semantic framework adapters —
three seams only (ARCHITECTURE.md).
