#!/usr/bin/env bash
# Opt-in CLI build-cache comparison. No compiler or target changes to the checkout.
set -euo pipefail

repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
revision=$(git -C "$repo" rev-parse HEAD)
command -v cargo forge rustc >/dev/null
work=$(mktemp -d "${TMPDIR:-/tmp}/irui-forge.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT

export FORGE_STORE="$work/store" FORGE_SCHEDULER=0 FORGE_NATIVE_CACHE=0 CARGO_INCREMENTAL=0
export RUSTC="$(command -v rustc)" RUSTDOC="$(command -v rustdoc)"
echo "IRUI $revision"
cargo --version
rustc --version
forge --forge-version

# Fetches are intentionally outside the timed work. Both copies use the same
# downloaded sources but isolated output paths. No existing build is removed.
mkdir "$work/first" "$work/second"
git -C "$repo" archive "$revision" | tar -xf - -C "$work/first"
cp -a "$work/first/." "$work/second"
printf '%s\n' '[{"key":"Tab"},{"key":"Enter"}]' > "$work/trace.json"
flags=(build --release --locked --offline -j 2 -p irui --features mcp --bin irui)
builders=(cargo forge)
if [[ ${IRUI_FORGE_FIRST:-0} == 1 ]]; then builders=(forge cargo); fi
leaf=src/bin/irui/cli.rs
cp "$work/first/$leaf" "$work/cli-original"
export TIMEFORMAT='%3R s wall'

for builder in "${builders[@]}"; do
    command=("$builder" "${flags[@]}")
    if [[ $builder == forge ]]; then command+=(--llvm); fi
    output="$work/$builder"
    cd "$work/first"
    printf '\n%s: cold\n' "$builder"
    time "${command[@]}" --target-dir "$output"
    "$output/release/irui" render "$work/$builder.ppm" > /dev/null
    "$output/release/irui" replay "$work/trace.json" "$work/$builder-replay.ppm" > "$work/$builder.json"

    sed 's/Print the IRUI version/Print the benchmark IRUI version/' "$work/cli-original" > "$leaf"
    printf '%s: one-file edit\n' "$builder"
    time "${command[@]}" --target-dir "$output"
    "$output/release/irui" --help | grep -F 'Print the benchmark IRUI version' > /dev/null
    cp "$work/cli-original" "$leaf"

    cd "$work/second"
    printf '%s: unchanged second checkout, fresh target\n' "$builder"
    time "${command[@]}" --target-dir "$output-second"
    "$output-second/release/irui" --help | grep -F 'Print the IRUI version' > /dev/null
    "$output-second/release/irui" render "$work/$builder-second.ppm" > /dev/null
    cmp "$work/$builder.ppm" "$work/$builder-second.ppm"
done

cmp "$work/cargo.ppm" "$work/forge.ppm"
cmp "$work/cargo-replay.ppm" "$work/forge-replay.ppm"
cmp "$work/cargo.json" "$work/forge.json"
echo 'Render, replay, and replay accessibility output matched.'
