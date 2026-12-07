# PLAN.md — IRUI milestones

Status legend: ✅ done (tests/commands run) · 🔨 in progress · ⏭ next ·
💡 deferred idea (see ARCHITECTURE.md). Update this file in the same change
that completes a step. Measurements live in `PERF.md`, never from memory.

## Current step

### 🔨 P1.1 — Workspace extraction, behaviour unchanged (ROADMAP Phase 1)

Goal: workspace with Phase-1 members and an unchanged public API via the
`irui` facade. Why now: it is the single ⏭ item in ROADMAP.md, and every
later item (P1.2 `no_std`, P1.3 layout plugins, P2.x) is sequenced after it.

Scope findings (verified by grep of `crate::` edges, 2026-12-07):
- Closed dependency-free set: `geom` ← `core` ← `tree` ⇄ `render`
  (`tree` builds `render::DisplayItem/TextItem`; `render` reads
  `tree::Damage` — both stay together in `irui-core`, no cycle break
  needed), plus standalone `anim` and `executor`.
- `input.rs` needs `ui::FrameInput` and `extend.rs`'s AccessKit builders
  need `ui::App` — a core/front-end cycle, so both stay facade-side until
  a later slice moves `FrameInput` or splits `extend.rs`.
- `gpu.rs` (2170 lines) mixes the wgpu renderer, the wgpu runner and the
  softbuffer CPU runner — splitting it across backend-gpu/backend-cpu is
  a refactor, not the pure move P1.1 promises. Deferred to its own slice.
- `tree.rs` carries `arrange_taffy` (feature `taffy-layout`): the optional
  `taffy` dep landed in `irui-core` for slice 1 and moved to
  `irui-layout` in slice 2 (ahead of P1.3).

Slice 1 steps:
- [x] Create `crates/irui-core` (`geom`, `core`, `anim`, `executor`,
  `tree`, `render`); root `Cargo.toml` becomes the workspace
  (`compare-bench` excluded, it keeps its own lockfile).
- [x] Facade `irui` re-exports the moved modules (`pub use irui_core::…`)
  so every public path, test and example is unchanged; facade features
  `taffy-layout`/`persistent-arena` forward to `irui-core`.
- [x] Update the dependency guard hook (allow the `irui-core` path dep;
  its purpose — a dependency-free core — now applies to that crate).
- [x] Gates, just run: `cargo test --workspace` (default) green,
  `-p irui --features window` green, `-p irui --features shaped-text`
  green, `--workspace --all-features` green (every block `ok`, exit 0),
  clippy `--workspace --all-targets --all-features -D warnings` clean,
  `cargo fmt --all --check` clean, hook self-check passed;
  `cargo tree -p irui-core` shows **no dependencies at all**;
  `counter` and `dashboard` examples run.

Slice 2 steps:
- [x] Create `crates/irui-layout` (`shaping`, `parley_text`,
  `rope_editor` moved; `arrange_taffy` + `to_taffy_style` extracted from
  `irui-core::tree` into `taffy_layout.rs`, logic unchanged).
- [x] Facade features `shaped-text`/`parley-text`/`rope`/`taffy-layout`
  forward to `irui-layout`; the optional deps moved with them, and
  `irui-core` now has **no dependencies and no taffy feature at all**
  (`cargo tree -p irui-core` empty even `--all-features`;
  `-p irui-layout` default = only `irui-core`). Public paths preserved:
  `irui::shaping` etc. re-exported, and `irui::tree` is a facade shim
  module (`irui_core::tree::*` + `arrange_taffy`) so
  `irui::tree::arrange_taffy` still resolves.
- [x] Gates, just run: `--workspace` default, `-p irui` window +
  shaped-text, `--workspace --all-features` (every block `ok`, exit 0),
  clippy `-D warnings`, `fmt --check`, hook self-check, `counter` +
  `dashboard` run — all green.

Slice 3 steps:
- [x] Create `crates/irui-frontends` (`ui`, `extend`, `input` moved;
  `FrameInput` lives in `ui`, so `input` sits beside it — the cycle is
  resolved by construction, no type moves). `crate::` rewrites in the
  moved files: core/layout items → `irui_core::`/`irui_layout::`,
  `crate::ui`/`crate::VERSION` unchanged (the crate defines its own
  `VERSION`, kept in lockstep at 0.1.0).
- [x] Facade features forward (`rope`/`taffy-layout`/`persistent-arena`
  now also enable the frontends features of the same name; `accesskit`
  keeps its facade dep because `gpu.rs` matches on `accesskit::Action`;
  `ui-events` dep moved to frontends). Public paths unchanged via
  module re-exports.
- [x] Gates, just run: `--workspace` default, `-p irui` window +
  shaped-text, `--workspace --all-features` (every block `ok`, exit 0),
  clippy `-D warnings`, `fmt --check`, hook self-check, `counter` +
  `dashboard` run, `cargo tree -p irui-frontends` shows only
  core+layout by default — all green.

Remaining P1.1 slice (last): split `gpu.rs` into renderer-vs-runner and
extract `irui-backend-gpu` / `irui-backend-cpu`. P1.1 is ✅ only when
all Phase-1 members exist.

Out of scope: `no_std` (P1.2), `irui-layout`/`irui-frontends`/
backend crates, any behaviour change, new dependencies.
Done when: the gates above are green with tests/examples unmodified.
Risks: feature unification across the workspace; `compare-bench`
nesting — both handled by explicit `exclude` + facade forwarding.

Baseline before this step (2026-12-07, previously verified): all-features
suite **62/62 green** (32 unit + 27 integration + 2 CLI/MCP + doctest),
clippy `--all-targets --all-features -D warnings` clean, `cargo fmt
--check` clean; `gpu_smoke` pixel parity verified (GTX 1070).
Positioning (per AGENTS.md): immediate-mode UI that sleeps when nothing
changes; borrows one idea each from GPUI/CPUI/egui/Iced/Slint; explicitly
**not** source-compatible with them and no universal "miles better" claim
(tick = parity with egui, ~10× cheaper idle frames — PERF.md).

### Handoff snapshot (for a fresh session)

- Read in order: `llms.txt` → `AGENTS.md` → this file → `ARCHITECTURE.md`
  → `GUIDE.md`. ADRs in `docs/adr/` (0001 skip gate · 0002 identity ·
  0003 seams · 0004 own-hash diffing · 0005 blit study · 0006 layers
  above core may host DOM/native/FFI/wasm).
- Toolchain: `cargo +stable-x86_64-pc-windows-msvc …` (gnullvm default
  has no linker on this machine).
- Feature flags: `window` (wgpu+winit), `shaped-text` (cosmic-text),
  `clipboard` (arboard), `accesskit` + `accesskit-winit` (live a11y in
  both runners), `rope` (ropey editor), `taffy-layout`, `softbuffer`
  (CPU window), `ui-events` + `ui-events-winit` (winit→ui-events pointer
  bridge in both runners), `parley-text`, `vello-cpu`, `vello` (GPU scene
  backend, shared wgpu-30 device), `tiny-skia` (damage-scoped CPU backend),
  `persistent-arena` (M10 prototype, opt-in), `mcp`
  (`irui` CLI + read-only MCP stdio binary), `file-dialog` (rfd).
- Known remaining gaps (honest): GPUI never benchmarked on this machine
  (CPUI's published M4 numbers cited instead); bidi is implicit-level
  visual ordering only (no explicit embeddings/bracket mirroring/Arabic
  contextual forms — needs a shaped glyph-run seam); colour emoji are
  tinted monochrome; no IME candidate window (composition/commit
  consumed, platform draws it); vello GPU renders offscreen and to a
  live surface via intermediate-texture blit (`examples/vello_windowed.rs`,
  screenshot-verified alongside the quad pipeline window).
- Compare-bench methodology caveats live in PERF.md — do not quote its
  Iced hand-driven whole-frame number without the caveat.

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
