//! # irui-backend-tui — IRUI Layer 4, terminal target
//!
//! ANSI `TerminalDevice` (cell-diffed present, UAX#14 wrapping) over
//! the same batched scene as every other backend, plus a crossterm
//! input runner (`run_tui`, feature `crossterm`) sharing the layout
//! tree and keyboard navigation. Extracted/moved from
//! `irui_core::render` by ROADMAP P2.2; the `irui` facade re-exports
//! `TerminalDevice`/`run_tui` at their original paths. Pixel mode
//! (softbuffer) stays in `irui-backend-cpu` — same layout tree,
//! already behind `IRUIBackend` (P1.5); `fontdue` was evaluated and
//! not adopted (bitmap + cosmic raster paths already cover it).

pub mod terminal;
pub use terminal::TerminalDevice;

#[cfg(feature = "crossterm")]
pub mod runner;
#[cfg(feature = "crossterm")]
pub use runner::run_tui;
