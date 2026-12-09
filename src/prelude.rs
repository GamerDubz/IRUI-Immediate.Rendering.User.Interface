//! The types most apps need, in one import.
//!
//! ```
//! use irui::prelude::*;
//! ```
//!
//! This brings in the app model ([`Program`], [`App`], [`Ui`]), styling and
//! geometry, signals, and the test harness. Everything else stays under its
//! module path (`irui::render`, `irui::tree`, ...) so a glob import does not
//! pull hundreds of names into scope. The prelude only grows in minor
//! releases, and removing a name from it is a breaking change (see
//! [the stability policy](https://github.com/QromaDigital/IRUI-ImmediateRenderingUserInterface/blob/main/docs/STABILITY.md)).

pub use crate::anim::{Easing, Spring};
pub use crate::core::{
    Align, Color, Direction, Edges, Justify, KeyAction, NodeId, Point, Rect, Signal, Size, Style,
    TextEditor,
};
pub use crate::extend::{Immediate, ImmediateApp, NoMsg};
pub use crate::tree::{AccessInfo, AccessRole, CustomWidget, WidgetEvent};
pub use crate::ui::{App, FrameInput, Program, ScrollController, TestHarness, Ui};
pub use crate::widget::{Button, Checkbox, Label, Response, Slider, TextEdit, Widget};

#[cfg(feature = "window")]
pub use crate::run;
