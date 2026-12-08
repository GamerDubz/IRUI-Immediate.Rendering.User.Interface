//! # irui-backend-baremetal — IRUI Layer 4, fixed-buffer bare-metal backend
//!
//! `no_std` (alloc only for the `IRUIBackend::poll_events` out-vec the
//! caller lends). Every buffer is caller-owned: the framebuffer and the
//! strip scratch are slices handed in at construction, the input queue is
//! a const-generic ring array. Nothing here allocates after construction,
//! and [`FixedSurface::ram_bytes`] / [`InputQueue::bytes`] report the exact
//! static footprint so a target's RAM budget is checkable arithmetic.

#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use core::convert::Infallible;
use irui_core::backend::{Frame, IRUIBackend};
use irui_core::core::{Color, Interner};
use irui_core::render::{CpuRenderer, DisplayItem};

/// Caller-owned framebuffer plus strip scratch. Rendering repaints the
/// whole frame through [`CpuRenderer::render_strips`] into scratch strips
/// and copies each strip into the framebuffer; damage-scoped strip
/// repaint is a later slice.
pub struct FixedSurface<'a> {
    fb: &'a mut [u32],
    scratch: &'a mut [u32],
    w: u32,
    h: u32,
    clear: Color,
}

impl<'a> FixedSurface<'a> {
    /// `fb` must hold exactly `w * h` ARGB pixels; `scratch` must hold a
    /// nonzero whole number of rows. Returns `None` otherwise.
    pub fn new(
        w: u32,
        h: u32,
        clear: Color,
        fb: &'a mut [u32],
        scratch: &'a mut [u32],
    ) -> Option<Self> {
        let pixels = w.checked_mul(h)? as usize;
        if w == 0
            || h == 0
            || fb.len() != pixels
            || scratch.is_empty()
            || !scratch.len().is_multiple_of(w as usize)
        {
            return None;
        }
        Some(Self {
            fb,
            scratch,
            w,
            h,
            clear,
        })
    }

    pub fn framebuffer(&self) -> &[u32] {
        self.fb
    }

    /// Exact static footprint: framebuffer bytes + scratch bytes + the
    /// surface state itself. No heap is used at any point.
    pub fn ram_bytes(&self) -> usize {
        (self.fb.len() + self.scratch.len()) * size_of::<u32>() + size_of::<Self>()
    }

    /// Paint the full scene. Returns false only if the dimensions were
    /// somehow invalidated after construction (they cannot be).
    pub fn render(&mut self, items: &[DisplayItem], interner: &Interner) -> bool {
        let Self {
            fb,
            scratch,
            w,
            h,
            clear,
        } = self;
        let stride = *w as usize;
        let fb = &mut **fb;
        CpuRenderer::render_strips(*w, *h, *clear, items, interner, scratch, |first, strip| {
            let start = first as usize * stride;
            fb[start..start + strip.len()].copy_from_slice(strip);
        })
    }
}

/// Bounded FIFO ring queue. [`push`](InputQueue::push) rejects the newest
/// value when full (returning it to the caller) and counts the drop, so
/// memory use is a compile-time constant and overflow is observable.
pub struct InputQueue<T: Copy, const N: usize> {
    buf: [Option<T>; N],
    head: usize,
    len: usize,
    dropped: u64,
}

impl<T: Copy, const N: usize> InputQueue<T, N> {
    pub const fn new() -> Self {
        Self {
            buf: [None; N],
            head: 0,
            len: 0,
            dropped: 0,
        }
    }

    pub const fn capacity(&self) -> usize {
        N
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn is_full(&self) -> bool {
        self.len == N
    }

    /// Values rejected because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Static footprint of the whole queue state, array included.
    pub fn bytes(&self) -> usize {
        size_of::<Self>()
    }

    pub fn push(&mut self, value: T) -> Result<(), T> {
        if self.len == N {
            self.dropped += 1;
            return Err(value);
        }
        let tail = (self.head + self.len) % N;
        self.buf[tail] = Some(value);
        self.len += 1;
        Ok(())
    }

    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        let value = self.buf[self.head].take();
        self.head = (self.head + 1) % N;
        self.len -= 1;
        value
    }
}

impl<T: Copy, const N: usize> Default for InputQueue<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

/// `IRUIBackend` device over a [`FixedSurface`] and a bounded input queue.
/// `poll_events` appends the queued inputs in FIFO order; callers clear
/// their out-vec per the usual backend convention.
pub struct BareMetalDevice<'a, T: Copy, const N: usize> {
    surface: FixedSurface<'a>,
    queue: InputQueue<T, N>,
}

impl<'a, T: Copy, const N: usize> BareMetalDevice<'a, T, N> {
    pub fn new(surface: FixedSurface<'a>) -> Self {
        Self {
            surface,
            queue: InputQueue::new(),
        }
    }

    pub fn surface(&self) -> &FixedSurface<'a> {
        &self.surface
    }

    pub fn queue(&self) -> &InputQueue<T, N> {
        &self.queue
    }

    pub fn push_input(&mut self, value: T) -> Result<(), T> {
        self.queue.push(value)
    }

    /// Exact static footprint: surface slices and state plus queue state.
    pub fn ram_bytes(&self) -> usize {
        self.surface.ram_bytes() + self.queue.bytes()
    }
}

impl<'a, T: Copy, const N: usize> IRUIBackend for BareMetalDevice<'a, T, N> {
    type Error = Infallible;
    type Input = T;

    fn render_frame(&mut self, frame: &Frame<'_>) -> Result<(), Self::Error> {
        // Strip rendering repaints the whole frame; damage_rects are
        // accepted and ignored until damage-scoped strips land.
        self.surface.render(frame.items, frame.interner);
        Ok(())
    }

    fn poll_events(&mut self, out: &mut Vec<T>) -> Result<(), Self::Error> {
        while let Some(value) = self.queue.pop() {
            out.push(value);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use irui_core::core::Rect;
    use irui_core::render::TextItem;
    use irui_core::tree::Damage;

    fn scene(inr: &mut Interner) -> Vec<DisplayItem> {
        let tid = inr.get_or_intern("hi");
        vec![
            DisplayItem::Rect {
                rect: Rect::new(0.0, 0.0, 20.0, 20.0),
                color: Color::rgb(200, 30, 30),
                radius: 0.0,
                border: None,
            },
            DisplayItem::Text(TextItem {
                origin: irui_core::core::Point::new(24.0, 2.0),
                text: tid,
                size: 14.0,
                color: Color::WHITE,
            }),
        ]
    }

    #[test]
    fn surface_rejects_wrong_sizes() {
        let mut fb = [0u32; 32];
        let mut scratch = [0u32; 8];
        assert!(FixedSurface::new(8, 4, Color::BLACK, &mut fb, &mut scratch).is_some());
        assert!(FixedSurface::new(8, 4, Color::BLACK, &mut fb[..31], &mut scratch).is_none());
        let mut odd = [0u32; 7];
        assert!(FixedSurface::new(8, 4, Color::BLACK, &mut fb, &mut odd).is_none());
        assert!(FixedSurface::new(0, 4, Color::BLACK, &mut fb, &mut scratch).is_none());
    }

    #[test]
    fn strip_rendering_matches_owned_renderer() {
        let inr = &mut Interner::new();
        let items = scene(inr);
        let mut reference = CpuRenderer::new(40, 20, Color::from_hex(0x14141a));
        let mut damage = Damage::default();
        damage.add(Rect::new(0.0, 0.0, 40.0, 20.0));
        reference.render(&items, inr, &damage);

        let mut fb = [0u32; 40 * 20];
        let mut scratch = [0u32; 40 * 3];
        let mut surface =
            FixedSurface::new(40, 20, Color::from_hex(0x14141a), &mut fb, &mut scratch).unwrap();
        assert!(surface.render(&items, inr));
        assert_eq!(surface.framebuffer(), reference.fb.as_slice());
    }

    #[test]
    fn ram_budget_is_exact_slice_and_state_bytes() {
        let mut fb = [0u32; 40 * 20];
        let mut scratch = [0u32; 40 * 3];
        let surface = FixedSurface::new(40, 20, Color::BLACK, &mut fb, &mut scratch).unwrap();
        let expected = (40 * 20 + 40 * 3) * 4 + size_of::<FixedSurface<'_>>();
        assert_eq!(surface.ram_bytes(), expected);

        let queue: InputQueue<u32, 16> = InputQueue::new();
        assert_eq!(queue.bytes(), size_of::<InputQueue<u32, 16>>());

        let device = BareMetalDevice::<u32, 16>::new(surface);
        assert_eq!(device.ram_bytes(), expected + queue.bytes());
    }

    #[test]
    fn queue_is_bounded_fifo_with_counted_drops() {
        let mut q: InputQueue<u32, 3> = InputQueue::new();
        assert!(q.is_empty());
        assert_eq!(q.push(1), Ok(()));
        assert_eq!(q.push(2), Ok(()));
        assert_eq!(q.push(3), Ok(()));
        assert!(q.is_full());
        assert_eq!(q.push(4), Err(4));
        assert_eq!(q.dropped(), 1);
        assert_eq!(q.pop(), Some(1));
        assert_eq!(q.push(4), Ok(()), "wrap-around slot frees exactly one");
        assert_eq!(q.pop(), Some(2));
        assert_eq!(q.pop(), Some(3));
        assert_eq!(q.pop(), Some(4));
        assert_eq!(q.pop(), None);
        assert!(q.is_empty());
    }

    #[test]
    fn device_renders_and_drains_inputs() {
        let inr = &mut Interner::new();
        let items = scene(inr);
        let mut fb = [0u32; 40 * 20];
        let mut scratch = [0u32; 40 * 4];
        let surface =
            FixedSurface::new(40, 20, Color::from_hex(0x14141a), &mut fb, &mut scratch).unwrap();
        let mut device = BareMetalDevice::<u8, 4>::new(surface);
        assert_eq!(device.push_input(b'a'), Ok(()));
        assert_eq!(device.push_input(b'b'), Ok(()));

        let frame = Frame {
            items: &items,
            batches: &[],
            interner: inr,
            damage_rects: &[],
        };
        device.render_frame(&frame).unwrap();
        assert_eq!(
            device.surface().framebuffer()[2 * 40 + 2],
            Color::rgb(200, 30, 30).to_argb()
        );

        let mut out = Vec::new();
        device.poll_events(&mut out).unwrap();
        assert_eq!(out, [b'a', b'b']);
        assert!(device.queue().is_empty());
    }
}
