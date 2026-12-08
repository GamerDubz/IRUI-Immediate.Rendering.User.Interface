# IRUI (Immediate Rendering User Interface)

An immediate-mode Rust UI that sleeps when nothing changes and renders a
shared scene on CPU or GPU. The core has no external dependencies.

See the [architecture](ARCHITECTURE.md) for design decisions and the
[project index](PROJECT_INDEX.md) for design references.

See [Contributing](CONTRIBUTING.md) for development and review, and
[Discussions](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/discussions) for questions.
IRUI is available under either the MIT License or Apache License 2.0.
See [LICENSE](LICENSE) for both texts.

## Quickstart

From an IRUI checkout, run the headless counter demo:

```sh
cargo run --example counter
```

The demo writes `target/counter.ppm`. To use the library from a separate
Cargo project, add the checkout as a path dependency and adjust the path
to match your directory layout:

```toml
[dependencies]
irui = { path = "../IRUI-ImmediateRenderingUserInterface" }
```

Save the following as `src/main.rs` in your project, then run `cargo run`
from its root. It writes `frame.ppm` in that directory.

```rust
use irui::*;

struct Counter { count: i32 }
#[derive(Clone)]
enum Msg { Inc, Dec }
struct CounterApp;

impl Program for CounterApp {
    type Model = Counter;
    type Msg = Msg;
    fn update(m: &mut Counter, msg: Msg) {
        match msg { Msg::Inc => m.count += 1, Msg::Dec => m.count -= 1 }
    }
    fn view(m: &mut Counter, ui: &mut Ui<'_, Msg>) {
        ui.column(Style::default().padding_all(16.0).gap(8.0).grow(1.0), |ui| {
            ui.label(&format!("count: {}", m.count));
            ui.row(Style::default().gap(8.0), |ui| {
                ui.button_msg("-", Msg::Dec);
                ui.button_msg("+", Msg::Inc);
            });
        });
    }
}

fn main() {
    let mut app = App::<CounterApp>::new(Counter { count: 0 }, Size::new(400.0, 300.0));
    app.frame(&FrameInput::default());
    app.write_ppm("frame.ppm").unwrap(); // no window/GPU needed to run
}
```

Or with egui-style direct responses (no Msg): `if ui.button("+") { m.count += 1 }`.
And with Slint-style reactivity: keep state in a `Signal<i32>`, read it with
`.get()` in the view — `signal.set(2)` marks dependent frames dirty
automatically (equal-value `set` is a no-op).

Optional `svg-icons` supports small bundled SVG icons via
[`SvgIcon`](src/svg.rs). Rasterize once and keep the icon in your app model.

## CLI and agent tooling

Build the optional CLI with `cargo build --release --features mcp --bin irui`.
Run `./target/release/irui --help` from the checkout (on Windows,
`.\target\release\irui.exe --help`). The `inspect --json` command returns
the built-in counter's viewport, text, and frame counters without writing
a file. Use `render preview.ppm` to export an image locally.

Run `irui replay trace.json new.ppm` to replay input on the built-in counter
and write a PPM image to a new path. The command prints a stable accessibility
snapshot as JSON. The trace is a JSON array of up to 256 events and 64 KiB,
such as `[{"key":"Tab"},{"key":"Enter"}]`. Supported keys are `Tab`,
`BackTab`, `Enter`, and `Space`. A pointer event uses `{"click":[x,y]}`
with coordinates inside the 400 × 300 viewport.

Build with `--features png-output` instead of `mcp` to also enable PNG.
Pass a `.png` output path to either `render` or `replay`; PPM remains the default.

For MCP, point your client's stdio command at the built `irui` executable
and pass `["mcp"]` as its arguments. Run a read-only inspection using the tools listed by the server.

To verify the MCP connection without a client, replay a read-only session
from the repository root (Bash or another POSIX shell):

```sh
./target/release/irui mcp <<'JSONL'
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"irui-smoke","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"irui_inspect"}}
JSONL
```

Expect three JSON responses: the negotiated protocol version, four read-only
tools, and the built-in counter's 400 × 300 viewport with `count: 0`. No file is
created. This smoke test inspects the demo, not another running IRUI app.

For projects upgrading from Fusion UI, see the [migration notes](CHANGELOG.md#branding-and-migration).

## Performance

[PERF.md](PERF.md) records the workloads, measurements and comparison limits.

## Component workbench

Run `cargo run --locked --features window,clipboard --example gallery` for a
native preview with **Copy Rust snippets**. If the clipboard is unavailable,
copy the snippets from the [example source](examples/gallery.rs). For a headless
preview, run `cargo run --locked --example gallery` to write `target/gallery.ppm`.
Add `accesskit-winit` to the windowed features to try native assistive technology.

The workbench previews a 100,000-row list that builds four editors at a time.
Try **Wide**, **Narrow**, and **Large text**. Edit a row and swap row pairs to
see the edit and keyboard focus follow the row. Wheel over the list or focus
a row and press Page Up/Down. **Reset scenario** restores the starting state.

**Move marker** runs a spring. **Reduce motion** makes it snap to the same
position. The **Last interaction** panel reports focus, CPU frame time,
layout cache hits, and repaint area after input or a window resize.
See the [virtual list guide](GUIDE.md#4-widgets--virtual-lists--examplesdashboardrs).
The gallery takes inspiration from [Fastframe](https://fastframe.dev/components/)
without pulling egui into IRUI. The standalone [Fastframe comparison](compare-bench/fastframe-list/)
measures fixed-viewport updates without adding a core dependency.

## Read-only data grid

Run `cargo run --locked --features window,clipboard --example data_grid` to
explore 100,000 synthetic inventory records. Click headers to sort, drag the
width sliders or use the width buttons to resize columns. Use Tab and Enter to
operate the width buttons, select a cell, or page through the grid.
**Copy row as TSV** copies the selected record in column order.
The example keeps selection by record ID across sorts and builds only 10 rows
at a time. For a headless preview, omit the features to write
`target/data-grid.ppm`. Inspired by [RustGrid](https://github.com/yisier/rustgrid),
with no database or GPUI dependency.

## Examples and extensions

- [Guide](GUIDE.md) for state, signals, virtual lists and custom widgets.
- [Examples](examples) for headless, windowed, terminal and editor demos.
- [Contributing](CONTRIBUTING.md) for build and CI checks.
- [Testing](TESTING.md) for input simulation and GPU smoke runs.

Run the [two-pane layout demo](examples/panels.rs) with
`cargo run --locked --features window --example panels -- --layout panels.layout`.
Drag the divider, choose which panels are open, and click **Save layout**.
Reopen with the same file to restore the layout.
Click **Reload layout** to apply edits to the file. An invalid or unreadable
file leaves the current layout intact. To validate the file without opening a
window, run `cargo run --locked --example panels -- --check-layout panels.layout`.

## Platform and text behavior

The `window` feature enables native windows. Enable `window,shaped-text`
for Unicode glyph masks from system fonts. The GPU atlas has a fixed
budget and can fall back to bitmap glyphs. Full text-run shaping and
color emoji are outside the current glyph interface.

An `App` owns one window's scene. Multiple windows are coordinated by
the host. Windowed coordinates currently use physical pixels.
