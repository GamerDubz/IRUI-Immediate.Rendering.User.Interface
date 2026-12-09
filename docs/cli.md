# CLI and MCP server

The optional `mcp` feature builds the `irui` command-line tool, which
renders, inspects and replays input against a built-in counter app, and
serves the same read-only inspection over the Model Context Protocol.

Install the CLI and MCP server from crates.io.

```sh
cargo install irui --features mcp
irui --help
```

`irui inspect --json` returns the built-in counter's viewport, text, and
frame counters without writing a file. Use `irui render preview.ppm` to
export an image locally. To build from source, run
`cargo build --locked --release --features mcp --bin irui` in a checkout.

Run `irui replay trace.json new.ppm` to replay input on the built-in counter
and write a PPM image to a new path. The command prints a stable accessibility
snapshot as JSON. Use `irui inspect --trace trace.json` for the same JSON
without rendering pixels or writing an image. The trace is a JSON array of up to 256 events and 64 KiB,
such as `[{"key":"Tab"},{"key":"Enter"}]`. Supported keys are `Tab`,
`BackTab`, `Enter`, and `Space`. A pointer event uses `{"click":[x,y]}`
with coordinates inside the 400 × 300 viewport.

Use `cargo install irui --features png-output` to enable PNG.
Pass a `.png` output path to either `render` or `replay`; PPM remains the default.

For MCP, point your client's stdio command at the built `irui` executable
and pass `["mcp"]` as its arguments. Run a read-only inspection using the tools listed by the server.

To verify the MCP connection without a client, run this read-only session
with the installed CLI in Bash or another POSIX shell.

```sh
irui mcp <<'JSONL'
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"irui-smoke","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"irui_inspect"}}
JSONL
```

Expect three JSON responses: the negotiated protocol version, five read-only
tools, and the built-in counter's 400 × 300 viewport with `count: 0`. No file is
created. This smoke test inspects the demo, not another running IRUI app.

Use the `irui_replay` tool to replay inline events instead of creating a trace
file. For example, call it with `{"events":[{"key":"Tab"},{"key":"Enter"}]}`.
It returns the same accessibility snapshot as `irui inspect --trace`. Each call
starts a fresh built-in counter, never reads or writes files, and never sends
input to the host. Invalid events report their position so clients can fix the
trace.
