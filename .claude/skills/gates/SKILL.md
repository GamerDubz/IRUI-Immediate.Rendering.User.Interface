---
name: gates
description: Run Fusion UI's full gate sequence (fmt, clippy at zero warnings, tests across feature sets, hook self-check) and stop at the first failure.
disable-model-invocation: true
---

# /gates

Run, from the repo root:

```sh
bash .claude/skills/gates/gates.sh
```

The script runs each gate in order with the MSVC toolchain and exits on the
first failure, printing which gate failed:

1. `cargo fmt` (fixes formatting; the per-edit hook usually already has)
2. `cargo clippy --all-targets --features window -- -D warnings`
3. `cargo test`
4. `cargo test --features window`
5. `cargo test --features shaped-text`
6. `python .claude/hooks/test_hooks.py`

Run it in the background (it can exceed two minutes on a cold build).

On failure: fix the root cause, then rerun the whole script, not just the
failed gate, because an earlier gate may be affected by the fix. Never
silence a clippy lint with `#[allow]` to get green without saying so.

Report each gate's result. Don't claim a gate passed unless it actually ran.
