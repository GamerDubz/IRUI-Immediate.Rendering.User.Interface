# TESTING.md — how IRUI is tested

Everything is headless by default: no test opens a window except the
explicit smoke runs at the bottom. Toolchain:
`cargo +stable-x86_64-pc-windows-msvc test [--features …]`.

## Layers

1. **Module unit tests** (`#[cfg(test)]` in each crate's `src/` files):
   geometry, arena reuse, interner dedup, signal versioning/wakeups,
   layout cache, batching, CPU rasterizer pixels (alpha blend, rounded
   corners, damage-clipped repaint leaves undamaged pixels untouched).
2. **Integration tests** (`tests/integration.rs`): full frames through
   `App` with simulated `FrameInput`. The core pattern:

   ```rust
   app.frame(&FrameInput::default());                       // lay out
   let r = app.find_rect("+").unwrap();                     // retained rect
   app.frame(&FrameInput { mouse: Some(centre(r)),
                           click_edge: true, ..Default::default() });
   assert_eq!(app.model.count, 1);                          // model effect
   assert!(app.scene_texts().iter().any(|t| t == "count: 1")); // scene effect
   ```

   `find_rect(text)` resolves via retained info (kind + interned text), so
   tests don't depend on node-id internals — except the identity tests,
   which deliberately capture ids by `Kind` to assert stability across
   text edits, sibling insertions (scoped/keyed), and capture.

   **`TestHarness<P>`** (in `irui_frontends::ui`, re-exported as
   `irui::TestHarness`) wraps the same `App` with the kittest-style
   surface: `click_text`/`click_role`/`click_access`/`click_at`,
   `drag(from, to)` (press → move → release), `hover(p)`,
   `type_text`, `press(KeyAction)`, `find_access(role, label)`,
   `find_all_access(role)`, `focused_access()`, plus `a11y_snapshot()`
   and `layout_snapshot()` strings for snapshot assertions in
   `cargo test`. It runs its first frame in `new`, and `harness.app`
   is the raw `App` when a test needs rects/stats directly.
3. **Feature tests**: `shaping.rs` cosmic tests (real system fonts
   required; skipped fonts would fail loudly, not silently), extend
   adapters in `crates/irui-frontends/src/extend.rs`.

## Text redraw parity at 1080p and 4K

```sh
cargo test --locked --features shaped-text --test text_damage
cargo test --locked --release --features shaped-text --test text_damage text_damage_timings -- --ignored --nocapture
```

The editor/log fixture checks incremental CPU output against an independent
full redraw under the same edit and cursor trace. A synthetic glyph with
overhang verifies that replacing or removing it clears ink outside the layout
box, regardless of installed fonts. The shaped editor case uses system
fonts. The optional timings separate scene preparation, incremental CPU
raster and full CPU raster; they are not GPU or display measurements.

## GPU verification without a window

`examples/gpu_smoke.rs` (`--features window[,shaped-text]`): renders the
same scene offscreen on a real adapter, reads back pixels, and asserts
exact matches against the CPU renderer at sampled points (background,
button interior) plus a bright-pixel count for text. This is the CI-safe
GPU proof; it runs in seconds and needs no display interaction.

## Windowed smoke run (manual)

```sh
IRUI_SMOKE_SECONDS=8 cargo run --release --features window --example windowed
```

The runner raises the window always-on-top under the smoke deadline and
exits itself; capture a desktop screenshot during the window to verify
surface presentation (done once, GTX 1070, 520×320 — see `PERF.md`).
Do not add window-opening tests to the default suite.

## Benchmarks are not tests

`examples/bench.rs` and `compare-bench/` measure; they assert nothing
beyond sanity (e.g. idle frames report `skipped`). Numbers go to
`PERF.md` only from completed runs, as ranges across repetitions.

## Adding a UI behaviour test

1. Frame once with default input to lay out.
2. Capture rects via `find_rect` / retained order by `Kind`.
3. Drive `FrameInput` (mouse/click/text/backspace/mouse_down) — remember
   hit-testing uses *last* frame's rects, so click on frame 2, assert on
   frame 2 (responses) or frame 3 (queued `Msg`s applying to the view).
4. Assert all three effects where relevant: model, `scene_texts()`/scene
   items, and framebuffer pixels (`app.renderer.pixel(x, y)`).
