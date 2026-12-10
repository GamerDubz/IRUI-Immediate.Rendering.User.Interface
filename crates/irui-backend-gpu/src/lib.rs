//! # irui-backend-gpu — IRUI Layer 4, GPU target
//!
//! The wgpu instanced-quad renderer (`gpu`, usable offscreen/windowless)
//! and its winit runner (`runner`). The `irui` facade re-exports these.
#![cfg_attr(docsrs, feature(doc_cfg))]
#![warn(missing_docs)]

#[cfg(feature = "renderer")]
mod error;
#[cfg(feature = "renderer")]
pub use error::GpuError;
#[cfg(feature = "renderer")]
pub mod gpu;
#[cfg(feature = "window")]
pub mod runner;
#[cfg(feature = "renderer")]
pub(crate) mod wgpu_resources;
