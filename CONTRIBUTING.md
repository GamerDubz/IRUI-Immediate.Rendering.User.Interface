# Developing IRUI

Fork the repository, make your changes on a branch, and open a pull request
against `main`. Include the behavior you changed and the checks you ran.
Check [open issues](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/issues)
for related work. Use [Discussions](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/discussions)
for questions or to discuss a larger change before implementing it.
The [IRUI Maintainers](https://github.com/orgs/QromaDigital/teams/irui-maintainers)
review contributions and merge pull requests after the required checks pass.
See the [Code of Conduct](CODE_OF_CONDUCT.md) for community expectations.

## Local checks

Run `cargo test --locked -p irui-core` for a quick check of the core. For
other changes, test the affected crate with the features you changed.

The full checks also need Python 3.11+, Clippy, rustfmt, and both cross-check
targets. On Windows, replace `stable` with `stable-x86_64-pc-windows-msvc`
in the install command.

```sh
rustup toolchain install stable --profile minimal --component clippy,rustfmt --target wasm32-unknown-unknown,thumbv7em-none-eabi
python scripts/check.py
```

For a machine-readable report, run `python scripts/check.py --json-report report.json`
with a new output path. The exit status and console output are unchanged.
The report records each command and its exit code, including which checks did
not run after a failure. It reports command results, not individual test cases:
a passing command can contain skipped tests. `gpu_required` records whether
`IRUI_REQUIRE_GPU` was set; `separate_gpu_job` records the scheduling option.
Neither field certifies that a GPU test ran.

GitHub also checks Linux feature combinations and runs the AppKit, GTK, and
Windows GPU suites. The GPU job requires an adapter for readback tests.
For all-feature checks on Linux, install the GTK4 development library
(`libgtk-4-dev` on Debian and Ubuntu).
[Testing](TESTING.md) covers headless tests and native smoke runs.
List in-tree path dependencies in the root manifest's `workspace.members`.
New workspace crates inherit the workspace license and include copies of
both root license files so Cargo ships both texts.

For a bug report, include a small reproduction, expected and actual
behavior, and enabled Cargo features. A headless screenshot from
`app.write_ppm` helps diagnose rendering defects.

Architectural decisions are recorded in [ADRs](docs/adr). Report
vulnerabilities using [the security policy](SECURITY.md).

## Optional: build cache across worktrees

[Kache](https://github.com/kunobi-ninja/kache) can reuse compiler output when a
second worktree starts with an empty Cargo target directory. It is optional
developer tooling, not an IRUI dependency, a CI setting, or an app speedup.

To compare on Linux, extract the verified [pinned release](https://github.com/kunobi-ninja/kache/releases/tag/v2.5.1).
Keep its matching `kache` and `kache-engine` together and put that directory
on `PATH`. Run this from a clean IRUI checkout, using the same Rust toolchain
throughout. Use a shell without any Kache remote settings. This example uses
a fresh local cache and does not run `kache init`.

```bash
(
set -e
kache_bin=$(command -v kache) || { echo 'Install Kache first.' >&2; exit 1; }
engine="$(dirname "$kache_bin")/kache-engine"
[[ -x "$engine" ]] || { echo 'Install the matching kache-engine beside kache.' >&2; exit 1; }
"$kache_bin" --version
bench=$(mktemp -d "$(dirname "$PWD")/irui-build-cache.XXXXXX")
git worktree add --detach "$bench/second" HEAD
cargo fetch --locked
export KACHE_CACHE_DIR="$bench/cache"
export KACHE_RUNTIME_DIR="$(mktemp -d)"
export KACHE_CONFIG="$bench/kache.toml" KACHE_HOST_CONFIG="$bench/kache.toml"
export KACHE_SOCKET_PATH="$KACHE_RUNTIME_DIR/daemon.sock"
export KACHE_LOCAL_ONLY=1
printf '[cache]
local_only = true
' > "$KACHE_CONFIG"
cleanup() {
  if [[ -S "$KACHE_SOCKET_PATH" ]]; then
    "$kache_bin" daemon stop || return
  fi
  rm -r -- "$KACHE_RUNTIME_DIR"
}
trap cleanup EXIT
printf '%s\n' '[{"key":"Tab"},{"key":"Enter"}]' > "$bench/trace.json"

build() (
  cd "$1" || exit
  export CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$bench/$3"
  export RUSTC_WRAPPER="$2" RUSTC_WORKSPACE_WRAPPER=
  time cargo build --offline --locked -j 4 --no-default-features --features mcp --bin irui || exit
  "$CARGO_TARGET_DIR/debug/irui" replay "$bench/trace.json" "$bench/$3.ppm" > "$bench/$3.json"
)
build "$bench/second" "" plain
build "$PWD" "$kache_bin" cold
"$kache_bin" stats --json > "$bench/cold-stats.json"
build "$bench/second" "$kache_bin" warm
"$kache_bin" stats --json > "$bench/warm-stats.json"
cmp "$bench/plain.json" "$bench/cold.json"
cmp "$bench/plain.json" "$bench/warm.json"
cmp "$bench/plain.ppm" "$bench/cold.ppm"
cmp "$bench/plain.ppm" "$bench/warm.ppm"
git worktree remove "$bench/second"
printf 'Results and cache: %s
' "$bench"
)
```

Repeat with a new benchmark directory each time and vary when you run plain
Cargo. Compare wall times only if `local_hits` increases from `cold-stats.json` to
`warm-stats.json`. Measure
the cache as well as the target directories; adding their sizes does not
tell you how many physical blocks are shared. Once you have recorded the
results, you can delete the printed benchmark directory.

On Linux x86-64 (AMD EPYC 9V74, four pinned CPUs, overlayfs, Rust 1.100.1,
Kache 2.5.1, IRUI `9b07923`), three runs gave median build times of **4.76 s**
plain, **5.04 s** with an empty cache, and **0.36 s** in the second worktree with
a seeded cache (13.3× versus plain). Kache reported 32 local hits in each
pair; the store held about 96 MiB. Replay JSON and pixels matched byte for
byte in the sampled runs. This is one headless CLI workload; it says nothing
about runtime, native window builds, other filesystems, or CI.

## Releases and crates

1. Update the workspace crate versions, their internal dependency requirements,
   `Cargo.lock`, and [the changelog](CHANGELOG.md) in a pull request.
2. After CI passes and the pull request is merged, create an annotated
   `vMAJOR.MINOR.PATCH` tag on the release commit and push that tag. The
   [Release workflow](.github/workflows/release.yml) checks the tag and builds
   the workspace packages before creating a GitHub release draft. Review the
   notes and assets, then publish the draft.
3. Publishing the GitHub release starts the
   [crates.io workflow](.github/workflows/publish.yml) automatically.
   The workflow verifies the published tag and uses
   [Trusted Publishing](https://crates.io/docs/trusted-publishing) to upload
   the workspace crates through the tag-restricted `crates-io` environment.
   To retry a failed upload, run
   `gh workflow run publish.yml --ref vMAJOR.MINOR.PATCH`. The retry skips
   crate versions that are already on crates.io.

For a brand-new workspace crate, a registry owner uploads its first version
with a local crates.io token, then registers this repository's `publish.yml`
workflow and the `crates-io` environment as its Trusted Publisher.

The registry archives resolve dependencies from crates.io. The source
checkout applies the pins in [Native dependency pins](docs/dependency-triage.md).
