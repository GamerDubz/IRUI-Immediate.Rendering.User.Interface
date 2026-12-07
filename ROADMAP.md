# ROADMAP.md — IRUI: Master Architecture (4 layers, 8 archetypes, 3 phases)

This supersedes the earlier Modes A–E roadmap. Direction of travel after
`PLAN.md` M0–M10 (all done, in the single `irui` crate). `PLAN.md` =
the currently executing plan; this file = the ordered backlog it is drawn
from. Measurements live in `PERF.md` only; settled decisions in
`ARCHITECTURE.md` (see "Decisions this supersedes" below).

Status legend: ✅ done (tests/commands run) · 🔨 in progress · ⏭ next ·
💡 trigger-based (not sequenced — starts only when its trigger is met).
Invariant: **exactly one ⏭ at a time.** That item is "the next thing".

## Trigger protocol — "we doing the next thing on the roadmap"

Exact phrases (any case): `we doing the next thing on the roadmap`,
`doing the next thing on the roadmap`, or naming an item (`do P1.3`,
`roadmap P2.1`). When one is said, before writing any code:

1. Read this file, `PLAN.md`, `ARCHITECTURE.md`, `AGENTS.md`.
2. Pick the single ⏭ item (or the named item). If there is not exactly
   one ⏭, or it conflicts with the invariants below, stop and report —
   do not guess.
3. Write the plan into the **`## Current step` section of `PLAN.md`**
   (leave the completed M0–M10 history below it untouched):
   item id + title, goal, why now, scope (files, verified by reading/grep —
   not guessed), ordered step checklist, explicitly out of scope,
   done-when (tests + gate commands), risks/unknowns — including, for
   any new dependency named in this roadmap, a step verifying the crate
   exists, is maintained, fits the licence, and (where required) is
   `no_std`, plus why it beats or complements the in-house equivalent.
   Mark the item 🔨 in both `PLAN.md` and here.
4. **Then follow that plan in the same turn** — writing the plan is not
   the deliverable and not a stopping point. (Stop after step 3 only if
   the user said "plan only" / "just make the plan".)
5. Check steps off in `PLAN.md` as they land. At the end, run the gates
   once (`AGENTS.md` commands), then in the same change: mark the item
   ✅ here, move ⏭ to the next item, and reset `PLAN.md` Current step to
   "Plan complete" state (or the next item if continuing).
6. If the plan turns out wrong or stale mid-flight: stop, record why in
   this file, re-plan — never silently patch the same layer repeatedly.

## Target architecture

Named crates below are **candidate implementations at each seam**, not
mandated dependencies: an item adopts one only after its verification
step in the PLAN, and only where it beats the in-house equivalent
(existing `Interner`, slab `Arena`/`GenHandle`, `FastMap`, uniform-grid
`SpatialIndex`, `anim.rs` springs). The layers, the workspace boundary,
the trait seam, and the 3-phase order are the commitment.

### Layers

| Layer | Contents |
|---|---|
| 1. Front-end drivers | Immediate/Elm Rust (`ui.button()` + `Msg`); HTML+CSS parser (`stylo` + `lightningcss`, Phase 3); RON/LiveView (`maud`/WebSocket, Phase 2–3); C/Lua/script FFI (`uniFFI`/Luau, 💡 trigger-based) |
| 2. `irui-core` — universal brain (`no_std` + `alloc`) | Pooled arena (slotmap or fixed stack buffer for MCU mode); structural differ (`rustc-hash`/FxHash) with upward/downward damage rects; string & style interner (`lasso`, `palette` OKLCH tokens, `velvet` springs are candidates); spatial index (`rstar` candidate) + normalised input (`ui-events`); semantic accessibility tree (`accesskit` + `kittest`) |
| 3. Layout & text engines (swappable solver plugins) | Flexbox/Grid (`taffy`); linear constraints (`kasuari`/Cassowary, Phase 3); rich text & buffers (`parley` + `fontique`, `ropey`, `unicode-bidi`) |
| 4. Target backends (8 archetypes) | Desktop/mobile; native OS projector; pure-Rust browser; shader/SDF/XR; CAD/audio-plugin; bare-metal MCU; terminal/pixel TUI; server LiveView/WASM |

`unicode-segmentation` is a candidate for grapheme-aware Left/Right,
Backspace, and Delete in `TextEditor` and `RopeEditor`. Keep its integration
above `irui-core` so the core remains dependency-free.

### One frame loop (all archetypes)

1. **Input normalisation** (`ui-events`): winit / baseview / crossterm /
   touch IRQ → `irui_core::FrameInput` → spatial index hit-test
   (previous frame's rects; known before the view runs).
2. **Front-end pass** (`irui-frontends`): immediate/Elm runs
   `view(&mut model, &mut ui)` — always executes, never skipped; HTML/CSS
   (Phase 3) emits the same arena nodes. Identity = parent+kind+index/key,
   never dynamic text.
3. **Structural diff & damage gate** (`irui-core`): bottom-up FxHash
   per subtree; root unchanged + nothing ticking → skip layout/scene/
   paint entirely. Dirty flags propagate only to changed subtrees;
   damage = old∪new rects of changed/moved nodes + removed rects.
4. **Deferred layout & shaping** (`irui-layout`): resolve dirty nodes
   only (taffy, or kasuari in Phase 3); shape text (parley) for dirty
   nodes; update the `accesskit` semantic tree in the same pass
   (`kittest` asserts against it headlessly).
5. **Backend execution** (Layer 4): GPU/SDF/plugin → `vello::Scene` or
   instanced wgpu quads/glyphs; CPU/headless → `vello_cpu`/`tiny-skia`
   into RAM + `softbuffer` present; native OS → mutate only changed
   control properties; TUI/MCU/LiveView → ANSI cells, scanline pixels,
   or binary WebSocket patches.

### Core trait seam (target contract, `crates/irui-core/src/backend.rs`)

```rust
#![no_std]
extern crate alloc;
use alloc::vec::Vec;

/// Universal contract implemented by every Layer 4 target backend.
pub trait IRUIBackend {
    type Error;
    fn render_frame(
        &mut self,
        arena: &Arena,
        damage_rects: &[Rect],
        access_update: Option<accesskit::TreeUpdate>,
    ) -> Result<(), Self::Error>;
    fn poll_events(&mut self, out: &mut Vec<FrameInput>) -> Result<(), Self::Error>;
}
```

Types must be core-owned or core-re-exported; whether `accesskit` and
`ui-events` are `no_std`-clean is verified in P1.2 before this signature
is frozen. It supersedes today's internal `GpuDevice` seam, which P1.1
maps onto it rather than breaking callers silently.

### Workspace layout (target, built crate-by-crate per phase)

```toml
[workspace]
resolver = "2"
members = [
    "crates/irui-core",          # Layer 2: arena, FxHash differ, events, AccessKit
    "crates/irui-layout",        # Layer 3: taffy + kasuari + parley
    "crates/irui-frontends",     # Layer 1: Immediate/Elm, HTML/CSS (stylo), LiveView
    "crates/irui-backend-gpu",   # Archetypes 1,3,4,5: wgpu, vello, glyphon, lyon, vger-rs
    "crates/irui-backend-cpu",   # Archetypes 1,7: vello_cpu, tiny-skia, softbuffer, fontdue
    "crates/irui-backend-os",    # Archetype 2: objc2, windows-rs, gtk4-rs, rfd, muda, arboard
    "crates/irui-backend-tui",   # Archetype 7: crossterm + unicode-linebreak + unicode-width
    "crates/irui-backend-mcu",   # Archetype 6: embedded-graphics + fontdue (no_std)
    "crates/irui-backend-web",   # Archetype 8: WASM DOM + WebSocket binary patcher
    "crates/irui",               # Public facade crate, features select backends
]
```

Members are added when their phase item starts — no stub crates.
`compare-bench/` stays outside the workspace, as today.

### Current home → target member (nothing here is built yet)

| Target member | Today in `irui` | Status |
|---|---|---|
| `irui-core` | `core.rs`, `geom.rs`, `tree.rs` (diff/damage), `render.rs` scene/`GpuDevice`, `anim.rs`, `extend.rs` a11y data, `input.rs` | ✅ extracted (P1.1/1) + `#![no_std]`+alloc (P1.2, wasm32-checked); a11y builders/`input.rs` now in irui-frontends (P1.1/3) |
| `irui-layout` | built-in flex/grid in `tree.rs`; `taffy` (`taffy-layout`); `parley` (`parley-text`); `ropey`; `cosmic-text` | ✅ plugins extracted (P1.1/2) + single `arrange` seam (P1.3); kasuari = P3.5 |
| `irui-frontends` | `ui.rs` (`Ui`/`Program`), `extend.rs` (`ImmediateApp`/`ViewProgram`) | ◐ slice 3 extracted (2026-12-07, incl. `input.rs`); HTML/CSS = P3.4 |
| `irui-backend-gpu` | `gpu.rs` (`window`: wgpu), `vello_gpu_backend.rs` (`vello`) | ✅ extracted (P1.1/4) + both devices behind `IRUIBackend`, windowless `renderer` feature (P1.4) |
| `irui-backend-cpu` | `CpuRenderer`, `tiny_skia_backend.rs`, `vello_backend.rs`, `softbuffer` | ✅ extracted (P1.1/4) + all devices behind `IRUIBackend` + facade `FallbackDevice`/`run_windowed_auto` (P1.5); built-in `CpuRenderer` stays in irui-core |
| `irui-backend-os` | `accesskit-winit` live tree; `rfd` dialogs; `arboard` clipboard | ◐ slice 1 (2026-12-07): neutral projector + Win32 host behind `windows` feature; events/IME/menus/macOS/GTK = later slices |
| `irui-backend-tui` | `TerminalDevice` (ANSI over the scene) | ✅ extracted + crossterm runner + UAX#14 wrapping (P2.2); pixel mode stays backend-cpu softbuffer (fontdue evaluated, not adopted) |
| `irui-backend-mcu` | — | ⬜ P3.3 |
| `irui-backend-web` | — (CLI/MCP stdio binary exists; not LiveView) | ◐ first slice (P2.3): binary arena-patch protocol + wasm32 proof; DOM/LiveView transport = Phase 3 |
| `irui` facade | the crate itself (`Cargo.toml` features, `lib.rs` re-exports) | ◐ stays at workspace root; re-exports all members at original paths |

## The 8 archetypes

| # | Archetype | Phase | Current analogue / gap |
|---|---|---|---|
| 1 | IRUI — hybrid immediate/Elm + deferred layout + dual GPU/CPU | 1 | largely shipped in one crate (winit+wgpu, `vello_cpu`/`tiny-skia`+softbuffer, taffy, parley/cosmic, accesskit); becomes the workspace in P1 |
| 2 | Native OS widget projector (objc2/windows-rs/gtk4-rs, muda, rfd, uniFFI) | 3 | not built; scoped by ADR 0006 — P3.2 |
| 3 | Pure-Rust browser / HTML+CSS engine (stylo, lightningcss, taffy, parley, vello/skia-safe) | 3 | not built — P3.4 |
| 4 | Shader/SDF/XR creative engine (wgpu+naga+lyon+vger-rs, palette OKLCH, velvet springs, rstar, subsecond hot-patch) | 3 | partial: wgpu SDF quads + own springs/spatial index exist; no lyon/vger/hot-reload — P3.6 |
| 5 | Constraint CAD/inspector/docking (kasuari, glyphon+etagere, ropey, arboard, baseview) | 3 | partial: ropey shipped, built-in solver only; no kasuari/baseview — P3.5 |
| 6 | Bare-metal MCU GUI (embedded-graphics + fontdue, zero-alloc) | 3 | not built; needs core fixed-buffer mode — P3.3 |
| 7 | Terminal & pixel TUI (crossterm, taffy, unicode-linebreak, unicode-width, softbuffer, fontdue) | 2 | partial: ANSI `TerminalDevice` + softbuffer shipped; crossterm = P2.2 |
| 8 | Server LiveView / WASM (binary arena patches over WebSocket → DOM/`WebUI`) | 2–3 | not built; wasm proof first — P2.3 |

## Decisions this supersedes (resolved by ADR 0006)

`ARCHITECTURE.md`'s "Rejected / out of scope" and `PLAN.md`'s non-goals
formerly excluded DOM/HTML engines, OS-native bindings as the rendering
model, JS/FFI shells, wasm/DOM frameworks and hot reload everywhere.
**ADR 0006** (`docs/adr/0006-layers-above-core-host-dom-native-and-ffi.md`,
accepted 2026-12-07, this change) rescopes those exclusions to
`irui-core` only: Layers 1/4 above the core may host them behind
their own features/crates, sequenced by the phases below. `ARCHITECTURE.md`
and `PLAN.md` were updated in the same change; ROADMAP P3.1 is ✅.
No item is ADR-blocked any more — the remaining gates are sequencing
and per-dependency verification.

Invariants that survive every phase (`AGENTS.md`): view always executes;
signals wake, hash skips; identity excludes dynamic text; damage
correctness over cleverness; `irui-core` never imports OS/GPU/windowing
headers — each target compiles only the crates it needs.

## Phase 1 — Ship IRUI v1 (Archetype 1, always shippable)

### ✅ P1.1 — Workspace extraction, behaviour unchanged (done 2026-12-07)

Slice 1 (2026-12-07): `crates/irui-core` extracted (`geom`, `core`,
`anim`, `executor`, `tree`, `render`), root manifest is the workspace,
facade re-exports keep every public path/test/example unchanged.
Slice 2 (2026-12-07): `crates/irui-layout` extracted (`shaping`,
`parley_text`, `rope_editor`, `taffy_layout` ex-`tree.rs`);
`cargo tree -p irui-core` = no deps even `--all-features`.
Slice 3 (2026-12-07): `crates/irui-frontends` extracted (`ui`, `extend`,
`input` — `FrameInput` cycle resolved by co-location).
Slice 4 (2026-12-07): `crates/irui-backend-gpu` /
`crates/irui-backend-cpu` extracted; `gpu.rs` split renderer-vs-runners.
All Phase-1 members exist; gates incl. `gpu_smoke` parity green.

- **Goal:** create the workspace with Phase-1 members
  (`irui-core`, `irui-layout`, `irui-frontends`,
  `irui-backend-gpu`, `irui-backend-cpu`, `irui` facade) by moving
  today's modules per the mapping table. Public API via the facade does
  not change; every existing test/example passes unmodified.
- **Out of scope:** `no_std` (P1.2), any backend behaviour change,
  renaming shipped features more than the move forces.
- **Done when:** workspace `cargo test` (gates per `AGENTS.md`) green,
  `counter`/`dashboard` run, `cargo tree` for `irui-core` shows no
  OS/GPU/windowing deps. This is a move, not a rewrite — a diff that
  changes behaviour is a failed item.

### ✅ P1.2 — `irui-core` to `no_std` + `alloc` (done 2026-12-07)

- **Goal:** core builds `#![no_std]` with `alloc` only: inventory std
  uses in the moved core, gate or remove std-only surface (filesystem,
  threads) into backends/facade, verify `ui-events`/`accesskit`
  compatibility, freeze the `IRUIBackend` trait above against real
  types. Depends on P1.1.
- **Done when:** core compiles `no_std` (a documented target — wasm32 or
  thumbv6/7 — checked in the item's PLAN), std test suite still green,
  `IRUIBackend` has an in-test null/headless implementation. If a
  dependency blocks `no_std`, record it here and stop rather than
  forking silently.

### ✅ P1.3 — `irui-layout` as swappable solver plugins (done 2026-12-07)

- **Goal:** layout/text behind one core-facing seam in
  `crates/irui-layout`: built-in flex/grid remains the dependency-free
  default, `taffy` and `parley`(+fontique) become its plugins, cosmic
  stays available. Deferred/dirty-subtree solving only (frame loop §4).
  Depends on P1.1 (P1.2 in parallel-safe order: layout after core types
  settle).

### ✅ P1.4 — `irui-backend-gpu` (wgpu + vello) (done 2026-12-07)

- **Goal:** move the wgpu quad pipeline and the vello scene backend
  behind `IRUIBackend`; renderer must also be usable windowless
  (render into a host texture — the old embedded-surface need) with no
  `winit` in the build. `lyon`/`glyphon`/`vger-rs`/`etagere`/`naga` are
  candidates for Archetypes 4–5 needs only, adopted in Phase 3 items
  with verification — not Phase 1 by default. Depends on P1.1–P1.2.

### ✅ P1.5 — `irui-backend-cpu` + GPU→CPU fallback (done 2026-12-07)

- **Goal:** `CpuRenderer`/`tiny-skia`/`vello_cpu` + `softbuffer` present
  behind `IRUIBackend`, plus automatic fallback: GPU unavailable →
  CPU path, same binary, no feature rebuild. Depends on P1.4.

### ✅ P1.6 — Front-end happy path: `irui::run(...)` + 12 core widgets (done 2026-12-07)

- **Goal:** `irui-frontends` immediate/Elm API (today's `Ui`/`Program`/
  adapters) with the documented minimal entry point — write the
  ~15-line example first, then make the API match it, not the reverse —
  and audit the core widget set against the "12 widgets" claim, filling
  only real gaps. Depends on P1.1.

### ✅ P1.7 — v1 release gate (done 2026-12-07) — Phase 1 complete

- **Goal:** Phase-1 workspace is the shipped product: full gates
  (`AGENTS.md`), examples (`counter`, `dashboard`, `bench`, `gpu_smoke`)
  green, `GUIDE.md`/`llms.txt` updated to the workspace, `PERF.md`
  numbers only from runs on this machine. No Phase-2 member is created
  before this gate passes.

## Phase 2 — Tooling & terminal backends (Archetypes 7, 8-first-slice, 1-tests)

### ✅ P2.1 — `kittest` headless runner completion (done 2026-12-07)

- **Goal:** audit `TestHarness` + accessibility tree against the
  kittest-style list (find/click by role/text, type, layout-rect and
  a11y assertions, snapshots in `cargo test`) and fill only gaps found;
  the runner lives against `irui-core`'s semantic tree, no second
  harness. Depends on P1.7.

### ✅ P2.2 — `irui-backend-tui` (crossterm + pixel mode) (done 2026-12-07)

- **Goal:** crossterm input/ANSI output behind `IRUIBackend`
  (today's `TerminalDevice` moves here), `unicode-linebreak` wrapping,
  `unicode-width` display-cell positioning and clipping, plus softbuffer +
  `fontdue` (candidate, verified in-plan) pixel mode
  sharing the same layout tree and keyboard navigation. Depends on P1.7.

### ✅ P2.3 — `irui-backend-web` first slice (wasm proof + patch protocol) (done 2026-12-07) — Phase 2 complete

- **Goal:** prove `irui-core` compiles for `wasm32-unknown-unknown`
  (exact command recorded; installing the target is a stated
  prerequisite), then design the binary arena-patch protocol. DOM shell
  output is scoped by ADR 0006 (see Decisions). Full LiveView = Phase 3.

## Phase 3 — Specialised shells (Archetypes 2, 3, 4, 5, 6, 8)

### ✅ P3.1 — ADR gate: amend the non-goals (done, ADR 0006)

- Landed as `docs/adr/0006-layers-above-core-host-dom-native-and-ffi.md`
  (2026-12-07), superseding the DOM/native-OS/FFI exclusions for Layers
  1 and 4 only, with `ARCHITECTURE.md` and `PLAN.md` updated in the same
  change. Phase-3 items are no longer ADR-blocked; they remain sequenced
  after Phases 1–2.

### ⏭ P3.2 — `irui-backend-os`: native OS projector (Archetype 2) (🔨 slice 1 landed: neutral projector + Win32 host; events/IME/menus/macOS/GTK remain)

- **Goal:** diff arena → mutate live AppKit/UIKit (`objc2`), Win32
  (`windows-rs`), GTK4 widgets — changed properties only — with native
  IME/menus (`muda`)/dialogs (`rfd`); each platform behind its own
  feature, building only on its OS. Every dep verified in-plan.

### P3.3 — `irui-backend-mcu`: bare-metal (Archetype 6)

- **Goal:** zero-alloc mode: fixed stack/ring buffers in core (the
  heap arena is explicitly not used here), `embedded-graphics` +
  `fontdue` scanline rendering, normalised hardware input. A documented
  RAM budget is part of done-when, proven on a `no_std` target build.

### P3.4 — HTML/CSS front-end (Archetype 3)

- **Goal:** `stylo` + `lightningcss` parse markup/styles into the same
  arena nodes `irui-frontends`' Rust API emits; rendering targets
  `irui-backend-gpu` (vello) — `skia-safe` only if verified and
  justified in-plan.

### P3.5 — Constraint solver + CAD/docking shell (Archetype 5)

- **Goal:** `kasuari` as a second `irui-layout` solver plugin
  alongside taffy; `baseview` host embedding (audio plugin/CAD);
  `glyphon` + `etagere` atlas/text in `irui-backend-gpu` if the
  verification step justifies them over the current atlas.

### P3.6 — Shader/SDF/XR engine (Archetype 4)

- **Goal:** custom WGSL/SDF rendering (`naga`, `lyon`, `vger-rs` —
  candidates, verified in-plan), `palette` OKLCH tokens in the style
  interner, springs as animation drivers (`velvet` candidate vs
  `anim.rs`), R-tree spatial culling (`rstar` candidate vs current
  `SpatialIndex`, adopted only on a measured need), hot-patching
  (`subsecond` candidate) as a dev-layer feature, never in core.

### 💡 LiveView full / FFI front-ends (trigger-based)

Server-driven WebSocket LiveView completion (Archetype 8) and C/Lua FFI
front-ends (`uniFFI`/Luau, Layer 1) start only on a concrete user need;
they plug into `irui-frontends`/`irui-backend-web` without touching
`irui-core`.

## Non-goals (reaffirmed, as amended by ADR 0006)

`irui-core` stays free of OS, GPU, windowing, DOM, and JS concerns in
every phase; no backend is added to Phase 1 by default; no named
candidate crate is adopted without its verification step; removing the
built-in solver, bitmap font, or CPU renderer is not on this roadmap.
