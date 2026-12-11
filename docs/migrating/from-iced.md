# Coming from Iced

IRUI's `Program` is the Elm architecture Iced uses: a model, a `Message`
enum, `update` and `view`. Your `Message` type and `update` function port
unchanged. The difference is `view`. Iced's view returns an element tree,
while IRUI's view adds widgets to a `Ui` it is handed, immediate-mode style.
IRUI then hashes that tree, skips layout and paint for parts that didn't
change, and sleeps between inputs.

The complete port of Iced's counter is
[`examples/from_iced.rs`](../../examples/from_iced.rs):

```sh
cargo run --example from_iced                              # headless, prints the result
cargo run --features window --example from_iced -- --window
```

## The app, side by side

<table>
<tr><th>Iced</th><th>IRUI</th></tr>
<tr><td>

```rust
use iced::widget::{button, column, text, Column};


#[derive(Debug, Clone)]
enum Message { Increment, Decrement }

fn update(value: &mut i64, message: Message) {
    match message {
        Message::Increment => *value += 1,
        Message::Decrement => *value -= 1,
    }
}

fn view(value: &i64) -> Column<Message> {
    column![
        button("+").on_press(Message::Increment),
        text(value).size(50),
        button("-").on_press(Message::Decrement),
    ]
    .padding(20)
    .spacing(10)
}

pub fn main() -> iced::Result {
    iced::application(i64::default, update, view)
        .window_size((300.0, 300.0))
        .run()
}
```

</td><td>

```rust
use irui::prelude::*;
use irui::widget::{button, text};

#[derive(Debug, Clone)]
enum Message { Increment, Decrement }

fn update(value: &mut i64, message: Message) {
    match message {
        Message::Increment => *value += 1,
        Message::Decrement => *value -= 1,
    }
}

fn view(value: &i64, ui: &mut Ui<'_, Message>) {
    ui.column(Style::default().padding_all(20.0).gap(10.0), |ui| {
        ui.add(button("+").on_press(Message::Increment));
        ui.add(text(value).size(50.0));
        ui.add(button("-").on_press(Message::Decrement));
    });
}



pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    irui::application(i64::default, update, view)
        .window_size((300.0, 300.0))
        .run()
}
```

</td></tr>
</table>

`window` is enabled by default, so `cargo add irui` is enough for `.run()`.

For bigger apps, implement the `Program` trait instead of passing functions:

```rust
struct Counter;
impl Program for Counter {
    type Model = i64;
    type Msg = Message;
    fn update(value: &mut i64, msg: Message) -> Task<Message> {
        update(value, msg);
        Task::none()
    }
    fn view(value: &mut i64, ui: &mut Ui<'_, Message>) { /* ... */ }
}
// irui::run::<Counter>(0, "Counter", Size::new(300.0, 300.0))
```

## What maps to what

| Iced | IRUI | Notes |
| --- | --- | --- |
| `iced::application(boot, update, view).run()` | `irui::application(boot, update, view).run()` | `.title(..)`, `.window_size(..)`, `.theme(..)`, `.theme_fn(..)`, `.subscription(..)`, `.run_tui()`, `.run_native()`, and `.into_harness()` all work on the builder. |
| `fn view(&State) -> Element<Message>` | `fn view(&State, ui: &mut Ui<'_, Message>)` | Add widgets to `ui` in order. You can use `if`, `for` and `match` around them directly. |
| `column![a, b]` / `row![a, b]` | `ui.column(style, \|ui\| { ..; .. })` / `ui.row(..)` | |
| `.padding(20)` / `.spacing(10)` | `Style::default().padding_all(20.0).gap(10.0)` | `.padding([8.0, 4.0].into())` works too. |
| `Length::Fill` / `Length::Fixed(w)` | `.grow(1.0)` / `.width(w)` | |
| `.align_x(Center)` | `.align(Align::Center)` on the parent | |
| `container(content)` | `ui.container(style, \|ui\| ..)` | |
| `button("+").on_press(Msg)` / `on_press_maybe(opt)` | the same, inside `ui.add(..)` | A button with no `on_press` stays **enabled** in IRUI. Use `on_press_maybe(None)` or `.enabled(false)` to disable it. |
| `text(value).size(50)` | `ui.add(text(value).size(50.0))`, or `ui.label(&value.to_string())` | |
| `checkbox(v).label("x").on_toggle(Msg::T)` | the same, inside `ui.add(..)` | |
| `slider(0.0..=100.0, v, Msg::V).step(1.0)` | the same, inside `ui.add(..)` | |
| `text_input("placeholder", &v).on_input(Msg::Changed)` | the same, inside `ui.add(..)` | `.on_submit(Msg::Submit)` is also supported. |
| `scrollable(..)` | `ScrollArea::vertical/horizontal/both().show(ui, ..)` or `Table::new(..)` / `ui.virtual_scroll(..)` | Auto-persisted smooth 2D scrolling; `Table` and `virtual_scroll` only build visible rows. |
| `Task<Message>` returned from `update` | `Task<Message>` (`none`, `done`, `perform`, `batch`, `map`, `abortable`...) | With `irui::application`, `update` may return `()` or a `Task`, as in Iced. See `examples/effects.rs`. |
| `Subscription` (`time::every`) | `application(...).subscription(\|s\| ..)` or `Program::subscription` returning `Subscription::every(period, msg)` | |
| `Theme::Dark` / `.theme(..)` | `application(...).theme(Theme::dark())`, `.theme_fn(\|s\| ..)`, or `ui.set_theme(..)` | |
| `iced_test::simulator` | `TestHarness` (`click_text`, `type_text`, `find_access`, `a11y_snapshot`) | Built in. See [Testing](../../TESTING.md). |
| `widget::Id` / `keyed_column` | `ui.key(u64)` before a widget, or `ui.scope("name", \|ui\| ..)` | Identity otherwise comes from the call site and order. |

## Things that work differently

- **The view is called with `&mut Model` when you implement `Program`**, and
  with `&State` through `irui::application`. Keep mutations in `update` if you
  want Iced's discipline. IRUI also lets widgets change state inline
  (`if ui.button("+") { m.count += 1 }`), which you can mix with messages in
  the same view.
- **Messages run after the view**, in the order they were queued, then the
  next frame shows the result. Iced works the same way.
- **No `Element` type, so no `.map()` on subviews.** To reuse a view that
  emits a different message type, pass a closure that builds the parent's
  message, or call the child view with the parent's `Ui` and message enum.
