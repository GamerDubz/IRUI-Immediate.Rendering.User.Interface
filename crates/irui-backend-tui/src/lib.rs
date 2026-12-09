//! # irui-backend-tui — IRUI Layer 4, terminal target
//!
//! ANSI `TerminalDevice` (cell-diffed present, UAX#14 wrapping) over
//! the same batched scene as every other backend, plus a crossterm
//! input runner (`run_tui`, feature `crossterm`) sharing the layout
//! tree and keyboard navigation. The `irui` facade re-exports
//! the terminal device and runner.
#![cfg_attr(docsrs, feature(doc_cfg))]
#![warn(missing_docs)]

pub mod terminal;
pub use terminal::TerminalDevice;

#[cfg(feature = "crossterm")]
pub mod runner;
#[cfg(feature = "crossterm")]
pub use runner::run_tui;
