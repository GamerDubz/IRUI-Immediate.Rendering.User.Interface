//! Core backend seam (frozen at P1.2, widened at P1.4 to carry the
//! exact inputs backends consume). Types are core-owned: the scene
//! slice every backend draws today (cf. `GpuDevice::draw`) plus
//! damage rects. The ROADMAP sketch's `accesskit::TreeUpdate`
//! parameter is deferred (accesskit is wasm-clean per the P1.2 probe,
//! but core stays dependency-free; it joins when a backend needs it)
//! and `FrameInput` stays a front-end type behind the associated
//! `Input`.

use crate::core::{Interner, Rect};
use crate::render::{Batch, DisplayItem};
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
}
