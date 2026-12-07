---
name: irui-perf-review
description: Review an IRUI performance PR or diagnose and fix a frame-time, wakeup, layout, damage, or rendering regression.
disable-model-invocation: true
---

## Establish the gap

For a PR, identify the claimed user-visible benefit, pin the PR head and merge base, and check whether the target already solves the problem. For merged PRs use the historical target before the merge. For a fix, reproduce the reported interaction before editing. In either case, trace the workload to the changed code before timing it.

## Measure the affected stage

| Symptom | Where to look and what to measure |
| --- | --- |
| Idle CPU or repeated redraws | Count wakeups and redraws over a fixed quiet interval in the affected window runner, under `crates/irui-backend-{cpu,gpu}/src/`. Set `IRUI_SMOKE_SECONDS` to bound the run. A skipped headless frame still ran the view. |
| Slow frames, large trees, or drag | Start with `FrameStats` and `App::flight_recorder()` in `crates/irui-frontends/src/ui.rs`. Replay the input. Compare layout and text cache hit/miss deltas and interner growth across equivalent frames. Trace misses into `crates/irui-core/src/tree.rs` or the active layout plugin. |
| Excessive damage or paint | Inspect `App::last_damage_rects()`. `damage_area` is the bounding box and can include untouched pixels. Trace scene batches and CPU paint through `crates/irui-core/src/render.rs`. Compare incremental output with a full repaint after the same edit. |
| Shaped-text CPU drawing | Run `cargo +stable-x86_64-pc-windows-msvc run --locked --release --features shaped-text --example bench_shaped_draw`. It times one changing label and 18 changing rows and prints a framebuffer-sequence hash for each. Copy the example into older checkouts that lack it. Use the same workload on both revisions, separate Cargo target directories, and matching fonts and toolchain. Compare hashes before interpreting the timings. |
| Shaped-text layout, GPU, or presentation | Use a workload that reaches the affected stage. For app-level shaped-text workloads, install `CosmicTextSystem` via `App::set_text_system`. Measure through present for window stalls. Offscreen pixel checks cover rendering correctness. |

For default headless workloads on Windows, run `bash .claude/skills/perf-run/perf_run.sh 5 bench` (or `bench_large`). For other paths, use a release workload with matching features. Keep machine, profile, input, and warmup identical. Alternate base and candidate runs, compare rendered output outside the timed section, and check the neighboring workload most likely to regress. Report run count, units, range, and median. Name the timed boundary (draw, whole frame, or present). Compare speedups only across matching boundaries and label author-reported results separately.

## Decide or fix

- **Review.** Recommend merge, narrow, decline, or request evidence. Cite the decisive measurement or code path. Identify a smaller sufficient change if one exists. When declining, keep any useful reproducer, test, or lesson. If the evidence is inconclusive, name the measurement that would settle it. Return the review in chat unless asked to post it.
- **Fix.** Read `ARCHITECTURE.md` and `PLAN.md` before changing core. Change one measured cause at a time. Preserve immediate view execution, message ordering, stable identity, and old/new damage coverage. Add a deterministic regression test for the behavior, then repeat the comparison. Keep timing thresholds out of unit tests.
- **Verify and record a fix.** Run the workspace and feature gates in `AGENTS.md`, including zero-warning all-feature Clippy. Check no-default-features on wasm for core changes and run `cargo +stable-x86_64-pc-windows-msvc run --release --features window --example gpu_smoke` for wgpu rendering changes. Record the workload, features, environment, and limits alongside the result. Use `/perf-run` for proposed `PERF.md` ranges and show the diff before editing. When committing is requested, keep each independently verified fix in its own commit.
