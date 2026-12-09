//! Scene definition, draw-call batching (GPUI), a wgpu-ready GPU device trait,
//! and the software CPU rasterizer (CPUI) that consumes the *same* scene.
//! Damaged regions only are repainted; everything else keeps its pixels.

use crate::core::*;
use crate::geom::{ceilf, floorf};
use crate::tree::Damage;
use alloc::vec::Vec;
#[cfg(feature = "std")]
use std::io::Write;

/// One run of text in the scene.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextItem {
    /// Top-left corner of the text's first line box.
    pub origin: Point,
    /// The text, interned in the frame's [`Interner`].
    pub text: InternId,
    /// Font size in logical pixels.
    pub size: f32,
    /// Text colour.
    pub color: Color,
}

/// One paint operation in the backend-neutral scene, in paint order.
#[derive(Debug, Clone)]
pub enum DisplayItem {
    /// A filled, optionally rounded and bordered rectangle.
    Rect {
        /// Area to fill.
        rect: Rect,
        /// Fill colour.
        color: Color,
        /// Corner radius.
        radius: f32,
        /// One-pixel border colour, if any.
        border: Option<Color>,
    },
    /// A run of text.
    Text(TextItem),
    /// An image loaded from a path, scaled to fill `rect`.
    Image {
        /// Area the image covers.
        rect: Rect,
        /// Image path, interned in the frame's [`Interner`].
        path: InternId,
        /// Corner radius used to clip the image.
        radius: f32,
    },
}
impl DisplayItem {
    /// Area the item may paint, for damage tests. Text uses a conservative box, since its width depends on the text system.
    pub fn bounds(&self) -> Rect {
        match self {
            Self::Rect { rect, .. } | Self::Image { rect, .. } => *rect,
            Self::Text(t) => Rect::new(t.origin.x, t.origin.y, 400.0, t.size * 1.25),
        }
    }
}

/// Deterministic placeholder tint for `DisplayItem::Image` shared by all backends.
pub fn image_tint(path: &str) -> Color {
    let h = fnv1a(0x811c_9dc5, path.as_bytes());
    Color::rgb(
        60 + (h % 140) as u8,
        60 + ((h >> 8) % 140) as u8,
        60 + ((h >> 16) % 140) as u8,
    )
}

/// Iterate every lit 5x7 bitmap cell `(x, y, w, h)` for a `TextItem`.
pub fn for_each_glyph_cell(t: &TextItem, inr: &Interner, mut f: impl FnMut(f32, f32, f32, f32)) {
    let (rh, mut x) = (t.size * 1.25 / 7.0, t.origin.x);
    for ch in visual_order(inr.resolve(t.text)).chars() {
        let adv = char_advance(ch, t.size);
        if let Some(rows) = glyph_rows(ch) {
            let cw = adv / 5.0;
            for (row, &bits) in rows.iter().enumerate() {
                if bits == 0 {
                    continue;
                }
                for col in 0..5 {
                    if bits & (1u8 << (4 - col)) != 0 {
                        f(
                            x + col as f32 * cw,
                            t.origin.y + row as f32 * rh,
                            cw * 0.85,
                            rh * 0.85,
                        );
                    }
                }
            }
        }
        x += adv;
    }
}

#[derive(Default)]
#[doc(hidden)]
pub struct InkDamage {
    previous: Vec<InkRun>,
    next: Vec<InkRun>,
    runs: FastMap<(InternId, u32), InkMetrics>,
}
pub(crate) struct InkRun {
    item: TextItem,
    rect: Rect,
    y: Option<(f32, f32)>,
}
#[derive(Clone, Copy)]
struct InkMetrics {
    rect: Rect,
    rows: Option<(i32, i32, u32)>,
}
impl InkMetrics {
    fn y_span(self, t: &TextItem) -> Option<(f32, f32)> {
        let (y, line) = (t.origin.y, t.size * 1.25);
        let row = line / 7.0;
        let mut top = y;
        let mut bot = ((y + 6.0 * row) + row * 0.85).max((y + row) + (line - 2.0 * row));
        if let Some((lo, hi, last)) = self.rows {
            let base = y + t.size * 0.9;
            top = top.min(base - hi as f32);
            bot = bot.max((base - lo as f32) + last as f32);
        }
        (line > 0.0 && top.is_finite() && bot.is_finite()).then_some((top, bot))
    }
}

impl InkDamage {
    #[doc(hidden)]
    pub fn update(
        &mut self,
        items: &[DisplayItem],
        inr: &Interner,
        sys: &dyn TextSystem,
        dmg: &mut Damage,
    ) {
        self.next.clear();
        let stable = sys.stable_glyphs();
        for item in items {
            let DisplayItem::Text(text) = item else {
                continue;
            };
            let prev = self.previous.get(self.next.len());
            let (rect, y) = if let Some(old) = prev.filter(|o| o.item == *text) {
                (old.rect, old.y)
            } else {
                if let Some(old) = prev {
                    dmg.add(old.rect);
                }
                let key = (text.text, text.size.to_bits());
                let ink = if let Some(&v) = self.runs.get(&key) {
                    v
                } else {
                    if self.runs.len() == 1024 {
                        self.runs.clear();
                    }
                    let v = shaped_ink(inr.resolve(text.text), text.size, sys, stable);
                    self.runs.insert(key, v);
                    v
                };
                let y = stable.then(|| ink.y_span(text)).flatten();
                let rect = if ink.rect.is_empty() {
                    Rect::EMPTY
                } else {
                    Rect::new(
                        ink.rect.x + text.origin.x,
                        ink.rect.y + text.origin.y,
                        ink.rect.w,
                        ink.rect.h,
                    )
                    .inflate(1.0)
                };
                dmg.add(rect);
                (rect, y)
            };
            self.next.push(InkRun {
                item: *text,
                rect,
                y,
            });
        }
        for old in self.previous.iter().skip(self.next.len()) {
            dmg.add(old.rect);
        }
        core::mem::swap(&mut self.previous, &mut self.next);
    }
}

fn shaped_ink(text: &str, size: f32, sys: &dyn TextSystem, stable: bool) -> InkMetrics {
    let (mut bounds, mut rows, mut x, base) =
        (Rect::EMPTY, None::<(i32, i32, u32)>, 0.0, size * 0.9);
    for ch in visual_order(text).chars() {
        if let Some(g) = sys.glyph(ch, size) {
            bounds = bounds.union(Rect::new(
                x + g.left as f32,
                base - g.top as f32,
                g.width as f32,
                g.height as f32,
            ));
            if stable && g.width != 0 && g.height != 0 {
                rows = Some(rows.map_or((g.top, g.top, g.height - 1), |(lo, hi, l)| {
                    (lo.min(g.top), hi.max(g.top), l.max(g.height - 1))
                }));
            }
            x += g.advance;
        } else {
            let adv = char_advance(ch, size);
            bounds = bounds.union(Rect::new(x, 0.0, adv, size * 1.25));
            x += adv;
        }
    }
    InkMetrics { rect: bounds, rows }
}

/// The material a [`Batch`] draws with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchKind {
    /// Filled rectangles.
    Rect,
    /// Text.
    Text,
    /// Images.
    Image,
}

/// A run of consecutive scene items that share one material, so a GPU backend can draw them in one call.
#[derive(Debug, Clone)]
pub struct Batch {
    /// Material of every item in the run.
    pub kind: BatchKind,
    /// Material key: items with equal keys can share pipeline state.
    pub key: u64,
    /// Index of the first item in the scene.
    pub start: usize,
    /// One past the index of the last item.
    pub end: usize,
}

/// Group *consecutive* same-material items into `out` (reusing its capacity).
#[inline]
pub fn batch_into(items: &[DisplayItem], out: &mut Vec<Batch>) {
    out.clear();
    for (i, item) in items.iter().enumerate() {
        let (kind, key) = match item {
            DisplayItem::Rect { color, radius, .. } => (
                BatchKind::Rect,
                mix_u64(color.to_argb() as u64, radius.to_bits() as u64),
            ),
            DisplayItem::Text(t) => (
                BatchKind::Text,
                mix_u64(t.color.to_argb() as u64, t.size.to_bits() as u64),
            ),
            DisplayItem::Image { path, .. } => (BatchKind::Image, path.0 as u64),
        };
        match out.last_mut() {
            Some(b) if b.kind == kind && b.key == key && b.end == i => b.end = i + 1,
            _ => out.push(Batch {
                kind,
                key,
                start: i,
                end: i + 1,
            }),
        }
    }
}

/// Group *consecutive* same-material items (painter's order is preserved, so
/// overlapping correctness never depends on the batcher).
pub fn batch(items: &[DisplayItem]) -> Vec<Batch> {
    let mut out = Vec::new();
    batch_into(items, &mut out);
    out
}

/// Remove geometry outside `viewport`, returning how many items were
/// removed. Text is retained because ink can exceed estimated bounds.
/// For owned scenes (exporters,
/// bare-metal strips); the retained-scene pipeline must cull at build
/// time instead, since batches and incremental ranges index into it.
pub fn cull_to_viewport(items: &mut Vec<DisplayItem>, vp: Rect) -> usize {
    let before = items.len();
    items.retain(|it| matches!(it, DisplayItem::Text(_)) || !it.bounds().intersect(vp).is_empty());
    before - items.len()
}

/// Shift every item by `(dx, dy)` (rects and text origins). The XR
/// evaluation's per-eye scene copies are built with this; painter's
/// order is preserved.
pub fn translate_items(items: &[DisplayItem], dx: f32, dy: f32) -> Vec<DisplayItem> {
    let mv = |r: &Rect| Rect::new(r.x + dx, r.y + dy, r.w, r.h);
    items
        .iter()
        .map(|it| match it {
            DisplayItem::Rect {
                rect,
                color,
                radius,
                border,
            } => DisplayItem::Rect {
                rect: mv(rect),
                color: *color,
                radius: *radius,
                border: *border,
            },
            DisplayItem::Text(t) => DisplayItem::Text(TextItem {
                origin: Point::new(t.origin.x + dx, t.origin.y + dy),
                ..*t
            }),
            DisplayItem::Image { rect, path, radius } => DisplayItem::Image {
                rect: mv(rect),
                path: *path,
                radius: *radius,
            },
        })
        .collect()
}

/// Multiply every coordinate, radius and font size in `items` by `scale`,
/// writing the result to `out` (cleared first).
///
/// Hosts lay out in logical pixels and call this to draw at the window's
/// physical resolution on HiDPI displays, so text is rasterized at its real
/// pixel size instead of being stretched.
pub fn scale_items_into(items: &[DisplayItem], scale: f32, out: &mut Vec<DisplayItem>) {
    let sr = |r: &Rect| Rect::new(r.x * scale, r.y * scale, r.w * scale, r.h * scale);
    out.clear();
    out.extend(items.iter().map(|it| match it {
        DisplayItem::Rect {
            rect,
            color,
            radius,
            border,
        } => DisplayItem::Rect {
            rect: sr(rect),
            color: *color,
            radius: radius * scale,
            border: *border,
        },
        DisplayItem::Text(t) => DisplayItem::Text(TextItem {
            origin: Point::new(t.origin.x * scale, t.origin.y * scale),
            size: t.size * scale,
            ..*t
        }),
        DisplayItem::Image { rect, path, radius } => DisplayItem::Image {
            rect: sr(rect),
            path: *path,
            radius: radius * scale,
        },
    }));
}

/// Anything that can turn the batched scene into pixels: wgpu/metal/gl backend
/// in production, `NullGpu` in tests, `CpuRenderer` without any GPU at all.
pub trait GpuDevice {
    /// Draws the whole batched scene.
    fn draw(&mut self, batches: &[Batch], items: &[DisplayItem], interner: &Interner);
}

/// A [`GpuDevice`] that draws nothing and counts calls, for tests.
#[derive(Default)]
pub struct NullGpu {
    /// Number of `draw` calls.
    pub draw_calls: u64,
    /// Total batches passed to `draw`.
    pub batches_seen: u64,
}
impl GpuDevice for NullGpu {
    fn draw(&mut self, batches: &[Batch], _: &[DisplayItem], _: &Interner) {
        self.draw_calls += 1;
        self.batches_seen += batches.len() as u64;
    }
}

/// Pure-software rasterizer over a packed `0xAARRGGBB` framebuffer, with damage-scoped repaint. `B` is the pixel storage: an owned `Vec<u32>` or a borrowed slice.
pub struct CpuRenderer<B = Vec<u32>> {
    /// Pixels, row-major, `w * h` long.
    pub fb: B,
    /// Width in pixels.
    pub w: u32,
    /// Height in pixels.
    pub h: u32,
    /// Colour damaged areas are cleared to before repainting.
    pub clear: Color,
    /// Pixels written since creation, for measuring repaint cost.
    pub pixels_written: u64,
    /// Scene items painted since creation.
    pub items_painted: u64,
}
impl CpuRenderer {
    /// An owned framebuffer of `w` × `h` filled with `clear`.
    pub fn new(w: u32, h: u32, clear: Color) -> Self {
        Self {
            fb: vec![clear.to_argb(); (w * h) as usize],
            w,
            h,
            clear,
            pixels_written: 0,
            items_painted: 0,
        }
    }
    /// Render a fresh frame into a reusable, tightly packed ARGB strip.
    ///
    /// Scratch must hold an integral, nonzero number of rows of `w` pixels.
    /// The callback receives the starting row and exactly the pixels for each
    /// strip, including a shorter final strip. This uses the bitmap font and
    /// paints the entire scene; it does not preserve a retained framebuffer.
    /// Returns `false` for invalid dimensions or scratch, without emitting.
    pub fn render_strips(
        w: u32,
        h: u32,
        clear: Color,
        items: &[DisplayItem],
        inr: &Interner,
        scratch: &mut [u32],
        emit: impl FnMut(u32, &[u32]),
    ) -> bool {
        Self::render_strips_in(w, h, (0, 0, w, h), clear, items, inr, scratch, emit)
    }
    /// Like [`CpuRenderer::render_strips`], but only for the pixel rectangle
    /// `(x, y, width, height)`: strips outside its rows are skipped and only
    /// its columns are painted. Each emitted strip is still full `w` wide;
    /// pixels outside the columns hold stale scratch data.
    #[allow(clippy::too_many_arguments)]
    pub fn render_strips_in(
        w: u32,
        h: u32,
        area: (u32, u32, u32, u32),
        clear: Color,
        items: &[DisplayItem],
        inr: &Interner,
        scratch: &mut [u32],
        mut emit: impl FnMut(u32, &[u32]),
    ) -> bool {
        if w == 0 || h == 0 || w > (1 << 24) || h > (1 << 24) || w.checked_mul(h).is_none() {
            return false;
        }
        let (Ok(stride), Ok(height)) = (usize::try_from(w), usize::try_from(h)) else {
            return false;
        };
        if scratch.is_empty() || !scratch.len().is_multiple_of(stride) {
            return false;
        }
        let (ax, ay) = (area.0.min(w), area.1.min(h));
        let (ax1, ay1) = (
            ax.saturating_add(area.2).min(w),
            ay.saturating_add(area.3).min(h),
        );
        let (max_rows, mut first) = ((scratch.len() / stride).min(height) as u32, ay);
        while first < ay1 && ax < ax1 {
            let rows = max_rows.min(ay1 - first);
            let px = &mut scratch[..rows as usize * stride];
            if clear.a != 255 {
                px.fill(clear.to_argb());
            }
            let mut strip = CpuRenderer {
                fb: px,
                w,
                h,
                clear,
                pixels_written: 0,
                items_painted: 0,
            };
            let clip = Rect::new(ax as f32, first as f32, (ax1 - ax) as f32, rows as f32);
            strip.render_rects_at::<true>(items, inr, &[clip], None, None, first);
            emit(first, strip.fb);
            first += rows;
        }
        true
    }
    /// Resizes the framebuffer, clearing it when the size changes.
    pub fn resize(&mut self, w: u32, h: u32) {
        if w != self.w || h != self.h {
            (self.w, self.h) = (w, h);
            self.fb.clear();
            self.fb.resize((w * h) as usize, self.clear.to_argb());
        }
    }
}

impl<'a> CpuRenderer<&'a mut [u32]> {
    /// Borrow a tightly packed ARGB buffer without allocating or clearing it.
    /// The first frame must cover the whole surface unless the caller already
    /// holds its prior pixels. A fixed surface cannot be resized.
    pub fn from_pixels(w: u32, h: u32, clear: Color, fb: &'a mut [u32]) -> Option<Self> {
        if w > i32::MAX as u32 || h > i32::MAX as u32 || fb.len() != w.checked_mul(h)? as usize {
            return None;
        }
        Some(Self {
            fb,
            w,
            h,
            clear,
            pixels_written: 0,
            items_painted: 0,
        })
    }
}

#[inline(always)]
fn strip_row<const STRIP: bool>(row: usize, first: u32) -> usize {
    if STRIP {
        row - first as usize
    } else {
        row
    }
}

impl<B: AsRef<[u32]> + AsMut<[u32]>> CpuRenderer<B> {
    /// Largest source accepted by [`Self::blit_rgba8`]: 16,777,216 pixels (64 MiB).
    pub const MAX_RGBA8_PIXELS: u32 = 1 << 24;

    /// Composite tightly packed, straight-alpha RGBA8 over the framebuffer.
    ///
    /// Draws at the integer destination `(x, y)` without scaling or allocation.
    /// The image is clipped to the surface; pixels outside it are untouched.
    /// This does not retain the image or update scene damage.
    /// Blending uses the same opaque-destination convention as scene rendering.
    /// Returns `false` without writing for an empty, oversized, or wrong-length
    /// source, or mismatched framebuffer storage. Fully clipped images succeed.
    pub fn blit_rgba8(&mut self, x: i32, y: i32, width: u32, height: u32, rgba: &[u8]) -> bool {
        let Some(pixels) = width.checked_mul(height) else {
            return false;
        };
        if !(1..=Self::MAX_RGBA8_PIXELS).contains(&pixels)
            || usize::try_from(pixels).ok().and_then(|n| n.checked_mul(4)) != Some(rgba.len())
        {
            return false;
        }
        let fb = self.fb.as_mut();
        let dst_stride = self.w as usize;
        if dst_stride.checked_mul(self.h as usize) != Some(fb.len()) {
            return false;
        }
        let (x, y) = (i64::from(x), i64::from(y));
        let (left, top) = (x.max(0), y.max(0));
        let right = (x + i64::from(width)).min(i64::from(self.w));
        let bottom = (y + i64::from(height)).min(i64::from(self.h));
        if left >= right || top >= bottom {
            return true;
        }
        let span = (right - left) as usize;
        let src_stride = width as usize * 4;
        let src_x = (left - x) as usize * 4;
        let mut written = 0;
        for row in top..bottom {
            let src = (row - y) as usize * src_stride + src_x;
            let dst = row as usize * dst_stride + left as usize;
            let (source, _) = rgba[src..src + span * 4].as_chunks::<4>();
            for (pixel, &[r, g, b, a]) in fb[dst..dst + span].iter_mut().zip(source) {
                if a != 0 {
                    *pixel = Self::blend(*pixel, Color::rgba(r, g, b, a));
                    written += 1;
                }
            }
        }
        self.pixels_written += written;
        true
    }

    /// The colour at `(x, y)`. Panics if out of bounds.
    pub fn pixel(&self, x: u32, y: u32) -> Color {
        Color::from_argb(self.fb.as_ref()[(y * self.w + x) as usize])
    }
    #[inline(always)]
    fn blend(dst: u32, src: Color) -> u32 {
        if src.a == 255 {
            return src.to_argb();
        }
        if src.a == 0 {
            return dst;
        }
        let (a, inv) = (src.a as u32, 255 - src.a as u32);
        let ch = |s: u8, sh: u32| (s as u32 * a + ((dst >> sh) & 0xff) * inv + 127) / 255;
        0xff00_0000 | (ch(src.r, 16) << 16) | (ch(src.g, 8) << 8) | ch(src.b, 0)
    }

    fn fill_at<const STRIP: bool>(
        &mut self,
        rect: Rect,
        color: Color,
        radius: f32,
        border: Option<Color>,
        clip: Rect,
        first: u32,
    ) {
        let r = rect.intersect(clip);
        if r.is_empty() || color.a == 0 {
            return;
        }
        let (x0, y0) = (r.x.max(0.0) as i32, r.y.max(0.0) as i32);
        let (x1, y1) = (
            (ceilf(r.right()) as i32).min(self.w as i32),
            (ceilf(r.bottom()) as i32).min(self.h as i32),
        );
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let stride = self.w as usize;
        if radius <= 0.0 && border.is_none() && color.a == 255 {
            let val = color.to_argb();
            for y in y0 as usize..y1 as usize {
                let row = strip_row::<STRIP>(y, first) * stride;
                self.fb.as_mut()[row + x0 as usize..row + x1 as usize].fill(val);
            }
            self.pixels_written += (x1 - x0) as u64 * (y1 - y0) as u64;
            return;
        }
        for y in y0..y1 {
            let row = strip_row::<STRIP>(y as usize, first) * stride;
            for x in x0..x1 {
                if radius > 0.0 && !rounded_contains(rect, radius, x as f32 + 0.5, y as f32 + 0.5) {
                    continue;
                }
                let bdr = border.is_some()
                    && (x as f32 - rect.x < 1.0
                        || rect.right() - (x as f32 + 1.0) < 1.0
                        || y as f32 - rect.y < 1.0
                        || rect.bottom() - (y as f32 + 1.0) < 1.0);
                let p = &mut self.fb.as_mut()[row + x as usize];
                *p = Self::blend(*p, if bdr { border.unwrap() } else { color });
                self.pixels_written += 1;
            }
        }
    }

    /// Repaint only damaged rects: clear each to `clear`, redraw clipped items.
    pub fn render(&mut self, items: &[DisplayItem], inr: &Interner, damage: &Damage) {
        self.render_with_sys(items, inr, damage, None);
    }
    /// Like [`render`](Self::render), drawing text with `sys` when given instead of the built-in bitmap font.
    pub fn render_with_sys(
        &mut self,
        items: &[DisplayItem],
        inr: &Interner,
        damage: &Damage,
        sys: Option<&dyn TextSystem>,
    ) {
        self.render_rects_at::<false>(items, inr, &damage.rects, sys, None, 0);
    }
    #[doc(hidden)]
    pub fn render_with_ink(
        &mut self,
        items: &[DisplayItem],
        inr: &Interner,
        damage: &Damage,
        sys: &dyn TextSystem,
        ink: &InkDamage,
    ) {
        self.render_rects_at::<false>(items, inr, &damage.rects, Some(sys), Some(&ink.previous), 0);
    }

    pub(crate) fn render_rects_at<const STRIP: bool>(
        &mut self,
        items: &[DisplayItem],
        inr: &Interner,
        damage: &[Rect],
        sys: Option<&dyn TextSystem>,
        runs_in: Option<&[InkRun]>,
        first: u32,
    ) {
        if damage.is_empty() {
            return;
        }
        let fb = Rect::new(0.0, 0.0, self.w as f32, self.h as f32);
        let text_out = |t: &TextItem, c: Rect| {
            sys.is_none()
                && t.size > 0.0
                && (t.origin.y >= c.bottom()
                    || t.origin.y + t.size * 1.25 <= c.y
                    || t.origin.x >= c.right())
        };
        for &dr in damage {
            let clip = dr.intersect(fb);
            if clip.is_empty() {
                continue;
            }
            // Repaint every pixel touched by the fractional clear.
            let clip = if !STRIP && sys.is_none() {
                let x = floorf(clip.x);
                let y = floorf(clip.y);
                Rect::new(x, y, ceilf(clip.right()) - x, ceilf(clip.bottom()) - y)
            } else {
                clip
            };
            let mut covered = false;
            for item in items {
                match item {
                    DisplayItem::Rect {
                        rect,
                        color,
                        radius,
                        border,
                    } => {
                        if rect.intersect(clip).is_empty() {
                            continue;
                        }
                        covered = color.a == 255
                            && *radius <= 0.0
                            && border.is_none()
                            && rect.x <= clip.x
                            && rect.y <= clip.y
                            && rect.right() >= clip.right()
                            && rect.bottom() >= clip.bottom();
                        break;
                    }
                    DisplayItem::Text(t) if text_out(t, clip) => continue,
                    DisplayItem::Image { rect, .. } if rect.intersect(clip).is_empty() => continue,
                    _ => break,
                }
            }
            if !covered {
                self.fill_at::<STRIP>(clip, self.clear, 0.0, None, clip, first);
            }
            let mut runs = runs_in.map(|r| r.iter());
            for item in items {
                if let (DisplayItem::Text(t), Some(it)) = (item, runs.as_mut()) {
                    if it.next().is_some_and(|r| {
                        r.item == *t
                            && r.y
                                .is_some_and(|(lo, hi)| lo >= clip.bottom() || hi < clip.y)
                    }) {
                        self.items_painted += 1;
                        continue;
                    }
                }
                match item {
                    DisplayItem::Rect {
                        rect,
                        color,
                        radius,
                        border,
                    } if !rect.intersect(clip).is_empty() => {
                        self.items_painted += 1;
                        self.fill_at::<STRIP>(*rect, *color, *radius, *border, clip, first);
                    }
                    DisplayItem::Text(t) if !text_out(t, clip) => {
                        self.items_painted += 1;
                        self.draw_text::<STRIP>(t, inr, clip, sys, first);
                    }
                    DisplayItem::Image { rect, path, radius }
                        if !rect.intersect(clip).is_empty() =>
                    {
                        self.items_painted += 1;
                        let tint = image_tint(inr.resolve(*path));
                        let bdr = Some(Color::WHITE.with_alpha(80));
                        self.fill_at::<STRIP>(*rect, tint, *radius, bdr, clip, first);
                    }
                    _ => {}
                }
            }
        }
    }

    fn draw_text<const STRIP: bool>(
        &mut self,
        t: &TextItem,
        inr: &Interner,
        clip: Rect,
        sys: Option<&dyn TextSystem>,
        first: u32,
    ) {
        let (lh, rh) = (t.size * 1.25, t.size * 1.25 / 7.0);
        if sys.is_none() && lh.is_finite() && lh > 0.0 && t.origin.y.is_finite() {
            let bot =
                ((t.origin.y + 6.0 * rh) + rh * 0.85).max((t.origin.y + rh) + (lh - 2.0 * rh));
            if t.origin.y >= clip.bottom() || bot <= clip.y {
                return;
            }
        }
        let (mut x, base) = (t.origin.x, t.origin.y + t.size * 0.9);
        for ch in visual_order(inr.resolve(t.text)).chars() {
            if let Some(g) = sys.and_then(|s| s.glyph(ch, t.size)) {
                let (gx, gy) = (x + g.left as f32, base - g.top as f32);
                x += g.advance;
                if g.width == 0
                    || g.height == 0
                    || gx >= clip.right()
                    || gy >= clip.bottom()
                    || gx + ((g.width - 1) as f32) < clip.x
                    || gy + ((g.height - 1) as f32) < clip.y
                {
                    continue;
                }
                for row in 0..g.height {
                    for col in 0..g.width {
                        let a = g.alpha[(row * g.width + col) as usize];
                        let (px, py) = (gx + col as f32, gy + row as f32);
                        if a == 0
                            || px < clip.x
                            || py < clip.y
                            || px >= clip.right()
                            || py >= clip.bottom()
                        {
                            continue;
                        }
                        let (ix, iy) = (px as i32, py as i32);
                        if ix < 0 || iy < 0 || ix >= self.w as i32 || iy >= self.h as i32 {
                            continue;
                        }
                        let idx =
                            strip_row::<STRIP>(iy as usize, first) * self.w as usize + ix as usize;
                        let a = if t.color.a == 255 {
                            a
                        } else {
                            ((u16::from(a) * u16::from(t.color.a) + 127) / 255) as u8
                        };
                        let p = &mut self.fb.as_mut()[idx];
                        *p = Self::blend(*p, Color { a, ..t.color });
                        self.pixels_written += 1;
                    }
                }
                continue;
            }
            let adv = char_advance(ch, t.size);
            if sys.is_none() {
                if x >= clip.right() {
                    break;
                }
                if x + adv <= clip.x {
                    x += adv;
                    continue;
                }
            }
            if let Some(rows) = glyph_rows(ch) {
                let cw = adv / 5.0;
                for (row, &bits) in rows.iter().enumerate() {
                    if bits == 0 {
                        continue;
                    }
                    for col in 0..5 {
                        if bits & (1u8 << (4 - col)) != 0 {
                            let r = Rect::new(
                                x + col as f32 * cw,
                                t.origin.y + row as f32 * rh,
                                cw * 0.85,
                                rh * 0.85,
                            );
                            self.fill_at::<STRIP>(r, t.color, 0.0, None, clip, first);
                        }
                    }
                }
            } else if ch != ' ' {
                let r = Rect::new(x, t.origin.y + rh, adv * 0.8, lh - 2.0 * rh);
                self.fill_at::<STRIP>(r, t.color, 0.0, Some(t.color), clip, first);
            }
            x += adv;
        }
    }

    /// Export to a caller-selected local path using the process's filesystem permissions.
    #[cfg(feature = "std")]
    pub fn write_ppm(&self, path: &str) -> std::io::Result<()> {
        let mut f = std::fs::File::create(path)?;
        write!(f, "P6\n{} {}\n255\n", self.w, self.h)?;
        let mut row = Vec::with_capacity((self.w * 3) as usize);
        for y in 0..self.h {
            row.clear();
            for x in 0..self.w {
                let c = self.pixel(x, y);
                row.extend_from_slice(&[c.r, c.g, c.b]);
            }
            f.write_all(&row)?;
        }
        Ok(())
    }
}

/// Rows of the built-in 5×7 font for `ch` (bit 4 = leftmost pixel), if ASCII.
pub fn glyph_rows(ch: char) -> Option<&'static [u8; 7]> {
    (' '..='~')
        .contains(&ch)
        .then(|| &FONT5X7[(ch as usize) - 32])
}

const fn unpack_font(enc: &[u8]) -> [[u8; 7]; 95] {
    let (mut out, mut i) = ([[0u8; 7]; 95], 0);
    while i < 95 {
        let mut r = 0;
        while r < 7 {
            out[i][r] = enc[i * 7 + r] - b'0';
            r += 1;
        }
        i += 1;
    }
    out
}

static FONT5X7: [[u8; 7]; 95] = unpack_font(concat!(
    "00000004444404:::0000::O:O::4?D>5N4IJ248;C<BD8EB=4480000248884284222484E>O>E4044?4400000<48000?",
    "00000000<<122488@>ACEIA>4<4444>>A1248OO2421A>26:BO22O@N11A>68@NAA>O124888>AA>AA>>AA?12<0<<0<<00",
    "<<0<48248@84200O0O008421248>A16404>AGEF@>>AAOAAANAANAAN>A@@@A>LBAAABLO@@N@@OO@@N@@@>A@GAA?AAAOA",
    "AA>44444>72222B<ABDHDBA@@@@@@OAKEEAAAAAIECAA>AAAAA>NAAN@@@>AAAEB=NAANDBA?@@>11NO444444AAAAAA>AA",
    "AAA:4AAAEEKAA:444:AAA:4444O1248@O>88888>@@84211>22222>4:A0000000000O842000000>1?A?@@NAAAN00>A@A",
    ">11?AAA?00>AO@>698N88800?AA?1@@NAAAA40<444>20622B<@@BDHDB<44444>00JEEEE00NAAAA00>AAA>0NAAN@@001",
    "?AA?00FI@@@00?@>1N88L889600AAAC=00AAA:400AEEE:00A:4:A00AAA?100O248O688L8864444444<22722<009F000"
).as_bytes());

fn rounded_contains(rect: Rect, radius: f32, px: f32, py: f32) -> bool {
    let r = radius.min(rect.w / 2.0).min(rect.h / 2.0);
    if r <= 0.0 {
        return true;
    }
    let near = |p: f32, s: f32, e: f32| p.max(s + r).min((e - r).max(s + r));
    let (dx, dy) = (
        px - near(px, rect.x, rect.right()),
        py - near(py, rect.y, rect.bottom()),
    );
    dx * dx + dy * dy <= r * r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ri(
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
        radius: f32,
        border: Option<Color>,
    ) -> DisplayItem {
        DisplayItem::Rect {
            rect: Rect::new(x, y, w, h),
            color,
            radius,
            border,
        }
    }
    fn ti(x: f32, y: f32, text: InternId, size: f32, color: Color) -> DisplayItem {
        DisplayItem::Text(TextItem {
            origin: Point::new(x, y),
            text,
            size,
            color,
        })
    }
    fn dmg(r: Rect) -> Damage {
        Damage { rects: vec![r] }
    }

    #[test]
    fn rgba8_blit_clips_composites_and_preserves_the_rest() {
        let bg = Color::rgb(32, 64, 96);
        let mut storage = [bg.to_argb(); 11];
        let mut r = CpuRenderer::from_pixels(3, 3, bg, &mut storage[1..10]).unwrap();
        // The first row and column are clipped. The remaining four pixels
        // cover opaque, translucent, and fully transparent input.
        let mut source = [0; 3 * 3 * 4];
        source[16..24].copy_from_slice(&[255, 0, 0, 128, 0, 0, 255, 255]);
        source[28..36].copy_from_slice(&[0, 255, 0, 0, 255, 255, 255, 255]);
        assert!(r.blit_rgba8(-1, -1, 3, 3, &source));
        assert_eq!(
            &*r.fb,
            &[
                Color::rgb(144, 32, 48).to_argb(),
                Color::rgb(0, 0, 255).to_argb(),
                bg.to_argb(),
                bg.to_argb(),
                Color::WHITE.to_argb(),
                bg.to_argb(),
                bg.to_argb(),
                bg.to_argb(),
                bg.to_argb(),
            ]
        );
        assert_eq!(r.pixels_written, 3);
        assert!(r.blit_rgba8(2, 2, 2, 2, &[255; 16]));
        assert_eq!(r.pixel(2, 2), Color::WHITE);
        assert_eq!(r.pixels_written, 4);
        assert_eq!(storage[0], bg.to_argb());
        assert_eq!(storage[10], bg.to_argb());
    }

    #[test]
    fn rgba8_blit_rejects_invalid_input_without_writing() {
        let mut r = CpuRenderer::new(2, 2, Color::BLACK);
        assert!(!r.blit_rgba8(0, 0, 0, 4, &[]));
        assert!(!r.blit_rgba8(0, 0, u32::MAX, 2, &[]));
        assert!(!r.blit_rgba8(0, 0, CpuRenderer::<Vec<u32>>::MAX_RGBA8_PIXELS + 1, 1, &[]));
        assert!(!r.blit_rgba8(0, 0, 1, 1, &[255; 3]));
        assert!(!r.blit_rgba8(0, 0, 1, 1, &[255; 5]));
        assert!(r.blit_rgba8(i32::MIN, i32::MAX, 1, 1, &[255; 4]));
        assert!(r.blit_rgba8(i32::MAX, 0, 1, 1, &[255; 4]));
        r.w = u32::MAX;
        assert!(!r.blit_rgba8(0, 0, 1, 1, &[255; 4]));
        assert_eq!(r.fb, [Color::BLACK.to_argb(); 4]);
        assert_eq!(r.pixels_written, 0);
    }

    #[test]
    fn moving_bitmap_text_matches_full_redraw_across_fractional_damage() {
        let (mut retained, mut inr) = (CpuRenderer::new(12, 8, Color::BLACK), Interner::new());
        let text = inr.get_or_intern("H");
        let full = dmg(Rect::new(0.0, 0.0, 12.0, 8.0));
        let mut previous = Rect::EMPTY;
        for (x, y) in [(10.125, 6.125), (1.125, 1.125), (0.125, -0.125)] {
            let items = [ti(x, y, text, 5.0, Color::WHITE)];
            let mut fresh = CpuRenderer::new(12, 8, Color::BLACK);
            fresh.render(&items, &inr, &full);
            assert!(fresh.pixels_written > 0);
            let current = Rect::new(x, y, 3.0, 6.25);
            let overlap = Rect::new(-1.0, -1.0, x + 0.9375, 10.0);
            retained.render(
                &items,
                &inr,
                &Damage {
                    rects: vec![previous, current, overlap],
                },
            );
            assert_eq!(retained.fb, fresh.fb, "text origin ({x}, {y})");
            previous = current;
        }
    }

    #[test]
    fn batching_fill_damage_and_translate() {
        let rr = Rect::new;
        let items: Vec<_> = (0..10)
            .map(|_| ri(0.0, 0.0, 4.0, 4.0, Color::WHITE, 0.0, None))
            .collect();
        let b = batch(&items);
        assert_eq!((b.len(), b[0].start, b[0].end), (1, 0, 10));

        let (mut r, inr) = (CpuRenderer::new(20, 20, Color::BLACK), Interner::new());
        let sc = [
            ri(2.0, 2.0, 10.0, 10.0, Color::WHITE, 0.0, None),
            ri(10.0, 2.0, 8.0, 8.0, Color::rgba(255, 0, 0, 128), 0.0, None),
            ri(2.0, 14.0, 8.0, 6.0, Color::WHITE, 4.0, None),
        ];
        r.render(&sc, &inr, &dmg(rr(0.0, 0.0, 20.0, 20.0)));
        assert!(r.pixel(12, 5).r > 100 && r.pixel(12, 5).g < 80);
        assert_eq!(
            (r.pixel(5, 5), r.pixel(18, 18)),
            (Color::WHITE, Color::BLACK)
        );
        assert_eq!(
            (r.pixel(2, 14), r.pixel(6, 17)),
            (Color::BLACK, Color::WHITE)
        );

        let (red, green) = (Color::rgb(255, 0, 0), Color::rgb(0, 255, 0));
        let mut r = CpuRenderer::new(20, 20, Color::BLACK);
        let a = ri(0.0, 0.0, 10.0, 10.0, red, 0.0, None);
        r.render(
            core::slice::from_ref(&a),
            &inr,
            &dmg(rr(0.0, 0.0, 20.0, 20.0)),
        );
        let b2 = [a, ri(10.0, 0.0, 10.0, 10.0, green, 0.0, None)];
        r.render(&b2, &inr, &dmg(rr(10.0, 0.0, 10.0, 20.0)));
        assert_eq!((r.pixel(5, 5), r.pixel(15, 5)), (red, green));

        let mut r = CpuRenderer::new(8, 5, Color::BLACK);
        r.fill_at::<false>(
            rr(-2.0, 0.25, 13.0, 4.0),
            Color::WHITE,
            0.0,
            None,
            rr(2.25, 1.25, 9.0, 1.5),
            0,
        );
        assert_eq!(r.pixels_written, 12);
        let mut r = CpuRenderer::new(100, 40, Color::BLACK);
        r.fill_at::<false>(
            rr(51.75, 1.0, 24.6, 30.0),
            Color::WHITE,
            15.0,
            None,
            rr(0.0, 0.0, 100.0, 40.0),
            0,
        );
        assert_eq!(
            (r.pixel(64, 15), r.pixel(52, 1)),
            (Color::WHITE, Color::BLACK)
        );

        let sc = [ri(90.0, 40.0, 20.0, 20.0, red, 0.0, None)];
        let xs = |dx| {
            let mut fb = vec![0u32; 200 * 100];
            let mut r = CpuRenderer::from_pixels(200, 100, Color::BLACK, &mut fb).unwrap();
            r.render(
                &translate_items(&sc, dx, 0.0),
                &inr,
                &dmg(rr(0.0, 0.0, 200.0, 100.0)),
            );
            (0..200)
                .filter(|&x| fb[50 * 200 + x] == red.to_argb())
                .collect::<Vec<_>>()
        };
        assert_eq!(xs(-50.0), (40..60).collect::<Vec<_>>());
        assert_eq!(xs(50.0), (140..160).collect::<Vec<_>>());
    }

    #[test]
    fn culling_and_strips() {
        let (mut inr, rr) = (Interner::new(), Rect::new);
        let lbl = inr.get_or_intern("x");
        let mut items: Vec<_> = (0..100)
            .flat_map(|y| {
                (0..100).map(move |x| {
                    ri(
                        (x * 10) as f32,
                        (y * 10) as f32,
                        10.0,
                        10.0,
                        Color::rgb(x as u8, y as u8, 128),
                        0.0,
                        None,
                    )
                })
            })
            .collect();
        items.extend([
            ti(5.0, 5.0, lbl, 14.0, Color::WHITE),
            ti(5000.0, 5000.0, lbl, 14.0, Color::WHITE),
        ]);
        let (vp, mut r1, mut r2) = (
            rr(0.0, 0.0, 320.0, 200.0),
            CpuRenderer::new(320, 200, Color::BLACK),
            CpuRenderer::new(320, 200, Color::BLACK),
        );
        let (d, b1) = (dmg(vp), batch(&items).len());
        r1.render(&items, &inr, &d);
        assert_eq!(cull_to_viewport(&mut items, vp), 10_002 - 642);
        r2.render(&items, &inr, &d);
        assert!(r2.fb == r1.fb && r2.items_painted == r1.items_painted && batch(&items).len() < b1);

        let mut edge = vec![
            ri(320.0, 0.0, 10.0, 10.0, Color::WHITE, 0.0, None),
            ri(319.0, 0.0, 10.0, 10.0, Color::WHITE, 0.0, None),
        ];
        assert_eq!((cull_to_viewport(&mut edge, vp), edge.len()), (1, 1));

        let mut long = vec![ti(
            -430.0,
            0.0,
            inr.get_or_intern(&"A".repeat(80)),
            14.0,
            Color::WHITE,
        )];
        let (mut a, mut b, vp2) = (
            CpuRenderer::new(40, 20, Color::BLACK),
            CpuRenderer::new(40, 20, Color::BLACK),
            rr(0.0, 0.0, 40.0, 20.0),
        );
        a.render(&long, &inr, &dmg(vp2));
        cull_to_viewport(&mut long, vp2);
        b.render(&long, &inr, &dmg(vp2));
        assert!(a.fb.contains(&Color::WHITE.to_argb()) && a.fb == b.fb);

        let (w, h) = (50u32, 27u32);
        let sc = [
            ri(0.0, 4.0, w as f32, 8.0, Color::WHITE, 0.0, None),
            ri(
                -1.25,
                5.75,
                31.5,
                19.5,
                Color::rgb(100, 120, 45),
                5.75,
                None,
            ),
            ri(
                2.5,
                -1.25,
                25.75,
                13.5,
                Color::rgba(240, 60, 90, 125),
                3.0,
                Some(Color::rgba(30, 120, 240, 80)),
            ),
            ti(3.25, 2.75, inr.get_or_intern("A界 Z"), 14.0, Color::BLACK),
            ti(
                1.25,
                11.25,
                inr.get_or_intern("שלום a"),
                10.0,
                Color::rgba(200, 240, 20, 170),
            ),
            DisplayItem::Image {
                rect: rr(29.25, 6.75, 24.0, 22.0),
                path: inr.get_or_intern("fixture"),
                radius: 2.5,
            },
        ];
        for clear in [
            Color::BLACK,
            Color::rgba(25, 23, 81, 0),
            Color::rgba(50, 17, 90, 91),
        ] {
            let mut full = CpuRenderer::new(w, h, clear);
            full.render(&sc, &inr, &dmg(rr(0.0, 0.0, w as f32, h as f32)));
            for rows in [1, 4, 16, 32] {
                let (mut next, px) = (0, w as usize * rows);
                let mut scratch = vec![0x55aa33ee; px + 1];
                let ok = CpuRenderer::render_strips(
                    w,
                    h,
                    clear,
                    &sc,
                    &inr,
                    &mut scratch[..px],
                    |f, s| {
                        assert_eq!(
                            (f, s),
                            (next, &full.fb[(f * w) as usize..(f * w) as usize + s.len()])
                        );
                        next += (s.len() / w as usize) as u32;
                    },
                );
                assert!(ok && next == h && scratch[px] == 0x55aa33ee);
            }
        }
        for (bw, bh, len) in [
            (0, 2, 4),
            (2, 0, 4),
            (2, 2, 0),
            (3, 2, 4),
            (65_536, 65_536, 4),
        ] {
            assert!(!CpuRenderer::render_strips(
                bw,
                bh,
                Color::BLACK,
                &[],
                &inr,
                &mut [0; 4][..len],
                |_, _| panic!()
            ));
        }

        let txt = TextItem {
            origin: Point::new(3.25, 7.25),
            text: inr.get_or_intern(&format!("{}g", " ".repeat(70))),
            size: 14.0,
            color: Color::WHITE,
        };
        let (mut full, mut cr) = (
            CpuRenderer::new(650, 35, Color::BLACK),
            CpuRenderer::new(650, 35, Color::BLACK),
        );
        full.draw_text::<false>(&txt, &inr, rr(0.0, 0.0, 650.0, 35.0), None, 0);
        cr.draw_text::<false>(&txt, &inr, rr(585.0, 22.0, 20.0, 2.0), None, 0);
        assert!(cr.pixels_written > 0);
        for y in 22..24 {
            for x in 585..605 {
                assert_eq!(cr.pixel(x, y), full.pixel(x, y));
            }
        }
        let n = cr.pixels_written;
        cr.draw_text::<false>(&txt, &inr, rr(585.0, 25.0, 20.0, 2.0), None, 0);
        assert_eq!(cr.pixels_written, n);
    }

    #[test]
    fn shaped_glyph_clip_and_ink_culling() {
        struct Sys {
            stable: bool,
            calls: core::cell::Cell<usize>,
        }
        impl TextSystem for Sys {
            fn measure(&self, _: &str, _: f32) -> Size {
                unreachable!()
            }
            fn stable_glyphs(&self) -> bool {
                self.stable
            }
            fn glyph(&self, ch: char, _: f32) -> Option<GlyphImage> {
                self.calls.set(self.calls.get() + 1);
                if ch == 'F' {
                    return None;
                }
                let (left, top, advance) = match ch {
                    'X' => (-2, 10, 1.5),
                    'Y' => (-8, 20, 1.5),
                    'A' => (-2, 108, 5.0),
                    'B' => (-2, -30, 5.0),
                    _ => (-2, 12, 5.0),
                };
                Some(GlyphImage {
                    width: 4,
                    height: 4,
                    left,
                    top,
                    advance,
                    alpha: vec![128; 16],
                })
            }
        }
        let (mut inr, rr) = (Interner::new(), Rect::new);
        let sys = Sys {
            stable: false,
            calls: core::cell::Cell::new(0),
        };
        let xy = [ti(7.75, 4.25, inr.get_or_intern("XY"), 20.0, Color::WHITE)];
        for (clip, (px, py)) in [
            (rr(6.75, 13.25, 1.0, 1.0), (6, 13)),
            (rr(0.25, 2.25, 1.01, 1.0), (1, 2)),
        ] {
            let mut r = CpuRenderer::new(20, 20, Color::BLACK);
            r.render_with_sys(&xy, &inr, &dmg(clip), Some(&sys));
            assert_ne!(r.pixel(px, py), Color::BLACK);
        }
        assert_eq!(sys.calls.get(), 4);

        let items: Vec<_> = [("A", 100.25), ("B", -40.25), ("F", 8.25), ("C", 400.25)]
            .into_iter()
            .map(|(s, y)| {
                ti(
                    7.75,
                    y,
                    inr.get_or_intern(s),
                    20.0,
                    Color::WHITE.with_alpha(172),
                )
            })
            .collect();
        let d = Damage {
            rects: vec![rr(1.25, 7.75, 22.5, 5.75), rr(1.25, 13.25, 22.5, 2.25)],
        };
        for stable in [false, true] {
            let (sys, mut idx) = (
                Sys {
                    stable,
                    calls: core::cell::Cell::new(0),
                },
                InkDamage::default(),
            );
            idx.update(&items, &inr, &sys, &mut Damage::default());
            sys.calls.set(0);
            let (mut r1, mut r2) = (
                CpuRenderer::new(30, 30, Color::BLACK),
                CpuRenderer::new(30, 30, Color::BLACK),
            );
            r1.render_with_sys(&items, &inr, &d, Some(&sys));
            let c1 = sys.calls.replace(0);
            r2.render_with_ink(&items, &inr, &d, &sys, &idx);
            assert!(
                r2.fb == r1.fb
                    && r2.pixels_written == r1.pixels_written
                    && r2.items_painted == r1.items_painted
            );
            assert_eq!(sys.calls.get() < c1, stable);
        }
    }
}
