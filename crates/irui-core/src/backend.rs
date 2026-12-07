//! Core backend seam (ROADMAP P1.2 freeze; real backends implement it
//! at P1.4). Types are core-owned: the scene slice every backend
//! consumes today (cf. `GpuDevice::draw`) plus damage rects. The
//! ROADMAP sketch's `accesskit::TreeUpdate` parameter is deferred to
//! P1.4 (accesskit `no_std` compatibility is probed at P1.2, see
//! PLAN.md) and `FrameInput` stays a front-end type behind the
//! associated `Input`.

use crate::core::Rect;
use crate::render::DisplayItem;
use alloc::vec::Vec;

/// Universal contract implemented by every Layer 4 target backend.
pub trait IRUIBackend {
    type Error;
    type Input;
    fn render_frame(
        &mut self,
        scene: &[DisplayItem],
        damage_rects: &[Rect],
    ) -> Result<(), Self::Error>;
    fn poll_events(&mut self, out: &mut Vec<Self::Input>) -> Result<(), Self::Error>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Null/headless implementation: records what it was given.
    #[derive(Default)]
    struct NullBackend {
        frames: usize,
        drained: usize,
    }

    impl IRUIBackend for NullBackend {
        type Error = core::convert::Infallible;
        type Input = u8;
        fn render_frame(
            &mut self,
            _scene: &[DisplayItem],
            _damage_rects: &[Rect],
        ) -> Result<(), Self::Error> {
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
        let damage = [Rect::new(0.0, 0.0, 4.0, 4.0)];
        b.render_frame(&[], &damage).unwrap();
        let mut q = alloc::vec![1u8, 2, 3];
        b.poll_events(&mut q).unwrap();
        assert_eq!(b.frames, 1);
        assert_eq!(b.drained, 3);
        assert!(q.is_empty());
    }
}
