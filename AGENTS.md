# IRUI

## First run

From the repository root, run a complete counter example without opening
a window, then build the CLI from the same checkout:

```sh
cargo run --locked --no-default-features --example counter
cargo build --locked --no-default-features --features mcp --bin irui
```

The example writes `target/counter.ppm` after checking that the count is 2.
To try the CLI's separate built-in counter, run this in a POSIX shell:

```sh
target/debug/irui inspect --json
trace=$(mktemp)
printf '%s\n' '[{"key":"Tab"},{"key":"Enter"}]' > "$trace"
target/debug/irui inspect --trace "$trace"
rm -f "$trace"
```

Look for `count: 0` before replay and `count: 1` afterward.
Use `target/debug/irui.exe` on Windows. The [CLI and MCP guide](docs/cli.md)
shows how to verify the MCP connection and attach to a running app; the
commands above only exercise the built-in demos.

## Before submitting

Run targeted tests for the changed crate and features. For a quick core
check, run `cargo test --locked -p irui-core`. See [Testing](TESTING.md) for
native and GPU smoke tests; don't report a headless check as a native pass.
