//! # irui-frontends — IRUI Layer 1, the Rust front-end
//!
//! Immediate/Elm API: `Ui` + widgets, `Program`/`App` frame pipeline,
//! app-shape adapters (`ImmediateApp`, `ViewProgram`, AccessKit builders)
//! and the normalized `UiEventsInput` accumulator. Extracted from the
//! single `irui` crate by ROADMAP P1.1 slice 3 (behaviour unchanged);
//! the `irui` facade re-exports every item at its original path.
//! `FrameInput` lives here in `ui`, which is what lets `input` sit in
//! this crate instead of cycling through the facade.

/// Crate version (kept in lockstep with the workspace crates; the
/// AccessKit tree builder reports it as the toolkit version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod extend;
#[cfg(feature = "html")]
pub mod html;
#[cfg(feature = "ui-events")]
pub mod input;
mod perfetto;
pub mod ui;
