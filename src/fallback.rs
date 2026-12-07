//! Automatic GPU→CPU fallback (P1.5): one binary, runtime choice.
//!
//! [`FallbackDevice`] tries the wgpu renderer first and falls back to
//! the tiny-skia CPU device (device-level composition for offscreen /
//! embedded hosts). [`run_windowed_auto`] probes GPU availability
//! with a 1×1 offscreen renderer *before* opening a window — the
//! wgpu runner swallows init failure as a clean loop exit with the
//! model consumed, so it cannot be the fallback trigger. Documented
//! limit: a surface that fails *after* a successful probe still ends
//! via the wgpu runner's own error path; the probe covers the
//! "GPU unavailable" case (no adapter/device) that fallback exists for.

use irui_core::Size;

#[cfg(all(feature = "window", feature = "tiny-skia"))]
use irui_backend_cpu::tiny_skia_backend::TinySkiaDevice;
#[cfg(all(feature = "window", any(feature = "tiny-skia", feature = "softbuffer")))]
use irui_backend_gpu::gpu::WgpuRenderer;
#[cfg(all(feature = "window", feature = "tiny-skia"))]
use irui_core::backend::{Frame, IRUIBackend};
#[cfg(all(feature = "window", feature = "tiny-skia"))]
use irui_core::render::{DisplayItem, GpuDevice};
#[cfg(all(feature = "window", feature = "tiny-skia"))]
use irui_frontends::ui::FrameInput;

/// Offscreen device that prefers the GPU and falls back to the
/// tiny-skia CPU device when no adapter/device can be created.
#[cfg(all(feature = "window", feature = "tiny-skia"))]
pub enum FallbackDevice {
    Gpu(Box<WgpuRenderer>),
    Cpu(Box<TinySkiaDevice>),
}

#[cfg(all(feature = "window", feature = "tiny-skia"))]
impl FallbackDevice {
    /// Try GPU offscreen at `width`×`height`; CPU on any failure.
    pub fn new_offscreen(width: u32, height: u32) -> Self {
        Self::from_gpu_result(WgpuRenderer::new_offscreen(width, height), width, height)
    }

    /// Split out so the fallback branch is testable without forcing
    /// a hardware failure.
    pub fn from_gpu_result(gpu: Result<WgpuRenderer, String>, width: u32, height: u32) -> Self {
        match gpu {
            Ok(dev) => Self::Gpu(Box::new(dev)),
            Err(_) => Self::Cpu(Box::new(TinySkiaDevice::new(width, height))),
        }
    }

    pub fn is_gpu(&self) -> bool {
        matches!(self, Self::Gpu(_))
    }
}

#[cfg(all(feature = "window", feature = "tiny-skia"))]
impl GpuDevice for FallbackDevice {
    fn draw(
        &mut self,
        batches: &[irui_core::render::Batch],
        items: &[DisplayItem],
        interner: &irui_core::core::Interner,
    ) {
        match self {
            Self::Gpu(d) => GpuDevice::draw(&mut **d, batches, items, interner),
            Self::Cpu(d) => GpuDevice::draw(&mut **d, batches, items, interner),
        }
    }
}

#[cfg(all(feature = "window", feature = "tiny-skia"))]
impl IRUIBackend for FallbackDevice {
    type Error = String;
    type Input = FrameInput;
    fn render_frame(&mut self, frame: &Frame<'_>) -> Result<(), String> {
        match self {
            // CpuRenderer-style infallible adapters map to String::Ok.
            Self::Gpu(d) => d.render_frame(frame),
            Self::Cpu(d) => d.render_frame(frame).map_err(|e| match e {}),
        }
    }
    fn poll_events(&mut self, out: &mut Vec<Self::Input>) -> Result<(), String> {
        match self {
            Self::Gpu(d) => d.poll_events(out),
            Self::Cpu(d) => d.poll_events(out).map_err(|e| match e {}),
        }
    }
}

/// The minimal entry point (P1.6 happy path): run a `Program` in a
/// window. With `softbuffer` compiled in this dispatches through
/// [`run_windowed_auto`] (GPU probed at startup, CPU fallback);
/// without it, the wgpu runner directly.
#[cfg(feature = "window")]
pub fn run<P: irui_frontends::ui::Program>(
    model: P::Model,
    title: &str,
    size: Size,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(feature = "softbuffer")]
    {
        run_windowed_auto::<P>(model, title, size)
    }
    #[cfg(not(feature = "softbuffer"))]
    {
        irui_backend_gpu::runner::run_windowed::<P>(model, title, size)
    }
}

/// Run the windowed app, choosing GPU or CPU at runtime: probe with a
/// 1×1 offscreen wgpu renderer; if that fails (no adapter/device),
/// run the softbuffer CPU runner instead. Same binary, same features.
#[cfg(all(feature = "window", feature = "softbuffer"))]
pub fn run_windowed_auto<P: irui_frontends::ui::Program>(
    model: P::Model,
    title: &str,
    size: Size,
) -> Result<(), Box<dyn std::error::Error>> {
    match WgpuRenderer::new_offscreen(1, 1) {
        Ok(_) => irui_backend_gpu::runner::run_windowed::<P>(model, title, size),
        Err(_) => irui_backend_cpu::softbuffer_runner::run_windowed_cpu::<P>(model, title, size),
    }
}

#[cfg(all(test, feature = "window", feature = "tiny-skia"))]
mod tests {
    use super::*;
    use irui_core::core::{Color, Interner, Rect};

    #[test]
    fn forced_gpu_failure_falls_back_to_cpu_and_renders() {
        let mut dev = FallbackDevice::from_gpu_result(Err("no gpu".to_owned()), 32, 32);
        assert!(!dev.is_gpu());
        let inr = Interner::new();
        let items = [DisplayItem::Rect {
            rect: Rect::new(2.0, 2.0, 10.0, 10.0),
            color: Color::rgb(200, 30, 30),
            radius: 0.0,
            border: None,
        }];
        let frame = Frame {
            items: &items,
            batches: &[],
            interner: &inr,
            damage_rects: &[],
        };
        dev.render_frame(&frame).expect("cpu fallback renders");
        match &dev {
            FallbackDevice::Cpu(cpu) => {
                assert_eq!(cpu.frames, 1);
                assert_eq!(
                    cpu.framebuffer_argb()[5 * 32 + 5],
                    Color::rgb(200, 30, 30).to_argb()
                );
            }
            FallbackDevice::Gpu(_) => panic!("expected CPU fallback variant"),
        }
    }

    #[test]
    fn gpu_path_renders_when_adapter_exists() {
        let Ok(mut dev) = WgpuRenderer::new_offscreen(32, 32)
            .map(|d| FallbackDevice::from_gpu_result(Ok(d), 32, 32))
        else {
            return;
        };
        assert!(dev.is_gpu());
        let inr = Interner::new();
        let frame = Frame {
            items: &[],
            batches: &[],
            interner: &inr,
            damage_rects: &[],
        };
        dev.render_frame(&frame).expect("gpu renders");
    }
}
