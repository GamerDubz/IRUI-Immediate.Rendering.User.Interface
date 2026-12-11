# Coming from egui

IRUI is an immediate-mode library like egui: you write a function that
describes the UI every frame, and widgets answer "was I clicked?" inline. Most
egui code ports by renaming a handful of calls. The difference is what happens
underneath. IRUI hashes the tree your function builds, skips layout and paint
for parts that didn't change, and sleeps between inputs. You get egui's
programming model without egui's per-frame cost.

The complete port of egui's `hello_world` example is
[`examples/from_egui.rs`](../../examples/from_egui.rs):

```sh
cargo run --example from_egui                              # headless, prints the result
cargo run --features window --example from_egui -- --window
```

## The app, side by side

<table>
<tr><th>egui / eframe</th><th>IRUI</th></tr>
<tr><td>

```rust
use eframe::egui;

#[derive(Default)]
struct MyApp { name: String, age: u32 }

impl eframe::App for MyApp {
    fn ui(&mut self, ui: &mut egui::Ui,
          _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("My egui Application");
            ui.horizontal(|ui| {
                ui.label("Your name: ");
                ui.text_edit_singleline(&mut self.name);
            });
            ui.add(egui::Slider::new(&mut self.age, 0..=120)
                .text("age"));
            if ui.button("Increment").clicked() {
                self.age += 1;
            }
            ui.label(format!("Hello '{}', age {}",
                self.name, self.age));
        });
    }
}

fn main() -> eframe::Result {
    eframe::run_native("My egui App",
        eframe::NativeOptions::default(),
        Box::new(|_cc| Ok(Box::<MyApp>::default())))
}
```

</td><td>

```rust
use irui::prelude::*;

#[derive(Default)]
struct MyApp { name: String, age: u32 }

impl ImmediateApp for MyApp {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
        CentralPanel::default().show(ui, |ui| {
            ui.heading("My egui Application");
            ui.horizontal(|ui| {
                ui.label("Your name: ");
                ui.text_edit_singleline(&mut self.name);
            });
            ui.add(Slider::new(&mut self.age, 0..=120)
                .text("age"));
            if ui.button("Increment") {
                self.age += 1;
            }
            ui.label(format!("Hello '{}', age {}",
                self.name, self.age));
        });
    }
}

fn main() {
    irui::immediate(MyApp::default())
        .title("My egui App")
        .window_size((320.0, 240.0))
        .run()
        .unwrap();
}
```

</td></tr>
</table>

`window` is enabled by default, so `cargo add irui` is enough for `irui::run`.

## What maps to what

| egui | IRUI | Notes |
| --- | --- | --- |
| `impl eframe::App { fn ui(&mut self, ui, frame) }` (`fn update(&mut self, ctx, frame)` before 0.37) | `impl ImmediateApp { fn ui(&mut self, ui) }` | Wrap it as `Immediate<MyApp>` wherever a `Program` is expected. |
| `eframe::run_native(title, options, ..)` | `irui::immediate(app).title(..).window_size(..).run()` or `irui::app(state, \|s, ui\| ..).run()` | Also supports `.theme(..)`, `.run_tui()`, `.run_native()`, `.into_harness()`. |
| `TopBottomPanel`, `SidePanel`, `CentralPanel` | `TopBottomPanel::top/bottom`, `SidePanel::left/right` (`.resizable(true)`), `CentralPanel::default()`, `SplitPane` | Compose side/central panels inside `ui.fill_row(\|ui\| ..)`. |
| `ui.horizontal(..)` / `ui.vertical(..)` | the same | Or `ui.row(style, ..)` / `ui.column(style, ..)` / `ui.fill_row(..)` / `ui.fill_column(..)`. |
| `ui.label(text)` / `ui.heading(text)` | the same (`impl AsRef<str>`) | Accepts `&str` or owned `String` (`format!(..)`). `ui.label_fmt(format_args!(..))` avoids allocating. |
| `ui.button("x").clicked()` | `ui.button("x")` returns `bool`, or `ui.add(Button::new("x")).clicked()` | |
| `ui.add_enabled(false, Button::new("x"))` | `ui.add(Button::new("x").enabled(false))` | |
| `ui.add(Slider::new(&mut v, 0..=120).text("age"))` | the same | Any integer or float type. `.step(5.0)` snaps. |
| `ui.checkbox(&mut b, "text")` | the same, or `ui.add(Checkbox::new(&mut b, "text"))` | IRUI 0.1 took `("text", &mut b)`. 0.2 switched to egui's order. |
| `ui.text_edit_singleline(&mut s)` / `_multiline` | the same | `ui.add(TextEdit::singleline(&mut s).hint_text("Name"))` for a placeholder. |
| `ui.add_space(8.0)` | the same | |
| `Response` (`clicked()`, `changed()`, `hovered()`, `has_focus()`, `.on_hover_text(..)`, `.context_menu(..)`) | `Response` from `ui.add(..)` has `clicked()`, `changed()`, `submitted()`, `hovered()`, `has_focus()`, `gained_focus()`, `lost_focus()`, `rect(ui)`, `on_hover_text(ui, ..)`, `context_menu(ui, ..)` | Plain `Copy` data; pass `ui` to attach tooltips/context menus or query `rect(ui)`. |
| `ui.separator()`, `ui.radio_value(..)`, `ui.collapsing(..)`, `ComboBox`, `ui.toggle_value(..)`, `.on_hover_text(..)` | `ui.separator()`, `ui.radio_value(..)`, `ui.collapsing(..)`, `ui.combo_box(..)`, `ui.toggle(..)`, `ui.tooltip(..)` / `resp.on_hover_text(ui, ..)`, `ui.context_menu(..)` | See [docs/WIDGETS.md](../WIDGETS.md). |
| `egui::Window::new(title).show(ctx, ..)` | `ui.window(title, style, \|ui\| ..)` | |
| `ScrollArea::vertical().show(ui, ..)` / `egui_extras::TableBuilder` | `ScrollArea::vertical/horizontal/both().show(ui, ..)` / `Table::new(id).columns(..).show(ui, &mut state, n, ..)` | `ScrollArea` auto-persists state with 2D scrollbars; `Table` virtualizes 100k+ rows with sorting, resizing & row context menus. |
| `ui.push_id(id, ..)` / `Id` | `ui.key(u64)` before a widget, or `ui.scope("name", \|ui\| ..)` | Identity otherwise comes from the call site and order. See [guide §9](../../GUIDE.md#9-identity-in-dynamic-layouts). |
| `ui.painter()` / custom `Widget` | `impl Widget<M>` for builders, or `CustomWidget` for custom painting | See [guide §6](../../GUIDE.md#6-custom-widgets). |
| `ctx.request_repaint()` / `request_repaint_after` | Usually not needed. Use `Signal::set`, `App::wake_in(dur)` or `App::request_repaint(id)`. | IRUI redraws on input, signal writes and timers, and only the changed rectangles. |
| `egui_kittest::Harness` | `TestHarness` (`click_text`, `type_text`, `find_access`, `a11y_snapshot`) | Built in. See [Testing](../../TESTING.md). |
| `Color32::from_rgb(r, g, b)` | `Color::rgb(r, g, b)`, `Color::from([r, g, b])` | |
| `vec2(w, h)` / `[w, h].into()` | `Size::new(w, h)` / `(w, h).into()` / `[w, h].into()` | |

## Things that work differently

- **Styling is per widget, not a global `Visuals`.** Pass a `Style`
  (`Style::default().bg(..).padding_all(..)`) to `row`, `column`, `*_styled`
  methods or a builder's `.style(..)`. App-wide light and dark themes:
  `ui.set_theme(Theme::light())` or `App::set_theme(..)`, like egui's `ctx.set_visuals(..)`.
- **Clicks hit-test last frame's layout**, like egui. A widget that first
  appears this frame responds from the next frame on.
- **Messages are optional.** egui has none. If you want Elm-style updates,
  implement `Program` instead of `ImmediateApp` and use
  `ui.add(Button::new("+").on_press(Msg::Inc))`. Both styles mix in one view.
- **Coordinates are logical pixels**, like egui's points. The window runners
  scale to the display's DPI.
