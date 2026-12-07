//! # irui-layout — IRUI Layer 3, swappable solver plugins
//!
//! Text/layout engines behind the `irui-core` seams: cosmic-text shaping
//! (`shaped-text`), parley measurement (`parley-text`), the ropey editor
//! buffer (`rope`) and the taffy whole-tree solver (`taffy-layout`).
//! Extracted from the single `irui` crate by ROADMAP P1.1 slice 2
//! (behaviour unchanged); the `irui` facade re-exports every item at its
//! original path. The built-in flex/grid solver stays in `irui-core` as
//! the dependency-free default.

#[cfg(feature = "parley-text")]
pub mod parley_text;
#[cfg(feature = "rope")]
pub mod rope_editor;
#[cfg(feature = "shaped-text")]
pub mod shaping;
#[cfg(feature = "taffy-layout")]
pub mod taffy_layout;
