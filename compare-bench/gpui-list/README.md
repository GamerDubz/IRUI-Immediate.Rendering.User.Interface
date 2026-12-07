# IRUI vs GPUI Kit: scrolling list preparation

Use Rust 1.100 or newer. The GPUI macro dependency uses the standard library's
`str::trim_prefix` API. Run from the repository root:

```sh
cargo run --locked --release --manifest-path compare-bench/gpui-list/Cargo.toml
```

On Debian/Ubuntu, the GPUI Kit headless test build needs development libraries
such as `libfontconfig-dev` and `libxkbcommon-dev`. The comparison uses
the virtual list from [GPUI Kit 0.12.0](https://github.com/longbridge/gpui-kit/tree/v0.12.0)
through `gpui-base` and the same GPUI Pre 0.3.15 engine. The benchmark
depends directly on those crates and the platform adapter. It needs no window or GPU.

This standalone crate pins upstream commits for HarfRust, Weezl, and the Linux
Wayland scanner's quick-xml 0.42 migration. Cargo also records quick-xml 0.41
for optional XCB support, which the benchmark does not enable. Remove each pin
when a compatible crates.io release carries the dependency update, then rerun
the viewport preflight.

Both sides show the same ten labeled rows out of 100,000, in the same 320×280
layout with 28-pixel rows. A 480-frame trace moves through four 120-frame
forward-and-back bursts, one row per frame within each burst. GPUI Kit uses
its built-in `v_virtual_list` and scroll handle; IRUI uses a row-aligned
viewport slice as in the gallery. GPUI Kit does its own overscan outside the
clip; both expose exactly the same labels in the viewport.

The untimed preflight warms both sides with the full trace and validates
visibility and label IDs at every offset and at both ends of the list.
Six 480-frame samples are taken per side, alternating execution order.
The printed values are the per-sample p50 and p95 in microseconds.

This compares headless layout and scene preparation for changed scroll
positions. It does not time input delivery, physical display, or end-to-end
scrolling FPS. GPUI's headless test window builds a scene with its platform
text system without presenting; IRUI uses shaped text and a null GPU, with a
zero-sized CPU framebuffer to avoid charging only IRUI for rasterizing. The
text and rendering pipelines still differ, so don't use this result as a
general renderer or framework ranking.
