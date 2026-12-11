# IRUI Ergonomics, Real-App Building Blocks, and Project CLI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver zero-boilerplate Rust app builders, `AsRef<str>` text ergonomics, richer `Response` + context menus, auto-state 2D `ScrollArea`, desktop layout panels (`TopBottomPanel`, `SidePanel`, `CentralPanel`, `SplitPane`), a virtualized sortable/resizable `Table`, and a project-ready `irui` CLI (`new`, `doctor`, live `--attach` `inspect`/`tree`/`screenshot`) without adding dependencies or touching `irui-core`.

**Architecture:** All UI ergonomics, persistent widget state, layout panels, and the virtualized table live in `crates/irui-frontends`, layered over existing `WidgetState`, `floating`, `scroll_area`, and `virtual_scroll` with zero-basis (`flex: 1 1 0%`) container bounding so `irui-core` stays untouched. The `irui` facade crate adds unified builders in `src/application.rs`, prelude exports, and modular CLI subcommands in `src/bin/irui/`.

**Tech Stack:** Rust 1.96+ (edition 2021), `irui-core` (untouched), `irui-frontends`, `irui`, `serde_json` + `png` (already gated under `mcp` feature), `TestHarness` headless tests.

**Spec:** [2026-12-11-rust-ergonomics-and-use-cases-design.md](../specs/2026-12-11-rust-ergonomics-and-use-cases-design.md)

## Global Constraints

- `crates/irui-core` must remain unchanged (zero dependencies, zero `unsafe`, `no_std`-compatible).
- MSRV is Rust 1.96 (`Cargo.toml` workspace setting); no new external crate dependencies added.
- `#![warn(missing_docs)]` must pass with zero warnings across all crates and feature combinations.
- Zero-idle sleep and structural-hash skip gate must remain intact (unchanged frames skip layout/paint).
- All existing `0.2.0` public APIs (`irui::run`, `ui.scroll_area`, `ui.button -> bool`, `Response: Copy + PartialEq + Eq + BitOr`, existing `irui` CLI commands/flags) must stay backwards-compatible.
- `run_tui` on app builders returns `Result<(), Box<dyn std::error::Error>>` to match `irui::run` and `irui::run_tui`.

## Review Focus

1. **Nested panels with `ScrollArea`/`Table` overflowing `TopBottomPanel::bottom`:** Verify a shell with top bar + resizable left sidebar + central `ScrollArea`/`Table` + bottom bar keeps all bars inside the viewport on frame 1 and lets `ScrollArea`/`Table` actually scroll (`viewport_size < content_size`).
2. **Right-click context menu persistence & dismissal:** Verify right-clicking a widget or `Table` row opens the menu at the pointer, survives subsequent pointer-move frames without caller state, and closes on clicking a `menu_item`, pressing `Escape`, or clicking outside.
3. **Zero-row / single-row `Table` and tiny viewport edge cases:** Verify `Table` with 0 rows, 1 row, or viewport smaller than header height never panics or produces NaN scrollbar/column math.
4. **Skip-gate invariance under new builders and widgets:** Verify `irui::app`, `irui::application(...).theme(...)`, panels, auto-state `ScrollArea`, and `Table` report `skipped == true` when woken with an empty `FrameInput` after settling.
5. **`irui new` path safety & offline patch resolution:** Verify `irui new` rejects invalid package names (`../evil`, `foo/bar`, `123bad`), refuses non-empty target directories, and resolves relative `[patch.crates-io]` paths when `--irui-path` is given so `cargo check` succeeds on generated projects.

---

## File Map

- `src/application.rs` — `ImmediateApplication`, `irui::app`, `irui::immediate`, upgraded `Application` (`.theme`, `.theme_fn`, `.subscription`, `.run_tui`, `.run_native`).
- `src/lib.rs`, `src/prelude.rs` — re-exports for builders, `ScrollArea`, `panels`, `table`.
- `crates/irui-frontends/src/ui.rs` — `impl AsRef<str>` text methods, `prev_focus` tracking, `Ui::fill_row`/`fill_column`/`hover_last`/`rect_of`, `ScrollController` fraction helpers, `TestHarness::right_click_at`/`right_click_text`.
- `crates/irui-frontends/src/ui/widgets.rs` — `WidgetState` maps (`scroll_areas`, `panel_sizes`, `context_menu`, `table_states`), 2D scrollbar support & bounded viewport in `Ui::scroll_area`, `Ui::context_menu`, `impl AsRef<str>` on themed widgets.
- `crates/irui-frontends/src/widget.rs` — enriched `Response` (`id`, `hovered`, `has_focus`, `gained_focus`, `lost_focus`, `rect`, `on_hover_text`, `context_menu`), `ScrollArea` builder + `ScrollAreaOutput`.
- `crates/irui-frontends/src/panels.rs` — `TopBottomPanel`, `SidePanel`, `CentralPanel`, `SplitPane`.
- `crates/irui-frontends/src/table.rs` — `Table`, `Column`, `TableState`, `TableResponse`, `RowUi`, `SortOrder`.
- `crates/irui-frontends/src/lib.rs` — export `panels` and `table`.
- `src/bin/irui/remote.rs` — shared loopback automation TCP client extracted from `mcp.rs`.
- `src/bin/irui/scaffold.rs` — `irui new` project generator & templates.
- `src/bin/irui/doctor.rs` — `irui doctor` diagnostics.
- `src/bin/irui/cli.rs`, `src/bin/irui/mcp.rs`, `src/bin/irui.rs` — wire `remote`, `new`, `doctor`, `tree`, `screenshot`, and `inspect --attach`.
- `tests/cli.rs` — headless CLI + live automation + scaffold validation tests.
- `examples/studio.rs`, `examples/from_egui.rs`, `examples/from_iced.rs` — showcase and updated migration examples.
- `README.md`, `docs/WIDGETS.md`, `docs/cli.md`, `docs/migrating/from-egui.md`, `docs/migrating/from-iced.md` — updated documentation.

---

### Task 1: Unified App Launch Builders (`irui::app`, `irui::immediate`, upgraded `irui::application`)

**Files:**
- Modify: `src/application.rs`, `src/lib.rs`, `src/prelude.rs`

**Interfaces:**
- Produces:
  - `irui::app<S, V: FnMut(&mut S, &mut Ui<'_, NoMsg>)>(initial: S, view: V) -> ImmediateApplication<S, V>`
  - `irui::immediate<T: ImmediateApp>(app: T) -> ImmediateApplication<T, fn(&mut T, &mut Ui<'_, NoMsg>)>`
  - `ImmediateApplication` & `Application`: `.title(impl Into<String>)`, `.window_size(impl Into<Size>)`, `.theme(Theme)`, `.theme_fn(impl Fn(&S) -> Theme + 'static)`, `.state()`, `.state_mut()`, `.into_app()`, `.into_harness()`, `.run()`, `.run_tui()`, `.run_native()`
  - `Application::subscription(impl Fn(&S) -> Subscription<M> + 'static)`
  - Re-exported in `irui::*` and `irui::prelude::*`.

- [ ] **Step 1:** Write unit tests in `src/application.rs` covering `irui::app` closure state mutation, `irui::immediate` wrapping an `ImmediateApp`, `.theme(Theme::light())` + `.theme_fn(...)` + skip-gate invariance on idle frames, and `Application::subscription(...)`.
- [ ] **Step 2:** Run `cargo test --locked --no-default-features --lib application` and verify new tests fail to compile.
- [ ] **Step 3:** Implement `ImmediateApplication`, `app`, `immediate`, and upgrade `Application` in `src/application.rs`; re-export in `src/lib.rs` and `src/prelude.rs`. Verify `App::frame` skips repaint when `ui.set_theme` receives the same theme value.
- [ ] **Step 4:** Run `cargo test --locked --no-default-features --lib application` and `cargo check --locked --no-default-features --features tui`. Expected: PASS with 0 warnings.
- [ ] **Step 5:** Commit `feat(app): add irui::app, irui::immediate, and theme/subscription/target builders`.

---

### Task 2: `impl AsRef<str>` Text Ergonomics, Enriched `Response`, and Context Menus

**Files:**
- Modify: `crates/irui-frontends/src/ui.rs`, `crates/irui-frontends/src/ui/widgets.rs`, `crates/irui-frontends/src/widget.rs`

**Interfaces:**
- Produces:
  - `Ui` text methods (`label`, `label_styled`, `heading`, `button*`, `checkbox*`, `tooltip`, `radio`, `radio_value`, `toggle`, `menu_button`, `menu_item`, `modal`, `window`, `collapsing`) accept `impl AsRef<str>`; `tabs` & `combo_box` accept `&[impl AsRef<str>]`.
  - `Ui::hover_last(&self) -> bool`, `Ui::rect_of(&self, id: NodeId) -> Option<Rect>`, `Ui::context_menu(&mut self, f: impl FnOnce(&mut Self))`.
  - `Response` (`Copy + PartialEq + Eq`): `.id() -> Option<NodeId>`, `.hovered() -> bool`, `.has_focus() -> bool`, `.gained_focus() -> bool`, `.lost_focus() -> bool`, `.rect<M>(&self, ui: &Ui<'_, M>) -> Option<Rect>`, `.on_hover_text<M>(self, ui: &mut Ui<'_, M>, text: impl AsRef<str>) -> Self`, `.context_menu<M>(self, ui: &mut Ui<'_, M>, f: impl FnOnce(&mut Ui<'_, M>)) -> Self`.
  - `WidgetState::open_context_menu(target: NodeId, anchor: Point, row: Option<usize>)` internal helper (consumed by Task 5 `Table`).
  - `TestHarness::right_click_at(&mut self, pos: Point)` and `TestHarness::right_click_text(&mut self, text: &str) -> bool`.

- [ ] **Step 1:** Write unit tests in `crates/irui-frontends/src/widget.rs` and `ui/widgets.rs` for: owned `String` (`format!(...)`) passed to `ui.label`/`ui.button`/`ui.heading`; `Response` `.hovered()`, `.has_focus()`, `.gained_focus()`, `.lost_focus()`, `.rect(ui)`, `.on_hover_text(ui, ...)`; right-click context menu opening, staying open across pointer moves, closing on `menu_item` click, closing on `Escape`, and closing on outside click.
- [ ] **Step 2:** Run `cargo test --locked -p irui-frontends` and verify new tests fail.
- [ ] **Step 3:** Implement `prev_focus` tracking in `App`/`Ui`, `impl AsRef<str>` wrappers delegating to `&str` inner helpers, enriched `Response`, `ContextMenuState` in `WidgetState` + `context_menu` rendering/dismissal, and `TestHarness::right_click_*`.
- [ ] **Step 4:** Run `cargo test --locked -p irui-frontends` and `cargo test --locked --no-default-features --tests`. Expected: PASS with 0 warnings.
- [ ] **Step 5:** Commit `feat(ui): accept AsRef<str>, enrich Response, and add context menus`.

---

### Task 3: Auto-State `ScrollArea` Builder, 2D Scrollbars, and Fill-Layout Helpers

**Files:**
- Modify: `crates/irui-frontends/src/ui.rs`, `crates/irui-frontends/src/ui/widgets.rs`, `crates/irui-frontends/src/widget.rs`, `src/lib.rs`, `src/prelude.rs`

**Interfaces:**
- Produces:
  - `Ui::fill_row(&mut self, f: impl FnOnce(&mut Self))`, `Ui::fill_column(&mut self, f: impl FnOnce(&mut Self))`, internal `Ui::fill_style(&self, base: Style) -> Style` (sets parent-axis `0.0` basis + `grow(1.0)` + `clip()`).
  - `ScrollArea::vertical()`, `ScrollArea::horizontal()`, `ScrollArea::both()`, `.id_salt(impl Hash)`, `.max_height(f32)`, `.max_width(f32)`, `.style(Style)`, `.show(ui, f) -> ScrollAreaOutput<R>`, `.show_with_state(ui, &mut state, f) -> R`.
  - `ScrollAreaOutput<R> { pub inner: R, pub state: ScrollAreaState }`.
  - 2D scrollbars in `Ui::scroll_area` with bounded inner `vp` (`width(0.0).height(0.0).grow(1.0).clip()`).

- [ ] **Step 1:** Write unit tests in `crates/irui-frontends/src/ui/widgets.rs` for: `ScrollArea::vertical().show(...)` auto-persisting scroll offset across frames without model state; `ScrollArea::horizontal()` & `ScrollArea::both()` rendering and dragging horizontal scrollbar; `ScrollArea` inside a column with a bottom bar staying bounded (`viewport_size < content_size`, bottom bar stays inside viewport); skip-gate invariance when idle.
- [ ] **Step 2:** Run `cargo test --locked -p irui-frontends scroll_area` and verify new tests fail.
- [ ] **Step 3:** Add `scroll_areas: FastMap<NodeId, ScrollAreaState>` to `WidgetState`, refactor `Ui::scroll_area` to delegate to `scroll_area_impl` with `(enable_x, enable_y)` + bounded `vp` + horizontal scrollbar track + corner spacer, implement `ScrollArea` builder + `Ui::fill_row`/`fill_column`, and re-export `ScrollArea`/`ScrollAreaOutput`.
- [ ] **Step 4:** Run `cargo test --locked -p irui-frontends`. Expected: PASS with 0 warnings.
- [ ] **Step 5:** Commit `feat(scroll): add auto-state ScrollArea builder, 2D scrollbars, and fill helpers`.

---

### Task 4: Desktop Layout Panels (`TopBottomPanel`, `SidePanel`, `CentralPanel`, `SplitPane`)

**Files:**
- Create: `crates/irui-frontends/src/panels.rs`
- Modify: `crates/irui-frontends/src/lib.rs`, `crates/irui-frontends/src/ui/widgets.rs`, `src/lib.rs`, `src/prelude.rs`

**Interfaces:**
- Consumes: `Ui::fill_style`, `WidgetState.panel_sizes`, `Ui::pointer_drag` / `release_capture` / `set_cursor`.
- Produces:
  - `TopBottomPanel::top(id)` / `bottom(id)` + `.exact_height(f32)`, `.padding(Edges)`, `.gap(f32)`, `.show_separator(bool)`, `.style(Style)`, `.show(ui, f) -> R`
  - `SidePanel::left(id)` / `right(id)` + `.default_width(f32)`, `.width_range(RangeInclusive<f32>)`, `.resizable(bool)`, `.padding(Edges)`, `.gap(f32)`, `.show_separator(bool)`, `.style(Style)`, `.show(ui, f) -> R`, `.show_with_width(ui, &mut f32, f) -> R`
  - `CentralPanel::default()` + `.padding(Edges)`, `.gap(f32)`, `.style(Style)`, `.show(ui, f) -> R`
  - `SplitPane::horizontal(id)` / `vertical(id)` + `.default_ratio(f32)`, `.ratio_range(RangeInclusive<f32>)`, `.divider_width(f32)`, `.style(Style)`, `.show(ui, first, second) -> f32`, `.show_with_ratio(ui, &mut f32, first, second) -> bool`

- [ ] **Step 1:** Write unit tests in `crates/irui-frontends/src/panels.rs` covering: full desktop shell (`TopBottomPanel::top` + `fill_row` with resizable `SidePanel::left` + `CentralPanel` containing overflowing `ScrollArea` + `TopBottomPanel::bottom`) verifying bottom bar stays within viewport and `ScrollArea` scrolls; dragging `SidePanel` divider updates & persists width within `width_range`; dragging `SplitPane::horizontal` and `SplitPane::vertical` updates & persists ratio; skip-gate invariance on idle frames.
- [ ] **Step 2:** Run `cargo test --locked -p irui-frontends panels` and verify compilation fails.
- [ ] **Step 3:** Implement `crates/irui-frontends/src/panels.rs`, add `panel_sizes: FastMap<NodeId, f32>` to `WidgetState`, expose `panels` in `irui-frontends`, `src/lib.rs`, and `src/prelude.rs`.
- [ ] **Step 4:** Run `cargo test --locked -p irui-frontends`. Expected: PASS with 0 warnings.
- [ ] **Step 5:** Commit `feat(panels): add TopBottomPanel, SidePanel, CentralPanel, and SplitPane`.

---

### Task 5: Virtualized, Sortable, Resizable `Table` Widget

**Files:**
- Create: `crates/irui-frontends/src/table.rs`
- Modify: `crates/irui-frontends/src/ui.rs` (`ScrollController` fraction/offset helpers), `crates/irui-frontends/src/ui/widgets.rs` (`WidgetState.table_states`), `crates/irui-frontends/src/lib.rs`, `src/lib.rs`, `src/prelude.rs`

**Interfaces:**
- Consumes: `Ui::virtual_scroll`, `Ui::fill_style`, `WidgetState::context_menu` (with `row: Option<usize>`), `WidgetState.table_states`.
- Produces:
  - `SortOrder { Ascending, Descending }`
  - `Column::fixed(f32)` / `initial(f32)` / `remainder()` + `.header(impl AsRef<str>)`, `.min_width(f32)`, `.max_width(f32)`, `.sortable(bool)`, `.resizable(bool)`
  - `TableState::new()` + `.row_height(f32)`, `.selected()`, `.select(Option<usize>)`, `.sort()`, `.set_sort(Option<(usize, SortOrder)>)`, `.scroll_to_row(usize)`, `.column_widths()`
  - `TableResponse { table_id, sort_changed, clicked_row, double_clicked_row, right_clicked_row, selection_changed }` + `.row_context_menu(ui, |row, ui| ...)`
  - `RowUi::cell(&mut self, f: impl FnOnce(&mut Ui<'_, M>))`
  - `Table::new(id)` + `.columns(...)`, `.row_height(f32)`, `.header_height(f32)`, `.height(f32)`, `.striped(bool)`, `.style(Style)`, `.show(ui, &mut state, total, render_row)`, `.show_auto(ui, total, render_row)`

- [ ] **Step 1:** Write unit tests in `crates/irui-frontends/src/table.rs` covering: 100,000-row table builds only visible rows; clicking sortable header toggles `Ascending -> Descending -> Ascending` and reports `sort_changed`; dragging resizable column header updates `column_widths` clamped to bounds; dragging vertical scrollbar moves visible rows; clicking a row selects it and Up/Down arrows move selection; right-clicking a row selects it and keeps `row_context_menu` open across pointer-move frames until `menu_item` clicked; 0-row, 1-row, and tiny-viewport edge cases never panic; skip-gate invariance when idle.
- [ ] **Step 2:** Run `cargo test --locked -p irui-frontends table` and verify failure.
- [ ] **Step 3:** Add `ScrollController` fraction helpers in `ui.rs`, `table_states` in `WidgetState`, implement `crates/irui-frontends/src/table.rs`, and re-export in `irui-frontends`, `src/lib.rs`, and `src/prelude.rs`.
- [ ] **Step 4:** Run `cargo test --locked -p irui-frontends`. Expected: PASS with 0 warnings.
- [ ] **Step 5:** Commit `feat(table): add virtualized, sortable, resizable Table widget`.

---

### Task 6: Project-Ready `irui` CLI (`remote`, `new`, `doctor`, `--attach` for `inspect`/`tree`/`screenshot`)

**Files:**
- Create: `src/bin/irui/remote.rs`, `src/bin/irui/scaffold.rs`, `src/bin/irui/doctor.rs`
- Modify: `src/bin/irui.rs`, `src/bin/irui/cli.rs`, `src/bin/irui/mcp.rs`, `tests/cli.rs`

**Interfaces:**
- Produces:
  - `irui new <name> [--template immediate|elm|dashboard|tui] [--path <dir>] [--irui-path <path>] [--json]`
  - `irui doctor [--json]`
  - `irui inspect --attach <addr> [--json]`
  - `irui tree [--attach <addr>] [--json]`
  - `irui screenshot --attach <addr> <out.png|out.ppm> [--json]`

- [ ] **Step 1:** Add integration tests in `tests/cli.rs` covering: `irui new` for all 4 templates (validates files, manifest, `--json`, invalid names rejected, non-empty dir refused, `--irui-path` copies & resolves `[patch.crates-io]` paths); `irui doctor [--json]`; live `--attach` `inspect`, `tree`, and `screenshot` (PPM + PNG) against a real loopback `Automation` endpoint in a background thread; plus a `#[cfg(feature = "window")]` test running `cargo check` on a scaffolded project using `--irui-path`.
- [ ] **Step 2:** Run `cargo test --locked --no-default-features --features mcp --test cli` and verify new tests fail.
- [ ] **Step 3:** Extract `Remote` into `src/bin/irui/remote.rs`, implement `scaffold.rs`, `doctor.rs`, pure-std base64 decoder + `tree`/`screenshot`/`inspect --attach` in `cli.rs`, and wire `mcp.rs` to use `remote::Remote`.
- [ ] **Step 4:** Run `cargo test --locked --no-default-features --features mcp --test cli`. Expected: PASS with 0 warnings.
- [ ] **Step 5:** Commit `feat(cli): add irui new, doctor, and live --attach inspect/tree/screenshot`.

---

### Task 7: Showcase `examples/studio.rs`, Updated Examples & Docs, Full Verification, and PR

**Files:**
- Create: `examples/studio.rs`
- Modify: `examples/from_egui.rs`, `examples/from_iced.rs`, `README.md`, `docs/WIDGETS.md`, `docs/cli.md`, `docs/migrating/from-egui.md`, `docs/migrating/from-iced.md`

- [ ] **Step 1:** Create `examples/studio.rs` demonstrating `irui::app`, `TopBottomPanel`, resizable `SidePanel`, `CentralPanel`, `SplitPane`, virtualized sortable 10,000-row `Table`, auto-state `ScrollArea`, `Response::on_hover_text`, and `row_context_menu` with `--headless` / `#[cfg(test)]` verification of interactions and zero-idle skip gate.
- [ ] **Step 2:** Update `examples/from_egui.rs`, `examples/from_iced.rs`, `README.md`, `docs/WIDGETS.md`, `docs/cli.md`, `docs/migrating/from-egui.md`, and `docs/migrating/from-iced.md` to showcase the zero-boilerplate APIs and new CLI commands.
- [ ] **Step 3:** Run the full verification matrix:
  - `cargo test --locked -p irui-core`
  - `cargo test --locked -p irui-frontends`
  - `cargo test --locked --no-default-features --features mcp`
  - `cargo test --locked`
  - `cargo run --locked --no-default-features --example studio`
  - `cargo check --locked --no-default-features`
  - `cargo check --locked --no-default-features --features tui`
  - `cargo check --locked --features win32` (on Windows)
- [ ] **Step 4:** Commit `feat(examples,docs): add studio showcase and update docs for ergonomic API & CLI`.
- [ ] **Step 5:** Run a fresh whole-branch code review check, fix any issues found, push branch `feat/rust-ergonomics-and-use-cases`, and open a clean PR with `gh pr create`.
