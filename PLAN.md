# IRUI milestones

## Current step

### 🔨 P3.2 — Native OS projector

The first slice landed on 2026-12-07. It added the platform-neutral projector
and Win32 host. The host passed a real-window create, update-in-place, and
remove check. The Web patch protocol and its round-trip tests changed in the
same slice to carry control values and checked state.

The Win32 host now exposes button and checkbox activations, Tab traversal,
bound EDIT changes, slider values, menu commands, and native focus by node
ID. Slider changes coalesce per trackbar like text edits and drain as
0..1 through `next_slider_value`. Win32 owns text composition.

The AppKit host (feature `appkit`) mirrors the Win32 contract — projection,
activation, committed-text, and slider drains, bound text values, and
first-responder focus — and type-checks for `x86_64-apple-darwin` in CI.
Its runtime behaviour has not been exercised on macOS yet.

The UIKit host (feature `uikit`) mirrors AppKit for iOS/tvOS — same
drains, checkbox as `UISwitch`, per-keystroke text edits via
`editingChanged` — and type-checks for `aarch64-apple-ios` in CI. UIKit
has no menu-bar surface, so menus are deferred there. Runtime on
iOS/tvOS hardware remains unexercised.

The GTK4 host (feature `gtk`) mirrors the same contract over a hand-written
libgtk-4 FFI subset (no new crate dependencies) and type-checks for
`x86_64-unknown-linux-gnu` in CI. Its runtime behaviour has not been
exercised on Linux yet, and gtk4-rs bindings remain the swap-in candidate
once a Linux host can verify them. Both hosts now also deliver native menu
commands (`install_menu`/`next_menu_command`, Win32-identical validation),
compile-checked in CI but runtime-unexercised. Physical IME and assistive
technology checks, the UIKit host, and macOS/Linux runtime runs remain
open. Exercise each host on its own platform before closing P3.2.

### P3.3 — Bare-metal backend (first slice)

Scope: a `no_std` crate (`irui-backend-baremetal`, depends only on
`irui-core` with default features off) providing a fixed-buffer surface —
caller-owned framebuffer and strip scratch, rendered through the core
strip rasterizer — with exact RAM accounting (`ram_bytes()` reports the
slice bytes plus the device state, nothing allocated), a bounded input
ring queue that rejects (and counts) overflow instead of growing, and an
`IRUIBackend` device draining that queue. Damage-scoped repaint copies
only rows intersecting fractional damage spans into the framebuffer
(untouched rows preserved, budget unchanged); embedded-graphics/fontdue
painting stays an evaluation for later slices.

Verification: host tests (strip output matches the owned `CpuRenderer`,
queue bounds and wrap-around, exact budget bytes), plus
`cargo check --target thumbv7em-none-eabi` wired into `scripts/check.py`
(the same gate CI runs). P3.2 above stays open until its runtime and
physical-input checks pass on their own platforms.

Scanline-painting evaluation (slice): measure the core 5×7 bitmap
painter (665 static bytes, scaled-rect fills) against embedded-graphics
`FONT_6X10` and fontdue rasterization of the vendored Cantarell TTF
(31,236 bytes) behind features in `irui-backend-baremetal` — pixel
writes, static bytes, and wall time on the same sample string, recorded
here as the adoption evidence. Neither engine replaces the core painter
until a target needs its quality/footprint point.

Findings (debug host build, "Hello, World! 123" at ~14px into 200×24):
core — 665 B static, 6,048 writes (scaled fills), ~0.33 ms;
embedded-graphics — 720 B, 181 writes (exact unscaled glyph pixels),
~0.4 ms, fixed bitmap sizes only (no scaling);
fontdue — 31,236 B font file (+907 B sample rasters), 565 writes
(anti-aliased coverage), ~26 ms incl. 19.6 ms font parse (parse-once
is mandatory; rasterize+paint ≈ 6 ms). Both engines type-check for
thumbv7em. Adoption line: core painter stays default (smallest,
fastest); embedded-graphics if a target wants its DrawTarget ecosystem
at similar bytes; fontdue only where AA text quality justifies ~50×
the font bytes. Revisit when a concrete MCU target appears.

### P3.4 — HTML and CSS frontend (first slice)

Evaluation: Stylo carries Servo's full style-cascade/DOM machinery and
Lightning CSS targets stylesheet compilation to CSS output; neither
projects onto our arena without a DOM layer in between. Deferred until a
concrete need justifies it — the entry point below covers the archetype
with zero new dependencies.

Scope: feature `html` in `irui-frontends` — a dependency-free parser for
an HTML subset (div/span/p/section…, button, input, img, headings, br/hr,
text with entities) that renders the parse tree through the existing
`Ui` widgets into the same arena, with inline `style` mapping for width,
height, background, color, flex-direction, gap, padding, margin, and
font-size. Interactive state (text inputs, checkboxes, button clicks by
structural path) lives in an `HtmlState` the app owns across frames.

Verification: unit tests over snapshots (kinds, styles, entities, parse
errors, input persistence, click routing) plus the full `check.py`
gates. Stylesheet slice landed next: `<style>` blocks with tag/class/id
selectors (comma lists) cascaded tag < class < id < inline, later rules
winning within a level. Combinator slice: descendant and child
combinators with (ids, classes, tags) specificity, universal selector,
and inherited `color`/`font-size` from the parent's computed style —
matching walks the ancestor chain threaded through render. Compound
slice: `tag.class`, `.a.b`, `#id.class` parts (all simples must match
the same element; specificity sums across the compound). External
sheets slice: `<link rel="stylesheet" href>` resolved through an
app-supplied loader closure on `HtmlState` (no IO in the frontend
itself), parsed rules cached per href, document order preserved with
`<style>` blocks. Sibling slice: adjacent `+` and general `~`
combinators over element siblings (text nodes ignored, per CSS).
`@media` slice: `(min-width)`/`(max-width)` queries (incl. `and`
conjunctions and nesting) gated on an app-supplied viewport width on
`HtmlState`; unknown width never matches a width feature.
Stylo/Lightning CSS remain open.

### P3.5 — Constraint solver evaluation (first slice)

Scope: evaluate kasuari (Cassowary-style linear constraints) alongside
Taffy and the built-in solver. New `kasuari-layout` feature in
`irui-layout`: per-container constraint solving (direction, gap, padding,
explicit/measured sizes, grow distribution, justify, align) behind the
same `arrange` seam, with the built-in solver as fallback for grid and
margined containers. Precedence: taffy > kasuari > built-in, so
all-features builds keep today's tested behaviour while kasuari-only
builds exercise the new solver. baseview (embedding host) and
glyphon/etagere (atlas) stay unevaluated until a measurement or embedding
host requires them.

Verification: kasuari unit tests (row/column placement, grow split,
center/end/space-between justify, stretch, padding/gap) matched against
built-in rects on canonical cases, plus the facade test suite run under
`--features kasuari-layout` in `scripts/check.py`, plus the full gates.

Atlas evaluation (slice): the dynamic glyph atlas (`glyph_atlas.rs`,
shaped-text) packs with a single-shelf allocator. Measure it against
etagere's skyline allocator on identical deterministic glyph demand
(placed count + occupancy in the 1024×1024 atlas) behind an
`etagere` feature; adoption only if packing measurably improves.
baseview remains deferred until an embedding host requires it.

Findings: on 4,000 deterministic glyphs (4–32×8–20px), shelf placed
2,580 (730,449 px²) vs etagere 2,648 (749,280 px²) — +2.6%, not worth
replacing the shelf+repack logic.

Glyphon evaluation (slice): glyphon 0.12 (wgpu 30, cosmic-text 0.19 —
both already our pins) replaces atlas+text batching wholesale. Prototype
behind `glyphon-eval`: render the sample string through glyphon and
through our DynamicAtlas path into offscreen targets, compare
prepare+render wall time and correctness (non-clear pixels). Adoption
only if glyphon is faster or materially simpler at equal quality;
system-font availability is the known environment dependency.

Findings (this host): glyphon renders correctly offscreen; cold
prepare+render ≈10 ms (font-system load + atlas upload), warm
prepare ≈0.3–0.6 ms vs builtin-path first draw ≈1.0–1.2 ms —
steady-state comparable, cold start worse. Glyphon's shaping quality is the same
cosmic-text our shaped-text DynamicAtlas already uses, so adoption
would duplicate that path for no measured gain. Not adopted;
revisit if DynamicAtlas maintenance exceeds glyphon's.

### P3.6 — Shader/XR engine (first slice: OKLCH tokens)

Scope: evaluate OKLCH color tokens against the existing conversions
(`to_oklab`/`from_oklab`/`lerp_oklch` in `irui-core`). The conversions
already cover interpolation; the missing token surface is
`to_oklch`/`from_oklch` (CSS hue degrees, powerless hue = 0) and
`parse_oklch` for `oklch(L C H / A)` design-token strings, so themes can
be authored perceptually and compiled to the same `Color`. Custom WGSL
rendering, animation drivers, and spatial culling stay evaluations
against the current wgpu/Spring/scene implementations; XR has no host
surface yet and remains unevaluated until one exists.

Verification: round-trip and CSS-reference-value tests in `geom.rs`
(red/blue spec anchors, achromatic hue, hue wrap, alpha, parse rejects),
plus the full `check.py` gates.

### P3.6 — XR evaluation (slice 5)

Scope: assess XR against the existing seams. Present today: offscreen
wgpu rendering with readback (`WgpuRenderer::new_offscreen`), and the
same scene driving CPU/GPU. Prototype: per-eye translated scene copies
(`translate_items` in core) rendered as a stereo pair on both paths —
proving eye-image production from the current pipeline. Missing for
real XR, recorded not built: OpenXR session/swapchain ownership, pose
input, per-eye perspective projection (the current WGSL is 2D
clip-space from rects; a 3D path is a new shader/backend), and
compositor/distortion. No XR dependency is adopted by this slice.

Verification: core stereo-pair test (disparity between translated
copies) in the main gates; GPU pair test in the renderer stage (skips
without an adapter, as existing GPU tests do).

### P3.6 — WGSL evaluation (slice 4)

Scope: the wgpu backend already ships custom WGSL (instanced SDF-rounded
quads + atlas text, `gpu.rs`), with vello as the second GPU path. The
gap: the shader is only validated when a GPU device is created, so
GPU-less CI never compiles it. Add a headless validation test (naga
parse + validate via the `wgpu::naga` re-export, no device) and record
the measured shape: shader source bytes, per-instance stride, and batch
counts on a synthetic scene. Custom WGSL rendering is therefore
already the implementation; this slice closes its validation gap.

Verification: `cargo test -p irui-backend-gpu --features renderer` on a
GPU-less host passes the validation test; full `check.py` gates.

### P3.6 — Animation-driver evaluation (slice 3)

Scope: the existing driver is semi-implicit Euler (`Spring::step`),
driven by `wake_in` durations — accurate at steady frame rates but
unstable when dt spikes (frame hiccup). Prototype an exact integrator
(`Spring::step_exact`, closed-form damped-oscillator solution for
under/critical/over-damped cases) and measure against Euler: settle
behaviour at 60 Hz, stability at dt=0.25 s, and step-splitting
consistency under irregular dt. No new dependency; Euler stays as the
default until the measurements say otherwise.

Verification: analytic-consistency tests (split-step equality,
critical-damping agreement with Euler at 60 Hz, big-dt stability where
Euler diverges, underdamped overshoot preserved), plus full gates.
Driver switch: `Ui::motion` now steps with `step_exact` at the same
fixed 1/60 dt — measured agreement with Euler at steady rates (core
tests), exactness retained if dt ever becomes wall-clock. Real-elapsed
dt remains a bigger semantic change (frame-count animation today) and
is not taken here.

### P3.6 — Spatial culling evaluation (slice 2)

Audit of the current path: scene build (`build_scene_*`) emits every
item; batches index into the retained scene, so in-place culling after
build would corrupt incremental patch ranges. Paint-side clipping
already exists (damage rects CPU-side, chunk-y spans, strip rows), but
every item is still iterated and batched every frame.

Scope: core prototype `cull_to_viewport` (in-place retain by
`DisplayItem::bounds`, conservative for text) with measurement tests —
painted-item counts and pixel-identical output on a synthetic
10k-item scene. Build-time wiring: pruning against the root rect alone
breaks `virtual_list` (rows at scroll-offset coordinates outside it),
so the content viewport is defined as **root rect ∪ damage bounds** —
items with paint bounded by their layout rect can be skipped outside
both. Text, slider thumbs, and custom paint can extend beyond their
layout rect and remain in the scene. The frame pipeline passes the
viewport at every build site. Incremental slot reuse requires the same
viewport as the previous build and falls back on a count mismatch.

Verification: cull counts (10k synthetic items → 642 retained), batch
count before/after, framebuffer pixel equality with/without culling,
plus full `check.py` gates. Finding: damage clipping already limits
paint work to visible items, so culling's win is iteration/batching —
worthwhile only when wired at scene build, not as a post-pass.

### Trigger-based — grapheme-aware editing

Scope: Left/Right/Backspace/Delete move by grapheme cluster instead of
char in BOTH editors (`TextEditor`, `RopeEditor`). Segmentation stays
above the core: `unicode-segmentation` behind the `grapheme` feature in
`irui-layout`, exposed as a `GraphemeEdit` trait implemented for both
editor types; `irui-frontends` forwards the feature and dispatches
cursor keys through it when enabled. Default builds unchanged.
When an edit begins inside a cluster, Backspace and Delete remove that
whole cluster.
Single-line `text_input` (cursor pinned at end) follows suit: its
Backspace pops the trailing grapheme cluster instead of one char.

Verification: layout tests on combining sequences, regional-indicator
flags, ZWJ emoji, and CRLF for both editors; facade suite under
`--features grapheme` in `scripts/check.py`; full gates.

### Trigger-based — LiveView DOM projection (first slice)

Scope: complete the remote-UI loop in `irui-backend-web` — a
consumer-side `LiveView` session that decodes wire patches, applies
them to its node map, and projects the tree to HTML with parent-relative
positions, escaped text and attributes, and stable sibling ordering.
Each projected node exposes its numeric ID as decimal `data-irui-id`
text for routing client events. The embedding app provides WebSocket
transport and applies the projected HTML to the DOM. FFI evaluation
remains open.

Verification: round-trip tests (diff→wire→LiveView→HTML contents,
escaping of hostile text, checkbox/slider attributes, garbage wire
rejected with state untouched) plus wasm/thumb `no_std` checks and the
full `check.py` gates. Runtime-evidence slice: macOS CI job runs the
AppKit host tests and a Linux job (xvfb + libgtk-4-dev) runs the GTK
tests, converting compile-only verification into runtime evidence;
iOS tests still need a simulator harness and stay compile-checked.
Event slice: client→server `ClientEvent`s
(click, text input value, checkbox toggle, slider value, discrete
keys) with their own versioned wire format and round-trip/garbage
tests — the inbound half of the LiveView loop. Sequencing slice: wire
v2 adds an optional per-patch sequence number (v1 still decodes,
unsequenced); the `LiveView` session enforces monotonic application —
gaps and replays are errors leaving state untouched.

## Milestones

| Milestone | Completed work |
| --- | --- |
| M0–M3 | Headless core, widgets, native GPU window, and optional real font shaping. |
| M4 | Wakeups, identity, damage, event ordering, and custom widget contracts hardened. [Decisions](ARCHITECTURE.md#design-decisions) |
| M5 | Layout, animation, terminal, text editing, and accessibility interfaces expanded. [Guide](GUIDE.md) |
| M6 | Competitive benchmark workloads measured. [Results and measurement limits](PERF.md) |
| M7 | Wrapping, rope editing, and implicit bidirectional ordering. Full glyph runs, contextual forms, and color emoji remain open. |
| M8 | Clipboard, focus and native accessibility, and file dialogs. Native text input owns its candidate window. |
| M9 | Read-only MCP diagnostics, CLI export, and a bounded frame flight recorder. |
| M10 | Opt-in persistent scene reuse. The 10k-node benchmark observed faster ticks while layout, diff and drawing still dominated. [Results](PERF.md#large-tree-ceiling--examplesbench_largers) |
| P1–P2 | Workspace split, dependency-free core, shared backend interface, headless harness, TUI, and Web patch protocol. [Backlog](ROADMAP.md) |

Release details are in [the changelog](CHANGELOG.md). Benchmarks and smoke
runs are recorded in [PERF.md](PERF.md).
