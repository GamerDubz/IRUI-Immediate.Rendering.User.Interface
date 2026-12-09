#!/usr/bin/env bash
# Build, test and emulate the embedded demo. Used by .github/workflows/embedded.yml.
#
# Needs: rustup target thumbv7em-none-eabihf, and qemu-system-arm on PATH.
# Writes screenshots and run logs to embedded/target/demo/.
set -euo pipefail
cd "$(dirname "$0")"
out=target/demo
mkdir -p "$out"

echo "== host: demo + simulator tests, clippy"
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked -p irui-embedded-sim --features window -- -D warnings

echo "== host: run the script in the simulator"
cargo run --locked -q -p irui-embedded-sim -- --out "$out" | tee "$out/sim.txt"

echo "== Cortex-M4: run the same script under QEMU (netduinoplus2 / STM32F405)"
(cd qemu && cargo clippy --locked --release -- -D warnings && cargo build --locked --release)
(cd qemu && timeout 300 cargo run --locked -q --release) | tee "$out/qemu.txt"
grep -qx PASS "$out/qemu.txt"
diff <(grep '^step' "$out/sim.txt") <(grep '^step' "$out/qemu.txt")
echo "QEMU output matches the desktop simulator."

echo "== STM32F411 firmware"
(cd stm32f4 && cargo clippy --locked --release -- -D warnings && cargo build --locked --release)
echo "All embedded checks passed."
