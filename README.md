# IRUI

[![Rust checks](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/actions/workflows/check.yml/badge.svg)](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/actions/workflows/check.yml)
[![crates.io](https://img.shields.io/crates/v/irui.svg)](https://crates.io/crates/irui)
[![docs.rs](https://docs.rs/irui/badge.svg)](https://docs.rs/irui)
[![MSRV 1.96](https://img.shields.io/badge/MSRV-1.96-orange.svg)](#minimum-supported-rust-version)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

IRUI (Immediate Rendering User Interface) is an immediate-mode UI library for
Rust that does no work when nothing changes. You write a plain `view`
function; IRUI hashes the tree it builds, skips layout and paint for
unchanged subtrees, and repaints only the damaged rectangles. The same scene
renders through a GPU renderer, a software rasterizer or a terminal.

- **Idle is free.** The host sleeps until input, a signal write or a timer
  wakes it. An unchanged frame does no layout and no drawing.
- **Small, dependency-free core.** `irui-core` has no dependencies and no
  `unsafe`, and builds for `wasm32-unknown-unknown` and bare-metal
  `thumbv7em-none-eabi`. Windows, GPUs, text shaping and accessibility are
  opt-in features.
- **Runs on microcontrollers.** The bare-metal backend renders without a
  framebuffer and sends only changed pixels to the display. The
  [embedded demo](embedded/README.md) runs a touch-and-button thermostat on an
  STM32F411 with a 240x320 ST7789 panel in 66 KB of flash and about 33 KB of
  RAM.
- **One scene, many targets.** GPU (wgpu, Vello), software, terminal and
  bare-metal backends draw the same batched scene. A web target projects it
  to the DOM, and Win32, AppKit, GTK and UIKit hosts map it onto native
  controls.
- **Testable without a screen.** Drive clicks and keys headlessly, query
  the accessibility tree and compare rendered pixels in ordinary unit tests.

## Quickstart

Install Rust 1.96 or newer, then add [IRUI on crates.io](https://crates.io/crates/irui)
to a Cargo project.

```sh
cargo new irui-counter
cd irui-counter
cargo add irui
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
                ui.add(Button::new("-").on_press(Msg::Dec));
                ui.add(Button::new("+").on_press(Msg::Inc));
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

Views can also react without messages. `if ui.button("+") { m.count += 1 }`
handles a click inline, and keeping state in a `Signal<i32>` that the view
reads with `.get()` marks dependent frames dirty when the signal changes
(an equal-value `set` is a no-op). The [guide](GUIDE.md) covers all three
styles.

## Coming from egui or Iced?

You can keep the app shape you already know. Both of these compile against IRUI:

```rust,ignore
// egui style: one `ui` method, widgets answer inline.
impl ImmediateApp for MyApp {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
        ui.heading("Hello");
        ui.add(Slider::new(&mut self.age, 0..=120).text("age"));
        if ui.add(Button::new("Increment")).clicked() { self.age += 1; }
    }
}
// irui::run::<Immediate<MyApp>>(MyApp::default(), "My app", Size::new(320.0, 240.0))

// Iced style: state, messages, update and view as plain functions.
fn view(value: &i64, ui: &mut Ui<'_, Message>) {
    ui.add(button("+").on_press(Message::Increment));
    ui.add(text(value).size(50.0));
}
// irui::application(i64::default, update, view).run()
```

The [egui guide](docs/migrating/from-egui.md) and [Iced guide](docs/migrating/from-iced.md)
put complete apps side by side and map every common call.
[`examples/from_egui.rs`](examples/from_egui.rs) and
[`examples/from_iced.rs`](examples/from_iced.rs) are the ports.

## Cargo features

The default build has no optional dependencies. Commonly used features:

| Feature | Adds |
| --- | --- |
| `window` | Native windows (winit) and the wgpu GPU renderer |
| `shaped-text` | Unicode shaping and glyph rasterization from system fonts (cosmic-text) |
| `softbuffer` | A CPU-rendered window for machines without a usable GPU |
| `accesskit`, `accesskit-winit` | Accessibility tree conversion and live platform accessibility |
| `clipboard`, `file-dialog` | OS clipboard and native file dialogs |
| `tui` | A terminal runner over the same scene |
| `svg-icons`, `png-output` | Small rasterized SVG icons; PNG screenshots for the CLI |
| `mcp` | The `irui` CLI and its read-only [MCP server](docs/cli.md) |

The [manifest](Cargo.toml) documents the remaining backends: alternative
layout (`taffy-layout`, `kasuari-layout`), text (`parley-text`) and rendering
(`vello`, `vello-cpu`, `tiny-skia`) engines, and input (`ui-events`).

## Examples and extensions

Clone the repository to run the bundled headless counter. It writes
`target/counter.ppm`.

```sh
git clone https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface.git irui
cd irui
cargo run --locked --example counter
```

- [Guide](GUIDE.md) for state, signals, virtual lists and custom widgets.
- [Examples](examples) for headless, windowed, terminal and editor demos.
- [Testing](TESTING.md) for input simulation and GPU smoke runs.

Run the [two-pane layout demo](examples/panels.rs) with
`cargo run --locked --features window --example panels -- --layout panels.layout`.
Drag the divider, choose which panels are open, and click **Save layout**.
Reopen with the same file to restore the layout.
Click **Reload layout** to apply edits to the file. An invalid or unreadable
file leaves the current layout intact. To validate the file without opening a
window, run `cargo run --locked --example panels -- --check-layout panels.layout`.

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

## Read-only data grid

Run `cargo run --locked --features window,clipboard --example data_grid` to
explore 100,000 synthetic inventory records. Click headers to sort, drag the
width sliders or use the width buttons to resize columns. Use Tab and Enter to
operate the width buttons, select a cell, or page through the grid.
**Copy row as TSV** copies the selected record in column order.
The example keeps selection by record ID across sorts and builds only 10 rows
at a time. For a headless preview, omit the features to write
`target/data-grid.ppm`.

## Platform and text behavior

The `window` feature enables native windows. Enable `window,shaped-text`
for Unicode glyph masks from system fonts. The GPU atlas has a fixed
budget and can fall back to bitmap glyphs. Full text-run shaping and
color emoji are outside the current glyph interface.

An `App` owns one window's scene. Multiple windows are coordinated by
the host. Windowed coordinates currently use physical pixels.

## Minimum supported Rust version

IRUI builds on Rust 1.96 and newer, with every Cargo feature enabled. CI
checks the whole workspace on 1.96 so the floor stays accurate. Raising it
is a minor-version change and is noted in the [changelog](CHANGELOG.md).
The `parley-text` feature's dependencies set this floor today.

## Stability

IRUI is pre-1.0. Patch releases (0.x.y) never break your build; minor
releases (0.x.0) may, and the changelog says how to upgrade. Every crate in
the workspace shares one version. [Stability and versioning](docs/STABILITY.md)
lists what counts as public API and how CI checks each release with
cargo-semver-checks.

## Documentation

- [Guide](GUIDE.md): state, signals, virtual lists and custom widgets
- [Switching to IRUI](docs/migrating/README.md): guides for egui, Iced and other frameworks' users
- [Architecture](ARCHITECTURE.md) and [design records](docs/adr): why IRUI works the way it does
- [Testing](TESTING.md): headless input, pixel checks and GPU smoke runs
- [Stability and versioning](docs/STABILITY.md): semver policy and what counts as public API
- [CLI and MCP server](docs/cli.md): render, inspect and replay from the command line
- [Prior art](PROJECT_INDEX.md): the projects that informed IRUI's design
- [Comparison benchmarks](https://github.com/QromaDigital/IRUI-compare-bench): IRUI against egui, Iced, Slint, GPUI and Fastframe

## Contributing

See [Contributing](CONTRIBUTING.md) for local checks and the release process,
and [Discussions](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/discussions)
for questions.

## License

IRUI is available under either the [MIT License](LICENSE-MIT) or the
[Apache License 2.0](LICENSE-APACHE), at your option.
