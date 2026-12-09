//! Scene definition, draw-call batching (GPUI), a wgpu-ready GPU device trait,
//! and the software CPU rasterizer (CPUI) that consumes the *same* scene.
//! Damaged regions only are repainted; everything else keeps its pixels.

use crate::core::*;
use crate::geom::ceilf;
#[cfg(feature = "std")]
use crate::geom::floorf;
use crate::tree::Damage;
use alloc::vec::Vec;
#[cfg(feature = "std")]
use std::io::Write;

// ---------------------------------------------------------------- scene

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextItem {
    pub origin: Point,
    pub text: InternId,
    pub size: f32,
    pub color: Color,
}

#[derive(Debug, Clone)]
pub enum DisplayItem {
    Rect {
        rect: Rect,
        color: Color,
        radius: f32,
        border: Option<Color>,
    },
    Text(TextItem),
    Image {
        rect: Rect,
        path: InternId,
        radius: f32,
    },
}
impl DisplayItem {
    pub fn bounds(&self) -> Rect {
        match self {
            DisplayItem::Rect { rect, .. } => *rect,
            DisplayItem::Text(t) => Rect::new(t.origin.x, t.origin.y, 400.0, t.size * 1.25),
            DisplayItem::Image { rect, .. } => *rect,
        }
    }
}

// Layout tracks advances, not the pixels a shaped glyph can touch. Keep the
// ink from the last paint so a narrower replacement also clears old overhang.
#[derive(Default)]
#[doc(hidden)]
pub struct InkDamage {
    previous: Vec<InkRun>,
    next: Vec<InkRun>,
    runs: FastMap<(InternId, u32), InkMetrics>,
}

struct InkRun {
    item: TextItem,
    rect: Rect,
    y: Option<(f32, f32)>,
}

#[derive(Clone, Copy)]
struct InkMetrics {
    rect: Rect,
    // Minimum and maximum top bearings, maximum last occupied mask row.
    rows: Option<(i32, i32, u32)>,
}

impl InkMetrics {
    fn y_span(self, text: &TextItem) -> Option<(f32, f32)> {
        let y = text.origin.y;
        let line = text.size * 1.25;
        let row = line / 7.0;
        // Include bitmap fallback rows even for glyphs not returned by the
        // text system. Match the painter's operation order at both extremes.
        let mut top = y;
        let mut bottom = ((y + 6.0 * row) + row * 0.85).max((y + row) + (line - 2.0 * row));
        if let Some((min_top, max_top, last_row)) = self.rows {
            let baseline = y + text.size * 0.9;
            top = top.min(baseline - max_top as f32);
            bottom = bottom.max((baseline - min_top as f32) + last_row as f32);
        }
        (line > 0.0 && top.is_finite() && bottom.is_finite()).then_some((top, bottom))
    }
}

impl InkDamage {
    #[doc(hidden)]
    pub fn update(
        &mut self,
        items: &[DisplayItem],
        interner: &Interner,
        sys: &dyn TextSystem,
        damage: &mut Damage,
    ) {
        self.next.clear();
        let stable = sys.stable_glyphs();
        for text in items.iter().filter_map(|item| match item {
            DisplayItem::Text(t) => Some(t),
            _ => None,
        }) {
            let previous = self.previous.get(self.next.len());
            let (rect, y) = if let Some(old) = previous.filter(|old| old.item == *text) {
                (old.rect, old.y)
            } else {
                if let Some(old) = previous {
                    damage.add(old.rect);
                }
                let key = (text.text, text.size.to_bits());
                let ink = if let Some(&ink) = self.runs.get(&key) {
                    ink
                } else {
                    let ink = shaped_ink(interner.resolve(text.text), text.size, sys, stable);
                    if self.runs.len() == 1024 {
                        self.runs.clear();
                    }
                    self.runs.insert(key, ink);
                    ink
                };
                let y = stable.then(|| ink.y_span(text)).flatten();
                let ink = ink.rect;
                let rect = if ink.is_empty() {
                    Rect::EMPTY
                } else {
                    // Preserve whole-pixel coverage if adding the run origin
                    // rounds differently from accumulation at paint time.
                    Rect::new(ink.x + text.origin.x, ink.y + text.origin.y, ink.w, ink.h)
                        .inflate(1.0)
                };
                damage.add(rect);
                (rect, y)
            };
            self.next.push(InkRun {
                item: *text,
                rect,
                y,
            });
        }
        for old in self.previous.iter().skip(self.next.len()) {
            damage.add(old.rect);
        }
        core::mem::swap(&mut self.previous, &mut self.next);
    }
}

fn shaped_ink(text: &str, size: f32, sys: &dyn TextSystem, stable: bool) -> InkMetrics {
    let mut bounds = Rect::EMPTY;
    let mut rows: Option<(i32, i32, u32)> = None;
    let mut x = 0.0;
    let baseline = size * 0.9;
    for ch in visual_order(text).chars() {
        if let Some(g) = sys.glyph(ch, size) {
            bounds = bounds.union(Rect::new(
                x + g.left as f32,
                baseline - g.top as f32,
                g.width as f32,
                g.height as f32,
            ));
            if stable && g.width != 0 && g.height != 0 {
                rows = Some(
                    rows.map_or((g.top, g.top, g.height - 1), |(min, max, last)| {
                        (min.min(g.top), max.max(g.top), last.max(g.height - 1))
                    }),
                );
            }
            x += g.advance;
        } else {
            let advance = char_advance(ch, size);
            bounds = bounds.union(Rect::new(x, 0.0, advance, size * 1.25));
            x += advance;
        }
    }
    InkMetrics { rect: bounds, rows }
}

// ---------------------------------------------------------------- batching

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchKind {
    Rect,
    Text,
    Image,
}
#[derive(Debug, Clone)]
pub struct Batch {
    pub kind: BatchKind,
    pub key: u64,
    pub start: usize,
    pub end: usize,
}

#[inline]
pub(crate) fn batch_key(item: &DisplayItem) -> (BatchKind, u64) {
    match item {
        DisplayItem::Rect { color, radius, .. } => (
            BatchKind::Rect,
            mix_u64(color.to_argb() as u64, radius.to_bits() as u64),
        ),
        DisplayItem::Text(t) => (
            BatchKind::Text,
            mix_u64(t.color.to_argb() as u64, t.size.to_bits() as u64),
        ),
        DisplayItem::Image { path, .. } => (BatchKind::Image, path.0 as u64),
    }
}

#[doc(hidden)]
pub const SCENE_CHUNK_SIZE: usize = 64;

#[inline]
#[doc(hidden)]
pub fn item_y_span(item: &DisplayItem) -> (f32, f32) {
    match item {
        DisplayItem::Rect { rect, .. } | DisplayItem::Image { rect, .. } => (rect.y, rect.bottom()),
        DisplayItem::Text(t) => (t.origin.y, t.origin.y + t.size * 1.25),
    }
}

#[doc(hidden)]
pub fn build_scene_chunk_y(items: &[DisplayItem], out: &mut Vec<(f32, f32)>) {
    out.clear();
    for chunk in items.chunks(SCENE_CHUNK_SIZE) {
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for item in chunk {
            let (y0, y1) = item_y_span(item);
            min_y = min_y.min(y0);
            max_y = max_y.max(y1);
        }
        out.push((min_y, max_y));
    }
}

/// Group *consecutive* same-material items into `out` (reusing its capacity).
#[inline]
pub fn batch_into(items: &[DisplayItem], out: &mut Vec<Batch>) {
    out.clear();
    for (i, item) in items.iter().enumerate() {
        let (kind, key) = batch_key(item);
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

/// Remove geometry outside `viewport`, returning how many items were
/// removed. Text is retained because ink can exceed estimated bounds.
/// For owned scenes (exporters,
/// bare-metal strips); the retained-scene pipeline must cull at build
/// time instead, since batches and incremental ranges index into it.
pub fn cull_to_viewport(items: &mut Vec<DisplayItem>, viewport: Rect) -> usize {
    let before = items.len();
    items.retain(|item| {
        matches!(item, DisplayItem::Text(_)) || !item.bounds().intersect(viewport).is_empty()
    });
    before - items.len()
}

/// Shift every item by `(dx, dy)` (rects and text origins). The XR
/// evaluation's per-eye scene copies are built with this; painter's
/// order is preserved.
pub fn translate_items(items: &[DisplayItem], dx: f32, dy: f32) -> Vec<DisplayItem> {
    items
        .iter()
        .map(|item| match item {
            DisplayItem::Rect {
                rect,
                color,
                radius,
                border,
            } => DisplayItem::Rect {
                rect: Rect::new(rect.x + dx, rect.y + dy, rect.w, rect.h),
                color: *color,
                radius: *radius,
                border: *border,
            },
            DisplayItem::Text(t) => DisplayItem::Text(TextItem {
                origin: Point::new(t.origin.x + dx, t.origin.y + dy),
                ..*t
            }),
            DisplayItem::Image { rect, path, radius } => DisplayItem::Image {
                rect: Rect::new(rect.x + dx, rect.y + dy, rect.w, rect.h),
                path: *path,
                radius: *radius,
            },
        })
        .collect()
}

/// Group *consecutive* same-material items (painter's order is preserved, so
/// overlapping correctness never depends on the batcher).
pub fn batch(items: &[DisplayItem]) -> Vec<Batch> {
    let mut out: Vec<Batch> = Vec::new();
    batch_into(items, &mut out);
    out
}

/// Anything that can turn the batched scene into pixels: wgpu/metal/gl backend
/// in production, `NullGpu` in tests, `CpuRenderer` without any GPU at all.
pub trait GpuDevice {
    fn draw(&mut self, batches: &[Batch], items: &[DisplayItem], interner: &Interner);
}

#[derive(Default)]
pub struct NullGpu {
    pub draw_calls: u64,
    pub batches_seen: u64,
}
impl GpuDevice for NullGpu {
    fn draw(&mut self, batches: &[Batch], _items: &[DisplayItem], _interner: &Interner) {
        self.draw_calls += 1;
        self.batches_seen += batches.len() as u64;
    }
}

// ---------------------------------------------------------------- CPU rasterizer

enum SceneCull<'a> {
    None,
    Bitmap(&'a [(f32, f32)]),
    Shaped(&'a [InkRun]),
}

pub struct CpuRenderer<B = Vec<u32>> {
    pub fb: B,
    pub w: u32,
    pub h: u32,
    pub clear: Color,
    pub pixels_written: u64,
    pub items_painted: u64,
}
impl CpuRenderer {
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
        interner: &Interner,
        scratch: &mut [u32],
        mut emit: impl FnMut(u32, &[u32]),
    ) -> bool {
        // Every integral strip boundary must be exact in raster coordinates.
        if w == 0 || h == 0 || w > (1 << 24) || h > (1 << 24) || w.checked_mul(h).is_none() {
            return false;
        }
        let (Ok(stride), Ok(height)) = (usize::try_from(w), usize::try_from(h)) else {
            return false;
        };
        if scratch.is_empty() || !scratch.len().is_multiple_of(stride) {
            return false;
        }
        let max_rows = (scratch.len() / stride).min(height) as u32;
        let mut first = 0;
        while first < h {
            let rows = max_rows.min(h - first);
            let pixels = &mut scratch[..rows as usize * stride];
            // A fresh owned framebuffer starts with clear's RGB even when
            // its alpha is zero; no previous strip pixels may leak through.
            if clear.a != 255 {
                pixels.fill(clear.to_argb());
            }
            let mut strip = CpuRenderer {
                fb: pixels,
                w,
                h,
                clear,
                pixels_written: 0,
                items_painted: 0,
            };
            let clip = Rect::new(0.0, first as f32, w as f32, rows as f32);
            strip.render_rects_at::<true>(items, interner, &[clip], None, SceneCull::None, first);
            emit(first, strip.fb);
            first += rows;
        }
        true
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w == self.w && h == self.h {
            return;
        }
        self.w = w;
        self.h = h;
        self.fb.clear();
        self.fb.resize((w * h) as usize, self.clear.to_argb());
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
fn strip_row<const STRIP: bool>(row: usize, first_row: u32) -> usize {
    if STRIP {
        row - first_row as usize
    } else {
        row
    }
}

impl<B: AsRef<[u32]> + AsMut<[u32]>> CpuRenderer<B> {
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
        let a = src.a as u32;
        let inv = 255 - a;
        let dr = (dst >> 16) & 0xff;
        let dg = (dst >> 8) & 0xff;
        let db = dst & 0xff;
        let r = (src.r as u32 * a + dr * inv + 127) / 255;
        let g = (src.g as u32 * a + dg * inv + 127) / 255;
        let b = (src.b as u32 * a + db * inv + 127) / 255;
        0xff00_0000 | (r << 16) | (g << 8) | b
    }

    #[cfg(test)]
    fn fill(&mut self, rect: Rect, color: Color, radius: f32, border: Option<Color>, clip: Rect) {
        self.fill_at::<false>(rect, color, radius, border, clip, 0);
    }

    fn fill_at<const STRIP: bool>(
        &mut self,
        rect: Rect,
        color: Color,
        radius: f32,
        border: Option<Color>,
        clip: Rect,
        first_row: u32,
    ) {
        let r = rect.intersect(clip);
        if r.is_empty() || color.a == 0 {
            return;
        }
        let x0 = r.x.max(0.0) as i32;
        let y0 = r.y.max(0.0) as i32;
        let x1 = (ceilf(r.right()) as i32).min(self.w as i32);
        let y1 = (ceilf(r.bottom()) as i32).min(self.h as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let stride = self.w as usize;
        if radius <= 0.0 && border.is_none() && color.a == 255 {
            let value = color.to_argb();
            for y in y0 as usize..y1 as usize {
                let row = strip_row::<STRIP>(y, first_row) * stride;
                self.fb.as_mut()[row + x0 as usize..row + x1 as usize].fill(value);
            }
            self.pixels_written += (x1 - x0) as u64 * (y1 - y0) as u64;
            return;
        }
        #[cfg(feature = "std")]
        if radius > 0.0
            && color.a == 255
            && border.is_none_or(|b| {
                b.a == 255
                    && rect.w >= 1.0
                    && rect.h >= 1.0
                    && rect.x.abs().max(rect.y.abs()) + rect.w.max(rect.h) < (1 << 24) as f32
            })
        {
            let rad = radius.min(rect.w / 2.0).min(rect.h / 2.0);
            if rad <= 0.0 {
                let value = color.to_argb();
                for y in y0 as usize..y1 as usize {
                    let row = strip_row::<STRIP>(y, first_row) * stride;
                    self.fb.as_mut()[row + x0 as usize..row + x1 as usize].fill(value);
                }
                self.pixels_written += (x1 - x0) as u64 * (y1 - y0) as u64;
                return;
            }
            let value = color.to_argb();
            let border = border.as_ref().map(Color::to_argb);
            let lo_x = rect.x + rad;
            let hi_x = (rect.right() - rad).max(lo_x);
            let lo_y = rect.y + rad;
            let hi_y = (rect.bottom() - rad).max(lo_y);
            let r2 = rad * rad;
            let mut written = 0u64;
            for y in y0..y1 {
                let py = y as f32 + 0.5;
                let cy = py.max(lo_y).min(hi_y);
                let dy = py - cy;
                let dy2 = dy * dy;
                let rem = r2 - dy2;
                if rem < 0.0 {
                    continue;
                }
                let max_dx = rem.sqrt();
                let mut sx0 = (ceilf(lo_x - max_dx - 0.5) as i32).max(x0);
                let mut sx1 = (floorf(hi_x + max_dx - 0.5) as i32 + 1).min(x1);
                // Exact boundary verification against dx*dx + dy*dy <= r*r.
                while sx0 > x0 {
                    let px = (sx0 - 1) as f32 + 0.5;
                    let dx = px - px.max(lo_x).min(hi_x);
                    if dx * dx + dy2 <= r2 {
                        sx0 -= 1;
                    } else {
                        break;
                    }
                }
                while sx0 < sx1 {
                    let px = sx0 as f32 + 0.5;
                    let dx = px - px.max(lo_x).min(hi_x);
                    if dx * dx + dy2 <= r2 {
                        break;
                    }
                    sx0 += 1;
                }
                while sx1 < x1 {
                    let px = sx1 as f32 + 0.5;
                    let dx = px - px.max(lo_x).min(hi_x);
                    if dx * dx + dy2 <= r2 {
                        sx1 += 1;
                    } else {
                        break;
                    }
                }
                while sx1 > sx0 {
                    let px = (sx1 - 1) as f32 + 0.5;
                    let dx = px - px.max(lo_x).min(hi_x);
                    if dx * dx + dy2 <= r2 {
                        break;
                    }
                    sx1 -= 1;
                }
                if sx0 < sx1 {
                    let row = strip_row::<STRIP>(y as usize, first_row) * stride;
                    let dst = &mut self.fb.as_mut()[row + sx0 as usize..row + sx1 as usize];
                    if let Some(border) = border {
                        // Keep the same fractional one-pixel border test as
                        // the per-pixel path. Only the edge spans need it.
                        if y as f32 - rect.y < 1.0 || rect.bottom() - (y as f32 + 1.0) < 1.0 {
                            dst.fill(border);
                        } else {
                            let mut left = sx0;
                            let mut right = sx1;
                            while left < right && left as f32 - rect.x < 1.0 {
                                left += 1;
                            }
                            while left < right && rect.right() - ((right - 1) as f32 + 1.0) < 1.0 {
                                right -= 1;
                            }
                            let (left, right) = ((left - sx0) as usize, (right - sx0) as usize);
                            dst[..left].fill(border);
                            dst[left..right].fill(value);
                            dst[right..].fill(border);
                        }
                    } else {
                        dst.fill(value);
                    }
                    written += (sx1 - sx0) as u64;
                }
            }
            self.pixels_written += written;
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                if radius > 0.0 && !rounded_contains(rect, radius, x as f32 + 0.5, y as f32 + 0.5) {
                    continue;
                }
                let idx = if STRIP {
                    (y as usize - first_row as usize) * stride + x as usize
                } else {
                    (y as u32 * self.w + x as u32) as usize
                };
                let is_border = border.is_some()
                    && (x as f32 - rect.x < 1.0
                        || rect.right() - (x as f32 + 1.0) < 1.0
                        || y as f32 - rect.y < 1.0
                        || rect.bottom() - (y as f32 + 1.0) < 1.0);
                let col = if is_border { border.unwrap() } else { color };
                let p = &mut self.fb.as_mut()[idx];
                *p = Self::blend(*p, col);
                self.pixels_written += 1;
            }
        }
    }

    /// Repaint only damaged rects: clear each to `clear`, redraw clipped items.
    pub fn render(&mut self, items: &[DisplayItem], interner: &Interner, damage: &Damage) {
        self.render_with_sys(items, interner, damage, None);
    }

    pub fn render_with_sys(
        &mut self,
        items: &[DisplayItem],
        interner: &Interner,
        damage: &Damage,
        sys: Option<&dyn TextSystem>,
    ) {
        self.render_with_chunks(items, interner, damage, sys, None);
    }

    #[doc(hidden)]
    pub fn render_with_chunks(
        &mut self,
        items: &[DisplayItem],
        interner: &Interner,
        damage: &Damage,
        sys: Option<&dyn TextSystem>,
        chunk_y: Option<&[(f32, f32)]>,
    ) {
        self.render_rects(items, interner, &damage.rects, sys, chunk_y);
    }

    /// Use ink records from the latest update of the same scene, interner
    /// and text system.
    #[doc(hidden)]
    pub fn render_with_ink(
        &mut self,
        items: &[DisplayItem],
        interner: &Interner,
        damage: &Damage,
        sys: &dyn TextSystem,
        ink: &InkDamage,
    ) {
        self.render_rects_at::<false>(
            items,
            interner,
            &damage.rects,
            Some(sys),
            SceneCull::Shaped(&ink.previous),
            0,
        );
    }

    pub(crate) fn render_rects(
        &mut self,
        items: &[DisplayItem],
        interner: &Interner,
        damage: &[Rect],
        sys: Option<&dyn TextSystem>,
        chunk_y: Option<&[(f32, f32)]>,
    ) {
        // Unshaped chunk spans do not account for overhang.
        let cull = match (sys, chunk_y) {
            (None, Some(bounds)) => SceneCull::Bitmap(bounds),
            _ => SceneCull::None,
        };
        self.render_rects_at::<false>(items, interner, damage, sys, cull, 0);
    }

    fn render_rects_at<const STRIP: bool>(
        &mut self,
        items: &[DisplayItem],
        interner: &Interner,
        damage: &[Rect],
        sys: Option<&dyn TextSystem>,
        cull: SceneCull<'_>,
        first_row: u32,
    ) {
        if damage.is_empty() {
            return;
        }
        let fb_rect = Rect::new(0.0, 0.0, self.w as f32, self.h as f32);
        for &dr in damage {
            let clip = dr.intersect(fb_rect);
            if clip.is_empty() {
                continue;
            }
            // If an early opaque, unrounded, borderless rect covers the entire
            // clip (before any partially-covering item), clearing `clip` first
            // would be immediately overwritten — skip the redundant fill.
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
                        if color.a == 255
                            && *radius <= 0.0
                            && border.is_none()
                            && rect.x <= clip.x
                            && rect.y <= clip.y
                            && rect.right() >= clip.right()
                            && rect.bottom() >= clip.bottom()
                        {
                            covered = true;
                        }
                        break;
                    }
                    DisplayItem::Text(t) => {
                        if sys.is_none()
                            && t.size > 0.0
                            && (t.origin.y >= clip.bottom()
                                || t.origin.y + t.size * 1.25 <= clip.y
                                || t.origin.x >= clip.right())
                        {
                            continue;
                        }
                        break;
                    }
                    DisplayItem::Image { rect, .. } => {
                        if rect.intersect(clip).is_empty() {
                            continue;
                        }
                        break;
                    }
                }
            }
            if !covered {
                self.fill_at::<STRIP>(clip, self.clear, 0.0, None, clip, first_row);
            }
            if let SceneCull::Bitmap(cy) = cull {
                for (ci, &(min_y, max_y)) in cy.iter().enumerate() {
                    if max_y <= clip.y || min_y >= clip.bottom() {
                        continue;
                    }
                    let start = ci * SCENE_CHUNK_SIZE;
                    let end = (start + SCENE_CHUNK_SIZE).min(items.len());
                    for item in &items[start..end] {
                        self.paint_item::<STRIP>(item, interner, clip, sys, first_row);
                    }
                }
            } else if let SceneCull::Shaped(runs) = cull {
                let mut runs = runs.iter();
                for item in items {
                    if let DisplayItem::Text(t) = item {
                        if runs.next().is_some_and(|r| {
                            r.item == *t
                                && r.y
                                    .is_some_and(|(lo, hi)| lo >= clip.bottom() || hi < clip.y)
                        }) {
                            self.items_painted += 1;
                            continue;
                        }
                    }
                    self.paint_item::<STRIP>(item, interner, clip, sys, first_row);
                }
            } else {
                for item in items {
                    self.paint_item::<STRIP>(item, interner, clip, sys, first_row);
                }
            }
        }
    }

    #[inline]
    fn paint_item<const STRIP: bool>(
        &mut self,
        item: &DisplayItem,
        interner: &Interner,
        clip: Rect,
        sys: Option<&dyn TextSystem>,
        first_row: u32,
    ) {
        match item {
            DisplayItem::Rect {
                rect,
                color,
                radius,
                border,
            } => {
                if rect.intersect(clip).is_empty() {
                    return;
                }
                self.items_painted += 1;
                self.fill_at::<STRIP>(*rect, *color, *radius, *border, clip, first_row);
            }
            DisplayItem::Text(t) => {
                if sys.is_none()
                    && t.size > 0.0
                    && (t.origin.y >= clip.bottom()
                        || t.origin.y + t.size * 1.25 <= clip.y
                        || t.origin.x >= clip.right())
                {
                    return;
                }
                self.items_painted += 1;
                self.draw_text::<STRIP>(t, interner, clip, sys, first_row);
            }
            DisplayItem::Image { rect, path, radius } => {
                if rect.intersect(clip).is_empty() {
                    return;
                }
                self.items_painted += 1;
                let s = interner.resolve(*path);
                let h = fnv1a(0x811c_9dc5, s.as_bytes());
                let tint = Color::rgb(
                    60 + (h % 140) as u8,
                    60 + ((h >> 8) % 140) as u8,
                    60 + ((h >> 16) % 140) as u8,
                );
                self.fill_at::<STRIP>(
                    *rect,
                    tint,
                    *radius,
                    Some(Color::WHITE.with_alpha(80)),
                    clip,
                    first_row,
                );
            }
        }
    }

    fn draw_text<const STRIP: bool>(
        &mut self,
        t: &TextItem,
        interner: &Interner,
        clip: Rect,
        sys: Option<&dyn TextSystem>,
        first_row: u32,
    ) {
        // With a shaping backend installed, glyphs are real rasterized coverage
        // (cosmic-text/swash). Otherwise the built-in 5x7 bitmap font is used;
        // non-ASCII falls back to a hollow block.
        let line_h = t.size * 1.25;
        let row_h = line_h / 7.0;
        if sys.is_none() && line_h.is_finite() && line_h > 0.0 && t.origin.y.is_finite() {
            // Use the exact last bitmap row and fallback-block extents, not
            // DisplayItem::bounds(), which has an approximate text width.
            // Shaped glyphs can have arbitrary overhangs and stay unculled.
            let bitmap_bottom = (t.origin.y + 6.0 * row_h) + row_h * 0.85;
            let fallback_bottom = (t.origin.y + row_h) + (line_h - 2.0 * row_h);
            if t.origin.y >= clip.bottom() || bitmap_bottom.max(fallback_bottom) <= clip.y {
                return;
            }
        }
        let s = interner.resolve(t.text);
        let visual = visual_order(s);
        let mut x = t.origin.x;
        let baseline = t.origin.y + t.size * 0.9;
        if sys.is_none() && t.color.a == 255 {
            // Fast inline 5x7 bitmap text rasterizer (opaque): precompute row
            // pixel spans once per TextItem and cull characters horizontally.
            let value = t.color.to_argb();
            let stride = self.w as usize;
            let fb_w = self.w as i32;
            let fb_h = self.h as i32;
            let dot_h = row_h * 0.85;
            let mut row_spans = [(0i32, 0i32); 7];
            for (row, span) in row_spans.iter_mut().enumerate() {
                let ry = t.origin.y + row as f32 * row_h;
                let ry_end = ry + dot_h;
                let cy0 = ry.max(clip.y);
                let cy1 = ry_end.min(clip.bottom());
                if cy1 > cy0 {
                    let py0 = cy0.max(0.0) as i32;
                    let py1 = (ceilf(cy1) as i32).min(fb_h);
                    *span = (py0, py1);
                }
            }
            let clip_l = clip.x;
            let clip_r = clip.right();
            let ascii_adv = t.size * 0.6;
            let ascii_cell_w = ascii_adv / 5.0;
            let ascii_dot_w = ascii_cell_w * 0.85;
            let mut written = 0u64;
            for ch in visual.chars() {
                if x >= clip_r {
                    break;
                }
                if (' '..='~').contains(&ch) {
                    if x + ascii_adv <= clip_l {
                        x += ascii_adv;
                        continue;
                    }
                    if ch != ' ' {
                        let glyph = FONT5X7[(ch as usize) - 32];
                        let mut col_spans = [(0usize, 0usize); 5];
                        for (col, span) in col_spans.iter_mut().enumerate() {
                            let rx = x + col as f32 * ascii_cell_w;
                            let cx0 = rx.max(clip_l);
                            let cx1 = (rx + ascii_dot_w).min(clip_r);
                            if cx1 > cx0 {
                                let px0 = cx0.max(0.0) as i32;
                                let px1 = (ceilf(cx1) as i32).min(fb_w);
                                if px0 < px1 {
                                    *span = (px0 as usize, px1 as usize);
                                }
                            }
                        }
                        for (row, &bits) in glyph.iter().enumerate() {
                            if bits == 0 {
                                continue;
                            }
                            let (py0, py1) = row_spans[row];
                            if py0 >= py1 {
                                continue;
                            }
                            for (col, &(px0, px1)) in col_spans.iter().enumerate() {
                                if bits & (1u8 << (4 - col)) != 0 && px0 < px1 {
                                    for py in py0 as usize..py1 as usize {
                                        let off = strip_row::<STRIP>(py, first_row) * stride;
                                        for px in px0..px1 {
                                            self.fb.as_mut()[off + px] = value;
                                        }
                                    }
                                    written += (px1 - px0) as u64 * (py1 - py0) as u64;
                                }
                            }
                        }
                    }
                    x += ascii_adv;
                } else {
                    let adv = char_advance(ch, t.size);
                    if x + adv > clip_l {
                        self.fill_at::<STRIP>(
                            Rect::new(x, t.origin.y + row_h, adv * 0.8, line_h - 2.0 * row_h),
                            t.color,
                            0.0,
                            Some(t.color),
                            clip,
                            first_row,
                        );
                    }
                    x += adv;
                }
            }
            self.pixels_written += written;
            return;
        }
        for ch in visual.chars() {
            if let Some(sys) = sys {
                if let Some(g) = sys.glyph(ch, t.size) {
                    let gx = x + g.left as f32;
                    let gy = baseline - g.top as f32;
                    x += g.advance;
                    // Test the first and last sample positions, not the
                    // advance or nominal line box: either can miss overhang.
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
                            if a == 0 {
                                continue;
                            }
                            let px = gx + col as f32;
                            let py = gy + row as f32;
                            if px < clip.x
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
                            let idx = if STRIP {
                                (iy as usize - first_row as usize) * self.w as usize + ix as usize
                            } else {
                                (iy as u32 * self.w + ix as u32) as usize
                            };
                            let a = if t.color.a == 255 {
                                a
                            } else {
                                ((u16::from(a) * u16::from(t.color.a) + 127) / 255) as u8
                            };
                            let col = Color { a, ..t.color };
                            let p = &mut self.fb.as_mut()[idx];
                            *p = Self::blend(*p, col);
                            self.pixels_written += 1;
                        }
                    }
                    continue;
                }
            }
            let adv = char_advance(ch, t.size);
            let cell_w = adv / 5.0;
            if (' '..='~').contains(&ch) {
                let glyph = FONT5X7[(ch as usize) - 32];
                for (row, &bits) in glyph.iter().enumerate() {
                    for col in 0..5 {
                        if bits & (1u8 << (4 - col)) != 0 {
                            self.fill_at::<STRIP>(
                                Rect::new(
                                    x + col as f32 * cell_w,
                                    t.origin.y + row as f32 * row_h,
                                    cell_w * 0.85,
                                    row_h * 0.85,
                                ),
                                t.color,
                                0.0,
                                None,
                                clip,
                                first_row,
                            );
                        }
                    }
                }
            } else if ch != ' ' {
                self.fill_at::<STRIP>(
                    Rect::new(x, t.origin.y + row_h, adv * 0.8, line_h - 2.0 * row_h),
                    t.color,
                    0.0,
                    Some(t.color),
                    clip,
                    first_row,
                );
            }
            x += adv;
        }
    }

    #[cfg(feature = "std")]
    /// Export to a caller-selected local path using the process's filesystem permissions.
    pub fn write_ppm(&self, path: &str) -> std::io::Result<()> {
        let mut f = std::fs::File::create(path)?;
        write!(f, "P6\n{} {}\n255\n", self.w, self.h)?;
        let mut row = Vec::with_capacity((self.w * 3) as usize);
        for y in 0..self.h {
            row.clear();
            for x in 0..self.w {
                let c = Color::from_argb(self.fb.as_ref()[(y * self.w + x) as usize]);
                row.extend_from_slice(&[c.r, c.g, c.b]);
            }
            f.write_all(&row)?;
        }
        Ok(())
    }
}

/// Rows of the built-in 5×7 font for `ch` (bit 4 = leftmost pixel), if ASCII.
pub fn glyph_rows(ch: char) -> Option<&'static [u8; 7]> {
    if (' '..='~').contains(&ch) {
        Some(&FONT5X7[(ch as usize) - 32])
    } else {
        None
    }
}

/// 5x7 bitmap font, ASCII 32..=126, one byte per row (bit 4 = leftmost pixel).
const FONT5X7: [[u8; 7]; 95] = [
    [0, 0, 0, 0, 0, 0, 0],                                     // space
    [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0b00100], // !
    [0b01010, 0b01010, 0b01010, 0, 0, 0, 0],                   // "
    [
        0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010,
    ], // #
    [
        0b00100, 0b01111, 0b10100, 0b01110, 0b00101, 0b11110, 0b00100,
    ], // $
    [
        0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011,
    ], // %
    [
        0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101,
    ], // &
    [0b00100, 0b00100, 0b01000, 0, 0, 0, 0],                   // '
    [
        0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010,
    ], // (
    [
        0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000,
    ], // )
    [
        0b00100, 0b10101, 0b01110, 0b11111, 0b01110, 0b10101, 0b00100,
    ], // *
    [0, 0b00100, 0b00100, 0b01111, 0b00100, 0b00100, 0],       // +
    [0, 0, 0, 0, 0b01100, 0b00100, 0b01000],                   // ,
    [0, 0, 0, 0b01111, 0, 0, 0],                               // -
    [0, 0, 0, 0, 0, 0b01100, 0b01100],                         // .
    [
        0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000,
    ], // /
    [
        0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
    ], // 0
    [
        0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ], // 1
    [
        0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
    ], // 2
    [
        0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
    ], // 3
    [
        0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
    ], // 4
    [
        0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
    ], // 5
    [
        0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
    ], // 6
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
    ], // 7
    [
        0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
    ], // 8
    [
        0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
    ], // 9
    [0, 0b01100, 0b01100, 0, 0b01100, 0b01100, 0],             // :
    [0, 0b01100, 0b01100, 0, 0b01100, 0b00100, 0b01000],       // ;
    [
        0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010,
    ], // <
    [0, 0, 0b11111, 0, 0b11111, 0, 0],                         // =
    [
        0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000,
    ], // >
    [0b01110, 0b10001, 0b00001, 0b00110, 0b00100, 0, 0b00100], // ?
    [
        0b01110, 0b10001, 0b10111, 0b10101, 0b10110, 0b10000, 0b01110,
    ], // @
    [
        0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
    ], // A
    [
        0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
    ], // B
    [
        0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
    ], // C
    [
        0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100,
    ], // D
    [
        0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
    ], // E
    [
        0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
    ], // F
    [
        0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111,
    ], // G
    [
        0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
    ], // H
    [
        0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ], // I
    [
        0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100,
    ], // J
    [
        0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
    ], // K
    [
        0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
    ], // L
    [
        0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
    ], // M
    [
        0b10001, 0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001,
    ], // N
    [
        0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
    ], // O
    [
        0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
    ], // P
    [
        0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
    ], // Q
    [
        0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
    ], // R
    [
        0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
    ], // S
    [
        0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
    ], // T
    [
        0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
    ], // U
    [
        0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
    ], // V
    [
        0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
    ], // W
    [
        0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b01010, 0b10001,
    ], // X
    [
        0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
    ], // Y
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
    ], // Z
    [
        0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110,
    ], // [
    [
        0b10000, 0b10000, 0b01000, 0b00100, 0b00010, 0b00001, 0b00001,
    ], // backslash
    [
        0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110,
    ], // ]
    [0b00100, 0b01010, 0b10001, 0, 0, 0, 0],                   // ^
    [0, 0, 0, 0, 0, 0, 0b11111],                               // _
    [0b01000, 0b00100, 0b00010, 0, 0, 0, 0],                   // `
    [0, 0, 0b01110, 0b00001, 0b01111, 0b10001, 0b01111],       // a
    [
        0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b11110,
    ], // b
    [0, 0, 0b01110, 0b10001, 0b10000, 0b10001, 0b01110],       // c
    [
        0b00001, 0b00001, 0b01111, 0b10001, 0b10001, 0b10001, 0b01111,
    ], // d
    [0, 0, 0b01110, 0b10001, 0b11111, 0b10000, 0b01110],       // e
    [
        0b00110, 0b01001, 0b01000, 0b11110, 0b01000, 0b01000, 0b01000,
    ], // f
    [0, 0, 0b01111, 0b10001, 0b10001, 0b01111, 0b00001],       // g
    [
        0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b10001,
    ], // h
    [0b00100, 0, 0b01100, 0b00100, 0b00100, 0b00100, 0b01110], // i
    [0b00010, 0, 0b00110, 0b00010, 0b00010, 0b10010, 0b01100], // j
    [
        0b10000, 0b10000, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010,
    ], // k
    [
        0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ], // l
    [0, 0, 0b11010, 0b10101, 0b10101, 0b10101, 0b10101],       // m
    [0, 0, 0b11110, 0b10001, 0b10001, 0b10001, 0b10001],       // n
    [0, 0, 0b01110, 0b10001, 0b10001, 0b10001, 0b01110],       // o
    [0, 0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000], // p
    [0, 0, 0b00001, 0b01111, 0b10001, 0b10001, 0b01111],       // q
    [0, 0, 0b10110, 0b11001, 0b10000, 0b10000, 0b10000],       // r
    [0, 0, 0b01111, 0b10000, 0b01110, 0b00001, 0b11110],       // s
    [
        0b01000, 0b01000, 0b11100, 0b01000, 0b01000, 0b01001, 0b00110,
    ], // t
    [0, 0, 0b10001, 0b10001, 0b10001, 0b10011, 0b01101],       // u
    [0, 0, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],       // v
    [0, 0, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010],       // w
    [0, 0, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001],       // x
    [0, 0, 0b10001, 0b10001, 0b10001, 0b01111, 0b00001],       // y
    [0, 0, 0b11111, 0b00010, 0b00100, 0b01000, 0b11111],       // z
    [
        0b00110, 0b01000, 0b01000, 0b11100, 0b01000, 0b01000, 0b00110,
    ], // {
    [
        0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
    ], // |
    [
        0b01100, 0b00010, 0b00010, 0b00111, 0b00010, 0b00010, 0b01100,
    ], // }
    [0, 0, 0b01001, 0b10110, 0, 0, 0],                         // ~
];

fn rounded_contains(rect: Rect, radius: f32, px: f32, py: f32) -> bool {
    let r = radius.min(rect.w / 2.0).min(rect.h / 2.0);
    if r <= 0.0 {
        return true;
    }
    // When the radius saturates a fractional dimension, rounding can put
    // its two center bounds a float apart in the wrong order. Treat them as
    // one center instead of passing a reversed interval to f32::clamp.
    let nearest = |p: f32, start: f32, end: f32| {
        let lo = start + r;
        p.max(lo).min((end - r).max(lo))
    };
    let cx = nearest(px, rect.x, rect.right());
    let cy = nearest(py, rect.y, rect.bottom());
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy <= r * r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batching_groups_consecutive_same_material() {
        let items: Vec<DisplayItem> = (0..10)
            .map(|_| DisplayItem::Rect {
                rect: Rect::new(0.0, 0.0, 4.0, 4.0),
                color: Color::WHITE,
                radius: 0.0,
                border: None,
            })
            .collect();
        let b = batch(&items);
        assert_eq!(b.len(), 1);
        assert_eq!((b[0].start, b[0].end), (0, 10));
    }

    #[test]
    fn cpu_fill_alpha_and_radius() {
        let mut r = CpuRenderer::new(20, 20, Color::BLACK);
        let items = vec![
            DisplayItem::Rect {
                rect: Rect::new(2.0, 2.0, 10.0, 10.0),
                color: Color::WHITE,
                radius: 0.0,
                border: None,
            },
            DisplayItem::Rect {
                rect: Rect::new(10.0, 2.0, 8.0, 8.0),
                color: Color::rgba(255, 0, 0, 128),
                radius: 0.0,
                border: None,
            },
            DisplayItem::Rect {
                rect: Rect::new(2.0, 14.0, 8.0, 6.0),
                color: Color::WHITE,
                radius: 4.0,
                border: None,
            },
        ];
        let mut d = Damage::default();
        d.add(Rect::new(0.0, 0.0, 20.0, 20.0));
        r.render(&items, &Interner::new(), &d);
        assert_eq!(r.pixel(5, 5), Color::WHITE);
        assert_eq!(r.pixel(18, 18), Color::BLACK); // untouched
        let blended = r.pixel(12, 5);
        assert!(
            blended.r > 100 && blended.g < 80,
            "alpha blend expected, got {:?}",
            blended
        );
        assert_eq!(
            r.pixel(2, 14),
            Color::BLACK,
            "rounded corner must be cut out"
        );
        assert_eq!(r.pixel(6, 17), Color::WHITE);
    }

    #[test]
    fn cull_to_viewport_drops_only_offscreen_items_and_paints_identically() {
        // 100x100 grid of 10px rects (10_000 items); viewport covers the
        // top-left 320x200 region = 32x20 items fully, plus edge-straddlers
        // whose bounds intersect it.
        let mut interner = Interner::new();
        let label = interner.get_or_intern("x");
        let mut items: Vec<DisplayItem> = (0..100)
            .flat_map(|row| {
                (0..100).map(move |col| DisplayItem::Rect {
                    rect: Rect::new((col * 10) as f32, (row * 10) as f32, 10.0, 10.0),
                    color: Color::rgb(col as u8, row as u8, 128),
                    radius: 0.0,
                    border: None,
                })
            })
            .collect();
        // One text item well inside, one well outside.
        items.push(DisplayItem::Text(TextItem {
            origin: Point::new(5.0, 5.0),
            text: label,
            size: 14.0,
            color: Color::WHITE,
        }));
        items.push(DisplayItem::Text(TextItem {
            origin: Point::new(5000.0, 5000.0),
            text: label,
            size: 14.0,
            color: Color::WHITE,
        }));
        assert_eq!(items.len(), 10_002);

        let viewport = Rect::new(0.0, 0.0, 320.0, 200.0);
        let mut reference = CpuRenderer::new(320, 200, Color::BLACK);
        let mut damage = Damage::default();
        damage.add(viewport);
        reference.render(&items, &interner, &damage);
        let painted_before = reference.items_painted;
        let batches_before = batch(&items).len();

        let removed = cull_to_viewport(&mut items, viewport);
        // Visible rects: cols 0..32, rows 0..20 = 640. Keep both text items.
        assert_eq!(items.len(), 642, "removed={removed}");
        assert_eq!(removed, 10_002 - 642);

        let mut culled = CpuRenderer::new(320, 200, Color::BLACK);
        culled.render(&items, &interner, &damage);
        if culled.fb != reference.fb {
            let at = culled
                .fb
                .iter()
                .zip(&reference.fb)
                .position(|(a, b)| a != b)
                .unwrap();
            panic!(
                "first differing pixel at ({}, {}): culled={:#x} reference={:#x} painted_before={painted_before} items_left={}",
                at % 320,
                at / 320,
                culled.fb[at],
                reference.fb[at],
                items.len()
            );
        }
        // Damage clipping already limits repaint work to the 641 visible
        // items; culling's win is iteration/batching over the other 9361.
        assert_eq!(culled.items_painted, painted_before);
        let batches_after = batch(&items).len();
        assert!(
            batches_after < batches_before,
            "batches drop from {batches_before} to {batches_after}"
        );
    }

    #[test]
    fn translated_copies_form_a_stereo_pair_with_expected_disparity() {
        // XR evaluation prototype: same scene translated per eye.
        let inr = Interner::new();
        let scene = [DisplayItem::Rect {
            rect: Rect::new(90.0, 40.0, 20.0, 20.0),
            color: Color::rgb(255, 0, 0),
            radius: 0.0,
            border: None,
        }];
        let render = |dx: f32| {
            let items = translate_items(&scene, dx, 0.0);
            let mut fb = vec![0u32; 200 * 100];
            let mut damage = Damage::default();
            damage.add(Rect::new(0.0, 0.0, 200.0, 100.0));
            let mut renderer = CpuRenderer::from_pixels(200, 100, Color::BLACK, &mut fb).unwrap();
            renderer.render(&items, &inr, &damage);
            fb
        };
        let left = render(-50.0);
        let right = render(50.0);
        let red = Color::rgb(255, 0, 0).to_argb();
        let red_xs = |fb: &[u32]| {
            (0..200)
                .filter(|&x| fb[50 * 200 + x] == red)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            red_xs(&left),
            (40..60).collect::<Vec<_>>(),
            "left eye shifted -50"
        );
        assert_eq!(
            red_xs(&right),
            (140..160).collect::<Vec<_>>(),
            "right eye shifted +50"
        );
    }

    #[test]
    fn cull_to_viewport_edge_touching_items_are_removed() {
        let mut items = vec![
            DisplayItem::Rect {
                rect: Rect::new(320.0, 0.0, 10.0, 10.0), // shares only the x=320 edge
                color: Color::WHITE,
                radius: 0.0,
                border: None,
            },
            DisplayItem::Rect {
                rect: Rect::new(319.0, 0.0, 10.0, 10.0), // 1px inside
                color: Color::WHITE,
                radius: 0.0,
                border: None,
            },
        ];
        assert_eq!(
            cull_to_viewport(&mut items, Rect::new(0.0, 0.0, 320.0, 200.0)),
            1
        );
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn viewport_culling_keeps_text_whose_ink_exceeds_the_estimated_bounds() {
        let mut interner = Interner::new();
        let text = interner.get_or_intern(&"A".repeat(80));
        let mut items = vec![DisplayItem::Text(TextItem {
            origin: Point::new(-430.0, 0.0),
            text,
            size: 14.0,
            color: Color::WHITE,
        })];
        let viewport = Rect::new(0.0, 0.0, 40.0, 20.0);
        let mut damage = Damage::default();
        damage.add(viewport);
        let mut reference = CpuRenderer::new(40, 20, Color::BLACK);
        reference.render(&items, &interner, &damage);
        assert!(reference.fb.contains(&Color::WHITE.to_argb()));
        cull_to_viewport(&mut items, viewport);
        let mut culled = CpuRenderer::new(40, 20, Color::BLACK);
        culled.render(&items, &interner, &damage);
        assert!(culled.fb == reference.fb, "culling erased visible text ink");
    }

    #[test]
    fn strips_match_full_fresh_raster_across_boundaries() {
        const W: u32 = 50;
        const H: u32 = 27;
        let mut interner = Interner::new();
        let label = interner.get_or_intern("A界 Z");
        let rtl = interner.get_or_intern("שלום a");
        let image = interner.get_or_intern("fixture");
        let items = [
            DisplayItem::Rect {
                rect: Rect::new(0.0, 4.0, W as f32, 8.0),
                color: Color::WHITE,
                radius: 0.0,
                border: None,
            },
            DisplayItem::Rect {
                rect: Rect::new(-1.25, 5.75, 31.5, 19.5),
                color: Color::rgb(100, 120, 45),
                radius: 5.75,
                border: None,
            },
            DisplayItem::Rect {
                rect: Rect::new(2.5, -1.25, 25.75, 13.5),
                color: Color::rgba(240, 60, 90, 125),
                radius: 3.0,
                border: Some(Color::rgba(30, 120, 240, 80)),
            },
            DisplayItem::Rect {
                rect: Rect::new(5.25, 0.5, 21.75, 24.25),
                color: Color::rgba(20, 235, 50, 200),
                radius: 0.0,
                border: None,
            },
            DisplayItem::Text(TextItem {
                origin: Point::new(3.25, 2.75),
                text: label,
                size: 14.0,
                color: Color::BLACK,
            }),
            DisplayItem::Text(TextItem {
                origin: Point::new(1.25, 11.25),
                text: rtl,
                size: 10.0,
                color: Color::rgba(200, 240, 20, 170),
            }),
            DisplayItem::Image {
                rect: Rect::new(29.25, 6.75, 24.0, 22.0),
                path: image,
                radius: 2.5,
            },
        ];
        let clip = Rect::new(0.0, 0.0, W as f32, H as f32);
        for clear in [
            Color::BLACK,
            Color::rgba(25, 23, 81, 0),
            Color::rgba(50, 17, 90, 91),
        ] {
            let mut full = CpuRenderer::new(W, H, clear);
            full.render_rects(&items, &interner, &[clip], None, None);
            for strip_rows in [1, 3, 4, 8, 16, 32] {
                let mut next = 0;
                let pixels = W as usize * strip_rows;
                let mut scratch = vec![0x55aa33ee; pixels + 1];
                assert!(CpuRenderer::render_strips(
                    W,
                    H,
                    clear,
                    &items,
                    &interner,
                    &mut scratch[..pixels],
                    |first, strip| {
                        assert_eq!(first, next);
                        let start = (first * W) as usize;
                        assert_eq!(
                            strip.len(),
                            W as usize * strip_rows.min((H - first) as usize)
                        );
                        assert_eq!(strip, &full.fb[start..start + strip.len()]);
                        next += (strip.len() / W as usize) as u32;
                    }
                ));
                assert_eq!(next, H);
                assert_eq!(scratch[pixels], 0x55aa33ee);
            }
        }
    }

    #[test]
    fn strips_reject_invalid_dimensions_and_partial_scratch_rows() {
        for (w, h, len) in [
            (0, 2, 4),
            (2, 0, 4),
            (2, 2, 0),
            (3, 2, 4),
            (65_536, 65_536, 4),
        ] {
            let mut scratch = [0; 4];
            assert!(!CpuRenderer::render_strips(
                w,
                h,
                Color::BLACK,
                &[],
                &Interner::new(),
                &mut scratch[..len],
                |_, _| panic!("invalid input emitted a strip"),
            ));
            assert_eq!(scratch, [0; 4]);
        }
    }

    #[test]
    fn damage_repaint_leaves_undamaged_pixels_alone() {
        let mut r = CpuRenderer::new(20, 20, Color::BLACK);
        let mut inr = Interner::new();
        let d1 = Damage {
            rects: vec![Rect::new(0.0, 0.0, 20.0, 20.0)],
        };
        let items1 = vec![DisplayItem::Rect {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            color: Color::rgb(255, 0, 0),
            radius: 0.0,
            border: None,
        }];
        r.render(&items1, &inr, &d1);
        assert_eq!(r.pixel(5, 5).r, 255);
        // Next frame: only right half damaged, content there is green; left stays red.
        let items2 = vec![
            DisplayItem::Rect {
                rect: Rect::new(0.0, 0.0, 10.0, 10.0),
                color: Color::rgb(255, 0, 0),
                radius: 0.0,
                border: None,
            },
            DisplayItem::Rect {
                rect: Rect::new(10.0, 0.0, 10.0, 10.0),
                color: Color::rgb(0, 255, 0),
                radius: 0.0,
                border: None,
            },
        ];
        let d2 = Damage {
            rects: vec![Rect::new(10.0, 0.0, 10.0, 20.0)],
        };
        r.render(&items2, &inr, &d2);
        assert_eq!(
            r.pixel(5, 5),
            Color::rgb(255, 0, 0),
            "undamaged pixel must be preserved"
        );
        assert_eq!(r.pixel(15, 5), Color::rgb(0, 255, 0));
        let _ = &mut inr;
    }

    #[test]
    fn solid_fill_preserves_fractional_clip_coverage_and_write_count() {
        let mut r = CpuRenderer::new(8, 5, Color::BLACK);
        let rect = Rect::new(-2.0, 0.25, 13.0, 4.0);
        r.fill(
            rect,
            Color::WHITE,
            0.0,
            None,
            Rect::new(2.25, 1.25, 9.0, 1.5),
        );
        for y in 0..5 {
            for x in 0..8 {
                assert_eq!(
                    r.pixel(x, y),
                    if (2..8).contains(&x) && (1..3).contains(&y) {
                        Color::WHITE
                    } else {
                        Color::BLACK
                    }
                );
            }
        }
        assert_eq!(r.pixels_written, 12);
    }

    #[test]
    fn radius_saturating_fractional_width_does_not_invert_center_bounds() {
        let mut r = CpuRenderer::new(100, 40, Color::BLACK);
        r.fill(
            Rect::new(51.75, 1.0, 24.6, 30.0),
            Color::WHITE,
            15.0,
            None,
            Rect::new(0.0, 0.0, 100.0, 40.0),
        );
        assert_eq!(r.pixel(64, 15), Color::WHITE);
        assert_eq!(r.pixel(52, 1), Color::BLACK);
    }

    #[test]
    fn bitmap_text_damage_keeps_last_row_and_unbounded_width() {
        let mut inr = Interner::new();
        let text = inr.get_or_intern(&format!("{}g", " ".repeat(70)));
        let text = TextItem {
            origin: Point::new(3.25, 7.25),
            text,
            size: 14.0,
            color: Color::WHITE,
        };
        let mut full = CpuRenderer::new(650, 35, Color::BLACK);
        full.draw_text::<false>(&text, &inr, Rect::new(0.0, 0.0, 650.0, 35.0), None, 0);
        let mut clipped = CpuRenderer::new(650, 35, Color::BLACK);
        clipped.draw_text::<false>(&text, &inr, Rect::new(585.0, 22.0, 20.0, 2.0), None, 0);
        assert!(clipped.pixels_written > 0);
        for y in 22..24 {
            for x in 585..605 {
                assert_eq!(clipped.pixel(x, y), full.pixel(x, y));
            }
        }
        let n = clipped.pixels_written;
        clipped.draw_text::<false>(&text, &inr, Rect::new(585.0, 25.0, 20.0, 2.0), None, 0);
        assert_eq!(clipped.pixels_written, n);
    }

    #[test]
    fn rounded_span_fill_matches_per_pixel_sdf() {
        let cases = [
            (
                Rect::new(2.0, 3.0, 24.0, 16.0),
                6.0,
                Rect::new(0.0, 0.0, 40.0, 30.0),
            ),
            (
                Rect::new(5.75, 1.25, 24.6, 18.4),
                15.0,
                Rect::new(3.0, 0.0, 35.0, 25.0),
            ),
            (
                Rect::new(4.2, 4.8, 19.3, 13.7),
                4.5,
                Rect::new(7.5, 6.2, 14.0, 10.0),
            ),
        ];
        let mut state = 13u32;
        let mut random = |lo, n| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            lo + ((state >> 8) % n) as f32 / 16.0
        };
        let extra = (0..512).map(|_| {
            let rect = Rect::new(
                random(-37.0, 1477),
                random(-37.0, 1271),
                random(0.0625, 1031),
                random(0.0625, 777),
            );
            let radius = random(0.00001, 1033);
            let clip = Rect::new(
                random(0.0, 463),
                random(0.0, 341),
                random(0.125, 841),
                random(0.125, 627),
            );
            (rect, radius, clip)
        });
        for (rect, radius, clip) in cases.into_iter().chain(extra) {
            for border in [
                None,
                Some(Color::rgb(90, 150, 30)),
                Some(Color::rgba(90, 150, 30, 113)),
            ] {
                let mut fast = CpuRenderer::new(40, 30, Color::BLACK);
                fast.fill(rect, Color::WHITE, radius, border, clip);
                let mut expected_written = 0u64;
                let r = rect.intersect(clip);
                let x0 = r.x.max(0.0) as i32;
                let y0 = r.y.max(0.0) as i32;
                let x1 = (ceilf(r.right()) as i32).min(40);
                let y1 = (ceilf(r.bottom()) as i32).min(30);
                for y in 0..30 {
                    for x in 0..40 {
                        let inside = x >= x0
                            && x < x1
                            && y >= y0
                            && y < y1
                            && rounded_contains(rect, radius, x as f32 + 0.5, y as f32 + 0.5);
                        let edge = x as f32 - rect.x < 1.0
                            || rect.right() - (x as f32 + 1.0) < 1.0
                            || y as f32 - rect.y < 1.0
                            || rect.bottom() - (y as f32 + 1.0) < 1.0;
                        let color = if inside {
                            expected_written += 1;
                            if edge {
                                border.unwrap_or(Color::WHITE)
                            } else {
                                Color::WHITE
                            }
                        } else {
                            Color::BLACK
                        };
                        assert_eq!(
                            fast.pixel(x as u32, y as u32),
                            Color::from_argb(CpuRenderer::<Vec<u32>>::blend(
                                Color::BLACK.to_argb(),
                                color
                            )),
                            "mismatch at ({x},{y}) for {rect:?} r={radius}, border={border:?}",
                        );
                    }
                }
                assert_eq!(fast.pixels_written, expected_written);
            }
        }
    }

    #[test]
    fn shaped_glyph_clip_uses_sample_positions_and_keeps_pen_advance() {
        struct ShiftedGlyphs(core::cell::Cell<usize>);
        impl TextSystem for ShiftedGlyphs {
            fn measure(&self, _: &str, _: f32) -> Size {
                unreachable!()
            }
            fn glyph(&self, ch: char, _: f32) -> Option<GlyphImage> {
                self.0.set(self.0.get() + 1);
                Some(GlyphImage {
                    width: 4,
                    height: 3,
                    left: if ch == 'A' { -2 } else { -8 },
                    top: if ch == 'A' { 10 } else { 20 },
                    advance: 1.5,
                    alpha: vec![255; 12],
                })
            }
        }
        let mut interner = Interner::new();
        let items = [DisplayItem::Text(TextItem {
            origin: Point::new(7.75, 4.25),
            text: interner.get_or_intern("AB"),
            size: 20.0,
            color: Color::WHITE,
        })];
        let sys = ShiftedGlyphs(core::cell::Cell::new(0));
        for (clip, pixel) in [
            (Rect::new(6.75, 13.25, 1.0, 1.0), (6, 13)),
            (Rect::new(0.25, 2.25, 1.01, 1.0), (1, 2)),
        ] {
            let mut renderer = CpuRenderer::new(20, 20, Color::BLACK);
            renderer.render_rects(&items, &interner, &[clip], Some(&sys), None);
            assert_eq!(renderer.pixel(pixel.0, pixel.1), Color::WHITE);
            assert_eq!(
                renderer
                    .fb
                    .iter()
                    .filter(|&&p| p == Color::WHITE.to_argb())
                    .count(),
                1
            );
        }
        assert_eq!(sys.0.get(), 4);
    }

    #[test]
    fn shaped_line_culling_preserves_overhang_fallback_and_custom_calls() {
        struct Text {
            stable: bool,
            calls: core::cell::Cell<usize>,
        }
        impl TextSystem for Text {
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
                Some(GlyphImage {
                    width: 4,
                    height: 4,
                    left: -2,
                    top: if ch == 'A' {
                        108
                    } else if ch == 'B' {
                        -30
                    } else {
                        12
                    },
                    advance: 5.0,
                    alpha: vec![128; 16],
                })
            }
        }
        let mut interner = Interner::new();
        let items = [("A", 100.25), ("B", -40.25), ("F", 8.25), ("C", 400.25)]
            .into_iter()
            .map(|(s, y)| {
                DisplayItem::Text(TextItem {
                    origin: Point::new(7.75, y),
                    text: interner.get_or_intern(s),
                    size: 20.0,
                    color: Color::WHITE.with_alpha(172),
                })
            })
            .collect::<Vec<_>>();
        let damage = Damage {
            rects: vec![
                Rect::new(1.25, 7.75, 22.50, 5.75),
                Rect::new(1.25, 13.25, 22.50, 2.25),
            ],
        };
        for stable in [false, true] {
            let sys = Text {
                stable,
                calls: core::cell::Cell::new(0),
            };
            let mut index = InkDamage::default();
            index.update(&items, &interner, &sys, &mut Damage::default());
            sys.calls.set(0);
            let mut reference = CpuRenderer::new(30, 30, Color::BLACK);
            reference.render_with_sys(&items, &interner, &damage, Some(&sys));
            let calls = sys.calls.replace(0);
            let mut tested = CpuRenderer::new(30, 30, Color::BLACK);
            tested.render_with_ink(&items, &interner, &damage, &sys, &index);
            assert_eq!(tested.fb, reference.fb);
            assert_eq!(tested.pixels_written, reference.pixels_written);
            assert_eq!(tested.items_painted, reference.items_painted);
            assert_eq!(sys.calls.get() < calls, stable);
            assert_ne!(
                tested.pixel(5, 10),
                Color::BLACK,
                "ink far above its origin"
            );
            assert_ne!(tested.pixel(5, 8), Color::BLACK, "ink below its origin");
            assert_ne!(
                tested.pixel(7, 11),
                Color::BLACK,
                "missing glyph uses bitmap"
            );
        }
    }

    #[test]
    fn chunk_y_culling_matches_full_render() {
        let mut inr = Interner::new();
        let mut items = Vec::new();
        for i in 0..320 {
            let y = i as f32 * 18.0;
            let tid = inr.get_or_intern(&format!("line {i}"));
            items.push(DisplayItem::Rect {
                rect: Rect::new(0.0, y, 200.0, 16.0),
                color: Color::rgb((i % 200) as u8, 40, 80),
                radius: 0.0,
                border: None,
            });
            items.push(DisplayItem::Text(TextItem {
                origin: Point::new(4.0, y),
                text: tid,
                size: 14.0,
                color: Color::WHITE,
            }));
        }
        let mut chunk_y = Vec::new();
        build_scene_chunk_y(&items, &mut chunk_y);
        let mut dmg = Damage::default();
        dmg.add(Rect::new(0.0, 90.0, 200.0, 40.0));
        dmg.add(Rect::new(0.0, 400.0, 200.0, 30.0));
        let mut a = CpuRenderer::new(220, 500, Color::BLACK);
        let mut b = CpuRenderer::new(220, 500, Color::BLACK);
        a.render_with_chunks(&items, &inr, &dmg, None, None);
        b.render_with_chunks(&items, &inr, &dmg, None, Some(&chunk_y));
        assert_eq!(a.fb, b.fb);
    }
}
