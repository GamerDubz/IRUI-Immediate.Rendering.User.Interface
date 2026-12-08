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
#[cfg(test)]
extern crate std;

pub mod eval_scanline;

use alloc::vec::Vec;
use core::convert::Infallible;
use irui_core::backend::{Frame, IRUIBackend};
use irui_core::core::{Color, Interner, Rect};
use irui_core::render::{CpuRenderer, DisplayItem};

// Strip raster coordinates must represent every integer pixel boundary.
const MAX_RASTER_DIMENSION: u32 = 1 << 24;

/// Caller-owned framebuffer plus strip scratch. Rendering paints through
/// [`CpuRenderer::render_strips`] into scratch strips and copies into the
/// framebuffer — every row for a full repaint, or only the rows
/// intersecting the damage for [`render_damage`](FixedSurface::render_damage),
/// leaving untouched framebuffer rows exactly as they were.
pub struct FixedSurface<'a> {
    fb: &'a mut [u32],
    scratch: &'a mut [u32],
    w: u32,
    h: u32,
    clear: Color,
}

impl<'a> FixedSurface<'a> {
    /// `fb` must hold exactly `w * h` ARGB pixels; `scratch` must hold a
    /// nonzero whole number of rows. Dimensions must be in 1..=2²⁴.
    /// Returns `None` otherwise.
    pub fn new(
        w: u32,
        h: u32,
        clear: Color,
        fb: &'a mut [u32],
        scratch: &'a mut [u32],
    ) -> Option<Self> {
        let pixels = usize::try_from(w.checked_mul(h)?).ok()?;
        if w == 0
            || h == 0
            || w > MAX_RASTER_DIMENSION
            || h > MAX_RASTER_DIMENSION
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

    /// Paint the full scene.
    pub fn render(&mut self, items: &[DisplayItem], interner: &Interner) -> bool {
        self.paint_strips(items, interner, |_| true)
    }

    /// Paint the scene but copy only rows intersecting a damage span
    /// into the framebuffer. An empty damage list (or one whose rects
    /// are all empty) copies nothing. Row spans are fractional: a rect
    /// from y=2.25 to 4.75 damages rows 2, 3, and 4.
    pub fn render_damage(
        &mut self,
        items: &[DisplayItem],
        interner: &Interner,
        damage: &[Rect],
    ) -> bool {
        let height = self.h;
        self.paint_strips(items, interner, |row| {
            damage.iter().filter(|r| !r.is_empty()).any(|r| {
                let y0 = r.y.max(0.0) as u32;
                // Ceiling row without libm (no_std has no f32::ceil).
                let bottom = r.bottom().clamp(0.0, height as f32);
                let truncated = bottom as u32;
                let y1 = if (truncated as f32) < bottom {
                    truncated + 1
                } else {
                    truncated
                };
                y0 <= row && row < y1
            })
        })
    }

    fn paint_strips(
        &mut self,
        items: &[DisplayItem],
        interner: &Interner,
        mut keep_row: impl FnMut(u32) -> bool,
    ) -> bool {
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
            for (i, strip_row) in strip.chunks(stride).enumerate() {
                let row = first + i as u32;
                if keep_row(row) {
                    let at = start + i * stride;
                    fb[at..at + strip_row.len()].copy_from_slice(strip_row);
                }
            }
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
        // Empty damage means "paint the whole frame" (core convention);
        // otherwise only rows intersecting the damage are copied.
        if frame.damage_rects.is_empty() {
            self.surface.render(frame.items, frame.interner);
        } else {
            self.surface
                .render_damage(frame.items, frame.interner, frame.damage_rects);
        }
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

    fn fill(color: Color) -> Vec<DisplayItem> {
        vec![DisplayItem::Rect {
            rect: Rect::new(0.0, 0.0, 40.0, 20.0),
            color,
            radius: 0.0,
            border: None,
        }]
    }

    fn filled_surface<'a>(fb: &'a mut [u32], scratch: &'a mut [u32]) -> FixedSurface<'a> {
        FixedSurface::new(40, 20, Color::BLACK, fb, scratch).unwrap()
    }

    #[test]
    fn damage_repaint_preserves_untouched_rows() {
        let inr = Interner::new();
        let mut fb = [0u32; 40 * 20];
        let mut scratch = [0u32; 40 * 3];
        let mut surface = filled_surface(&mut fb, &mut scratch);
        assert!(surface.render(&fill(Color::rgb(200, 30, 30)), &inr));
        let budget = surface.ram_bytes();

        assert!(surface.render_damage(
            &fill(Color::rgb(30, 30, 200)),
            &inr,
            &[Rect::new(0.0, 0.0, 40.0, 10.0)],
        ));
        assert_eq!(
            surface.ram_bytes(),
            budget,
            "damage render allocates nothing"
        );
        assert_eq!(
            surface.framebuffer()[5 * 40 + 2],
            Color::rgb(30, 30, 200).to_argb(),
            "damaged rows repainted"
        );
        assert_eq!(
            surface.framebuffer()[15 * 40 + 2],
            Color::rgb(200, 30, 30).to_argb(),
            "untouched rows preserved"
        );

        // Empty damage copies nothing.
        assert!(surface.render_damage(&fill(Color::rgb(1, 2, 3)), &inr, &[]));
        assert_eq!(
            surface.framebuffer()[5 * 40 + 2],
            Color::rgb(30, 30, 200).to_argb()
        );
    }

    #[test]
    fn fractional_damage_covers_touched_rows_only() {
        let inr = Interner::new();
        let mut fb = [0u32; 40 * 20];
        let mut scratch = [0u32; 40 * 3];
        let mut surface = filled_surface(&mut fb, &mut scratch);
        assert!(surface.render(&fill(Color::rgb(200, 30, 30)), &inr));
        // y=2.25..4.75 touches rows 2, 3, and 4.
        assert!(surface.render_damage(
            &fill(Color::rgb(30, 30, 200)),
            &inr,
            &[Rect::new(0.0, 2.25, 40.0, 2.5)],
        ));
        let px = |row: usize| surface.framebuffer()[row * 40 + 2];
        assert_eq!(
            px(1),
            Color::rgb(200, 30, 30).to_argb(),
            "row above preserved"
        );
        assert_eq!(
            px(3),
            Color::rgb(30, 30, 200).to_argb(),
            "touched row repainted"
        );
        assert_eq!(
            px(5),
            Color::rgb(200, 30, 30).to_argb(),
            "row below preserved"
        );
    }

    #[test]
    fn damage_extending_past_the_surface_repaints_through_the_last_row() {
        let mut fb = [0u32; 40 * 20];
        let mut scratch = [0u32; 40 * 3];
        let mut surface = filled_surface(&mut fb, &mut scratch);
        assert!(surface.render_damage(
            &fill(Color::WHITE),
            &Interner::new(),
            &[Rect::new(0.0, 19.0, 40.0, 5_000_000_000.0)],
        ));
        assert_eq!(surface.framebuffer()[18 * 40], 0);
        assert_eq!(surface.framebuffer()[19 * 40], Color::WHITE.to_argb());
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
