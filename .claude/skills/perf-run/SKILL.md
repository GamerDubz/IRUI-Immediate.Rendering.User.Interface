---
name: perf-run
description: Measure Fusion UI benchmarks on this machine with repetitions and propose PERF.md updates as ranges, with methodology. Never edits PERF.md without approval.
disable-model-invocation: true
argument-hint: "[runs, default 5] [bench|bench_large|all, default all]"
---

# /perf-run

PERF.md rules (AGENTS.md): numbers come only from an actual run on this
machine, quoted as **ranges across repetitions**, with methodology. Never
copy another project's numbers without attribution.

## Steps

1. Run in the background (release + fat LTO builds are slow):

   ```sh
   bash .claude/skills/perf-run/perf_run.sh <runs> <bench|bench_large|all>
   ```

   It builds once, then runs each example `<runs>` times. It writes the raw
   output plus a machine header (CPU, GPU, OS, rustc) to a timestamped folder
   under `target/perf-runs/` and prints that path.

2. Parse every `... us/frame` line and the cache hit-rate lines from the raw
   files. For each metric, report `min–max` across runs, plus the median.

3. Show a table: metric | new range | current PERF.md value | change. Call
   out any regression of more than 10% against the PERF.md range.

4. Draft the PERF.md edit: updated ranges, run count and frame counts, plus
   the machine header. Keep the existing section structure and the
   "honest reading" wording unless the numbers contradict it. If they do,
   flag it. Don't quietly rewrite it.

5. **Stop and ask** before editing PERF.md. Show the diff first.

Don't touch the `compare-bench/` rows from this skill. Those come from the
separate crate's own runs.
