# IRUI vs Fastframe: fixed-height virtual list

From the repository root:

```sh
cargo run --release --locked --manifest-path compare-bench/fastframe-list/Cargo.toml
```

The benchmark is isolated from the library and pins Fastframe v0.20.0 by
commit. Both apps build the same ten keyed labels in a 400 × 200 viewport
over 100,000 logical rows. The viewport stays fixed; both lists display the
same changing window of backing data. Overscan and the Fastframe scrollbar
are disabled. An untimed pass verifies that all ten distinct labels stay
inside the viewport on both paths for every step. Timed runs keep only the
cheaper row count and index assertions.

After 128 warm-up frames per framework it alternates run order for six
2,000-frame samples and reports per-frame p50 and p95. These are headless UI
preparation costs, not pixels or FPS: IRUI builds and batches its scene using
NullGpu and a zero-sized CPU framebuffer without changing the layout viewport.
Fastframe generates egui shapes without tessellating or drawing them. Earlier
timings that used NullGpu without also disabling the CPU framebuffer included
IRUI rasterization and aren't equivalent.
The test does not measure scrolling, variable row heights, GPU uploads,
presentation, or whole-app performance.
