//! The types most apps need, in one import.
//!
//! ```
//! use irui::prelude::*;
//! ```
//!
//! This brings in the app model ([`Program`], [`App`], [`Ui`], and the
//! [`Command`] and [`Subscription`] effects `Program` returns), styling and
//! geometry, themes, signals, and the test harness. Everything else stays under its
//! module path (`irui::render`, `irui::tree`, ...) so a glob import does not
//! pull hundreds of names into scope. The prelude only grows in minor
//! releases, and removing a name from it is a breaking change (see
//! [the stability policy](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/blob/main/docs/STABILITY.md)).

pub use crate::anim::{Easing, Spring};
pub use crate::core::{
    Align, Color, Direction, Edges, Justify, KeyAction, NodeId, Point, Rect, Signal, Size, Style,
    TextEditor,
};
pub use crate::effect::{AbortHandle, Command, Subscription};
pub use crate::text_doc::Lines;
pub use crate::text_edit::EditCommand;
pub use crate::theme::{Theme, ThemeMode};
pub use crate::tree::{AccessInfo, AccessRole, CustomWidget, WidgetEvent};
pub use crate::ui::{App, FrameInput, Program, ScrollController, TestHarness, TextView, Ui};

#[cfg(feature = "window")]
pub use crate::run;
