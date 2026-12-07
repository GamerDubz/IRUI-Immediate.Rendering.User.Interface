# IRUI (Immediate Rendering User Interface)

An immediate-mode Rust UI that sleeps when nothing changes and renders on CPU
or GPU from one scene. It takes one idea each from GPUI, CPUI, egui, Iced and
Slint (and borrows patterns from Xilem/Masonry, Floem, Kas, Vizia and others
below); it does not run apps written for those frameworks.
Zero external crates in the core.

Where IRUI actually wins today (measured, `PERF.md`): idle frames
(view+hash only, then sleep via signal/timer wakeups — ~10× cheaper than
egui's always-rebuild frame) and embeddability (dependency-free core,
identical scene on CPU or GPU). On constantly-changing frames it is at
parity with egui.

| From | What IRUI takes |
|------|-------------------|
| **GPUI** (Zed) | Retained arena tree, elements → batched scene graph, GPU draw-call batching, damage-tracked repaint, hybrid immediate + retained model |
| **egui** | Immediate-mode `Ui` API: `ui.button("+")`, `ui.checkbox(...)`, `ui.slider(...)` return responses right in the view |
| **Iced** (+ libcosmic) | Elm architecture: `Program { type Model; type Msg; update; view }`, widgets can queue messages drained through `update` |
| **Slint** | Reactive `Signal<T>` properties with dependency tracking — write in a signal, dependent views repaint; equal-value writes are no-ops |
| **CPUI** (DEEIX) | A software CPU rasterizer consuming the *same* scene; idle-draws-nothing + damage-only redraws; virtualised lists |
| **Xilem / Masonry** (Linebender) | Declarative pure `view(state)` apps (`ViewProgram`), retained-tree reconciliation, AccessKit-ready widget hook, headless test-harness pattern (see `TESTING.md`) |
| **Floem** | Fine-grained signals as the wakeup/dependency layer, CSS-like chained styling (`Style` builder), SDF-shaped GPU quads, spring/easing animation primitives (`src/anim.rs`); its build-view-once model is the contrasting execution model documented in ADR 0001 |
| **Freya / Dioxus / Blitz** | rsx-style declarative composition maps onto closure-based views today; Stylo/Taffy/CSS layout is the deferred backend swap (`ARCHITECTURE.md`) |
| **Kas / Vizia** | Stateful trait widgets + AccessKit-first design (`CustomWidget::accessibility`); morphorm-style sub-linear layout is a deferred `measure` backend |
| **Bevy UI / Fyrox / Ratatui** | Flexbox-first layout, retained widget trees, and immediate cell/framebuffer rendering — a terminal/framebuffer `GpuDevice` is a planned backend over the same scene |
| **microui** | Clean-room reference for minimal immediate mode: layout cursor + command list in ~1k lines — the shape IRUI's `Ui` aims at |
| **Foundational crates** | winit (windowing, adopted), wgpu (GPU, adopted), cosmic-text+swash (shaping, adopted), tiny-skia (benchmark reference), arboard + accesskit (adopted behind features), taffy-style grid (simplified, adopted), rstar-style spatial index (adopted, dependency-free); vello/parley/ropey/slotmap remain deferred with triggers (`ARCHITECTURE.md`) |

Inspection depth, honestly: GPUI, CPUI, egui, Iced, Slint, Masonry and Floem
were read directly (docs/source); the remaining frameworks are classified
from the ecosystem survey in `ARCHITECTURE.md` as adopted/compatible/
deferred/rejected so their ideas are mapped to IRUI's seams without
pretending each repo was audited line-by-line.

See the [project index](PROJECT_INDEX.md) for what IRUI borrowed, tested,
or deferred and how to verify the remaining work.

## How a frame works

```
FrameInput ─► view() builds arena tree (sibling linked lists, interned strings)
           ─► structural hash of the view output
                ├─ identical to last frame + no events ─► SKIP layout/scene/paint
                └─ changed ─► layout (structural-hash cache)
                            ─► diff vs retained frame ─► Damage rects
                            ─► pooled Scene ─► batches ─► GpuDevice (you) / CpuRenderer
```

## Optimisations

- **Slab arena + sibling linked lists** — nodes allocate nothing per frame after
  warm-up; `Arena::reset()` keeps capacity (`crates/irui-core/src/core.rs`, `tree.rs`).
- **String interning** — every widget text is stored once; nodes hold a `u32`.
- **Structural-hash layout cache** — unchanged subtrees reuse measured sizes
  (86% hit rate on the bench tree).
- **Own-hash diffing** — a changed leaf damages its own rect, not every
  ancestor's (subtree hashes are still kept for layout/skip decisions).
- **Damage repaint** — the CPU renderer repaints only damaged rects; pixels
  outside damage are preserved bit-for-bit (tested).
- **Frame skipping** — identical view output + no events = no layout, no scene
  build, no paint. This is wear egui (repaints continuously) and GPUI
  (re-renders the scene) don't have.
- **Pooled scene buffer** — `Vec<DisplayItem>` capacity is retained across frames.
- **Consecutive-material batching** — painter's order is preserved, so batching
  can never break overlap correctness.

## Quickstart

From an IRUI checkout, run the headless counter demo:

```sh
cargo run --example counter
```

The demo writes `target/counter.ppm`. To use the library from a separate
Cargo project, add the checkout as a path dependency and adjust the path
to match your directory layout:

```toml
[dependencies]
irui = { path = "../IRUI-Immediate.Rendering.User.Interface" }
```

Save the following as `src/main.rs` in your project, then run `cargo run`
from its root. It writes `frame.ppm` in that directory.

```rust
use irui::*;

struct Counter { count: i32 }
#[derive(Clone)]
enum Msg { Inc, Dec }
struct CounterApp;

impl Program for CounterApp {
    type Model = Counter;
    type Msg = Msg;
    fn update(m: &mut Counter, msg: Msg) {
        match msg { Msg::Inc => m.count += 1, Msg::Dec => m.count -= 1 }
    }
    fn view(m: &mut Counter, ui: &mut Ui<'_, Msg>) {
        ui.column(Style::default().padding_all(16.0).gap(8.0).grow(1.0), |ui| {
            ui.label(&format!("count: {}", m.count));
            ui.row(Style::default().gap(8.0), |ui| {
                ui.button_msg("-", Msg::Dec);
                ui.button_msg("+", Msg::Inc);
            });
        });
    }
}

fn main() {
    let mut app = App::<CounterApp>::new(Counter { count: 0 }, Size::new(400.0, 300.0));
    app.frame(&FrameInput::default());
    app.write_ppm("frame.ppm").unwrap(); // no window/GPU needed to run
}
```

Or with egui-style direct responses (no Msg): `if ui.button("+") { m.count += 1 }`.
And with Slint-style reactivity: keep state in a `Signal<i32>`, read it with
`.get()` in the view — `signal.set(2)` marks dependent frames dirty
automatically (equal-value `set` is a no-op).

## CLI and agent tooling

Build the optional CLI with `cargo build --release --features mcp --bin irui`.
Run `./target/release/irui --help` from the checkout (on Windows,
`.\target\release\irui.exe --help`). The `inspect --json` command returns
the built-in counter's viewport, text, and frame counters without writing
a file. Use `render preview.ppm` to export an image locally.

For MCP, point your client's stdio command at the built `irui` executable
and pass `["mcp"]` as its arguments. It advertises four read-only tools:
`irui_version`, `irui_features`, `irui_scene_texts`, and `irui_inspect`.
It negotiates MCP revisions 2024-11-05 through
2025-11-25 (2024-11-05, 2025-03-26, 2025-06-18 and 2025-11-25).

For projects upgrading from Fusion UI, see the [migration notes](CHANGELOG.md#branding-and-migration).

## Measured performance

`cargo run --release --example bench` — 303-node tree, 900×700, Windows/MSVC,
release+LTO on the development machine (absolute numbers are machine-dependent):

| Regime | Cost/frame (varies run-to-run on this machine) |
|--------|-----------|
| Idle (identical view → frame skipped) | ~25–45 µs |
| Signal tick (one label changes, local damage) | ~300–350 µs |
| Worst case (every label re-interned/re-measured) | ~3.0–3.3 ms |

Layout-cache hit rate 86.0%, text-cache hit rate 86.6% over the run. The idle
number is dominated by the bench app's own `format!` calls in its view closure,
not by the framework. A full repaint is never required for a small change:
changing one counter label damages ~18% of a 520×300 window (the stretched
label line), and pixel-level tests prove undamaged regions are untouched.

### Head-to-head: IRUI vs egui vs Iced (this machine)

`compare-bench/` runs the *same* program in three frameworks — a tick label
plus 60 rows of (label, button, label, spacer) at 900×700, tick changing every
frame so nothing can be reused wholesale. Median of 5 runs × 500 frames,
3 repetitions (ranges across repetitions):

| Framework | What is timed | µs/frame |
|-----------|---------------|----------|
| **IRUI** | full pipeline: view + hash + layout + diff + scene + **CPU paint** | 269–329 |
| **IRUI** | idle frame (identical view → skipped) | 26–39 |
| egui 0.38 | layout + shape generation + **tessellation** (excludes GPU upload/draw) | 271–359 |
| Slint 1.19 | software-renderer whole frame into an RGB buffer (excl. present) | 215–416 |
| Iced 0.14 | view-tree construction only — a *lower bound*; layout/paint excluded | 38–48 |

Read it honestly: on constantly-changing frames IRUI is at **parity with
egui while doing strictly more work** (CPU painting vs tessellation alone)
and somewhat behind Slint's software renderer on this program; on idle
frames IRUI is ~10× cheaper because egui rebuilds every frame and
IRUI's structural-hash skip does not. Iced's hand-driven whole-frame
number (~108–144ms, methodology caveat in `PERF.md`) bypasses the real
runtime's caching — for published whole-frame numbers see CPUI's
comparison below.

For context, CPUI's own published comparison (Apple M4 Pro, counter changing
every frame, <https://cpui.io/guides/performance/>): CPUI itself 0.30–0.36 ms
CPU/frame, Iced-wgpu 1.07–1.68 ms, egui-wgpu 1.35–1.44 ms, GPUI 2.02–2.16 ms.
CPUI's offscreen budgets: idle 0.005 ms, full 800×600 frame 0.098 ms, scrolling
a 100,000-row list 0.192 ms (median p95). IRUI matches CPUI's key mechanisms
(idle draws nothing; damage-only redraws; virtualised lists) and adds the
GPU path, Elm loop and reactive signals CPUI does not have — while CPUI ships
real text shaping (HarfRust/Skrifa/Zeno) and 40+ widgets that IRUI plugs
into through the same seams (see *Extending*).

## Component gallery

Run `cargo run --locked --features window,clipboard --example gallery` for a
native preview with **Copy Rust snippets**. If the clipboard is unavailable,
copy the snippets from the [example source](examples/gallery.rs). For a headless
preview, run `cargo run --locked --example gallery` to write `target/gallery.ppm`.

The gallery shows focusable inputs, a disabled-to-enabled Save button, and a
100,000-row list that builds only the four visible editors. Wheel over the rows
to scroll in whole-row steps, or Tab to Earlier/Later and press Enter or Space.
Edit a row, then swap pairs: the note and keyboard focus follow the item's stable
ID while it stays visible. Scroll away and back to see the edit persist.
This example doesn't add a general scroll-view API.

The gallery takes inspiration from [Fastframe](https://fastframe.dev/components/)
without pulling egui into IRUI. The standalone [Fastframe comparison](compare-bench/fastframe-list/)
measures fixed-viewport updates without adding a core dependency.

## Examples & tests

```sh
cargo test                                        # 26 tests: units + integration + doctest
cargo test --features window                      # + the wgpu/winit backend compiles and passes
cargo run --release --example counter           # Elm counter, simulated clicks -> target/counter.ppm
cargo run --release --example dashboard         # sidebar/cards/slider/checkboxes/text input -> target/dashboard.ppm
cargo run --release --example bench             # frame-cost regimes above
cargo run --release --features window --example gpu_smoke   # offscreen GPU proof (no window)
cargo run --release --features window --example windowed    # real window (interactive)
cargo run --release --manifest-path compare-bench/Cargo.toml # IRUI vs egui vs Iced
```

Integration tests drive real simulated input: clicking the `+` button through
the retained rects, dragging the slider to 75%, toggling the checkbox, typing
into the text input — and assert model state, scene contents, damage area and
actual framebuffer pixels.

## Going to a real window / GPU

Behind the `window` feature (`crates/irui-backend-gpu/src/`), IRUI ships a real backend:

- **Window**: `run_windowed::<P>(model, title, size)` — a winit event loop that
  feeds `FrameInput` (cursor, click edges, drags, text, backspace) into
  `App::frame_with` and requests redraws only on input. Coordinates are
  physical pixels.
- **GPU**: `WgpuRenderer` implements `GpuDevice` over wgpu — rects are
  SDF-rounded quads, text uses the 5×7 bitmap atlas by default, and borders
  and images use quads. It renders to a surface or to an offscreen texture
  with readback (`read_offscreen`).
- **Unicode glyphs**: enable `window,shaped-text` to rasterize glyph masks from
  installed fonts on demand. The GPU atlas has a fixed budget and retains a
  bitmap fallback for glyphs it cannot fit or resolve. This improves Unicode
  coverage; it does not add full text-run shaping or color emoji rendering.
  Custom window hosts can share their `Rc<dyn TextSystem>` with
  `WgpuRenderer::set_dynamic_text_system`.

Verified on a GTX 1070 by `gpu_smoke`: the dashboard scene rendered offscreen
matches the CPU framebuffer pixel-for-pixel at sampled points (background
26,26,36; button 46,139,255) with 987 bright title-text pixels. The
`windowed` example is compile-verified and uses the identical code path
through a surface; it is interactive, so it is not run by the headless tests.

The seams stay public for other backends: a platform layer produces
`FrameInput`s and calls `App::frame_with(&input, device)`; a renderer
implements `GpuDevice::draw(&mut self, batches, items, interner)`.

## Extending: Xilem, Floem, and the next framework

IRUI is deliberately *not* fused shut. Three public seams absorb new
toolkits without touching the core (`crates/irui-frontends/src/extend.rs`, `crates/irui-core/src/tree.rs`,
`src/core.rs`):

1. **App shape** — three adapters cover the shapes Rust GUIs converge to:
   - Elm/Iced: implement `Program` directly (`update` + `view`).
   - Immediate (egui/CPUI): implement `ImmediateApp::ui(&mut self, ui)` and run
     it via `App::<Immediate<T>>` — CPUI's `App::ui(&mut self, ui: &mut Ui)`
     signature maps 1:1, widget responses handled inline.
   - Declarative view tree (Xilem): implement `ViewProgram` —
     `view(state, ui)` as a pure function of state plus `event(state, msg)` — and run via
     `ViewProgramApp<T>`. IRUI's retained diff + layout cache already play
     Xilem's view-tree reconciliation role (unchanged subtrees are not
     re-laid-out or repainted).
2. **Widgets** — implement `CustomWidget { measure, paint, on_event }` for a
   foreign widget (Floem/Xilem custom view) and host it with `ui.custom(...)`;
   it measures, paints into the shared scene, receives click events, and
   forces damage for its rect when it handles one. Lists virtualise with
   `ui.virtual_list(total, row_h, scroll, viewport_h, render_row)`.
3. **Backends** — swap text shaping behind `TextSystem` (e.g. CPUI-style
   HarfRust/Skrifa measurement), rendering behind `GpuDevice`, and windowing
   behind any loop producing `FrameInput`.

Floem mapping: Floem signals → `Signal<T>` (dependency-tracked reads in the
view), Floem views → closures/`ViewProgram::view`, Floem custom widgets →
`CustomWidget`, Floem events → widget responses + `FrameInput`. A future
framework needs only to fit these three seams — app shape, widget, backend —
which is the same decomposition GPUI/CPUI/egui/Iced/Slint each arrived at
independently.

## Execution model: resolving the paradigm collisions

Combining immediate mode, reactivity, Elm and retained rendering creates four
real tensions. IRUI's resolutions (each is a deliberate choice, not an
accident):

1. **Immediate execution vs. fine-grained reactivity.** The view closure always
   runs every frame (so inline click handling can never be skipped wrongly);
   what is skipped is layout/scene/paint when the view output's structural
   hash matches the retained frame. Signals don't gate view execution — they
   are the *wakeup* trigger: `Signal::set` (only on real change) fires
   registered wakers, and `App::wake_in(dur)` schedules timer wakeups, so the
   winit runner sleeps in `ControlFlow::Wait`/`WaitUntil` when idle instead of
   running view+hash at refresh rate. Damage propagates by rect comparison:
   if a leaf's laid-out rect changes (growth/reflow), the diff damages the
   union of old∪new rects for every moved node, including reflowed siblings
   and resized ancestors — not just the changed leaf.
2. **Elm vs. inline mutation.** Two sanctioned styles, never blended inside
   one widget: `button_msg` queues messages drained into `update` *after the
   entire view completes* (so inline mutations earlier in the same view are
   visible to `update` — documented on `Program`, tested); widget responses
   (`ui.button(..).clicked()`, `ui.checkbox(&mut ..)`) mutate inline against
   last frame's laid-out rects (hit-testing happens before the view runs;
   brand-new widgets register clicks next frame). Choose per widget.
3. **Stable identity.** Node ids are `hash(parent, kind, sibling_index)` —
   dynamic display text is deliberately *excluded* (a text input's content
   changes per keystroke; a button toggling "Connect"→"Disconnect" must not
   mint a new identity and drop focus/hover/capture). Text changes are still
   detected by the node's own-hash. For dynamic lists, `ui.key(k)` gives the
   next widget a position-independent identity and `ui.scope(name, |ui| ..)`
   wraps a subtree in a keyed transparent container so sibling insertions
   outside the scope can't shift identities inside it. Worst case is a
   cache miss + union damage, never corrupted state.
4. **Adapters without lowest-common-denominator loss.** Only three thin seams
   (app shape, widget, backend) — see *Extending*. `CustomWidget` additionally
   supports the protocols real widgets need: a `damage_key()` repaint-request
   key mixed into its node hash, pointer capture (drag events keep arriving
   outside the rect until release), and an `accessibility()` hook so custom
   controls aren't blank boxes to screen readers.

## Honest limitations

- Text is *measured* with a monospace-ish advance model and rasterized with a
  built-in 5×7 ASCII bitmap font on both render paths. Real shaping
  (cosmic-text, HarfRust/Skrifa as in CPUI, DirectWrite) plugs in behind the
  `TextSystem` trait and a glyph-atlas texture; bidi/emoji/wrapping are not
  handled by the built-in path.
- No general scroll-view or clipping stack. The gallery scrolls fixed-height
  rows in whole-row steps. Built-in controls have a basic accessibility tree,
  with an optional native AccessKit bridge. Custom widgets can add semantics
  via `accessibility()`. Text does not wrap: an over-long
  label overflows its rect instead of growing taller, which limits how
  growth-driven reflow shows up for text (height-driven reflow from padding/
  font-size/explicit heights does propagate through damage).
- The `windowed` example is compile-verified; the GPU path itself is verified
  headlessly by `gpu_smoke` (offscreen readback), not by opening a window.
- Layout is single-threaded (the cache is the optimisation instead of threads);
  `Signal` is `Rc`-based and not `Send`.
- One `App` = one window's scene; multi-window is the platform layer's job.

## Layout of the code

| File | Contents |
|------|----------|
| `src/core.rs` | Geometry, colour, `Style`, arena, interner, text cache + `TextSystem`, `Signal` + tracking, `FastMap` |
| `crates/irui-core/src/tree.rs` | Arena element tree, flex layout + cache, retained diff/damage, scene building, `CustomWidget` |
| `src/render.rs` | `DisplayItem` scene, batching, `GpuDevice` trait, CPU rasterizer + PPM writer |
| `crates/irui-frontends/src/ui.rs` | Immediate `Ui` + widgets (incl. virtual list), Elm `Program` trait, `App` frame pipeline, stats |
| `crates/irui-backend-gpu/src/gpu.rs` + `runner.rs` | (feature `window`) wgpu renderer + winit runner over the batched scene |
| `src/extend.rs` | Adapters: `ImmediateApp` (egui/CPUI shape), `ViewProgram` (Xilem shape) |
| `examples/` | `counter`, `dashboard`, `bench`, `gpu_smoke` (offscreen GPU proof), `windowed` (real window) |
| `compare-bench/` | Same-program IRUI vs egui vs Iced frame-cost comparison |
| `tests/integration.rs` | End-to-end input/damage/pixel/virtual-list/custom-widget tests |
