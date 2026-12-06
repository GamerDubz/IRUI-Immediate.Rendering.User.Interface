# ADR 0005 — Blit blueprint study: deferred two-pass layout, call-site identity, frame motion

Status: accepted (study of nicoburniske/blit + pasttheboonies.com/jots/blit)

## Context

Blit is a ~5k-line experimental no_std immediate-mode UI with deferred
layout (build → layout → paint passes), arena/bump frame storage, a
decoupled display list with CPU (tile damage) and GPU (wgpu, timestamps,
atlas) renderers, a TUI renderer with cell diffing, and a widget set
(flex/grid/wrap layouts, scroll lists, popovers, drag/focus/press).
It was studied as a blueprint, explicitly not adopted as a dependency:
Fusion needs its own arena node metadata for structural hashing
(ADR 0004), damage tracking, and the dual Program/ImmediateApp paths.

## What blit does that Fusion now mirrors

- **Two-pass layout (fit bottom-up, distribute top-down)** —
  structurally identical to Fusion's measure (bottom-up, cached by
  subtree hash) + arrange (top-down). Blit stores fits in an array
  indexed by node (<100B/node vs Taffy's >1KB/node); Fusion stores
  sizes in an external hash-keyed cache. Same complexity class;
  Fusion's cache additionally survives across frames by hash.
- **Frame-to-frame motion** — blit springs rects between last frame and
  layout target when a widget declares `.motion(Spring::layout())`.
  Adopted as `ui.motion(key, spring)` (per-rect springs in
  `App::motion_states`, stepped pre-diff; active springs block frame
  skipping). First sight snaps to target.
- **Typed ambient context** — blit's generic `C` threaded through the
  frame. Adopted in lightweight form: `App::set_context::<T>()` +
  `Ui::context::<T>()` downcast (theme/services lookup without globals).
- **Tile/present damage** — blit's CPU renderer damages by tiles;
  Fusion damages by rects and now presents with damage
  (`softbuffer::present_with_damage` in the CPU runner,
  `App::last_damage_rects()`).
- **TUI cell-diff present** — `TerminalDevice` now diffs a cell grid
  and emits only changed cells (identical frames emit ~nothing).
- **Call-site identity** — blit matches children to last frame by
  `#[track_caller]` location + iteration count instead of hashing.
  Fusion's `hash(parent, kind, sibling_index)` is the same semantics
  (sibling index = iteration count) via a different mechanism;
  `ui.key`/`ui.scope` cover the explicit-key case both designs need.

## What we deliberately did not adopt

- **Persistent retained arena across frames** (blit keeps frame state in
  arrays reset by length; nodes persist by call-site matching).
  Fusion rebuilds the arena each frame and diffs by hash — simpler
  correctness story, measured parity perf. Revisit only if profiling
  shows view-build cost dominating at large scales (memoization,
  ADR 0001 follow-up, already mitigates).
- **Bump-allocated untyped frame data** (u32-offset byte arena for
  closures/layouts): our typed slab arena covers the same ground for
  Fusion's node types; untyped bumps would fight the borrow checker
  for no measured gain.
- **Executor/task scope, profile crate**: deferred (PLAN M9); signals +
  wakeups cover today's async needs.
- **no_std core split**: blit's zero-dep no_std core is the model for a
  future `fusion-core` crate split (geometry/arena/scene are alloc-only);
  not done now because signals use thread-locals and the crate targets
  desktop first. Recorded in PLAN M9.

## Addendum (measurement, 10k nodes)

`examples/bench_large.rs` on this machine, 10,003 unvirtualized labels:
idle 2.75ms/frame, tick 18.9ms/frame (over 60fps budget). The persistent
arena question is therefore no longer hypothetical at >10k live nodes:
virtualization (already shipped) and memoization cover the common cases;
a persistent-arena prototype is scheduled as PLAN M10 with bench_large
as its regression harness, to be adopted only if it beats 18.9ms at 10k
without regressing the 303-node tick (~0.28ms).

## Consequences

Fusion's architecture is independently convergent with blit's on the
load-bearing choices (deferred two-pass layout, arena frame storage,
display-list decoupling, damage-scoped present, headless test harness),
which raises confidence in the design; the remaining divergence
(persistent vs rebuilt arena) is documented above with its trigger
for revisiting.
