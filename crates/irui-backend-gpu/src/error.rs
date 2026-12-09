//! Error type for the GPU backends.

use std::fmt;

/// Why a GPU renderer could not be created or read back.
///
/// Returned by [`WgpuRenderer`](crate::gpu::WgpuRenderer) and, with the
/// `vello` feature, `VelloDevice`. The underlying wgpu or vello error is
/// kept as the [`source`](std::error::Error::source) where there is one.
#[derive(Debug)]
#[non_exhaustive]
pub enum GpuError {
    /// No adapter matched the request (no GPU, or none compatible with the surface).
    RequestAdapter(Box<dyn std::error::Error + Send + Sync>),
    /// The adapter refused to open a device.
    RequestDevice(Box<dyn std::error::Error + Send + Sync>),
    /// The window could not provide a wgpu surface.
    CreateSurface(wgpu::CreateSurfaceError),
    /// The surface offers none of the texture formats this renderer can draw to.
    NoSurfaceFormat,
    /// Readback was asked of a renderer that draws to a window, not a texture.
    NotOffscreen,
    /// Mapping the readback buffer failed.
    BufferMap(Box<dyn std::error::Error + Send + Sync>),
    /// The GPU did not finish the readback before the deadline.
    ReadbackTimedOut,
    /// The readback callback was dropped before it reported a result.
    ReadbackCancelled,
    /// Vello could not build its renderer.
    #[cfg(feature = "vello")]
    Vello(vello::Error),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RequestAdapter(e) => write!(f, "no suitable GPU adapter: {e}"),
            Self::RequestDevice(e) => write!(f, "GPU device request failed: {e}"),
            Self::CreateSurface(e) => write!(f, "could not create a window surface: {e}"),
            Self::NoSurfaceFormat => f.write_str("the surface supports no usable texture format"),
            Self::NotOffscreen => f.write_str("not an offscreen renderer"),
            Self::BufferMap(e) => write!(f, "readback buffer map failed: {e}"),
            Self::ReadbackTimedOut => f.write_str("GPU readback timed out"),
            Self::ReadbackCancelled => f.write_str("GPU readback was cancelled"),
            #[cfg(feature = "vello")]
            Self::Vello(e) => write!(f, "vello renderer failed: {e}"),
        }
    }
}

impl std::error::Error for GpuError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::RequestAdapter(e) => Some(e.as_ref()),
            Self::RequestDevice(e) => Some(e.as_ref()),
            Self::CreateSurface(e) => Some(e),
            Self::BufferMap(e) => Some(e.as_ref()),
            #[cfg(feature = "vello")]
            Self::Vello(e) => Some(e),
            _ => None,
        }
    }
}
