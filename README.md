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
  wakes it. An unchanged frame does no layout and no drawing. CI checks this
  on a real window ([numbers below](#performance)).
- **Small, dependency-free core.** `irui-core` has no dependencies and no
  `unsafe`, and builds for `wasm32-unknown-unknown` and bare-metal
  `thumbv7em-none-eabi`. The `irui` crate adds a real window, a GPU
  renderer, HiDPI scaling and platform accessibility by default; turn them
  off with `default-features = false`.
- **Runs on microcontrollers.** The bare-metal backend renders without a
  framebuffer and sends only changed pixels to the display. The
  [embedded demo](embedded/README.md) runs a touch-and-button thermostat on an
  STM32F411 with a 240x320 ST7789 panel in 66 KB of flash and about 33 KB of
  RAM.
- **One scene, many targets.** GPU (wgpu, Vello), software, terminal and
  bare-metal backends draw the same batched scene. A web target projects it
  to the DOM, and a native Win32 host maps it onto real Windows controls
  (AppKit, GTK and UIKit hosts are experimental).
- **Testable without a screen.** Drive clicks and keys headlessly, query
  the accessibility tree and compare rendered pixels in ordinary unit tests.
- **Drivable by AI agents.** Run any app with `IRUI_AUTOMATION=1` and the
  `irui mcp --attach` server lets an agent click, type, read the
  accessibility tree and take screenshots ([how](docs/cli.md#drive-a-running-app)).

## See it

![Tasks demo: adding a task, ticking one off, dragging to reorder, filtering and switching to the light theme](docs/images/todo-demo.gif)

[`examples/todo.rs`](examples/todo.rs) is a complete to-do app in about 340
lines of app code. It saves to a Markdown task list on a background thread
after every change (a `Task` from `update`), reorders by drag and drop, filters
with tabs, asks before clearing finished tasks, and follows the light or dark
theme. Run it with `cargo run --example todo`. Open a plain Markdown task
list in one instance at a time.

| Dark | Light |
| --- | --- |
| ![Tasks app in the dark theme](docs/images/todo-dark.png) | ![Tasks app in the light theme](docs/images/todo-light.png) |

Every widget, with its status, is in the [widget gallery](docs/WIDGETS.md).

## Quickstart

**From crates.io (v0.1.1):** follow the [v0.1.1 quickstart](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/blob/v0.1.1/README.md#quickstart)
to render a counter to `frame.ppm` without opening a window.

**From this repository (`main`):** install Rust 1.96 or newer, clone this
repository, and run from its root:

```sh
cargo run --locked --example quickstart
```

The window opens with a button; each click updates the label. The two
windowed snippets below use APIs from `main`, not the published v0.1.1 API.
To try the first snippet verbatim, save it as `examples/my_counter.rs`
in the checkout and run `cargo run --locked --example my_counter`.

```rust
use irui::*;

struct Counter { count: i32 }

impl ImmediateApp for Counter {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
        ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
            ui.label(&format!("Clicked {} times", self.count));
            if ui.button("Click me") { self.count += 1; }
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    run::<Immediate<Counter>>(Counter { count: 0 }, "Counter", Size::new(320.0, 160.0))
}
```

The window follows the display's scale factor, so it is the same apparent
size and its text stays sharp on a HiDPI monitor. Screen readers see the
label and the button through [AccessKit](https://accesskit.dev). To run the
same view without a window, for a test or a screenshot, see
[Testing](TESTING.md).

Replace the contents of `examples/my_counter.rs` with this version to try
the Elm style, which keeps state changes in one `update` function:

```rust
use irui::*;

#[derive(Clone)]
enum Msg { Inc, Dec }
struct CounterApp;

impl Program for CounterApp {
    type Model = i32;
    type Msg = Msg;
    fn update(count: &mut i32, msg: Msg) -> Task<Msg> {
        match msg { Msg::Inc => *count += 1, Msg::Dec => *count -= 1 }
        Task::none()
    }
    fn view(count: &mut i32, ui: &mut Ui<'_, Msg>) {
        ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
            ui.label(&format!("count: {count}"));
            ui.row(Style::default().gap(8.0), |ui| {
                ui.add(Button::new("-").on_press(Msg::Dec));
                ui.add(Button::new("+").on_press(Msg::Inc));
            });
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    run::<CounterApp>(0, "Counter", Size::new(320.0, 160.0))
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

The default features are `window` and `accesskit-winit`. For a headless,
terminal or embedded build without them, depend on
`irui = { version = "0.1", default-features = false }` and add back what you
need. Commonly used features:

| Feature | Adds |
| --- | --- |
| `window` (default) | Native windows (winit), the wgpu GPU renderer and HiDPI scaling |
| `shaped-text` | Unicode shaping and glyph rasterization from system fonts (cosmic-text) |
| `softbuffer` | A CPU-rendered window for machines without a usable GPU |
| `accesskit`, `accesskit-winit` (default) | Accessibility tree conversion and live platform accessibility |
| `clipboard`, `file-dialog` | OS clipboard and native file dialogs |
| `win32` | [Native Windows controls](#native-windows-controls) via `irui::run_native` |
| `tui` | A terminal runner over the same scene |
| `svg-icons`, `png-output` | Small rasterized SVG icons; PNG screenshots for the CLI |
| `automation` | A loopback endpoint (`IRUI_AUTOMATION=1`) that tests and AI agents use to drive a running app |
| `mcp` | The `irui` CLI and its [MCP server](docs/cli.md), which can attach to any app built with `automation` |
| `persist` | Save app state as JSON in the platform config folder ([app kit](docs/APP_KIT.md)) |

The [manifest](Cargo.toml) documents the remaining backends: alternative
layout (`taffy-layout`, `kasuari-layout`), text (`parley-text`) and rendering
(`vello`, `vello-cpu`, `tiny-skia`) engines, and input (`ui-events`).

## Examples and extensions

Clone the repository to run the quickstart, or the headless counter, which
writes `target/counter.ppm` without opening a window.

```sh
git clone https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface.git irui
cd irui
cargo run --locked --example quickstart
cargo run --locked --example counter
```

- [Guide](GUIDE.md) for state, signals, virtual lists and custom widgets.
- [Examples](examples) for headless, windowed, terminal and editor demos.
- [Testing](TESTING.md) for input simulation, snapshot tests and GPU smoke runs.
- [App kit](docs/APP_KIT.md) for undo/redo, toasts, a command palette, a tree
  view, translations and saved state.

Run the [two-pane layout demo](examples/panels.rs) with
`cargo run --locked --features window --example panels -- --layout panels.layout`.
Drag the divider, choose which panels are open, and click **Save layout**.
Reopen with the same file to restore the layout.
Click **Reload layout** to apply edits to the file. An invalid or unreadable
file leaves the current layout intact. To validate the file without opening a
window, run `cargo run --locked --example panels -- --check-layout panels.layout`.

## Widgets and themes

`cargo run --locked --example widgets` renders every widget in the light and
dark themes. See [docs/WIDGETS.md](docs/WIDGETS.md) for each widget's status.

## CPU raster images and RAW previews

For already-decoded images, use `irui::render::CpuRenderer::blit_rgba8` to
composite tightly packed RGBA8 pixels into a CPU framebuffer. It validates
the source and clips writes to the image's visible bounds without an extra
allocation. This is a CPU drawing API, not a change to `ui.image(path, …)`
or GPU textures.

The [standalone RAW preview example](examples/raw-preview) uses FlashRaw
outside IRUI's workspace and default dependencies. By default it exports
the camera's embedded preview to PPM without demosaicing the RAW image.
Pass `--full` to explicitly decode the sensor image instead:

```sh
cargo run --locked --release --manifest-path examples/raw-preview/Cargo.toml -- photo.DNG preview.ppm
cargo run --locked --release --manifest-path examples/raw-preview/Cargo.toml -- photo.DNG full.ppm --full
```

## Component workbench

Run `cargo run --locked --features window,clipboard --example gallery` for a
native preview with **Copy Rust snippets**. If the clipboard is unavailable,
copy the snippets from the [example source](examples/gallery.rs). For a headless
preview, run `cargo run --locked --no-default-features --example gallery` to write `target/gallery.ppm`.
Add `accesskit-winit` to the windowed features to try native assistive technology.

The workbench previews a 100,000-row list that builds four editors at a time.
Try **Wide**, **Narrow**, and **Large text**. Edit a row and swap row pairs to
see the edit and keyboard focus follow the row. Wheel over the list or focus
a row and press Page Up/Down. **Reset scenario** restores the starting state.

**Move marker** runs a spring. **Reduce motion** makes it snap to the same
position. The **Last interaction** panel reports focus, CPU frame time,
layout cache hits, and repaint area after input or a window resize.
See the [virtual list guide](GUIDE.md#5-widgets--virtual-lists--examplesdashboardrs).

## Read-only data grid

Run `cargo run --locked --features window,clipboard --example data_grid` to
explore 100,000 synthetic inventory records. Activate a header to sort by one
column. Shift+click or Shift+Enter adds a sort key or reverses it in place.
Use the sliders or width buttons to resize columns. Use Tab and Enter to
operate the width buttons, select a cell, or page through the grid.
**Copy row as TSV** copies the selected record in column order.
The example keeps selection by record ID across sorts and builds only 10 rows
at a time. For a headless preview, run it with `--no-default-features` to write
`target/data-grid.ppm`.

## Performance

The same 60-row program in IRUI, egui and Iced, measured on a 4-core cloud
Xeon with Linux and no GPU (Xvfb), Rust 1.97, 2026-12-09. Harnesses, method
and raw numbers are in
[IRUI-compare-bench](https://github.com/QromaDigital/IRUI-compare-bench).

**CPU use of a real 900 × 700 window** (percent of one core, median of 3 runs):

| | IRUI | egui (eframe) | Iced |
| --- | ---: | ---: | ---: |
| Idle, 10 s untouched | 0.00% | 0.00% | 0.00% |
| Pointer moving over empty space, 60 Hz | 0.5% | 151%¹ | 0.7% |

All three sleep when idle, so IRUI's advantage is not idle CPU itself. It
shows up when input arrives that changes nothing: IRUI rebuilds the view,
finds it identical and skips layout and paint.
¹ egui repaints the window on every input event; with no GPU here, Mesa's
software OpenGL does that work on the CPU, so egui's figure on a GPU machine
would be much lower.

**Time per frame when one label changes** (headless, µs, median of 3 runs):

| What one frame does | µs |
| --- | ---: |
| IRUI: view, layout, diff, paint of the changed label | 38 |
| IRUI: same, whole window repainted on the CPU | 437 |
| IRUI: woken with nothing changed | 13 |
| egui: layout, shapes and tessellation, no rasterization | 175 |
| Iced: diff, layout, draw and whole-window tiny-skia paint | 38,120 |

The rows do different work. Compare IRUI's whole-window repaint with Iced,
and IRUI's damage-tracked frame with egui. We have not profiled why Iced's
whole-frame time is this high in the harness.

## Native Windows controls

On Windows, the `win32` feature runs the same app on real Win32 controls
instead of a GPU-drawn window: `irui::run_native` takes the same arguments
as `irui::run`. Buttons, checkboxes, text fields, sliders, progress bars and
labels become native controls, so the app gets the system font and keyboard
behavior, and screen readers reach it through UI Automation. The window is
per-monitor DPI aware and sleeps until input or a wakeup.

```sh
cargo run --features win32 --example win32_native
```

Custom widgets and drawn-only styling have no native counterpart and are
not shown; use `irui::run` when the app needs them. The AppKit, GTK and
UIKit hosts in `irui-backend-os` project the tree but have no event loop yet.

## Platform and text behavior

The `window` feature enables native windows. Enable `window,shaped-text`
for Unicode glyph masks from system fonts. The GPU atlas has a fixed
budget and can fall back to bitmap glyphs. Full text-run shaping and
color emoji are outside the current glyph interface.

An `App` owns one window's scene. Multiple windows are coordinated by
the host. Layout, input and the accessibility tree use logical pixels; the
window draws at the display's physical resolution and follows scale-factor
changes as it moves between monitors. `App::set_scale_factor` does the same
for custom hosts.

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
- [CLI and MCP server](docs/cli.md): render, inspect and replay from the command line, or let an agent click, type, read the accessibility tree and screenshot a running app
- [Prior art](PROJECT_INDEX.md): the projects that informed IRUI's design
- [Comparison benchmarks](https://github.com/QromaDigital/IRUI-compare-bench): IRUI against egui, Iced, Slint, GPUI and Fastframe

## Contributing

See [Contributing](CONTRIBUTING.md) for local checks and the release process,
and [Discussions](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/discussions)
for questions.

## License

IRUI is available under either the [MIT License](LICENSE-MIT) or the
[Apache License 2.0](LICENSE-APACHE), at your option.
