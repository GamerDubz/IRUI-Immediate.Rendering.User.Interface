//! # irui-backend-gpu — IRUI Layer 4, GPU targets
//!
//! The wgpu instanced-quad renderer (`gpu`, usable offscreen/windowless)
//! and its winit runner (`runner`), plus the vello scene backend
//! (`vello_gpu_backend`). Split out of the single `irui` crate's
//! `gpu.rs` by ROADMAP P1.1 slice 4 (behaviour unchanged); the `irui`
//! facade re-exports every item at its original path. Behind the common
//! `IRUIBackend` trait is P1.4.

#[cfg(feature = "renderer")]
pub mod gpu;
#[cfg(feature = "window")]
pub mod runner;
#[cfg(feature = "vello")]
pub mod vello_gpu_backend;
