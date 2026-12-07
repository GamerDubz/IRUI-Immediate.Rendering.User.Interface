//! # irui-backend-cpu — IRUI Layer 4, CPU targets
//!
//! Damage-scoped tiny-skia device, vello_cpu scene device, and the
//! softbuffer/winit CPU window runner. Extracted from the single
//! `irui` crate by ROADMAP P1.1 slice 4 (behaviour unchanged; the
//! built-in `CpuRenderer` stays in `irui-core::render`); the `irui`
//! facade re-exports every item at its original path. Automatic
//! GPU→CPU fallback is P1.5.

#[cfg(feature = "softbuffer")]
pub mod softbuffer_runner;
#[cfg(feature = "tiny-skia")]
pub mod tiny_skia_backend;
#[cfg(feature = "vello-cpu")]
pub mod vello_backend;
