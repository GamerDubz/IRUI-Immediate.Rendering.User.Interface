# IRUI vs standalone GPUI and egui: scrolling list preparation

Use Rust 1.100 or newer. The GPUI macro dependency uses the standard library's
`str::trim_prefix` API. Run from the repository root:

```sh
cargo run --locked --release --manifest-path compare-bench/gpui-list/Cargo.toml
```

On Debian/Ubuntu, the GPUI headless test build needs development libraries
such as `libfontconfig-dev` and `libxkbcommon-dev`. The benchmark uses the
GPUI Pre 0.3.15 engine and its platform adapter directly, not GPUI Kit,
and egui 0.38 directly, not Fastframe. It requires no display server or GPU.

This standalone crate pins upstream commits for Cosmic Text, GIF, and TIFF and shares
the workspace's Wayland scanner backport for quick-xml 0.42. The Linux GPUI
renderer uses the patched Cosmic Text API with automatic text direction. Cargo
also records quick-xml 0.41 for optional XCB support, which the benchmark does
not enable. Remove each pin or backport when a compatible crates.io release
carries the dependency update, then rerun the viewport preflight.

The benchmark also carries source patches under `vendor/` for two dependency
upgrades. The original crates and their licenses are retained there.

- [Image 0.25.10](https://crates.io/crates/image/0.25.10) uses `moxcms` 0.9.2
  for AIKIDO-2026-175889 and adapts its TIFF decoder to the pinned TIFF API.
- [Markup5ever 0.12.1](https://crates.io/crates/markup5ever/0.12.1) uses
  [string_cache 0.11.0](https://crates.io/crates/string_cache/0.11.0) and its
  matching atom generator for AIKIDO-2026-577724. The local string cache
  retains GPUI Kit's `AsRef<str>` inference by omitting the added
  `AsRef<[u8]>` convenience impl. The upstream security fixes are intact.

Remove these patches when the benchmark's upstream parents support the fixed
versions directly.

All three show the same ten `Row {index:05}` labels out of 100,000, in the
same 320×280 layout with 28-pixel rows. A 480-frame trace moves through four
120-frame forward-and-back bursts, one row per frame within each burst.
GPUI uses its built-in `uniform_list` and scroll handle; egui uses
`ScrollArea::show_rows` and includes a clipped overscan row. IRUI uses a
row-aligned viewport slice as in the gallery.

The untimed preflight warms all implementations with the full trace and
validates visible label IDs and row positions at every offset and at both
ends of the list. Six 480-frame samples per framework cover all six execution
orders.
The printed values are the per-sample p50 and p95 in microseconds.

This compares headless layout and scene preparation for changed scroll
positions. It does not time input delivery, physical display, or end-to-end
scrolling FPS. GPUI's headless test window builds a scene with its platform
text system without presenting; IRUI uses shaped text and a null GPU, with a
zero-sized CPU framebuffer to avoid charging only IRUI for rasterizing.
egui builds clipped paint shapes but does not tessellate or submit them.
Text and output pipelines differ, so don't use this result as a general
renderer or framework ranking.
