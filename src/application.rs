//! Iced-style apps built from plain functions.
//!
//! [`application`] takes the same three pieces as `iced::application`: a
//! function that creates the state, an `update` function and a `view`
//! function. It saves writing a [`Program`] impl for small apps.
//!
//! ```no_run
//! use irui::prelude::*;
//! use irui::widget::{button, text};
//!
//! #[derive(Debug, Clone)]
//! enum Message { Increment }
//!
//! fn update(value: &mut u64, message: Message) {
//!     match message { Message::Increment => *value += 1 }
//! }
//!
//! fn view(value: &u64, ui: &mut Ui<'_, Message>) {
//!     ui.add(text(value));
//!     ui.add(button("+").on_press(Message::Increment));
//! }
//!
//! # #[cfg(feature = "window")]
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     irui::application(u64::default, update, view).title("Counter").run()
//! }
//! # #[cfg(not(feature = "window"))] fn main() {}
//! ```
//!
//! The view gets `&State` (like Iced) plus the [`Ui`] to add widgets to,
//! instead of returning an element tree.

use std::marker::PhantomData;

use crate::core::Size;
use crate::effect::Task;
use crate::ui::{App, Program, TestHarness, Ui};

/// An app made of a state value and `update`/`view` functions. Created by
/// [`application`]; it is its own [`Program`] and model.
pub struct Application<S, M, U, V, R = ()> {
    state: S,
    update: U,
    view: V,
    title: String,
    size: Size,
    _msg: PhantomData<fn(M) -> R>,
}

/// Creates an [`Application`] from a function that builds the initial state,
/// an `update` function and a `view` function, like `iced::application`.
///
/// `update` may return `()` or a [`Task`] for follow-up work, as in Iced.
pub fn application<S, M, U, V, R>(
    boot: impl FnOnce() -> S,
    update: U,
    view: V,
) -> Application<S, M, U, V, R>
where
    M: Clone,
    U: Fn(&mut S, M) -> R,
    R: Into<Task<M>>,
    V: Fn(&S, &mut Ui<'_, M>),
{
    Application {
        state: boot(),
        update,
        view,
        title: "IRUI".to_owned(),
        size: Size::new(800.0, 600.0),
        _msg: PhantomData,
    }
}

impl<S, M, U, V, R> Application<S, M, U, V, R>
where
    M: Clone,
    U: Fn(&mut S, M) -> R,
    R: Into<Task<M>>,
    V: Fn(&S, &mut Ui<'_, M>),
{
    /// Sets the window title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Sets the initial window size in logical pixels; accepts a [`Size`],
    /// `(w, h)` or `[w, h]`.
    pub fn window_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }

    /// The current state.
    pub fn state(&self) -> &S {
        &self.state
    }

    /// The current state, mutably.
    pub fn state_mut(&mut self) -> &mut S {
        &mut self.state
    }

    /// A headless [`App`] at the configured size, for rendering to a file or
    /// driving by hand.
    pub fn into_app(self) -> App<Self> {
        let size = self.size;
        App::new(self, size)
    }

    /// A headless [`TestHarness`] at the configured size.
    pub fn into_harness(self) -> TestHarness<Self> {
        let size = self.size;
        TestHarness::new(self, size)
    }

    /// Opens a window and runs the app until it is closed.
    #[cfg(feature = "window")]
    pub fn run(self) -> Result<(), Box<dyn std::error::Error>>
    where
        Self: 'static,
    {
        let (title, size) = (self.title.clone(), self.size);
        crate::run::<Self>(self, &title, size)
    }
}

impl<S, M, U, V, R> Program for Application<S, M, U, V, R>
where
    M: Clone,
    U: Fn(&mut S, M) -> R,
    R: Into<Task<M>>,
    V: Fn(&S, &mut Ui<'_, M>),
{
    type Model = Self;
    type Msg = M;
    fn update(app: &mut Self, msg: M) -> Task<M> {
        (app.update)(&mut app.state, msg).into()
    }
    fn view(app: &mut Self, ui: &mut Ui<'_, M>) {
        (app.view)(&app.state, ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::{button, text};

    #[derive(Debug, Clone)]
    enum Message {
        Increment,
    }
    fn update(value: &mut u64, m: Message) {
        match m {
            Message::Increment => *value += 1,
        }
    }
    fn view(value: &u64, ui: &mut Ui<'_, Message>) {
        ui.add(text(value));
        ui.add(button("+").on_press(Message::Increment));
    }

    #[test]
    fn update_can_return_a_task() {
        let mut h = application(
            u64::default,
            |value: &mut u64, Message::Increment| {
                *value += 1;
                if *value == 1 {
                    Task::done(Message::Increment)
                } else {
                    Task::none()
                }
            },
            view,
        )
        .into_harness();
        assert!(h.click_text("+"));
        h.app.run_effects();
        assert_eq!(*h.app.model.state(), 2);
    }

    #[test]
    fn counter_from_functions() {
        let mut h = application(u64::default, update, view)
            .window_size((200.0, 100.0))
            .into_harness();
        assert!(h.click_text("+"));
        assert!(h.click_text("+"));
        assert_eq!(*h.app.model.state(), 2);
        assert!(h.texts().iter().any(|t| t == "2"));
    }
}
