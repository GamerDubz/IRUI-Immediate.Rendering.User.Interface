#!/usr/bin/env bash
# Repeated release runs of Fusion benches; raw output only, no PERF.md writes.
set -euo pipefail
cd "$(dirname "$0")/../../.."

RUNS=${1:-5}
WHICH=${2:-all}
TOOLCHAIN=+stable-x86_64-pc-windows-msvc
case "$WHICH" in
  all) EXAMPLES=(bench bench_large) ;;
  bench|bench_large) EXAMPLES=("$WHICH") ;;
  *) echo "unknown bench '$WHICH' (bench|bench_large|all)" >&2; exit 2 ;;
esac
[[ "$RUNS" =~ ^[1-9][0-9]*$ ]] || { echo "runs must be a positive integer, got '$RUNS'" >&2; exit 2; }

OUT="target/perf-runs/$(date +%Y%m%d-%H%M%S)"
mkdir -p "$OUT"
{
  echo "date: $(date -Iseconds)"
  echo "rustc: $(rustc $TOOLCHAIN -V)"
  powershell.exe -NoProfile -Command \
    "'cpu: ' + (Get-CimInstance Win32_Processor).Name; 'gpu: ' + ((Get-CimInstance Win32_VideoController).Name -join ', '); 'os: ' + (Get-CimInstance Win32_OperatingSystem).Caption" \
    | tr -d '\r'
  echo "profile: release (lto=fat, codegen-units=1), runs=$RUNS"
} > "$OUT/machine.txt"

for example in "${EXAMPLES[@]}"; do
  cargo $TOOLCHAIN build --release --example "$example"
  for run in $(seq 1 "$RUNS"); do
    echo "=== $example run $run/$RUNS"
    cargo $TOOLCHAIN run --quiet --release --example "$example" | tee "$OUT/$example-$run.txt"
  done
done
echo "raw results: $OUT"
