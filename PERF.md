# PERF.md — measured performance

All Fusion numbers below were measured on the development machine
(Windows, MSVC release+LTO, GTX 1070 for GPU paths) in this session.
Ranges are across repetitions of the same run. Another project's numbers
are cited as theirs and never mixed into Fusion rows.

## Fusion frame costs — `examples/bench.rs`

303-node tree (tick label + 60 rows × label/button/label/spacer), 900×700.
Last measured 2026-12-06 with `/perf-run` (5 runs; 2000/2000/500 frames
per regime; Ryzen 5 2600, GTX 1070, Windows 11, rustc 1.99.0, release with
fat LTO). The ranges cover the min to max across those runs, and the
median is in brackets. The spread between runs is wide (up to ~60%), so
treat the low end as the uncontended cost.

| Regime | µs/frame | Notes |
|---|---|---|
| Idle (identical view → skipped) | 40–76 (48) | View rebuild + hash only; dominated by the bench app's own `format!` calls |
| Signal tick (one label changes) | 343–540 (444) | Full pipeline incl. CPU paint of damaged label line |
| Structural churn (every label changes) | 1,767–2,822 (2,207) | Worst case: every row re-interns/re-measures. Earlier runs recorded ~3,000–3,300; current code measures lower |

Cache effectiveness over a mixed run: layout-cache hit rate 86.0%,
text-cache hit rate 86.6%. Interned strings are bounded by distinct texts
(33,804 accumulated during the churn phase — monotonic growth there is
expected and documented; steady-state apps reuse the same strings).

### Large-tree ceiling — `examples/bench_large.rs`

Flat column of 10,000 labels (10,003 nodes, deliberately *unvirtualized*),
600×4000 viewport, 5 runs on 2026-12-06: idle (view+hash, skipped)
**2.51–3.13ms/frame** (median 2.76, dominated by the view's 10k `format!`
allocations), tick frame (full layout + scene rebuild + CPU paint)
**18.1–24.5ms/frame** (median 20.1) — over a 60fps budget. This is the
measured ceiling that justifies the mitigations Fusion already has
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

Program: tick label + 60 rows of (label, button, label, spacer), 900×700,
tick changes every frame. Median of 5 runs × 500 frames, repeated 4×.
What each timing includes differs — read the middle column:

| Framework | Includes | µs/frame (range) |
|---|---|---|
| **Fusion** | view + hash + layout + diff + scene + CPU paint | 269–329 |
| **Fusion (idle)** | view + hash (layout/paint skipped) | 26–39 |
| egui 0.38 | layout + shapes + tessellation (excl. GPU upload/draw) | 271–359 |
| Iced 0.14 | view-tree construction only (lower bound; layout/paint excl.) | 38–48 |
| Iced 0.14 | whole frame, hand-driven runtime sequence (diff+layout+draw+tiny-skia paint to pixmap, fresh element tree/frame, 30 frames × 3 runs) | 108,245–144,294 µs/frame — **upper-bound drive method, not representative**: it bypasses persistent widget-state/paragraph caching of a real Iced runtime (CPUI's published persistent-runtime whole frame on M4 Pro: 1.07–1.68 ms). Use the published figure for cross-framework claims |
| Slint 1.19 | software-renderer whole frame (MinimalSoftwareWindow @900×700, excl. present; tick property changes every frame) | 215–416 (latest clean runs ~224) |

Honest reading: on constantly-changing frames Fusion is at parity with
egui+tessellation while doing strictly more work (CPU painting vs
tessellation only), and somewhat behind Slint's software renderer on
this program; on idle frames Fusion is ~10× cheaper because its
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
- Live window runs (6s `FUSION_SMOKE_SECONDS` self-exit, exit 0):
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
  rlib errors (`can't find crate for fusion_ui`, `crate ash/naga/winit
  required in rlib format`) — the paging-file failure family. The same
  fresh-target build under the repo's jobs=2 cap (`.cargo/config.toml`)
  **passed** (62/62) in 388s. The cap trades wall time for not corrupting
  artifacts on this machine; override with `-j N` where memory allows.

## How to reproduce

```sh
cargo +stable-x86_64-pc-windows-msvc run --release --example bench
cargo +stable-x86_64-pc-windows-msvc run --release --features window,shaped-text --example gpu_smoke
cargo +stable-x86_64-pc-windows-msvc run --release --manifest-path compare-bench/Cargo.toml
```

Update this file only with numbers from a completed run, as ranges
across repetitions, with the methodology column kept accurate.
