# CONVENTIONS.md — Fusion UI code style

Short version: match the surrounding code. The details below are the parts
that aren't obvious from a glance.

## Layout & naming

- Feature-based modules, one concern each (see table in `AGENTS.md`).
- Full words over abbreviations (`id`, `url`, `db` excepted). Booleans:
  `is_`/`has_`/`should_`. Handlers `handle_*`, fetchers `fetch_*`/`load_*`.
- Constants named and co-located; no magic numbers in layout/paint code
  (e.g. button min-height 30px lives in `leaf_size`, named by context).
- Comments explain *why*, never *what*; one line where possible. Prefix
  known-limit shortcuts with `shortcut:` plus when to upgrade
  (e.g. the CPU text-input focus shortcut in `Ui::text_input`).

## Types & errors

- Strict types (branded ids: `NodeId = u64`, `InternId(u32)`). No bare
  `any`-equivalents (no `unsafe` casts between unrelated types); use
  `unknown`-style narrowing — in Rust terms: enums over stringly-typed tags
  (`Kind`, `AccessRole`), `Option` over sentinel values where shown in UI
  (`Option<Rect>` for hit tests, never a zero rect meaning "none").
- No silent failures: errors are handled, logged, or re-thrown. Async ops
  have timeouts (see `read_offscreen`'s 10s deadline). Nested `Result`s from
  platform layers are named (`GpuInit` errors surface as `String` at the
  `run_windowed` boundary only).

## Performance-sensitive code (most of the core)

- Per-frame code must not allocate after warm-up: arena nodes, sibling
  linked lists (no `Vec` per container), pooled scene buffer, interned
  strings. `children()` exists for tests/one-off walks — hot paths walk
  siblings directly.
- Internal per-frame maps are `FastMap` (FxHash-style). New integer-keyed
  per-frame maps should use it too; `HashMap` remains fine for cold paths.
- Layout is cached by structural (subtree) hash; diffing uses own-field
  hash. Keep the two distinct — conflating them damages every ancestor of a
  changed leaf (fixed bug, regression-tested).
- String formatting in *user* views is the user's allocation cost; framework
  code should intern once via `Interner` and pass `InternId`s around.

## Testing

- Unit tests live with the module (`#[cfg(test)]`); end-to-end behaviour
  (input → model → scene → pixels) lives in `tests/integration.rs`.
- Every behavioural fix ships a regression test named for the behaviour
  (`signal_change_fires_wakeups_only_on_real_change`,
  `identity_stable_across_text_and_sibling_changes`,
  `custom_widget_measures_paints_and_handles_events`).
- Feature-gated code (`window`, `shaped-text`) must compile and pass tests
  both with and without the feature. Headless GPU proof is `gpu_smoke`
  (offscreen readback vs CPU pixels), not launching a window in CI.

## UI/UX standards (applies to example apps and widgets)

- Touch targets ≥ 44×44px, body text ≥ 16px (`font_size` is in physical px
  on the windowed path today — known limitation, see `PLAN.md`).
- Every widget handles loading/empty/error/populated where applicable;
  hover/focus/active states distinct. No emoji in UI; icon-font/SVG glyphs
  via custom widgets when needed.
- Accessibility: interactive custom widgets implement `accessibility()`;
  decorative custom paint should not claim interactive roles.

## Commits

```
type(scope): what changed, in plain English
```

Behaviour-change subjects, lowercase, e.g.
`feat(identity): stabilise widget ids across text changes with scope/key`,
`fix(signal): wake platform loops only on real value changes`.
One logical change per commit; no drive-by refactors.
