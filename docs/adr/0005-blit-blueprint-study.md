# ADR 0005 — Blit blueprint study: deferred two-pass layout, call-site identity, frame motion

Status: accepted (study of nicoburniske/blit + pasttheboonies.com/jots/blit)

## Context

Blit is a ~5k-line experimental no_std immediate-mode UI with deferred
layout (build → layout → paint passes), arena/bump frame storage, a
decoupled display list with CPU (tile damage) and GPU (wgpu, timestamps,
atlas) renderers, a TUI renderer with cell diffing, and a widget set
(flex/grid/wrap layouts, scroll lists, popovers, drag/focus/press).
It was studied as a blueprint, explicitly not adopted as a dependency:
IRUI needs its own arena node metadata for structural hashing
(ADR 0004), damage tracking, and the dual Program/ImmediateApp paths.

## What blit does that IRUI now mirrors

- **Two-pass layout (fit bottom-up, distribute top-down)** —
  structurally identical to IRUI's measure (bottom-up, cached by
  subtree hash) + arrange (top-down). Blit stores fits in an array
  indexed by node (<100B/node vs Taffy's >1KB/node); IRUI stores
  sizes in an external hash-keyed cache. Same complexity class;
  IRUI's cache additionally survives across frames by hash.
- **Frame-to-frame motion** — blit springs rects between last frame and
  layout target when a widget declares `.motion(Spring::layout())`.
  Adopted as `ui.motion(key, spring)` (per-rect springs in
  `App::motion_states`, stepped pre-diff; active springs block frame
  skipping). First sight snaps to target.
- **Typed ambient context** — blit's generic `C` threaded through the
  frame. Adopted in lightweight form: `App::set_context::<T>()` +
  `Ui::context::<T>()` downcast (theme/services lookup without globals).
- **Tile/present damage** — blit's CPU renderer damages by tiles;
  IRUI damages by rects and now presents with damage
  (`softbuffer::present_with_damage` in the CPU runner,
  `App::last_damage_rects()`).
- **TUI cell-diff present** — `TerminalDevice` now diffs a cell grid
  and emits only changed cells (identical frames emit ~nothing).
- **Call-site identity** — blit matches children to last frame by
  `#[track_caller]` location + iteration count instead of hashing.
  IRUI's `hash(parent, kind, sibling_index)` is the same semantics
  (sibling index = iteration count) via a different mechanism;
  `ui.key`/`ui.scope` cover the explicit-key case both designs need.

## What we deliberately did not adopt

- **Persistent retained arena across frames** (blit keeps frame state in
  arrays reset by length; nodes persist by call-site matching).
  IRUI rebuilds the arena each frame and diffs by hash — simpler
  correctness story, measured parity perf. Revisit only if profiling
  shows view-build cost dominating at large scales (memoization,
  ADR 0001 follow-up, already mitigates).
- **Bump-allocated untyped frame data** (u32-offset byte arena for
  closures/layouts): our typed slab arena covers the same ground for
  IRUI's node types; untyped bumps would fight the borrow checker
  for no measured gain.
- **Task scoping and a profiling crate** were deferred in the original study.
- **Dependency-free core** informed the split into `irui-core`, which supports
  `no_std` with `alloc` when default features are disabled.

## Addendum (measurement, 10k nodes)

The [large-tree benchmark](../../examples/bench_large.rs) measures
unvirtualized labels. A `persistent-arena` feature that reused scene items
for unchanged subtrees was measured at a 5 to 8% gain, had a hover bug, and
was removed in favour of skipping view work with `ui.reactive` and
`ui.memo` ([bench_reactive](../../examples/bench_reactive.rs)).
Virtualization and memoization reduce work in the default path.

## Consequences

IRUI's architecture is independently convergent with blit's on the
load-bearing choices (deferred two-pass layout, arena frame storage,
display-list decoupling, damage-scoped present, headless test harness),
which raises confidence in the design; the remaining divergence
(persistent vs rebuilt arena) is documented above with its trigger
for revisiting.
