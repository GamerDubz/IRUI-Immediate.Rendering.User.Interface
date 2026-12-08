# PERF.md — measured performance

Except where stated, IRUI numbers below were measured on the development machine
(Windows, MSVC release+LTO, GTX 1070 for GPU paths) in this session.
Ranges are across repetitions of the same run. Another project's numbers
are cited as theirs and never mixed into IRUI rows.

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

## Linux before/after: clipped CPU painting

On one x86-64 Xeon Platinum 8573C cloud host, compare baseline
`963845f` with the renderer and frame-loop changes using release
opt-level 3, fat LTO, one codegen unit, Rust 1.100.1, and default features.
Five alternating pairs per workload pinned to the same logical CPU.
Numbers show median (min–max) across per-run means. Cloud load varied.

| Workload | Before | After | Median speed-up |
|---|---:|---:|---:|
| 303 nodes, idle | 75.2–96.3 µs¹ | 64.9–105.6 µs | Not established |
| 303 nodes, signal tick | 507.5 µs (387.5–711.4) | 163.6 µs (151.5–168.3) | 3.10× |
| 303 nodes, structural churn | 7.759 ms (6.964–8.112) | 1.343 ms (1.222–1.841) | 5.78× |
| 10,003 nodes, changing frame | 17.569 ms (16.730–18.727) | 8.222 ms (6.387–11.606) | 2.14× |

¹ Small and large idle ranges overlap; there is no established idle gain.
Large idle ranges were 3.605–4.827 ms before and 3.435–5.193 ms after.
Reproduce with `cargo run --release --example bench` and
`cargo run --release --example bench_large` on each revision and alternate
the resulting binaries. Work counts matched. A separate deterministic
600-frame CPU raster comparison matched framebuffer bytes and paint
counters where both implementations were defined. These numbers do not
measure shaped text, actual display present, or a physical GPU.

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
| Iced 0.14: hand-driven software-frame approximation | 36,994–57,841 |

IRUI was faster than these egui and Slint timings for this workload.
They do not represent identical rendering work or all workloads. The Iced
manual driver is not an Iced application runtime and its whole-frame
number must not be used for a speed-up claim. No GPUI, CPUI, physical GPU,
or platform presentation comparison was run here.

## IRUI frame costs — `examples/bench.rs`

303-node tree (tick label + 60 rows × label/button/label/spacer), 900×700.
Re-measured 2026-12-07 post-workspace-extraction (P1.7 gate; 3 runs;
2000/2000/500 frames per regime; Ryzen 5 2600, GTX 1070, Windows 11,
release with fat LTO). Ranges are min–max across those runs, median in
brackets. These runs landed in a quiet-machine window and measure well
below the 2026-12-06 ranges (idle 40–76, tick 343–540, churn
1,767–2,822 µs — that day's runs were load-affected; spread between
runs can exceed 2×, so treat the low end as the uncontended cost).

| Regime | µs/frame | Notes |
|---|---|---|
| Idle (identical view → skipped) | 51–58 (54) | View rebuild + hash only; dominated by the bench app's own `format!` calls |
| Signal tick (one label changes) | 163–187 (169) | Full pipeline incl. CPU paint of damaged label line |
| Structural churn (every label changes) | 646–812 (745) | Worst case: every row re-interns/re-measures |

Cache effectiveness over a mixed run: layout-cache hit rate 86.0%,
text-cache hit rate 86.6%. Interned strings are bounded by distinct texts
(33,804 accumulated during the churn phase — monotonic growth there is
expected and documented; steady-state apps reuse the same strings).

### Large-tree ceiling — `examples/bench_large.rs`

Flat column of 10,000 labels (10,003 nodes, deliberately *unvirtualized*),
600×4000 viewport, 5 runs on 2026-12-06: idle (view+hash, skipped)
**2.51–3.13ms/frame** (median 2.76, dominated by the view's 10k `format!`
allocations), tick frame (full layout + scene rebuild + CPU paint)
**18.1–24.5ms/frame** (median 20.1) — over a 60fps budget.
Re-run 2026-12-07 (5 runs, P1.7 gate): idle **2.71–7.13ms** (median
6.95 — three runs landed in contended windows; the low end matches
2026-12-06), tick **8.90–22.12ms** (median 18.4, consistent with
2026-12-06). Same conclusion either way: unvirtualized 10k is over
budget; the swing is machine load, not the workspace move. This is the
measured ceiling that justifies the mitigations IRUI already has
(`ui.virtual_list` renders a viewport of the 10k, `ui.memo` skips unchanged
subtrees entirely) and sets the trigger for a persistent-arena prototype
(PLAN M10): unvirtualized trees beyond ~10k live nodes.

### M10 persistent-arena prototype — `bench_large` / `bench`, feature `persistent-arena`

Prototype (2026-12-06, same machine/methodology as above): `App` retains
the previous frame's scene items as flat ranges keyed by node id;
`build_scene_persistent` clones a subtree's recorded items when its
subtree hash + rect are unchanged, instead of re-resolving/re-measuring
text. 3 runs of `bench_large` (50 tick frames each) and 2 runs of `bench`
(2000 tick frames each), with and without `--features persistent-arena`:

| Tree | Regime | Default | persistent-arena |
|---|---|---|---|
| 10,003 nodes | idle | 2.49–2.82 ms | 2.43–2.52 ms |
| 10,003 nodes | tick | 17.7–19.6 ms | 17.0–17.4 ms (~5% better) |
| 303 nodes | idle | 39–40 µs | 39–41 µs |
| 303 nodes | tick | 299–304 µs | 276–278 µs (~8% better) |
| 303 nodes | churn | 1.60–1.64 ms | 1.62–1.66 ms |

An earlier cut recording per-node item `Vec`s was a wash to slower
(18.8–24.9 ms tick at 10k) — recording allocations ate the reuse win;
ranges into a ping-ponged flat buffer fixed that. Even so the win is
small: at 10k nodes most of a tick frame is **not** scene building — it
is the O(n) arrange/collect-info/diff/render walks that run regardless
of reuse, so the 10k tick stays over a 60fps budget. Verdict: keep the
prototype behind the `persistent-arena` feature (opt-in, no regression
at 303 nodes); do not adopt always-on. A full persistent arena would
need subtree retention in arrange/diff/render too — that rewrite is not
justified by this data. Virtual lists / `ui.memo` remain the answer at
this scale.

Damage locality (integration-tested): changing one counter label damages
~18% of a 520×300 window (the stretched label line) instead of repainting
the full frame; pixel tests prove undamaged regions are untouched.

## Head-to-head — `compare-bench/` (same program, this machine)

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
| Iced 0.14 | whole frame, hand-driven runtime sequence (diff+layout+draw+tiny-skia paint to pixmap, fresh element tree/frame, 30 frames × 3 runs) | 108,245–144,294 µs/frame — **upper-bound drive method, not representative**: it bypasses persistent widget-state/paragraph caching of a real Iced runtime (CPUI's published persistent-runtime whole frame on M4 Pro: 1.07–1.68 ms). Use the published figure for cross-framework claims |
| Slint 1.19 | software-renderer whole frame (MinimalSoftwareWindow @900×700, excl. present; tick property changes every frame) | 215–416 (latest clean runs ~224) |

Honest reading: on constantly-changing frames IRUI is at parity with
egui+tessellation while doing strictly more work (CPU painting vs
tessellation only), and somewhat behind Slint's software renderer on
this program; on idle frames IRUI is ~10× cheaper because its
structural-hash skip avoids the rebuild egui always performs. The
"miles better on every frame" claim is **not** made from this data.

## Published comparison (not ours): CPUI's own numbers

From <https://cpui.io/guides/performance/> (Apple M4 Pro, release,
counter changing every frame, 800×600 @120Hz): CPUI 0.1.0 CPU
0.30–0.36 ms/frame; Iced 0.14 wgpu 1.07–1.68 ms; egui 0.37 wgpu
1.35–1.44 ms; GPUI 0.2.2 (Metal) 2.02–2.16 ms; idle memory 28 MB (CPUI)
vs 44–76 MB (others). CPUI offscreen budgets (median p95): idle
0.005 ms, full frame 0.098 ms, 100k-row list scroll 0.192 ms.
Machines and scopes differ from the table above; cited for context only.

## GPU path verification (`gpu_smoke`, GTX 1070)

Offscreen wgpu render of the counter scene matches the CPU
framebuffer exactly at sampled pixels: background (26,26,36), button
(46,139,255); 987 bright title-text pixels with the bitmap atlas, 395
with the shaped (cosmic-text) atlas — both asserted >20. GPU timestamp
profiling (`WgpuRenderer::enable_profiling`, TIMESTAMP_QUERY): measured
GPU draw time for the counter scene = **10.24µs** (second draw, GTX 1070).

2026-12-07 re-verification after unifying the tree on wgpu 30 (vello
0.12's pin; the quad pipeline downgraded from 31 — only descriptor
fields differed) and converting the quad pipeline to instanced drawing:

- `gpu_smoke` timestamp profiling, 5 runs, same scene: **9.216–10.24µs**
  per draw — overlaps the earlier 10.24µs reading; no regression
  observed at this resolution (timer quantization is coarse).
- CPU benches re-run (release, 4× `bench`, 1× `bench_large`):
  idle 44.8–70.3µs, tick 327–535µs, churn 1837–2775µs; 10k-node idle
  3.02ms, tick 20.5ms — all inside the 2026-12-06 ranges above. (CPU
  paths don't touch wgpu, so this is a regression check on the
  instancing/harness changes, not a 30-vs-31 comparison.)
- Live window runs (6s `IRUI_SMOKE_SECONDS` self-exit, exit 0):
  quad pipeline `windowed` on wgpu 30, and the new vello surface path
  (`examples/vello_windowed.rs`: `render_to_texture` into intermediate
  texture + `TextureBlitter` to surface). Both screenshot-verified
  2026-12-07 (desktop capture of the live windows): quad path shows
  shaped text/slider; vello path shows vector-outline text — the
  screenshot caught (and we fixed) the example initially rendering
  buttons with no text because no text system was installed.
  Earlier windowed runs were likewise screenshot-verified (520×320,
  GTX 1070); zero-GPU softbuffer window likewise screenshot-verified.
- Build robustness (this machine): fresh-target `cargo test
  --all-features` at `-j 8` **failed** after 227s with corrupt/missing
  rlib errors (`can't find crate for irui`, `crate ash/naga/winit
  required in rlib format`) — the paging-file failure family. The same
  fresh-target build under the repo's jobs=2 cap (`.cargo/config.toml`)
  **passed** (62/62) in 388s. The cap trades wall time for not corrupting
  artifacts on this machine; override with `-j N` where memory allows.

## How to reproduce

`python scripts/benchmark.py 5 all` runs both headless workloads,
records raw results in `target/perf-runs/`, and summarizes each
metric across repetitions.

```sh
cargo +stable-x86_64-pc-windows-msvc run --release --features window,shaped-text --example gpu_smoke
cargo +stable-x86_64-pc-windows-msvc run --release --manifest-path compare-bench/Cargo.toml
```

### Windows Vello diagnostics

Run `pwsh -NoProfile -File scripts/probe_vello.ps1` from the repository root
to run each Vello GPU test in a fresh process. The probe reports failure if
any case fails or no tests are found. To select the Direct3D 12 backend,
set `WGPU_BACKEND=dx12` in the calling shell. `WGPU_DX12_COMPILER` selects
`auto` or `fxc`, and `WGPU_DEBUG` and `WGPU_VALIDATION` control validation.
The **Windows Vello probe** runs the same script on Server 2022 for pull
requests that change the probe. Manual runs can also select FXC or disable
API debug and validation on Server 2025. Both Server 2025 settings reproduced
access violations with Vello 0.12.1.
[Hosted reproduction](https://github.com/GamerDubz/IRUI-ImmediateRenderingUserInterface/actions/runs/48002800249)

Update this file only with numbers from a completed run, as ranges
across repetitions, with the methodology column kept accurate.

### Optional build-cache comparison

Forge is not a renderer, project dependency, or CI requirement. Keep Cargo as
the default. To compare isolated IRUI CLI builds of the current commit on Linux
with Forge 0.1.8 installed and the same supported Rust toolchain on `PATH`:

```sh
cargo fetch --locked
bash scripts/bench-forge.sh
IRUI_FORGE_FIRST=1 bash scripts/bench-forge.sh
```

The script runs offline after the fetch, builds two clean copies of `HEAD`,
uses Forge's LLVM mode, measures cold, one-source-file edit, and an unchanged
second checkout with a fresh target, and verifies image/replay parity. Repeat
in alternating order on an otherwise idle host. It does not touch the current
worktree or its normal build cache.

On Linux x86_64 at `4d11697` (Rust 1.100.1 and LLVM 23.1.5, three pairs), the
fresh second checkout took 21.20 s with Cargo and 1.36 s with Forge (medians);
Forge restored all 17 units each time. Cargo took 0.76 s when intentionally using
the same target for unchanged source, a different case. Cold and one-file
rebuild differences were inconclusive under shared host load. Both builders
passed the same 59 CLI/package tests and produced identical render and replay
output. This measured the `mcp` CLI only, not native codegen or rendering speed.
