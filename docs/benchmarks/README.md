# IRUI benchmark results

[Download the workbook](irui-0.2.0-benchmarks.xlsx). The cross-framework fixture sources are in [IRUI-compare-bench](https://github.com/QromaDigital/IRUI-compare-bench).

## Running the expanded suite

```sh
python scripts/benchmark.py 5 all
python scripts/benchmark.py 1 bench_workloads --profile bitmap --long-churn
```

The harness builds stripped release examples once per feature profile and
rotates the launch order across trials. The default matrix covers bitmap
text, shaped text with rope and grapheme editing, and that same shaped profile
with Taffy layout. Use `--profile default` to measure the default desktop
feature set. The document fixture uses `Lines` when `rope` is disabled, so
its bitmap-to-shaped comparison also changes document storage. Raw timing
records, p50/p95/p99/max, peak process RSS, executable sizes and toolchain
metadata go into `target/perf-runs/`. RSS and size apply to the whole process
and executable respectively. The first-paint case begins inside `main` and
includes application and font setup.

The added workloads cover a clipped dashboard with a wrapped multilingual
paragraph, pointer movement across buttons, wheel input over the clipped
content, viewport resizing, 120 spring targets, a 100,000-line editor and
10,000 frames of unique text churn. Taffy comparisons measure the whole
application frame with each solver and the same shaped-text configuration.

```sh
cargo run --locked --release --example bench_workloads --features window,shaped-text -- --gpu
cargo run --locked --release --example bench_native --features window,shaped-text -- --large
cargo run --locked --release --example bench_native --features softbuffer,shaped-text -- --cpu --large
```

The offscreen wgpu cases report application-frame and device-draw timings
when the adapter exposes timestamps. Native runs measure the interval between
successive views in the event loop, including wake scheduling and the previous
frame's submit and present calls. Each completed frame requests the next wake
immediately. The Xvfb PR job rotates base and candidate over both redraw workloads on a software X11
display. For the real-window Windows framework comparison, see the measured
cadence and renderer differences below.

### Windows optimization preflight

The bitmap base was `de68615`. The candidate included the reactive, table,
software presentation and clip changes. This was an exploratory Windows run
with three rotated trials per case on a Ryzen 5 2600. Other builds were active
during collection. Units are µs per sample. [Raw matrix](windows-optimization-matrix.csv)

| Bitmap workload | Base p50 | Candidate p50 | Base p95 | Candidate p95 |
| --- | ---: | ---: | ---: | ---: |
| 60-row local damage | 51.2 | 41.6 | 74.7 | 62.1 |
| 60-row full CPU repaint | 197.2 | 182.8 | 305.3 | 284.7 |
| Scroll through 100,000 logical table rows | 244.0 | 175.3 | 320.9 | 239.8 |
| Local update in a clipped dashboard | 3,132.0 | 2,428.2 | 3,654.4 | 2,954.6 |
| All 2,000 reactive rows change | 6,643.0 | 5,161.6 | 8,520.1 | 7,703.6 |

The original shaped preflight exposed remaining costs. Updating all reactive rows took
158.8 ms p50 with reactive tracking and 131.9 ms with plain rebuilds.
In the same shaped profile, the mixed-script dashboard took 4.05 ms p50,
pointer input over buttons took 0.73 ms, and wheel scrolling in the rope
editor took 1.96 ms. With Taffy enabled, the 60-row local update rose from
0.10 ms to 1.12 ms p50 and virtual table scrolling rose from 0.16 ms to
0.37 ms. These timings include the whole CPU frame around the solver.
[Dedicated all-row rerun](#shaped-reactive-before-and-after)

A separate 10,000-frame bitmap churn run on `d75c290` measured 0.590 ms p50,
0.837 ms p95, 1.200 ms p99, and a 2.751 ms maximum. It recorded 24 interner
compactions, 20.34 MiB peak process RSS and a 642.5 KiB stripped executable.

### Shaped reactive before and after

The Windows CPU fixture updated all 2,000 shaped-text rows per frame. Six
paired trials alternated the launch order of `ba2052c` and `63937e8`. Each
binary used the same Rust 1.99 Windows GNU release profile with
`shaped-text,grapheme,rope`. The measured binaries exclude the window backend.
Values below are medians of the process percentiles. [Trial data](windows-shaped-reactive-before-after.tsv)

| Workload | Before p50 | After p50 | Before p95 | After p95 |
| --- | ---: | ---: | ---: | ---: |
| Reactive, all rows change | 95.93 ms | 47.24 ms | 103.68 ms | 52.62 ms |
| Plain, all rows change | 98.20 ms | 48.99 ms | 104.68 ms | 54.14 ms |
| Reactive, one row changes | 0.47 ms | 0.28 ms | 0.72 ms | 0.41 ms |

Damage bounds previously pulled offscreen rows into the CPU scene. Limiting
scene construction to the paintable viewport cut all-row reactive p50 by
50.8%. The paired before runs put reactive and plain p50 within 3% of each
other. The regression test checks that offscreen text stays out of the CPU
scene and that pixels match a fresh render.

### Measuring shaped text without positioning glyphs

Six paired Windows release trials used the shaped headless reactive fixture
on main (`9ed82dd`) and the candidate. For unwrapped printable ASCII,
the candidate measures the full Cosmic Text shape from its word advances
without producing positioned glyphs. Kerning and ligatures still come from
shaping the complete string. The parity test compares the size to a full
layout with both the pinned and published Cosmic Text versions.
[Trial data](windows-shaped-width.tsv)

| Workload | Main p50 / p95 | Candidate p50 / p95 |
| --- | ---: | ---: |
| One reactive row | 0.195 / 0.238 ms | 0.194 / 0.276 ms |
| All 2,000 reactive rows | 47.380 / 53.516 ms | 45.039 / 50.321 ms |
| All 2,000 plain rows | 47.420 / 54.564 ms | 46.892 / 52.322 ms |

The all-row reactive p50 fell by 4.9%. Single-row medians were within
1 µs, and its p95 increased in this run.

### Single-row reactive follow-up

The unchanged `bench_reactive` fixture ran on Windows with the same
`--no-default-features --features shaped-text` release configuration for
all three builds. Each trial ran the full fixture on logical CPU 10, and
the six trials used every launch order once. Values are medians of the
per-process percentiles over 200 measured single-row frames.
[Trial data](windows-shaped-single-row.tsv)

| Build | Single-row p50 | Single-row p95 |
| --- | ---: | ---: |
| Main (`9ed82dd`) | 0.286 ms | 0.593 ms |
| Shaped-width candidate | 0.327 ms | 1.085 ms |
| With memo and layout reuse | 0.188 ms | 0.318 ms |

Six more pairs alternated main and the final build with normal Windows
scheduling. The same-run single-row results were 0.267 ms p50 and
0.497 ms p95 on main, and 0.200 ms p50 and 0.321 ms p95 with the fix.
The absolute p95 was higher than the earlier 0.238 ms main reading.

Frame traces put most of the time before pixel drawing. The optimized
frame reuses prepared memoized nodes, matching column measurements, and
the retained arena and rects for damage comparison. The damage regression
covers both a moved memoized region and a change to its contents.

### Windows shaped-text framework rerun

The 900 × 700 fixture changes a tick label above 60 static rows. These are
medians of five release processes with thin LTO on Windows 11, a Ryzen 5
2600 and Rust 1.99.0 GNU. Each process warms up for 50 frames and measures
five 500-frame batches. The local IRUI build used `default-features = false`
with `shaped-text` and installed `CosmicTextSystem` on the app before its
first frame. The rerun kept the Iced draw-list reset and verifies nonempty
Slint damage on every tick. [Raw trials](windows-shaped-frameworks.csv)

| Framework and timed work | Median (µs) | Process range (µs) |
| --- | ---: | ---: |
| IRUI with shaped text, CPU damage paint | 81.7 | 79.6–107.5 |
| IRUI with shaped text, forced full CPU repaint | 237.6 | 224.2–315.9 |
| IRUI with shaped text, unchanged wakeup | 21.1 | 20.6–31.5 |
| egui 0.38.0, layout through tessellation | 304.3 | 293.9–416.2 |
| Iced 0.14, widget tree construction | 38.5 | 37.7–52.3 |
| Iced 0.14 with tiny-skia 0.14.1, forced full CPU repaint | 2,458.3 | 2,440.9–3,007.3 |
| Slint 1.19.1, software paint to a reused buffer | 262.2 | 254.7–350.1 |

The Iced and IRUI full-repaint rows both cover the viewport with shaped text.
The libraries use different font and glyph rasterization paths. The egui and
Slint rows record their own output paths, and these headless results exclude
window presentation. The fixture uses the view and timing code from
[comparison PR #1](https://github.com/QromaDigital/IRUI-compare-bench/pull/1).

### Windows offscreen wgpu on a GTX 1070

One shaped-text release process collected 240 frames per 900 × 700 case after
24 warm-up frames. GPU timestamps were available. The application column
includes view, layout, preparation, submission and any timestamp readback
wait in the timed call. The device column covers the render pass.
[Raw timings](windows-wgpu-offscreen.tsv)

| Workload | Application p50 | Device draw p50 | Application p95 |
| --- | ---: | ---: | ---: |
| Dashboard update | 2,215.1 µs | 25.6 µs | 2,823.8 µs |
| Full redraw | 2,189.8 µs | 45.0 µs | 2,811.3 µs |
| Virtual table scroll | 1,513.8 µs | 76.8 µs | 2,059.9 µs |

### Windows wgpu window cadence

On the same Windows machine, five rotating native-window trials measured
600 view-to-view intervals after 300 warm-up frames. The medians of the
small-update trials were 5.10 ms p50 and 10.19 ms p95. Alternating the full
window background gave 5.10 ms p50 and 10.18 ms p95. The graphics surface's
presentation pacing is part of these intervals. [Trial data](windows-wgpu-native.tsv)

### Windows native GPU framework comparison

Three rotating trials per framework and workload used the same GTX 1070 and
primary monitor. Each process recorded 600 frame-start intervals after 300
warm-up frames at a 900 × 700 logical window size. The table reports the
median of each process statistic. IRUI scrolls its virtual `Table`. The
comparison apps build a moving range of 26 visible rows from the same logical
dataset. [Fixture and commands](native-gpu/README.md) · [Trial data](windows-native-gpu-frameworks.tsv)

| Framework | One label p50 / p95 | Full redraw p50 / p95 | Table scroll p50 / p95 | Table peak working set | Stripped executable |
| --- | ---: | ---: | ---: | ---: | ---: |
| IRUI wgpu 31 | 5.12 / 10.16 ms | 5.16 / 10.19 ms | 5.07 / 10.14 ms | 136.5 MiB | 7.33 MiB |
| eframe 0.38 wgpu 30 | 5.11 / 10.15 ms | 5.10 / 10.16 ms | 5.11 / 10.18 ms | 168.7 MiB | 10.99 MiB |
| Iced 0.14 wgpu 27 | 5.14 / 10.20 ms | 5.09 / 10.17 ms | 5.10 / 10.15 ms | 147.3 MiB | 8.27 MiB |
| GPUI `0.3.16` Direct3D 11 | 4.97 / 6.06 ms | 5.00 / 6.09 ms | 4.98 / 6.09 ms | 52.2 MiB | 9.01 MiB |

The wgpu apps had similar frame cadence. GPUI had shorter callback intervals
and the lowest working set. IRUI produced the smallest stripped executable
and used less memory than the other wgpu apps. These intervals include each
framework's pacing and submission behavior. GPUI uses DWM scheduling and a
zero-sync-interval Direct3D present. IRUI uses FIFO presentation. The
measurement does not resolve device-only draw or display scanout latency.
The GNU release builds used Rust 1.99 for the wgpu apps and 1.100.1 for GPUI.
IRUI used fat LTO. The comparison executables used thin LTO. GPUI's GNU
linker warned about duplicate Windows manifests and the binary ran all trials.

### Linux Xvfb base and candidate redraws

This Ubuntu hosted run used the same 900 × 700 native software fixture on
the base (`de68615`) and candidate (`b0e23a2`). Each of six paired trials
per workload recorded 600 unpaced view intervals after 300 warm-up frames.
The numbers are medians across trials. [Trial data](linux-xvfb-optimization-cadence.tsv)

| Workload | Base p50 | Candidate p50 | Base p95 | Candidate p95 |
| --- | ---: | ---: | ---: | ---: |
| One-label update | 70.9 µs | 68.4 µs | 89.4 µs | 92.9 µs |
| Alternating window background | 428.6 µs | 429.5 µs | 448.3 µs | 519.7 µs |

Large-redraw p95 rose 15.9%. This result covers the complete candidate and
cannot isolate the cost of the software presentation change. The earlier
1 ms paced fixture hit its timer ceiling on both builds.
[GitHub Actions run](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/actions/runs/48754450967)

### Linux full-redraw follow-up

The final Xvfb run compared `de68615` (main), `ba2052c` (before), and
`1b20bf1` (after) on one runner. The application and Xvfb were pinned to
separate logical CPUs. Each build ran 12 rotated trials per workload, with
600 measured intervals per trial. The table reports median process percentiles.
[Run](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/actions/runs/48766387165) · [Trial data](linux-xvfb-redraw-before-after.tsv) · [Revisions](linux-xvfb-redraw-before-after-revisions.tsv)

| Workload | Main p50 / p95 | Before p50 / p95 | After p50 / p95 |
| --- | ---: | ---: | ---: |
| One-label update | 44.03 / 49.02 µs | 43.96 / 49.21 µs | 44.00 / 48.93 µs |
| Alternating window background | 614.22 / 639.76 µs | 610.84 / 636.28 µs | 612.59 / 637.50 µs |

The final full-redraw p95 was within 0.4% of main and the before build. The historical 15.9%
gap above was absent in the matched reruns. An experimental AVX2 copy gave
329.34 µs before and 330.12 µs after on its host. The final revision uses the
portable copy path. [AVX2 experiment](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/actions/runs/48765572180)

## Windows 60-row framework comparison

The 900 × 700 fixture builds 60 rows and changes one label each frame. The
Windows 11 run used a Ryzen 5 2600 and Rust 1.99.0 with the Windows GNU target,
release profile and thin LTO. Each process reports the median of five
500-frame batches. The table reports the median and range across five
processes. [Raw trials](windows-frameworks.csv)

| Framework and timed scope | Median | Range |
| --- | ---: | ---: |
| IRUI 0.2.0 candidate, view through CPU paint of damaged pixels | 44.6 µs | 43.5–51.9 µs |
| IRUI 0.2.0 candidate, forced full-window CPU repaint | 177.9 µs | 175.5–196.1 µs |
| IRUI 0.2.0 candidate, unchanged wakeup | 28.3 µs | 27.1–30.1 µs |
| egui 0.38.0, layout, shapes and tessellation | 392.7 µs | 381.6–405.9 µs |
| Iced 0.14, widget tree construction | 37.1 µs | 36.3–40.1 µs |
| Iced 0.14 with tiny-skia 0.14.1, forced full-window CPU repaint | 2,522.2 µs | 2,504.7–2,787.5 µs |

In this fixture, Iced's forced repaint took 14.18× as long as IRUI's forced
repaint. We checked that IRUI's repaint covered the whole viewport and that
100 Iced frames from the reused renderer matched fresh renders byte for byte.
The Iced driver uses its shaped text stack and rebuilds the view while retaining
its widget tree. IRUI uses its built-in bitmap font. The forced-repaint result
describes this headless fixture and these text paths.

The egui stage took 8.80× as long as the IRUI small-damage frame. IRUI includes
partial CPU rasterization and egui stops at triangle meshes. Window
presentation and GPU drawing are outside the timed scope.

The rerun uses the IRUI, egui and Iced stages from
[comparison PR #1 at `5cade75`](https://github.com/QromaDigital/IRUI-compare-bench/pull/1)
with the [draw-list patch](iced-draw-list-reset.patch). The IRUI dependency
points at the 0.2.0 candidate (`de68615`) with its default features disabled.
The IRUI `Program::update` returns `Task::none()` for the 0.2 API, and the
Iced forced paint uses the same 50 warm-up frames and five 500-frame batches
as the other stages.

## IRUI 0.2 Windows headless

Measured on 2026-12-11 with the 0.2.0 candidate based on `de68615`, Windows 11
(build 26200), a Ryzen 5 2600 and Rust 1.99.0 (`x86_64-pc-windows-gnullvm`).
Release profile, fat LTO, `--no-default-features`, the built-in bitmap font
and the CPU framebuffer. Each executable ran in five separate processes,
with the launch order rotated by one position on each trial. Values are the
median of the reported per-process statistic. The [raw trials](windows-headless.csv)
and workbook include min–max ranges.

| Workload | Per-run statistic | Result |
| --- | --- | ---: |
| 60 rows, rebuild an unchanged tree | Mean | 27.3 µs |
| 60 rows, change one label | Mean | 45.1 µs |
| 60 rows, change every row | Mean | 194.6 µs |
| 10,003 nodes, unvirtualized, unchanged | Mean | 1,111.5 µs |
| 10,003 nodes, unvirtualized, one change | Mean | 1,651.1 µs |

The unchanged 60-row fixture skipped all 2,020 attempts, including 20 warm-up
frames. The timing includes the app's view rebuild and hash. A sleeping
window avoids making those frame calls in the first place.

### Virtual table scale

The two-column fixture uses prebuilt labels and a 640 × 420 viewport. Each
sample jumps to a different row and times the frame through CPU paint. Each
process warms up for 48 frames and measures 480. Every measured frame asserts
that the target row is rendered and the number of built rows stays bounded.
The harness times viewport rendering. Sorting and filtering costs depend
on the app's data model.

| Logical rows | Median p50 | Median p95 | Peak rows built |
| ---: | ---: | ---: | ---: |
| 1,000 | 188.3 µs | 267.3 µs | 13 |
| 10,000 | 188.7 µs | 279.1 µs | 13 |
| 100,000 | 189.2 µs | 273.8 µs | 13 |

### Reactive rows

Same 2,000-row view and 600 × 1,000 framebuffer, with and without
`Ui::reactive`. Each process measures 200 unchanged frames, 200 single-row
changes and 20 all-row changes, after five warm-ups for each case.

| Workload | Plain p50 | Reactive p50 |
| --- | ---: | ---: |
| Unchanged | 1,055.3 µs | 76.8 µs |
| One row changes | 1,337.4 µs | 172.1 µs |
| Every row changes | 3,322.8 µs | 4,019.4 µs |

Reactive rows saved work when a small share of the view changed. Updating
the entire dataset took about 21% longer with reactive tracking enabled.

Reproduce the four benchmarks by building once and running each compiled
example in turn. Keep hardware and build settings fixed across trials.

```sh
cargo build --locked --release --no-default-features --example bench --example bench_large --example bench_reactive --example bench_table
```

## Linux Xvfb idle and pointer input

On 2026-12-09 the same 60-row app ran in a 900 × 700 Xvfb window on a
four-core cloud Xeon with Rust 1.97. The median of three trials is shown
as a percentage of one CPU core.

| Workload | IRUI | egui (eframe) | Iced |
| --- | ---: | ---: | ---: |
| Untouched for 10 seconds | 0.00% | 0.00% | 0.00% |
| Pointer over empty space at 60 Hz | 0.5% | 151% | 0.7% |

The egui run used Mesa software OpenGL because the host had no GPU. Its
CPU result includes software rasterization and is specific to this setup.

A separate headless run of the fixture measured 38 µs for an IRUI frame
with local damage, 437 µs for a forced full CPU repaint, and 13 µs for an
unchanged wakeup. egui measured 175 µs through tessellation. Those rows
time different stages of the rendering pipelines.

The [original window setup and measurements](https://github.com/QromaDigital/IRUI-compare-bench/pull/1)
use a separate runner from the corrected Iced headless benchmark.

## Linux native presentation: damage-only surface copy

Six rotated trials each of stock IRUI (`4cfce66`), the damage-only
copy candidate, and standalone Iced. Same 900×700, 60-row changing-tick
window, 300 warm-up and 600 measured frames per run. Standalone Rust
1.100.1 release binaries, same software X11 virtual display over
loopback, app pinned to one logical CPU. Values are the medians of the
per-run statistics, with min–max in parentheses. This is runtime frame
cadence, not monitor latency.

| App | p50 interval, ms | p95 interval, ms | Peak app RSS, MiB |
|---|---:|---:|---:|
| IRUI stock | 1.731 (1.707–1.761) | 2.117 (2.075–2.436) | 10.53 (10.39–10.56) |
| IRUI damage-only copy | 1.413 (1.233–1.444) | 1.849 (1.805–2.055) | 10.62 (10.60–10.72) |
| Iced 0.14 tiny-skia | 1.536 (1.495–1.593) | 2.015 (1.939–2.128) | 11.04 (10.99–11.10) |

The candidate was faster than both baselines on p50 in all six rotations.
Median present-call elapsed time fell from 1.428 ms (1.395–1.449) to
1.099 ms (0.918–1.140); median render time stayed at 0.267 ms
(stock 0.266–0.272, candidate 0.265–0.270). An untimed X11 capture of the same final
frame matched byte for byte; all measured IRUI redraws presented.
Only age-one buffers reuse undamaged pixels. Unknown/older buffers still
receive a full copy, and resizing or failed submission forces full
presentation. Failed presentations schedule a delayed retry even when the window is idle.
This is a small-damage software-window benchmark, not
an all-workload, all-platform, or physical-GPU claim.

### Large redraws, same native runtime

The same window now alternated the background of the dashboard every
frame. Consecutive captures differed across 91.3% of window pixels.
Six paired runs alternated launch order, with the same display, build
settings and frame counts as above. This is IRUI versus IRUI;
the Iced numbers above are for the small-update workload only.

| App | p50 interval, ms | p95 interval, ms | Peak app RSS, MiB |
|---|---:|---:|---:|
| IRUI stock | 2.174 (2.166–2.205) | 2.590 (2.557–2.975) | 10.69 (10.55–10.77) |
| IRUI damage-only copy | 2.172 (2.151–2.183) | 2.664 (2.591–3.243) | 10.62 (10.57–10.67) |

Each of the two alternating frames matched stock pixel for pixel in
separate X11 captures. Both builds presented all 900 frames in every run.

## Linux comparison: headless 60-row workload

Three pinned release process runs of `compare-bench` on the same type of
cloud host, 900×700. Each value is the range of process medians.
The benchmark checks that Slint really paints nonempty damage on every tick.

| Framework and timed scope | µs/frame |
|---|---:|
| IRUI: view, layout, damage and CPU paint | 98.4–103.0 |
| IRUI: unchanged view, skipping layout and paint | 46.0–54.4 |
| egui 0.38: layout, shapes and tessellation; no GPU draw | 234.7–262.3 |
| Slint 1.19: software paint to a buffer; no presentation | 202.4–205.1 |
| Iced 0.14: view construction only; no layout or paint | 15.9–16.8 |

IRUI was faster than these egui and Slint timings for this workload.
The paths time different stages. Earlier hand-driven Iced repaint timings
were invalidated because the benchmark accumulated drawing commands between
frames. The separate real-window measurements above still apply.

## Earlier Windows headless comparison

The older comparison keeps Iced 0.14's Cosmic Text 0.15 API through a local
source patch using HarfRust 0.12 and fontdb 0.24. Slint's image dependencies
use the patched Image source shared with the GPUI benchmark and the upstream
GIF revision that uses Weezl 0.2. The lockfile selects typed-index-collections
3.2.3, the latest compatible release before its optional Bincode dependency.
The figures below were recorded before these dependency changes.

Program: tick label + 60 rows of (label, button, label, spacer), 900×700,
tick changes every frame. Median of 5 runs × 500 frames, repeated 4×.
What each timing includes differs — read the middle column:

| Framework | Includes | µs/frame (range) |
|---|---|---|
| **IRUI** | view + hash + layout + diff + scene + CPU paint | 269–329 |
| **IRUI (idle)** | view + hash (layout/paint skipped) | 26–39 |
| egui 0.38 | layout + shapes + tessellation (excl. GPU upload/draw) | 271–359 |
| Iced 0.14 | view-tree construction only (lower bound; layout/paint excl.) | 38–48 |
| Slint 1.19 | software-renderer whole frame (MinimalSoftwareWindow @900×700, excl. present; tick property changes every frame) | 215–416 (latest clean runs ~224) |

## Iced draw-list correction

The [benchmark patch](iced-draw-list-reset.patch) applies to
[comparison PR #1](https://github.com/QromaDigital/IRUI-compare-bench/pull/1)
at `5cade75`. It clears Iced's draw commands before recording the current
frame while retaining the widget tree. The regression compares 100 reused
frames with fresh renders byte for byte. The harness compares the corrected
Iced full repaint with IRUI's forced full-window repaint.

```sh
cargo test --locked --release iced_reused_renderer_matches_fresh_frames
```
