# IRUI vs Fastframe: fixed-height virtual list

From the repository root:

```sh
cargo run --release --locked --manifest-path compare-bench/fastframe-list/Cargo.toml
```

The benchmark is isolated from the library and pins Fastframe v0.20.0 by
commit. Both apps build the same ten keyed labels in a 400 × 200 viewport
over 100,000 logical rows. Both receive the same deterministic sequence of
changes to the first visible row. Overscan and the Fastframe scrollbar are
disabled. Assertions verify every row index and the number of rows built.

After 128 warm-up frames per framework it alternates run order for six
2,000-frame samples and reports per-frame p50 and p95. These are headless UI
preparation costs, not pixels or FPS: IRUI builds and batches its scene using
NullGpu; Fastframe generates egui shapes without tessellating or drawing them.
The test does not measure wheel input, variable row heights, GPU uploads,
presentation, or whole-app performance.
