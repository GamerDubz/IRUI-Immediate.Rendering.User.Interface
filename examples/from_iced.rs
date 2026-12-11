//! Iced's counter, ported to IRUI two ways: with `irui::application`
//! (Iced's function style) and with a `Program` impl (Iced's trait style).
//! See docs/migrating/from-iced.md for the side-by-side walkthrough.
//!
//! Headless (clicks "+" twice and "-" once, prints the count):
//!   cargo run --example from_iced
//! In a window:
//!   cargo run --features window --example from_iced -- --window
use irui::prelude::*;
use irui::widget::{button, text};

// Iced: `#[derive(Debug, Clone)] enum Message { .. }`. Unchanged.
#[derive(Debug, Clone)]
enum Message {
    Increment,
    Decrement,
}

// Iced: `fn update(value: &mut i64, message: Message)`. Unchanged.
fn update(value: &mut i64, message: Message) {
    match message {
        Message::Increment => *value += 1,
        Message::Decrement => *value -= 1,
    }
}

// Iced: `fn view(value: &i64) -> Column<Message> {
//            column![button("+").on_press(..), text(value).size(50), button("-").on_press(..)] }`
// IRUI: the view adds widgets to a `Ui` instead of returning a tree.
fn view(value: &i64, ui: &mut Ui<'_, Message>) {
    ui.column(
        Style::default()
            .padding_all(20.0)
            .gap(10.0)
            .align(Align::Center),
        |ui| {
            ui.add(button("+").on_press(Message::Increment));
            ui.add(text(value).size(50.0));
            ui.add(button("-").on_press(Message::Decrement));
        },
    );
}

fn main() {
    // Iced: `iced::application(i64::default, update, view).window_size((300.0, 300.0))`
    let app = irui::application(i64::default, update, view)
        .title("Counter")
        .window_size((300.0, 300.0))
        .theme(Theme::dark());

    #[cfg(feature = "window")]
    if std::env::args().any(|a| a == "--window") {
        // Iced: `.run()`
        app.run().unwrap();
        return;
    }

    let mut h = app.into_harness();
    h.click_text("+");
    h.click_text("+");
    h.click_text("-");
    println!("count: {}", h.app.model.state());
    assert_eq!(*h.app.model.state(), 1);
}
