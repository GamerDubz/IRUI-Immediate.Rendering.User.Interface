# ARCHITECTURE.md — Fusion UI

Fusion is an immediate-mode UI that sleeps when nothing changes and renders on
CPU or GPU from one scene. It takes one idea each from GPUI (retained scene),
CPUI (CPU rendering), egui (immediate responses), Iced (Elm update) and Slint
(signals); it does not run apps written for them. This file records how the pieces fit, which parts of the wider Rust GUI
ecosystem we adopt, stay compatible with, defer, or deliberately reject —
so future work doesn't re-litigate settled decisions. Current milestone
state lives in `PLAN.md`; measurements in `PERF.md`.

## Frame pipeline

```
OS events / Signal wakeup / timer
        │
        ▼
view(model, ui) ──► arena tree (sibling linked lists, interned strings)
        │            queued Msg ──► update(model)   (after whole view)
        ▼
structural hash of view output
        ├─ identical + no events ──► SKIP layout/scene/paint
        └─ changed ──► flex layout (subtree-hash cache)
                   ──► diff vs retained (own-hash + rect) ──► Damage rects
                   ──► pooled Scene ──► batches ──► GpuDevice (wgpu)
                   │                                  └─► CpuRenderer (damage-clipped)
                   └─► retained = new rects/hashes/info/accessibility
```

Permanent invariants (see `AGENTS.md` for the operational form):
view always executes; signals wake, hash skips; identity excludes dynamic
text; diff correctness (old∪new damage) beats cache cleverness.

## The three seams (extension points)

Positioning (per `AGENTS.md`): Fusion is an immediate-mode UI that sleeps
when nothing changes. It is **not source-compatible** with egui/Iced/
Slint/Xilem/Floem/GPUI — adapters below convert *code shape* into Fusion's
own `Ui`/`Program`; they do not embed foreign toolkits, event loops, focus
or IME systems, and no such claim should be made for them.

1. **App shape** (`src/extend.rs`): `Program` (Elm: `update`+`view`),
   `ImmediateApp` (egui/CPUI: `ui(&mut self, ui)` with inline responses),
   `ViewProgram` (Xilem: pure `view(state)` + `event(state, msg)`).
   Floem maps onto core types directly: Floem signals → `Signal<T>`,
   Floem views → closures, Floem events → responses + `FrameInput`.
2. **Widget**: built-ins (`label/button/checkbox/slider/text_input/image`,
   virtual lists) plus `CustomWidget { measure, paint, on_event,
   damage_key, accessibility }` hosted via `ui.custom(...)` with pointer
   capture. Foreign widgets paint into the shared scene instead of being
   lossily translated.
3. **Backend**: `TextSystem` (measure + glyph raster; default = advance
   model + 5×7 bitmap, `shaped-text` = cosmic-text/swash),
   `GpuDevice` (`NullGpu`, wgpu), windowing = any producer of `FrameInput`
   (`run_windowed` on winit included).

Tooling (CLI/MCP, PLAN M9) is built as the `fusion` binary behind the
`mcp` feature (std-only): it wraps `VERSION`, `compiled_features()`,
`App::stats`, `FrameStats`, `write_ppm`, `scene_texts` with no new core
surface — subcommands plus an MCP stdio server (tools/list, tools/call).

## Ecosystem mapping (adopted / compatible / deferred / rejected)

Decisions from surveying the Rust GUI ecosystem. "Compatible" means the
seams above can host it without core changes; it does not mean tested.

### Adopted in the core today

| Source | What we took |
|---|---|
| GPUI (Zed) | Retained arena tree, elements→batched scene, damage-tracked repaint, hybrid immediate+retained, hover-in-view |
| CPUI (DEEIX) | CPU-only renderer from the same scene, idle-draws-nothing + damage-only redraw budgets, virtualised lists, immediate `ui(&mut self)` shape (`ImmediateApp`) |
| egui | Immediate `Ui` responses, painter→scene building, custom mesh generation analogue (batched quads) |
| Iced | Elm `Program{Model,Msg,update,view}`, message queue drained after view |
| Slint | Reactive `Signal<T>` with versioned dependency tracking; equal-value sets are no-ops |
| winit + wgpu (feature `window`) | Windowing/event loop (incl. user-event wakeups), GPU backend with SDF rounded rects + glyph atlas |
| cosmic-text + swash (feature `shaped-text`) | Real shaping (fallback, proportional advances) + glyph rasterization for both renderers |
| FxHash-style `FastMap` (rustc-hash idea) | Fast non-cryptographic hashing for integer-keyed per-frame maps |
| Masonry/Xilem ideas | Typed declarative view descriptions (`ViewProgram`), retained-tree reconciliation via hash diff, accessibility hook shape |
| Blit (nicoburniske, blueprint only — ADR 0005) | Deferred two-pass layout validation, frame-to-frame rect motion springs (`ui.motion`), typed ambient context (`Ui::context`), tile/rect damage present (`present_with_damage`), TUI cell-diff present; call-site identity converges with our sibling-index+key scheme |
| Floem/Rosin animation ideas | `src/anim.rs`: damped springs + easing + keyframe tracks, driven by `App::wake_in` (see `examples/animation.rs`) |
| Ratatui / microui | `TerminalDevice` ANSI backend over the same scene (`GpuDevice`); microui is the clean-room minimal-immediate reference (layout cursor + command list ≈ our arena+scene) |
| Taffy/Floem/Bevy layout ideas | Equal-track grid containers (`Style::grid_cols`, `ui.grid(..)`) in the existing flex solver; full CSS grid/block remains deferred |
| rstar-style hit testing | Dependency-free uniform-grid `SpatialIndex` for hover/hit-test on large trees (linear scan retained ≤256 nodes) |
| arboard (feature `clipboard`) | OS clipboard: `Clipboard` trait + `ArboardClipboard`, Ctrl+V paste into text widgets via `FrameInput::paste` |
| accesskit (feature `accesskit`) | `to_accesskit_node(&AccessInfo)` conversion for the platform a11y tree |
| Kas/Vizia AccessKit-first design | `AccessInfo`/`AccessRole` collected per frame (`App::accessibility()`) from custom widgets |

### Compatible via the seams (designed for, not yet implemented)

| Source | Seam / path |
|---|---|
| Xilem, Masonry (verified: now lives in the Xilem repo; foundational widget tree explicitly designed so immediate/Elm/reactive layers build on top, with a `TestHarness` doing mouse-click + render-snapshot tests — the pattern our `TESTING.md` harness follows), Freya (Dioxus rsx!), Blitz, Snow UI | `ViewProgram` + `CustomWidget`; Freya/Blitz need a component/HTML layer above `Ui`, not core changes |
| Floem (verified: Lapce team; `RwSignal`/`derived` fine-grained reactivity, view tree built once, Taffy flex/grid, vger/vello wgpu or tiny-skia CPU renderers, CSS-like classes/themes, springs/transitions, element inspector) | `Signal` + `CustomWidget` painted as SDF quads (our wgpu shader already does SDF rounded rects). Key difference: Floem builds its view once and updates reactively; Fusion re-runs the view and skips via structural hash (ADR 0001) — same idle outcome, different execution contract |
| libcosmic (Iced fork), Iced widgets (`iced_aw`) | `Program` + custom widgets; theming = `Style` tokens |
| Kas, Vizia (morphorm layout, AccessKit-first) | `AccessInfo` → `accesskit` adapter; layout solver behind `measure` seam |
| Cushy, Tessera, Rosin, zgx, rui, Rosace, Teksilo | Same seams; their differentiators (SDF shaders, hot reload, flight recorders) are backend/debugging-layer features (see PLAN) |
| GPUI-CE, gpui-component | Retained-scene/component patterns map to `CustomWidget` + widgets; GPUI itself is a benchmark reference, not a dependency |
| Docking/plots/node-graphs (egui_dock, egui_plot, iced_aw) | Composite widgets built from built-ins + `CustomWidget` canvas painting |
| Ratatui-style TUIs, `embedded-graphics` | Terminal backend implemented (`TerminalDevice`); framebuffer/`embedded-graphics` target via a `GpuDevice` writing to a pixel slice |
| Bevy UI / Fyrox / macroquad::ui | Flexbox alignment adopted in simplified form (equal-track grid); full taffy solver deferred; ECS-as-core-model explicitly not adopted |

### Deferred (planned, sequenced in PLAN.md)

| Item | Why deferred / trigger |
|---|---|
| taffy (full flexbox/grid/block solver) | Simplified equal-track grid shipped in the built-in solver; complete taffy backend implemented behind feature `taffy-layout` (whole-tree solve, leaf sizes from cached measure) — built-in solver remains default for dependency-free builds |
| generational arena (`slotmap` idea) | Current `Option<usize>` linked lists can't dangle (arena reset per frame); generational indices matter if nodes outlive a frame — evaluate with persistent widgets |
| parley (Linebender shaping) / rustybuzz | cosmic-text already covers shaping+fallback; revisit for bidi/emoji correctness |
| `accesskit` platform tree plumbing | Node conversion (`to_accesskit_node`, feature `accesskit`) shipped; feeding the live Windows/macOS/Linux a11y tree from the winit runner is the remaining step |
| vello / vello_cpu backend | wgpu quad pipeline covers current widgets; vello when arbitrary vector paths/shadows are needed |
| ropey text buffers | Multi-line `text_area` on `String` shipped; rope needed only for million-line editor-scale buffers |
| `rfd` dialogs, tray | Platform services behind the windowing seam; no widget needs them yet (clipboard via arboard shipped) |
| `rstar` hit-testing | Retained order is linear and damage-bounded; revisit at 10k+ interactive nodes |
| Text wrapping/line-break (`unicode-linebreak`) | Known limitation: long labels overflow instead of wrapping |
| Hot reload (subsecond-style) | Dev-tooling layer above `Program`; not core |

### Rejected / out of scope for the core

Within the core (ADR 0006 rescopes this list; it no longer applies
above the core): WebView stacks (Tauri/Wry/Tao-as-renderer,
webview2/webkit), HTML/CSS DOM engines (Stylo/Blitz-as-core, Azul), JS
bridges (Neon/napi-rs, flutter_rust_bridge, uniFFI shells), OS-native
bindings as the core rendering model (gtk4/CXX-Qt/FLTK/Cacao/windows-rs),
wasm/DOM frameworks as the core model (Leptos/Yew/Dioxus web), and
hot-reload machinery. Above the core — ROADMAP Layer 1 front-ends and
Layer 4 backends, sequenced in `ROADMAP.md` Phases 2–3 — these are
permitted behind their own features/crates: HTML/CSS front-ends,
native-OS projector backends, wasm/LiveView DOM, FFI front-ends. The
core boundary itself is unchanged: no such dependency in the default
build, abstract `FrameInput` in, arena + damage + semantic tree out.
Keeping them out of the core is what keeps it dependency-free and
auditable.

## Rendering backends

- **CPU** (`CpuRenderer`): ARGB framebuffer, alpha blending, SDF-ish rounded
  corners, damage-clipped repaint only. Presentation via any pixel-buffer
  blit (softbuffer/pixels-style) or PPM export for tests.
- **GPU** (`WgpuRenderer`, feature `window`): one pipeline, vertex =
  pos/uv/color/rect/radius/kind; fragment = rounded-box SDF or atlas sample;
  batches honoured as consecutive draw ranges (painter's order preserved).
  sRGB targets get linearized vertex colours so GPU bytes match CPU exactly
  (verified by `gpu_smoke` pixel comparison).
