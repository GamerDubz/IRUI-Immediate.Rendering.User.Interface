# IRUI examples

Run the commands below from the repository root. Start with
`cargo run --locked --example quickstart` for a counter window or
`cargo run --locked --example counter` to write `target/counter.ppm`
headlessly.

## Studio

Run `cargo run --locked --example studio` to explore a 10,000-service table,
sortable headers, resizable panes, row context menus and an inspector.
Add `-- --headless` to check sorting, the row menu and the idle skip gate.
Add `-- --screenshots` to render `target/studio-dark.ppm` and
`target/studio-light.ppm` with shaped text.

## To-do app

Run `cargo run --locked --example todo` to add tasks, reorder them, filter the
list and switch themes. The app saves each change to a Markdown task list
on a background thread. Open a given task list in one instance at a time.

## Desktop panels

Run the [two-pane layout demo](panels.rs) with
`cargo run --locked --features window --example panels -- --layout panels.layout`.
Drag the divider, choose which panels are open, and click **Save layout**.
Reopen with the same file to restore the layout.
Click **Reload layout** to apply edits to the file. An invalid or unreadable
file leaves the current layout intact. To validate the file without opening a
window, run `cargo run --locked --example panels -- --check-layout panels.layout`.

## Widgets and themes

`cargo run --locked --example widgets` opens the gallery. Add `-- --screenshots` to render both themes to PPM. See [docs/WIDGETS.md](../docs/WIDGETS.md) for each widget's status.

## Component workbench

Run `cargo run --locked --features window,clipboard --example gallery` for a
native preview with **Copy Rust snippets**. If the clipboard is unavailable,
copy the snippets from the [example source](gallery.rs). For a headless
preview, run `cargo run --locked --no-default-features --example gallery` to write `target/gallery.ppm`.
Add `accesskit-winit` to the windowed features to try native assistive technology.

The workbench previews a 100,000-row list that builds four editors at a time.
Try **Wide**, **Narrow**, and **Large text**. Edit a row and swap row pairs to
see the edit and keyboard focus follow the row. Wheel over the list or focus
a row and press Page Up/Down. **Reset scenario** restores the starting state.

**Move marker** runs a spring. **Reduce motion** makes it snap to the same
position. The **Last interaction** panel reports focus, CPU frame time,
layout cache hits, and repaint area after input or a window resize.
See the [virtual list guide](../GUIDE.md#5-widgets--virtual-lists--examplesdashboardrs).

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
