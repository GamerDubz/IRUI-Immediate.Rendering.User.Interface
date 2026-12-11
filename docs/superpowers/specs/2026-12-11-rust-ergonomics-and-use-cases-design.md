# IRUI Ergonomics, Real-App Building Blocks, and Project CLI Design

**Date:** 2026-12-11
**Status:** Draft (pending builder review and user approval)
**Scope:** Project (3 coordinated pillars across `irui-frontends`, `irui`, `src/bin/irui`, examples, and docs)

---

## 1. Intent and Why

IRUI's core engine already solves the hard systems problems: zero-idle sleep, structural-hash subtree skipping, damage-tracked repainting, 80-byte arena nodes, shaped typography, and one scene across GPU, CPU, terminal, Win32, web, and bare-metal targets.

What holds IRUI back from being a practical daily-driver Rust UI framework is **day-to-day developer ergonomics and real-app building blocks**:

- Starting a simple app requires ceremony (`irui::run::<Immediate<MyApp>>(MyApp::default(), "Title", Size::new(w, h))`) and omits common options (initial theme, subscriptions, running the same app on TUI or Win32).
- Common UI code requires `&format!(...)` on `&str`-only widget APIs, raw flexbox `Style::default().padding_all(...).grow(1.0)` boilerplate for basic window chrome, manual model fields for scroll state, and hundreds of lines of hand-rolled drag/scroll code for resizable panels and sortable data tables.
- `Response` lacks everyday queries and attachments (`hovered()`, `has_focus()`, `rect()`, tooltips, right-click context menus).
- The `irui` CLI only inspects and renders its own hardcoded counter demo instead of scaffolding projects, diagnosing the local environment, or inspecting/screenshotting a developer's own running app.

**Target positioning (what is viable and high-leverage):** Make IRUI the fastest, lowest-friction Rust framework for desktop tools, developer utilities, data-heavy dashboards, editors, and GUI/TUI companions—with `egui`/`Iced`-familiar Rust ergonomics so Rust developers feel productive in minutes—without compromising `irui-core`'s zero-dependency, zero-`unsafe`, zero-idle performance architecture.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
1. **Zero-boilerplate startup** for both immediate-mode (`irui::app`, `irui::immediate`) and Elm-style (`irui::application`) apps, with unified `.title()`, `.window_size()`, `.theme()`, `.run()`, `.run_tui()`, `.run_native()`, `.into_app()`, and `.into_harness()` methods.
2. **Idiomatic Rust text ergonomics** (`impl AsRef<str>` on common `Ui` widget methods) without sacrificing IRUI's allocation-free fast paths.
3. **Complete everyday `Response` ergonomics**: hover/focus/rect queries, attached hover tooltips, and right-click context menus.
4. **Zero-boilerplate stateful layout & data primitives**: auto-persisted `ScrollArea`, `TopBottomPanel`, resizable `SidePanel`, `CentralPanel`, `SplitPane`, and a virtualized, sortable, resizable `Table`.
5. **Project-useful `irui` CLI**: `irui new`, `irui doctor`, and `--attach` support for `inspect`, `tree`, and `screenshot` against any running app built with `automation`.
6. **100% headless testability** for every new widget, panel, table, context menu, and CLI command via `TestHarness` and unit/integration tests.

### Non-Goals
- **Not a 3D / game engine** (no arbitrary 3D scene graph or custom shader material pipeline).
- **Not a web/SEO SPA framework** (no custom DOM router or WASM bundler replacing Leptos/Dioxus).
- **Not a mobile platform SDK** (iOS/Android hosts remain outside scope).
- **No proc-macro DSL** (`view! { ... }` / `rsx!` macros are explicitly excluded because they add a new dialect and slow compile times).
- **No custom hot-reload dev server or installer bundler** (`cargo run` / `cargo test` remain the standard workflow).

### Anti-Goals (Failure Modes to Prevent)
- **Never add dependencies or `unsafe` to `irui-core`.** All new ergonomic layers live in `irui-frontends` and the `irui` facade crate.
- **Never break zero-idle sleep or the structural-hash skip gate.** Hovering empty space or sitting idle in an app built with panels, scroll areas, or tables must still skip layout and paint when nothing visually changed.
- **Never introduce unrequested breaking changes** to existing `irui` 0.2 public APIs (`irui::run`, `ui.scroll_area`, `ui.button -> bool`, `Response: Copy + PartialEq + BitOr`, existing `irui` CLI flags).
- **Never break `#![warn(missing_docs)]` or feature-flag isolation** (`--no-default-features`, `--features mcp`, `--features tui`, `--features win32`, `--all-features`).

---

## 3. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
| --- | --- | --- | --- |
| **A. Ergonomic Layer + Real-App Building Blocks + Project CLI** | Keep `irui-core` untouched; add unified app builders, `AsRef<str>`, richer `Response` + context menus, auto-state `ScrollArea`, panels/`SplitPane`, virtualized `Table`, and `irui new`/`doctor`/`--attach` CLI commands. | Broadest scope (3 coordinated pillars), requires strict API discipline and phased verification. | **Selected** — fills every real-app and Rust-feel gap while keeping the core fast and dependency-free. |
| **B. Library Ergonomics Only** | Launch builders, `AsRef<str>`, `Response`, auto-state `ScrollArea`, and basic panels only; skip `Table`, `SplitPane`, and CLI upgrades. | Smaller surface area and quicker to finish, but real data/tool apps still hand-roll tables/dividers and the CLI stays demo-only. | Rejected — leaves major real-app gaps open. |
| **C. Full Macro DSL & Custom Toolchain** | Add `view!` proc-macros, hot-reload dev server, and custom packaging commands (Dioxus/Tauri style). | Increases learning curve with a custom dialect, hurts compile times, and creates heavy toolchain maintenance. | Rejected — works against "feels like normal Rust." |

---

## 4. Technical Design

### Architectural Constraints & Rules
- **Crate boundaries:**
  - `crates/irui-core`: **no changes required** (zero dependencies, zero `unsafe`, `no_std`-compatible).
  - `crates/irui-frontends`: owns `Response` extensions, `AsRef<str>` `Ui` methods, `WidgetState` persistent storage (scroll/panel/split/context-menu/table state), `ScrollArea` builder, `panels` module, `table` module, and `TestHarness` helpers.
  - `src/` (`irui` facade): owns unified app builders in `src/application.rs`, re-exports in `src/lib.rs` and `src/prelude.rs`, and CLI extensions in `src/bin/irui/`.
- **Minimum Supported Rust Version:** 1.96 (per `Cargo.toml` workspace setting).
- **Doc & SemVer discipline:** All new public items must have rustdoc comments (`#![warn(missing_docs)]`), and `irui::prelude::*` exports the everyday types without polluting scope with low-level internals.

---

### Pillar 1: Zero-Boilerplate App Launch & Core Rust Ergonomics

#### 1.1 Unified App Builders (`src/application.rs`, re-exported in `src/lib.rs` and `src/prelude.rs`)

Add two sibling builders alongside the existing `Application` (Iced-style) so every programming style has a clean, turbofish-free entry point:

1. **Immediate closure app (`irui::app`)**:
   ```rust
   pub fn app<S, V>(initial: S, view: V) -> ImmediateApplication<S, V>
   where
       V: FnMut(&mut S, &mut Ui<'_, NoMsg>),
   ```
   Example:
   ```rust
   use irui::prelude::*;

   fn main() -> Result<(), Box<dyn std::error::Error>> {
       irui::app(0_i32, |count, ui| {
           ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
               ui.label(format!("Clicked {count} times"));
               if ui.button("Click me") { *count += 1; }
           });
       })
       .title("Counter")
       .window_size((320.0, 160.0))
       .run()
   }
   ```

2. **`ImmediateApp` struct wrapper (`irui::immediate`)**:
   ```rust
   pub fn immediate<T: ImmediateApp>(app: T) -> ImmediateApplication<T, fn(&mut T, &mut Ui<'_, NoMsg>)>
   ```
   Lets existing `impl ImmediateApp for MyApp` structs launch as `irui::immediate(MyApp::default()).title("My App").window_size((800.0, 600.0)).run()` without `::<Immediate<MyApp>>`.

3. **Expanded `Application` (Iced-style `irui::application`)**:
   Keep the existing `application(boot, update, view)` signature intact and add:
   - `.theme(theme: Theme) -> Self` (static initial theme)
   - `.theme_fn(f: impl Fn(&S) -> Theme + 'static) -> Self` (reactive theme derived from state, matching Iced's `.theme(App::theme)`)
   - `.subscription(f: impl Fn(&S) -> Subscription<M> + 'static) -> Self` (forwards to `Program::subscription`)

4. **Common builder methods on BOTH `Application` and `ImmediateApplication`**:
   - `.title(impl Into<String>) -> Self` (default: `"IRUI"`)
   - `.window_size(impl Into<Size>) -> Self` (default: `Size::new(800.0, 600.0)`)
   - `.theme(Theme) -> Self` (applied once on first frame—or dynamically for `theme_fn`—using `ui.set_theme(...)` and also on `App::set_theme` inside `into_app()`/`into_harness()` so the initial frame starts in the chosen theme with zero extra repaint)
   - `.state(&self) -> &S` and `.state_mut(&mut self) -> &mut S`
   - `.into_app(self) -> App<Self>` (sets title and initial theme)
   - `.into_harness(self) -> TestHarness<Self>` (sets title and initial theme)
   - `#[cfg(feature = "window")] pub fn run(self) -> Result<(), Box<dyn std::error::Error>>`
   - `#[cfg(feature = "tui")] pub fn run_tui(self) -> Result<(), Box<dyn std::error::Error>>` *(matches existing `irui::run_tui` and `.run()`)*
   - `#[cfg(all(feature = "win32", target_os = "windows"))] pub fn run_native(self) -> Result<(), crate::HostError>`

   *Design call (theme & skip gate):* In `Program::view`, if a static `theme: Option<Theme>` is set, apply it only on first frame (`if let Some(t) = app.initial_theme.take() { ui.set_theme(t); }`). This guarantees (a) the user's code inside `view` can still switch themes later via `ui.set_theme(...)` without being overwritten every frame, and (b) unchanged frames still hit the skip gate cleanly. For `theme_fn`, call `ui.set_theme((f)(&state))` before user `view`; `App` only triggers a full repaint when the theme value differs from the previous frame's theme (verify/enforce equality check in `App::frame`).

   *Design call (`ImmediateApplication` closure mutability):* `Program::view(app: &mut Self, ui: &mut Ui<'_, NoMsg>)` already takes `&mut Self`, so `ImmediateApplication` can accept `FnMut(&mut S, &mut Ui<'_, NoMsg>)`!

5. **Prelude additions (`src/prelude.rs`)**:
   Re-export `app`, `application`, `immediate`, `ScrollArea`, `TopBottomPanel`, `SidePanel`, `CentralPanel`, `SplitPane`, `Table`, `TableState`, `Column`, `SortOrder`.

#### 1.2 String Ergonomics (`impl AsRef<str>`)

Upgrade everyday text-taking methods on `Ui` from `&str` to `impl AsRef<str>`:
- `label`, `label_styled`, `heading`
- `button`, `button_styled`, `button_enabled`, `button_enabled_styled`, `button_msg`, `button_msg_styled`
- `checkbox`, `checkbox_styled`, `checkbox_signal`
- `tooltip`, `radio`, `radio_value`, `toggle`
- `menu_button`, `menu_item`, `modal`, `window`, `collapsing`

Implementation rule: each public method immediately converts `let text = text.as_ref();` and delegates to an internal `&str` helper so monomorphized code stays tiny and the zero-alloc `label` fast path stays identical in performance.

*Note on `tabs` and `combo_box`:* Upgrade `labels: &[impl AsRef<str>]` / `options: &[impl AsRef<str>]` so both `&["All", "Active"]` and `&Vec<String>` work seamlessly. Verify zero regressions across all workspace tests and examples.

---

### Pillar 2: Richer `Response`, Context Menus, Stateful `ScrollArea`, Panels/`SplitPane`, and Virtualized `Table`

#### 2.1 Persistent Widget Memory (`WidgetState` in `crates/irui-frontends/src/ui/widgets.rs`)

Extend `WidgetState` (which already holds `mem: FastMap<NodeId, u64>`) with compact typed maps for stateful built-in widgets:
- `scroll_areas: FastMap<NodeId, ScrollAreaState>` — auto-persisted scroll offsets & sizes for `ScrollArea`.
- `panel_sizes: FastMap<NodeId, f32>` — auto-persisted widths/ratios for resizable `SidePanel` and `SplitPane`.
- `context_menu: Option<ContextMenuState>` — at most one open context menu: `{ target: NodeId, anchor: Point, row: Option<usize> }` (optional `row` payload lets `Table` keep row-scoped context menus open across frames without caller-side model state).
- `prev_focus: Option<NodeId>` — last frame's focused node ID (on `App` / passed into `Ui`), enabling `Response::gained_focus()` and `Response::lost_focus()`.
- `table_states: FastMap<NodeId, TableState>` — optional auto-persisted table state when using `Table::show_auto`.

Memory hygiene: Entries are keyed by stable `NodeId`. This matches the existing `mem: FastMap<NodeId, u64>` pattern used by `collapsing`, `combo_box`, and `menu_button`.

#### 2.2 Richer `Response` & Context Menus (`crates/irui-frontends/src/widget.rs`, `ui/widgets.rs`)

Keep `Response: Debug + Clone + Copy + PartialEq + Eq + Default` (note: `rect` uses `Option<Rect>`; since `Rect` contains `f32`, wait — `Response` currently derives `Eq`! **Important constraint caught during design:** adding `Option<Rect>` directly to `Response` would break `Eq`!).

**Solution to preserve `Response: Copy + PartialEq + Eq`:**
- Store `id: Option<NodeId>` (a `u64`, which IS `Copy + PartialEq + Eq`) and boolean flags:
  - `clicked: bool`, `changed: bool`, `submitted: bool`, `right_clicked: bool`, `middle_clicked: bool`, `double_clicked: bool`
  - `hovered: bool`, `has_focus: bool`, `gained_focus: bool`, `lost_focus: bool`
- Provide:
  - `pub fn id(&self) -> Option<NodeId>`
  - `pub fn hovered(&self) -> bool`
  - `pub fn has_focus(&self) -> bool`
  - `pub fn gained_focus(&self) -> bool`
  - `pub fn lost_focus(&self) -> bool`
  - `pub fn rect<M>(&self, ui: &Ui<'_, M>) -> Option<Rect>` — fetches the widget's last-frame `Rect` from `ui.prev_rect(id)` without breaking `Response: Eq`!
  - `pub fn on_hover_text<M>(self, ui: &mut Ui<'_, M>, text: impl AsRef<str>) -> Self` — shows a themed floating tooltip under `self`'s rect when `self.hovered()` (and not dragging/mouse_down), returning `self` for chaining!
  - `pub fn context_menu<M>(self, ui: &mut Ui<'_, M>, f: impl FnOnce(&mut Ui<'_, M>)) -> Self` — opens/renders a right-click context menu anchored at the right-click pointer position when `self.right_clicked()`, kept open across frames via `WidgetState.context_menu` until an item is clicked (`ui.menu_item(...)`), Escape is pressed, or a click lands outside the menu.

Also add `Ui::context_menu(&mut self, f: impl FnOnce(&mut Self))` (attaching to `last_node_id()`, parallel to `Ui::tooltip`) and `Ui::hover_last(&self) -> bool` / `Ui::rect_of(&self, id: NodeId) -> Option<Rect>`.

Add `TestHarness` helpers in `crates/irui-frontends/src/ui.rs`:
- `right_click_at(&mut self, pos: Point)`
- `right_click_text(&mut self, text: &str) -> bool`

#### 2.3 Auto-State `ScrollArea` Builder & 2D Scrollbars (`crates/irui-frontends/src/widget.rs`, `ui/widgets.rs`)

Add `ScrollArea` builder matching `egui::ScrollArea`'s ergonomics while building on IRUI's smooth `Ui::scroll_area`:
- Constructors: `ScrollArea::vertical()`, `ScrollArea::horizontal()`, `ScrollArea::both()`
- Builder methods:
  - `.id_salt(salt: impl Hash) -> Self` (optional stable key disambiguation)
  - `.max_height(h: f32) -> Self` / `.max_width(w: f32) -> Self`
  - `.style(style: Style) -> Self` (merges padding/gap/bg/direction)
- Execution methods:
  - `.show<M, R>(self, ui: &mut Ui<'_, M>, f: impl FnOnce(&mut Ui<'_, M>) -> R) -> ScrollAreaOutput<R>` where `ScrollAreaOutput<R>` has `pub inner: R` and `pub state: ScrollAreaState`. Scroll state is automatically loaded from and saved back to `WidgetState.scroll_areas` keyed by the scroll area's `NodeId`!
  - `.show_with_state<M, R>(self, ui: &mut Ui<'_, M>, state: &mut ScrollAreaState, f: impl FnOnce(&mut Ui<'_, M>) -> R) -> R` for explicit model-owned scroll state.
- **Layout bounding & 2D scrollbars *(design call)*:**
  - Because `irui-core`'s flex solver has no flex-shrink (`leftover = (cm - fixed - gap).max(0.0)`), every filling container (`ScrollArea`, `fill_row`, `fill_column`, `CentralPanel`, `SplitPane`, `Table`) sets **zero main-axis basis + `grow(1.0)` + `clip()`** (matching the parent container's `Direction`, i.e., `height(0.0).grow(1.0)` inside a `Column`, `width(0.0).grow(1.0)` inside a `Row`—the same `flex: 1 1 0%` pattern already used in `examples/panels.rs`) unless an explicit `width`/`height`/`max_width`/`max_height` is supplied. Inside a content-sized parent (e.g., `collapsing` or `window`), callers pass `.max_height(h)` / `.max_width(w)` (documented in rustdoc).
  - Inside `Ui::scroll_area`, give the internal viewport `vp` node `width(0.0).height(0.0).grow(1.0).clip()` (preserving natural intrinsic measurement on the inner `content` child) so wide/tall content never pushes sibling panels off-screen and `viewport_size < content_size` holds on frame 1.
  - Extend `Ui::scroll_area` internally with axis flags (`enable_x`, `enable_y`, defaulting both to `true` for the existing `ui.scroll_area` method) and render a draggable bottom horizontal scrollbar track (plus bottom-right corner spacer when both bars are visible) whenever `enable_x && max_x > 0.5`. `ScrollArea::vertical()` sets `(false, true)`, `ScrollArea::horizontal()` sets `(true, false)`, and `ScrollArea::both()` sets `(true, true)`.

#### 2.4 App Layout Panels & `SplitPane` (`crates/irui-frontends/src/panels.rs`)

Provide standard desktop layout containers that work natively inside IRUI's flexbox tree without hand-writing `Style` structs:

1. **Convenience layout helpers on `Ui`**:
   - `ui.fill_row(f)` / `ui.fill_column(f)` — `row`/`column` with parent-axis `0.0` basis + `grow(1.0)` + `clip()` so multi-panel shells stay bounded and never push sibling bars off-screen.

2. **`TopBottomPanel`**:
   - `TopBottomPanel::top(id: impl AsRef<str>)` / `TopBottomPanel::bottom(id: impl AsRef<str>)`
   - `.exact_height(h: f32)` / `.padding(Edges)` / `.gap(f32)` / `.show_separator(bool)` (default `true`) / `.style(Style)`
   - `.show<M, R>(self, ui: &mut Ui<'_, M>, f: impl FnOnce(&mut Ui<'_, M>) -> R) -> R`
   - Renders a full-width themed bar (`theme.surface`) with horizontal layout (`Direction::Row`, `Align::Center`) and a 1px divider line (`theme.border`) on the inner edge (bottom for `top`, top for `bottom`).

3. **`SidePanel`**:
   - `SidePanel::left(id: impl AsRef<str>)` / `SidePanel::right(id: impl AsRef<str>)`
   - `.default_width(w: f32)` (default `220.0`)
   - `.width_range(RangeInclusive<f32>)` (default `120.0..=500.0`)
   - `.resizable(bool)` (default `false`)
   - `.padding(Edges)` / `.gap(f32)` / `.show_separator(bool)` (default `true`) / `.style(Style)`
   - `.show<M, R>(self, ui: &mut Ui<'_, M>, f: impl FnOnce(&mut Ui<'_, M>) -> R) -> R`
   - `.show_with_width<M, R>(self, ui: &mut Ui<'_, M>, width: &mut f32, f: impl FnOnce(&mut Ui<'_, M>) -> R) -> R`
   - When `.resizable(true)`: places a 6px hit-target drag handle (with centered 1px border line) on the panel's inner edge, sets `CursorIcon::EwResize` on hover/drag, tracks pointer capture via `pointer_drag`, clamps width to `width_range`, and persists the width in `WidgetState.panel_sizes` keyed by the panel's stable `id` hash.

4. **`CentralPanel`**:
   - `CentralPanel::default()`
   - `.padding(Edges)` / `.gap(f32)` / `.style(Style)`
   - `.show<M, R>(self, ui: &mut Ui<'_, M>, f: impl FnOnce(&mut Ui<'_, M>) -> R) -> R`
   - Renders a parent-axis `0.0`-basis `grow(1.0)` clipped column container with themed background (`theme.bg`) and default padding (`theme.space_md`).

5. **`SplitPane`**:
   - `SplitPane::horizontal(id: impl AsRef<str>)` (left | right) / `SplitPane::vertical(id: impl AsRef<str>)` (top / bottom)
   - `.default_ratio(f32)` (default `0.5`, clamped to `ratio_range`)
   - `.ratio_range(RangeInclusive<f32>)` (default `0.15..=0.85`)
   - `.divider_width(f32)` (default `6.0`)
   - `.style(Style)` (defaults to parent-axis `0.0`-basis `grow(1.0)` + `clip()`)
   - `.show<M>(self, ui: &mut Ui<'_, M>, first: impl FnOnce(&mut Ui<'_, M>), second: impl FnOnce(&mut Ui<'_, M>)) -> f32` (returns current ratio, auto-persisted in `WidgetState.panel_sizes`)
   - `.show_with_ratio<M>(self, ui: &mut Ui<'_, M>, ratio: &mut f32, first: impl FnOnce(&mut Ui<'_, M>), second: impl FnOnce(&mut Ui<'_, M>)) -> bool` (returns `true` if dragged this frame; lets callers save/reload layouts like `examples/panels.rs`).
   - Uses `0.0` split-axis basis + proportional `grow(ratio)` / `grow(1.0 - ratio)` + `clip()` on the two panes so proportions are exact on frame 1 (matching `examples/panels.rs`), sets `CursorIcon::EwResize` / `NsResize` on the divider, and drags smoothly with pointer capture using `prev_rect` of the split container.

#### 2.5 Virtualized `Table` Widget (`crates/irui-frontends/src/table.rs`)

A reusable, high-performance data table built over IRUI's `virtual_scroll` so 100k+ rows build only the visible viewport rows:

- **Core types:**
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum SortOrder { Ascending, Descending }`
  - `pub struct Column`:
    - `Column::fixed(width: f32)`
    - `Column::initial(width: f32)` (resizable if `.resizable(true)`)
    - `Column::remainder()` (fills remaining horizontal space via `grow(1.0)`)
    - `.header(label: impl AsRef<str>) -> Self`
    - `.min_width(w: f32) -> Self` (default `48.0`)
    - `.max_width(w: f32) -> Self` (default `600.0`)
    - `.sortable(bool) -> Self` (default `false`)
    - `.resizable(bool) -> Self` (default `false`)
  - `pub struct TableState`:
    - Owns `ScrollController`, `selected: Option<usize>`, `sort: Option<(usize, SortOrder)>`, `column_widths: Vec<f32>`, and row height.
    - Constructors & methods: `TableState::new()`, `.row_height(f32)`, `.selected() -> Option<usize>`, `.select(Option<usize>)`, `.sort() -> Option<(usize, SortOrder)>`, `.set_sort(Option<(usize, SortOrder)>)`, `.scroll_to_row(usize)`, `.column_widths() -> &[f32]`.
  - `pub struct TableResponse`:
    - `pub table_id: NodeId`
    - `pub sort_changed: Option<(usize, SortOrder)>`
    - `pub clicked_row: Option<usize>`
    - `pub double_clicked_row: Option<usize>`
    - `pub right_clicked_row: Option<usize>`
    - `pub selection_changed: bool`
    - `pub fn row_context_menu<M>(self, ui: &mut Ui<'_, M>, f: impl FnOnce(usize, &mut Ui<'_, M>)) -> Self` — *(design call)* opens/renders a row-scoped context menu anchored at the pointer when a row is right-clicked, persisting `(table_id, anchor, Some(row_idx))` in `WidgetState.context_menu` across frames so callers never need to store a `context_row` field in their own model! Right-clicking a row also selects that row.
  - `pub struct RowUi<'a, 'ui, M>`:
    - Passed to the user's row closure for each visible row; `row_ui.cell(|ui| { ... })` automatically wraps each cell in a clipped container sized to the corresponding column's width (or `width(0.0).grow(1.0)` for `remainder`), vertically centered, with consistent padding.
  - `pub struct Table<'a>`:
    - `Table::new(id: impl AsRef<str>)`
    - `.columns(impl Into<Vec<Column>>)`
    - `.row_height(f32)` (default `28.0`)
    - `.header_height(f32)` (default `32.0`)
    - `.height(f32)` (optional explicit height for content-sized parents; otherwise parent-axis `0.0`-basis `grow(1.0)` + `clip()`)
    - `.striped(bool)` (default `true`)
    - `.style(Style)`
    - `.show<M>(self, ui: &mut Ui<'_, M>, state: &mut TableState, total_rows: usize, render_row: impl FnMut(usize, &mut RowUi<'_, '_, M>)) -> TableResponse`
    - `.show_auto<M>(self, ui: &mut Ui<'_, M>, total_rows: usize, render_row: impl FnMut(usize, &mut RowUi<'_, '_, M>)) -> TableResponse` (stores `TableState` in `WidgetState.table_states` by table ID for zero-boilerplate read-only tables).

- **Behavior details:**
  - **Header row:** Fixed at top, renders each column header label + sort indicator (`^` / `v` or crisp ASCII/chevron indicator matching current font fallback safety) when sorted. Clicking a sortable header cycles `None -> Ascending -> Descending -> Ascending`, updates `state.sort`, and sets `response.sort_changed`.
  - **Column resizing:** Resizable non-remainder columns include a 6px right-edge drag handle (`CursorIcon::EwResize`), clamping width to `min_width..=max_width` in `state.column_widths`.
  - **Draggable vertical scrollbar *(design call)*:** Render a sleek right-edge vertical scrollbar track alongside the virtualized row viewport whenever `total_rows > visible_rows`, driving `ScrollController` directly (add a `set_scroll_fraction(frac, total, visible)` / `scroll_fraction(total, visible)` helper on `ScrollController`). Horizontal overflow of fixed columns clips cleanly at the right edge (no 2D virtual-table horizontal sync in v1).
  - **Row selection & striping:** Alternating subtle surface tint when `striped(true)`, accented highlight on `state.selected == Some(row_idx)`, clicking or right-clicking a row selects it, double-click / right-click reported on `TableResponse`.
  - **Keyboard navigation:** When focused, Up/Down arrow keys move `state.selected` within `0..total_rows` and keep the selected row scrolled into view; PageUp/PageDown paginate via `ScrollController`.
  - **Performance:** Only visible rows returned by `virtual_scroll` invoke `render_row`, and the body container uses `height(0.0).grow(1.0).clip()` so it never overflows sibling panels. Unchanged frames still hit IRUI's structural-hash skip gate.

---

### Pillar 3: Project-Ready `irui` CLI (`src/bin/irui/`)

Keep every existing command and flag (`version`, `features`, `inspect`, `render`, `replay`, `mcp`) 100% compatible, and add three developer-facing capabilities:

#### 3.1 Shared Remote Automation Client (`src/bin/irui/remote.rs`)
Extract `Remote` from `src/bin/irui/mcp.rs` into `src/bin/irui/remote.rs` (loopback-only TCP client speaking the existing newline-delimited JSON automation protocol in `crates/irui-frontends/src/automation.rs`). Both `mcp.rs` and `cli.rs` use this single client—zero duplicated networking code.

#### 3.2 Live-App Inspection & Screenshots (`--attach <addr>`)
Extend `src/bin/irui/cli.rs`:
- `irui inspect --attach <addr> [--json]`:
  - Connects to a running app started with `IRUI_AUTOMATION=1` (loopback address `127.0.0.1:PORT`).
  - Queries `info`, `texts`, and `stats` over automation (does **not** trigger a repaint on an idle app).
  - Prints human-readable summary (viewport, texts, frame/skip stats) or JSON (`--json`).
- `irui tree --attach <addr> [--json]`:
  - Queries `tree` from the running app (or built-in demo if `--attach` is omitted).
  - Prints an indented human-readable accessibility tree (`role "label" [x,y w×h] (focused|disabled)`) or raw JSON (`--json`).
- `irui screenshot --attach <addr> <out.png|out.ppm> [--json]`:
  - Queries `screenshot` (`width`, `height`, base64 `rgb`) from the running app, decodes the RGB bytes, and writes PNG (when `png-output` is enabled and extension is `.png`) or P6 PPM.
  - Note: base64 decoding is trivial (~30 lines of pure Rust, zero new crate dependencies needed!).

#### 3.3 Project Scaffolding (`irui new`)
```text
irui new <name> [--template immediate|elm|dashboard|tui] [--path <dir>] [--irui-path <path>] [--json]
```
- Validates `<name>` as a valid Cargo package name (ASCII alphanumeric, `-`, `_`, starting with ASCII letter/underscore; rejects path separators or `..`).
- Target directory defaults to `./<name>` (or `--path <dir>`). Refuses to overwrite an existing non-empty directory.
- Generates:
  - `Cargo.toml` (edition 2021, `irui` dependency pointing to version `irui::VERSION` or `path = "..."` when `--irui-path` is given, with appropriate features per template). *(Design call)* When `--irui-path <repo>` is provided and `<repo>/Cargo.toml` contains a `[patch.crates-io]` section, copy that section into the scaffolded `Cargo.toml` with relative `path = "..."` entries resolved against `<repo>` so local checkout builds work out of the box; without `--irui-path`, omit `[patch.crates-io]` cleanly.
  - `src/main.rs` tailored to the template (clean, ungated `fn main()` with zero `#[cfg]` clutter for beginners):
    - `immediate` (default): `irui::app(...)` counter + input form + `ScrollArea` + built-in `#[test]` using `.into_harness()`.
    - `elm`: `irui::application(...)` with `Message`, `update`, `view`, `.theme(...)`, `.subscription(...)` + built-in `#[test]`.
    - `dashboard`: `TopBottomPanel`, resizable `SidePanel`, `CentralPanel`, `SplitPane`, virtualized sortable `Table`, `.on_hover_text(...)`, `row_context_menu(...)` + built-in `#[test]`.
    - `tui`: `default-features = false, features = ["tui"]` app running via `.run_tui()` + built-in `#[test]`.
  - `.gitignore` (`/target`).
- Prints crisp next steps (`cd <name>` / `cargo run` / `cargo test`), or JSON manifest when `--json` is passed.

#### 3.4 Environment Diagnostics (`irui doctor [--json]`)
- Reports:
  - `irui` CLI version and compiled Cargo features.
  - `rustc --version` and `cargo --version` (and checks against MSRV `1.96`).
  - Backend readiness: `window` (and if compiled, whether a wgpu GPU adapter is detected via `WgpuRenderer::has_adapter()`, vs `softbuffer` CPU fallback), `shaped-text`, `clipboard`, `tui`, `win32`, `automation`, `png-output`.
- Exits 0 if toolchain + at least one target are healthy, non-zero if `rustc`/`cargo` is missing or below MSRV.

---

## 5. Showcase Example & Documentation Plan

- Add **`examples/studio.rs`** (a concise ~150-line realistic desktop developer tool: top toolbar with theme toggle & search box, resizable left file/category sidebar, split pane with a virtualized sortable 10,000-row table + detail inspector with auto-state `ScrollArea`, tooltips, and right-click context menu) runnable both windowed and headlessly (`--headless` / unit test verifying skip-gate and interactions).
- Update `examples/from_egui.rs` and `examples/from_iced.rs` to showcase the new zero-boilerplate APIs (`irui::immediate`, `irui::application(...).theme(...)`, `ui.label(format!(...))`).
- Update `README.md`, `docs/WIDGETS.md`, `docs/cli.md`, `docs/migrating/from-egui.md`, and `docs/migrating/from-iced.md` so newcomers see the clean ergonomic API first.

---

## 6. Verification Strategy

Every phase must pass before moving on:
1. `cargo test --locked -p irui-core` (confirming core untouched & zero regressions).
2. `cargo test --locked -p irui-frontends` (unit tests for `AsRef<str>`, `Response` hover/focus/rect/tooltip/context menu, auto-state `ScrollArea`, `TopBottomPanel`/`SidePanel`/`CentralPanel`/`SplitPane`, virtualized `Table` sorting/resizing/selection/keyboard nav, and skip-gate invariance).
3. `cargo test --locked --no-default-features --features mcp` (fast headless CLI tests: `irui new` file/manifest generation & validation, `irui doctor`, and live `--attach` `inspect`/`tree`/`screenshot` against a real `Automation` loopback endpoint).
4. `cargo test --locked` (full default feature suite including integration tests, `examples/studio.rs` headless check, and a `#[cfg(feature = "window")]` test verifying `cargo check` succeeds on generated GUI templates with `--irui-path`).
5. `cargo check --locked --no-default-features` and `cargo check --locked --no-default-features --features tui` (confirming feature-flag isolation and zero `missing_docs` warnings).

---

## 7. What's Left to the Builder

- Exact internal hashing salts for `ScrollArea`, `SidePanel`, `SplitPane`, `Table`, and `ContextMenu` node keys.
- Exact visual styling tokens (padding/border/stripe alpha values) within `Theme` defaults so both dark and light themes pass WCAG AA contrast.
- Exact base64 decoder implementation inside `src/bin/irui/` (pure std Rust, no extra dependency) and CLI table/tree formatting layout.
- Exact test data inside `examples/studio.rs`.
