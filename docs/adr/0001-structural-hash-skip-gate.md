# ADR 0001 — Structural-hash skip gate; signals are wakeups, not gates

Status: accepted (M0, hardened M4)

## Context

Immediate mode must run the view closure every frame to discover widgets
and hit-test clicks. Fine-grained reactivity (Slint/Floem) instead skips
view execution unless a signal changed. These conflict: skipping view
execution breaks inline `ui.button().clicked()` handling; always executing
view+layout+paint at refresh rate wastes battery/CPU when idle.

An intermediate design — skip when no tracked signal changed — was tried
first and found incorrect: views also read plain model fields, so a model
mutation with no signal change was wrongly skipped (caught by
`elm_counter_click_and_message_flow`).

## Decision

- The view closure **always runs** (arena writes + interning are cheap).
- A structural hash of the view output gates the expensive stages:
  identical hash + no events + no hover change ⇒ skip layout, scene build
  and paint.
- Signals have two distinct jobs: dependency records, and **wakeups**
  (`register_wakeup`, fired only on real value change) that let the
  platform loop sleep (`ControlFlow::Wait`) or wake on timers
  (`App::wake_in` → `WaitUntil`). They never gate frame correctness.

## Consequences

- Idle cost is view+hash (~25–45µs for a 303-node tree in `PERF.md`),
  dominated by user `format!` calls; layout/paint cost is ~zero when idle.
- Correctness does not depend on users routing state through signals.
- View closures must be cheap to re-run (arena/interning make this the
  encouraged style); very expensive view construction still costs per frame.

## Alternatives considered

- Signal-gated view skipping (rejected: incorrect for untracked reads,
  breaks inline responses).
- Full repaint every frame like egui (rejected: leaves the idle win on
  the table; GPUI-style scene rebuild has similar costs measured in PERF).
