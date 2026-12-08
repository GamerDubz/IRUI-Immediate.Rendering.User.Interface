# Testing IRUI

Run the [CI checks](CONTRIBUTING.md) with `python scripts/check.py`.

## Test a widget headlessly

Use [`TestHarness`](crates/irui-frontends/src/ui.rs) to drive clicks,
keyboard input, and accessibility queries through an app. When driving
`App::frame` directly, build a frame before clicking so the widget has a
laid-out rectangle. [Integration tests](tests/integration.rs) show where to
assert model state, scene output, and rendered pixels.

Run `cargo test --locked --example gallery` to replay the workbench scenario.
The tests use the same starting state as the native gallery and check focus
and row edits across resize and reorder, rendered text size, the last
interaction snapshot, and both spring and reduced-motion behavior.

The [text damage fixtures](tests/text_damage.rs) compare incremental
painting against an independent full redraw. Use `--features shaped-text`
to include installed fonts. The ignored timing test measures scene
preparation and CPU rasterization.

## GPU and window smoke runs

Run `cargo run --locked --release --features window,shaped-text --example gpu_smoke`
on a machine with a GPU adapter. It checks offscreen readback against
sampled CPU pixels.

For native presentation, set `IRUI_SMOKE_SECONDS` to `8` and run
`cargo run --locked --features window,shaped-text --example windowed`.
In PowerShell, use `$env:IRUI_SMOKE_SECONDS = '8'`. Inspect the window
before the runner exits.

## Inspect a frame in Perfetto

Set `IRUI_TRACE_FILE=irui-trace.json` before running the `windowed` example.
Interact with the window, then close it normally to write the trace. Use a new
file name: an existing file is never overwritten. Open the result in
[Perfetto](https://ui.perfetto.dev/) to see layout and damage, scene and batching,
and the device draw call on the CPU timeline. These timings do not measure GPU
completion or display presentation, and separate CPU raster time is not split out.

Custom hosts can call `App::enable_perfetto_trace()` and then write to any
`std::io::Write` with `App::write_perfetto_trace()`. The capture keeps the
latest 256 frames and records timings and counts, not text or input. Tracing
is off by default.
