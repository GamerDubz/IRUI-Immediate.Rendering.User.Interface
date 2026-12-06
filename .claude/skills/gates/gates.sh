#!/usr/bin/env bash
# Fusion UI gates, in AGENTS.md order; stops at the first failure.
set -uo pipefail
cd "$(dirname "$0")/../../.."

TOOLCHAIN=+stable-x86_64-pc-windows-msvc  # default gnullvm has no linker

run_gate() {
  local name=$1; shift
  echo "=== gate: $name"
  if ! "$@"; then
    echo "=== FAILED: $name" >&2
    exit 1
  fi
}

run_gate fmt cargo $TOOLCHAIN fmt
run_gate clippy cargo $TOOLCHAIN clippy --all-targets --features window -- -D warnings
run_gate test cargo $TOOLCHAIN test
run_gate "test (window)" cargo $TOOLCHAIN test --features window
run_gate "test (shaped-text)" cargo $TOOLCHAIN test --features shaped-text
run_gate "hook self-check" python .claude/hooks/test_hooks.py
echo "=== all gates passed"
