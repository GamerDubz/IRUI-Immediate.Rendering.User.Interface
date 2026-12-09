//! # irui-backend-gpu — IRUI Layer 4, GPU targets
//!
//! The wgpu instanced-quad renderer (`gpu`, usable offscreen/windowless)
//! and its winit runner (`runner`), plus the vello scene backend
//! (`vello_gpu_backend`). The `irui` facade re-exports these backends.
#![cfg_attr(docsrs, feature(doc_cfg))]
#![warn(missing_docs)]

#[cfg(feature = "renderer")]
mod error;
#[cfg(feature = "renderer")]
pub use error::GpuError;
#[cfg(feature = "renderer")]
pub mod gpu;
#[cfg(feature = "renderer")]
mod readback;
#[cfg(feature = "window")]
pub mod runner;
#[cfg(feature = "vello")]
pub mod vello_gpu_backend;
