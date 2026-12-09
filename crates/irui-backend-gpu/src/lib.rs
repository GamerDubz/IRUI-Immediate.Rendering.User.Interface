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
pub(crate) mod wgpu31 {
    macro_rules! texture_descriptor {
        ($($fields:tt)*) => {
            wgpu::TextureDescriptor { $($fields)* texture_binding_view_dimension: None }
        };
    }
    include!("wgpu_resources.rs");
    include!("wgpu_surface.rs");
}

// The published Vello and Glyphon use wgpu 30, so their handles stay within
// this module's API. Both versions share the same device and readback code.
#[cfg(any(
    feature = "vello",
    all(
        test,
        feature = "renderer",
        feature = "shaped-text",
        feature = "glyphon-eval"
    )
))]
pub(crate) mod wgpu30 {
    use ::wgpu30 as wgpu;
    macro_rules! texture_descriptor {
        ($($fields:tt)*) => { wgpu::TextureDescriptor { $($fields)* } };
    }
    include!("wgpu_resources.rs");
    #[cfg(feature = "vello")]
    include!("wgpu_surface.rs");
}
#[cfg(feature = "window")]
pub mod runner;
#[cfg(feature = "vello")]
pub mod vello_gpu_backend;
