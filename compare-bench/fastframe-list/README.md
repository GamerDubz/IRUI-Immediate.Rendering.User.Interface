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

## Instruction counts (optional, Linux)

Inspired by [Rustls 0.23.48's CI benchmarking](https://github.com/rustls/rustls/blob/v/0.23.48/ci-bench/README.md).
Run this from the repository root with Valgrind installed. Build once,
then collect one profile per framework:

```sh
cargo build --release --locked --manifest-path compare-bench/fastframe-list/Cargo.toml
bench=compare-bench/fastframe-list/target/release/irui-fastframe-list-bench
for framework in irui fastframe; do
  valgrind --tool=callgrind --collect-atstart=no \
    --toggle-collect='*count_frames*' --callgrind-out-file="list-$framework.callgrind" \
    "$bench" "--count-$framework" || exit 1
  awk '/^totals:/ && $2 > 0 { print $2, "instructions"; ok = 1 }
       END { if (!ok) exit 1 }' "list-$framework.callgrind" || exit 1
done
```

Use the default target directory and keep release symbols (no stripping).
Callgrind counts instructions for the 2,000-frame replay, excluding startup,
warm-up, bounds preflight, and per-frame clock reads. Within each framework,
compare the same workload, architecture, Rust version and build settings on
the base and candidate commits. Lower instruction counts mean less execution
work in this fixture, not necessarily lower latency. Use the normal run for
wall-clock measurements and a rendered test for GPU or presentation costs.
Instruction counts are not a required CI check.
