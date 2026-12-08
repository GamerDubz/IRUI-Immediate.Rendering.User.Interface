//! Core backend seam (frozen at P1.2, widened at P1.4 to carry the
//! exact inputs backends consume). Types are core-owned: the scene
//! slice every backend draws today (cf. `GpuDevice::draw`) plus
//! damage rects. The ROADMAP sketch's `accesskit::TreeUpdate`
//! parameter is deferred (accesskit is wasm-clean per the P1.2 probe,
//! but core stays dependency-free; it joins when a backend needs it)
//! and `FrameInput` stays a front-end type behind the associated
//! `Input`.

use crate::core::{Interner, Rect};
use crate::render::{Batch, CpuRenderer, DisplayItem};
use alloc::vec::Vec;

/// One frame's worth of backend input: the batched scene plus the
/// damage to repaint. Mirrors the `GpuDevice::draw` call `App` makes
/// today, so existing backends implement `IRUIBackend` by delegating.
pub struct Frame<'a> {
    pub items: &'a [DisplayItem],
    pub batches: &'a [Batch],
    pub interner: &'a Interner,
    pub damage_rects: &'a [Rect],
}

/// Universal contract implemented by every Layer 4 target backend.
pub trait IRUIBackend {
    type Error;
    type Input;
    fn render_frame(&mut self, frame: &Frame<'_>) -> Result<(), Self::Error>;
    fn poll_events(&mut self, out: &mut Vec<Self::Input>) -> Result<(), Self::Error>;
}

/// Built-in CPU rasterizer behind the Layer-4 contract (P1.5).
/// `Input = ()`: core owns no event source — front-end runners feed
/// `FrameInput` through `App`, not through the device. An empty
/// damage list means "paint the whole frame" (the inherent
/// `render` treats empty damage as a no-op).
impl IRUIBackend for CpuRenderer {
    type Error = core::convert::Infallible;
    type Input = ();
    fn render_frame(&mut self, frame: &Frame<'_>) -> Result<(), Self::Error> {
        let full = [Rect::new(0.0, 0.0, self.w as f32, self.h as f32)];
        let damage = if frame.damage_rects.is_empty() {
            &full
        } else {
            frame.damage_rects
        };
        self.render_rects(frame.items, frame.interner, damage, None, None);
        Ok(())
    }
    fn poll_events(&mut self, _out: &mut Vec<Self::Input>) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Interner;

    /// Null/headless implementation: records what it was given.
    #[derive(Default)]
    struct NullBackend {
        frames: usize,
        drained: usize,
    }

    impl IRUIBackend for NullBackend {
        type Error = core::convert::Infallible;
        type Input = u8;
        fn render_frame(&mut self, _frame: &Frame<'_>) -> Result<(), Self::Error> {
            self.frames += 1;
            Ok(())
        }
        fn poll_events(&mut self, out: &mut Vec<Self::Input>) -> Result<(), Self::Error> {
            self.drained += out.len();
            out.clear();
            Ok(())
        }
    }

    #[test]
    fn null_backend_renders_and_drains() {
        let mut b = NullBackend::default();
        let interner = Interner::new();
        let damage = [Rect::new(0.0, 0.0, 4.0, 4.0)];
        let frame = Frame {
            items: &[],
            batches: &[],
            interner: &interner,
            damage_rects: &damage,
        };
        b.render_frame(&frame).unwrap();
        let mut q = alloc::vec![1u8, 2, 3];
        b.poll_events(&mut q).unwrap();
        assert_eq!(b.frames, 1);
        assert_eq!(b.drained, 3);
        assert!(q.is_empty());
    }

    #[test]
    fn cpu_renderer_renders_through_trait() {
        use crate::core::Color;
        let mut dev = CpuRenderer::new(20, 20, Color::BLACK);
        let inr = Interner::new();
        let items = [DisplayItem::Rect {
            rect: Rect::new(2.0, 2.0, 10.0, 10.0),
            color: Color::rgb(200, 30, 30),
            radius: 0.0,
            border: None,
        }];
        // Empty damage = whole frame (trait contract).
        let frame = Frame {
            items: &items,
            batches: &[],
            interner: &inr,
            damage_rects: &[],
        };
        dev.render_frame(&frame).unwrap();
        let painted = dev.fb[5 * 20 + 5];
        assert_ne!(painted, Color::BLACK.to_argb(), "rect pixel painted");
        assert_eq!(painted, Color::rgb(200, 30, 30).to_argb());

        dev.fb.fill(Color::WHITE.to_argb());
        let damage = [
            Rect::new(4.0, 4.0, 2.0, 2.0),
            Rect::new(15.0, 15.0, 2.0, 2.0),
        ];
        dev.render_frame(&Frame {
            damage_rects: &damage,
            ..frame
        })
        .unwrap();
        assert_eq!(dev.pixel(5, 5), Color::rgb(200, 30, 30));
        assert_eq!(dev.pixel(15, 15), Color::BLACK);
        assert_eq!(dev.pixel(8, 8), Color::WHITE, "outside both damage rects");
    }
}
