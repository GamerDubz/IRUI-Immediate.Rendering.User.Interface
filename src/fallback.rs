//! Automatic GPU→CPU fallback: offscreen `FallbackDevice` and windowed runtime probe.

#[cfg(all(feature = "window", any(feature = "tiny-skia", feature = "softbuffer")))]
use irui_backend_gpu::gpu::WgpuRenderer;
use irui_core::Size;
#[cfg(all(feature = "window", feature = "tiny-skia"))]
use {
    irui_backend_cpu::tiny_skia_backend::TinySkiaDevice,
    irui_core::backend::{Frame, IRUIBackend},
    irui_core::render::{Batch, DisplayItem, GpuDevice},
    irui_frontends::ui::FrameInput,
};

#[cfg(all(feature = "window", feature = "tiny-skia"))]
pub enum FallbackDevice {
    Gpu(Box<WgpuRenderer>),
    Cpu(Box<TinySkiaDevice>),
}

#[cfg(all(feature = "window", feature = "tiny-skia"))]
impl FallbackDevice {
    pub fn new_offscreen(w: u32, h: u32) -> Self {
        Self::from_gpu_result(WgpuRenderer::new_offscreen(w, h), w, h)
    }
    pub fn from_gpu_result(gpu: Result<WgpuRenderer, String>, w: u32, h: u32) -> Self {
        match gpu {
            Ok(d) => Self::Gpu(Box::new(d)),
            Err(_) => Self::Cpu(Box::new(TinySkiaDevice::new(w, h))),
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
        batches: &[Batch],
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
    fn fallback_renders_cpu_and_optional_gpu() {
        let mut dev = FallbackDevice::from_gpu_result(Err("no gpu".into()), 32, 32);
        assert!(!dev.is_gpu());
        let inr = Interner::new();
        let items = [DisplayItem::Rect {
            rect: Rect::new(2.0, 2.0, 10.0, 10.0),
            color: Color::rgb(200, 30, 30),
            radius: 0.0,
            border: None,
        }];
        dev.render_frame(&Frame {
            items: &items,
            batches: &[],
            interner: &inr,
            damage_rects: &[],
        })
        .unwrap();
        let FallbackDevice::Cpu(cpu) = &dev else {
            panic!("expected CPU")
        };
        assert_eq!(
            (cpu.frames, cpu.framebuffer_argb()[5 * 32 + 5]),
            (1, Color::rgb(200, 30, 30).to_argb())
        );
        if let Ok(d) = WgpuRenderer::new_offscreen(32, 32) {
            let mut gpu = FallbackDevice::from_gpu_result(Ok(d), 32, 32);
            assert!(gpu.is_gpu());
            gpu.render_frame(&Frame {
                items: &[],
                batches: &[],
                interner: &inr,
                damage_rects: &[],
            })
            .unwrap();
        }
    }
}
