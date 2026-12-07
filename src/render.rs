//! Scene definition, draw-call batching (GPUI), a wgpu-ready GPU device trait,
//! and the software CPU rasterizer (CPUI) that consumes the *same* scene.
//! Damaged regions only are repainted; everything else keeps its pixels.

use crate::core::*;
use crate::tree::Damage;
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
pub(crate) struct InkDamage {
    previous: Vec<(TextItem, Rect)>,
    next: Vec<(TextItem, Rect)>,
    runs: FastMap<(InternId, u32), Rect>,
}

impl InkDamage {
    pub(crate) fn update(
        &mut self,
        items: &[DisplayItem],
        interner: &Interner,
        sys: &dyn TextSystem,
        damage: &mut Damage,
    ) {
        self.next.clear();
        for text in items.iter().filter_map(|item| match item {
            DisplayItem::Text(t) => Some(t),
            _ => None,
        }) {
            let previous = self.previous.get(self.next.len());
            let rect = if let Some((_, rect)) = previous.filter(|(old, _)| old == text) {
                *rect
            } else {
                if let Some((_, old)) = previous {
                    damage.add(*old);
                }
                let key = (text.text, text.size.to_bits());
                let ink = if let Some(&ink) = self.runs.get(&key) {
                    ink
                } else {
                    let ink = shaped_ink(interner.resolve(text.text), text.size, sys);
                    if self.runs.len() == 1024 {
                        self.runs.clear();
                    }
                    self.runs.insert(key, ink);
                    ink
                };
                let rect = if ink.is_empty() {
                    Rect::EMPTY
                } else {
                    // Preserve whole-pixel coverage if adding the run origin
                    // rounds differently from accumulation at paint time.
                    Rect::new(ink.x + text.origin.x, ink.y + text.origin.y, ink.w, ink.h)
                        .inflate(1.0)
                };
                damage.add(rect);
                rect
            };
            self.next.push((*text, rect));
        }
        for (_, rect) in self.previous.iter().skip(self.next.len()) {
            damage.add(*rect);
        }
        std::mem::swap(&mut self.previous, &mut self.next);
    }
}

fn shaped_ink(text: &str, size: f32, sys: &dyn TextSystem) -> Rect {
    let mut bounds = Rect::EMPTY;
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
            x += g.advance;
        } else {
            let advance = char_advance(ch, size);
            bounds = bounds.union(Rect::new(x, 0.0, advance, size * 1.25));
            x += advance;
        }
    }
    bounds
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

pub(crate) const SCENE_CHUNK_SIZE: usize = 64;

#[inline]
pub(crate) fn item_y_span(item: &DisplayItem) -> (f32, f32) {
    match item {
        DisplayItem::Rect { rect, .. } | DisplayItem::Image { rect, .. } => (rect.y, rect.bottom()),
        DisplayItem::Text(t) => (t.origin.y, t.origin.y + t.size * 1.25),
    }
}

pub(crate) fn build_scene_chunk_y(items: &[DisplayItem], out: &mut Vec<(f32, f32)>) {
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

/// Group *consecutive* same-material items (painter's order is preserved, so
/// overlapping correctness never depends on the batcher).
pub fn batch(items: &[DisplayItem]) -> Vec<Batch> {
    let mut out: Vec<Batch> = Vec::new();
    batch_into(items, &mut out);
    out
}

/// Terminal backend (Ratatui-style): renders the scene as ANSI escapes —
/// rects become background-coloured cell runs, text is written as real
/// terminal text at cell coordinates (cell ≈ 8×16px by default).
#[derive(Clone, PartialEq)]
struct TermCell {
    ch: &'static str,
    fg: (u8, u8, u8),
    bg: Option<(u8, u8, u8)>,
}
impl Default for TermCell {
    fn default() -> Self {
        Self {
            ch: " ",
            fg: (255, 255, 255),
            bg: None,
        }
    }
}

pub struct TerminalDevice<W: std::io::Write> {
    pub out: W,
    pub cols: u16,
    pub rows: u16,
    pub cell_w: f32,
    pub cell_h: f32,
    prev: Vec<TermCell>,
    drawn_once: bool,
}
impl<W: std::io::Write> TerminalDevice<W> {
    pub fn new(out: W, cols: u16, rows: u16) -> Self {
        Self {
            out,
            cols,
            rows,
            cell_w: 8.0,
            cell_h: 16.0,
            prev: vec![TermCell::default(); cols as usize * rows as usize],
            drawn_once: false,
        }
    }
    fn cell_range(&self, rect: Rect) -> (u16, u16, u16, u16) {
        let x0 = (rect.x / self.cell_w).floor().clamp(0.0, self.cols as f32) as u16;
        let y0 = (rect.y / self.cell_h).floor().clamp(0.0, self.rows as f32) as u16;
        let x1 = (rect.right() / self.cell_w)
            .ceil()
            .clamp(0.0, self.cols as f32) as u16;
        let y1 = (rect.bottom() / self.cell_h)
            .ceil()
            .clamp(0.0, self.rows as f32) as u16;
        (
            x0.min(self.cols),
            y0.min(self.rows),
            x1.min(self.cols),
            y1.min(self.rows),
        )
    }
}
impl<W: std::io::Write> GpuDevice for TerminalDevice<W> {
    fn draw(&mut self, _batches: &[Batch], items: &[DisplayItem], interner: &Interner) {
        let mut grid = vec![TermCell::default(); self.cols as usize * self.rows as usize];
        let idx = |x: u16, y: u16, cols: u16| y as usize * cols as usize + x as usize;
        for item in items {
            match item {
                DisplayItem::Rect { rect, color, .. } => {
                    let (x0, y0, x1, y1) = self.cell_range(*rect);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            grid[idx(x, y, self.cols)] = TermCell {
                                ch: " ",
                                fg: (255, 255, 255),
                                bg: Some((color.r, color.g, color.b)),
                            };
                        }
                    }
                }
                DisplayItem::Text(t) => {
                    let (x0, y0, _, _) =
                        self.cell_range(Rect::new(t.origin.x, t.origin.y, 0.0, 0.0));
                    // Leak-free single-char storage: intern via a small static-free approach —
                    // reuse the resolved string's chars by storing leaked refs is wasteful;
                    // instead map ASCII printable chars to static strings.
                    let visual = visual_order(interner.resolve(t.text));
                    for (i, ch) in visual.chars().enumerate() {
                        let x = x0 + i as u16;
                        if x >= self.cols || y0 >= self.rows {
                            break;
                        }
                        let static_ch: &'static str = match ch {
                            ' ' => " ",
                            '!' => "!",
                            '"' => "\"",
                            '#' => "#",
                            '$' => "$",
                            '%' => "%",
                            '&' => "&",
                            '\'' => "'",
                            '(' => "(",
                            ')' => ")",
                            '*' => "*",
                            '+' => "+",
                            ',' => ",",
                            '-' => "-",
                            '.' => ".",
                            '/' => "/",
                            '0' => "0",
                            '1' => "1",
                            '2' => "2",
                            '3' => "3",
                            '4' => "4",
                            '5' => "5",
                            '6' => "6",
                            '7' => "7",
                            '8' => "8",
                            '9' => "9",
                            ':' => ":",
                            ';' => ";",
                            '<' => "<",
                            '=' => "=",
                            '>' => ">",
                            '?' => "?",
                            '@' => "@",
                            'A' => "A",
                            'B' => "B",
                            'C' => "C",
                            'D' => "D",
                            'E' => "E",
                            'F' => "F",
                            'G' => "G",
                            'H' => "H",
                            'I' => "I",
                            'J' => "J",
                            'K' => "K",
                            'L' => "L",
                            'M' => "M",
                            'N' => "N",
                            'O' => "O",
                            'P' => "P",
                            'Q' => "Q",
                            'R' => "R",
                            'S' => "S",
                            'T' => "T",
                            'U' => "U",
                            'V' => "V",
                            'W' => "W",
                            'X' => "X",
                            'Y' => "Y",
                            'Z' => "Z",
                            '[' => "[",
                            '\\' => "\\",
                            ']' => "]",
                            '^' => "^",
                            '_' => "_",
                            '`' => "`",
                            'a' => "a",
                            'b' => "b",
                            'c' => "c",
                            'd' => "d",
                            'e' => "e",
                            'f' => "f",
                            'g' => "g",
                            'h' => "h",
                            'i' => "i",
                            'j' => "j",
                            'k' => "k",
                            'l' => "l",
                            'm' => "m",
                            'n' => "n",
                            'o' => "o",
                            'p' => "p",
                            'q' => "q",
                            'r' => "r",
                            's' => "s",
                            't' => "t",
                            'u' => "u",
                            'v' => "v",
                            'w' => "w",
                            'x' => "x",
                            'y' => "y",
                            'z' => "z",
                            '{' => "{",
                            '|' => "|",
                            '}' => "}",
                            '~' => "~",
                            _ => "?",
                        };
                        grid[idx(x, y0, self.cols)] = TermCell {
                            ch: static_ch,
                            fg: (t.color.r, t.color.g, t.color.b),
                            bg: None,
                        };
                    }
                }
                DisplayItem::Image { rect, .. } => {
                    let (x0, y0, _, _) = self.cell_range(*rect);
                    if x0 < self.cols && y0 < self.rows {
                        grid[idx(x0, y0, self.cols)] = TermCell {
                            ch: "[",
                            fg: (255, 255, 255),
                            bg: Some((80, 80, 120)),
                        };
                    }
                }
            }
        }
        // Emit only changed cells (blit TUI-style present diffing).
        let mut s = String::new();
        if !self.drawn_once {
            s.push_str("\x1b[2J\x1b[H");
            self.drawn_once = true;
        }
        for y in 0..self.rows {
            for x in 0..self.cols {
                let i = idx(x, y, self.cols);
                if grid[i] != self.prev[i] {
                    let c = &grid[i];
                    s.push_str(&format!("\x1b[{};{}H", y + 1, x + 1));
                    match c.bg {
                        Some((r, g, b)) => s.push_str(&format!("\x1b[48;2;{r};{g};{b}m")),
                        None => s.push_str(&format!("\x1b[38;2;{};{};{}m", c.fg.0, c.fg.1, c.fg.2)),
                    }
                    s.push_str(c.ch);
                }
            }
        }
        s.push_str("\x1b[0m");
        let _ = self.out.write_all(s.as_bytes());
        let _ = self.out.flush();
        self.prev = grid;
    }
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

pub struct CpuRenderer {
    pub fb: Vec<u32>,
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
    pub fn resize(&mut self, w: u32, h: u32) {
        if w == self.w && h == self.h {
            return;
        }
        self.w = w;
        self.h = h;
        self.fb.clear();
        self.fb.resize((w * h) as usize, self.clear.to_argb());
    }
    pub fn pixel(&self, x: u32, y: u32) -> Color {
        Color::from_argb(self.fb[(y * self.w + x) as usize])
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

    fn fill(&mut self, rect: Rect, color: Color, radius: f32, border: Option<Color>, clip: Rect) {
        let r = rect.intersect(clip);
        if r.is_empty() || color.a == 0 {
            return;
        }
        let x0 = r.x.max(0.0) as i32;
        let y0 = r.y.max(0.0) as i32;
        let x1 = (r.right().ceil() as i32).min(self.w as i32);
        let y1 = (r.bottom().ceil() as i32).min(self.h as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let stride = self.w as usize;
        if radius <= 0.0 && border.is_none() && color.a == 255 {
            let value = color.to_argb();
            for y in y0 as usize..y1 as usize {
                let row = y * stride;
                self.fb[row + x0 as usize..row + x1 as usize].fill(value);
            }
            self.pixels_written += (x1 - x0) as u64 * (y1 - y0) as u64;
            return;
        }
        if radius > 0.0 && border.is_none() && color.a == 255 {
            let rad = radius.min(rect.w / 2.0).min(rect.h / 2.0);
            if rad <= 0.0 {
                let value = color.to_argb();
                for y in y0 as usize..y1 as usize {
                    let row = y * stride;
                    self.fb[row + x0 as usize..row + x1 as usize].fill(value);
                }
                self.pixels_written += (x1 - x0) as u64 * (y1 - y0) as u64;
                return;
            }
            let value = color.to_argb();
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
                let mut sx0 = ((lo_x - max_dx - 0.5).ceil() as i32).max(x0);
                let mut sx1 = ((hi_x + max_dx - 0.5).floor() as i32 + 1).min(x1);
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
                    let row = y as usize * stride;
                    self.fb[row + sx0 as usize..row + sx1 as usize].fill(value);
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
                let idx = (y as u32 * self.w + x as u32) as usize;
                let is_border = border.is_some()
                    && (x as f32 - rect.x < 1.0
                        || rect.right() - (x as f32 + 1.0) < 1.0
                        || y as f32 - rect.y < 1.0
                        || rect.bottom() - (y as f32 + 1.0) < 1.0);
                let col = if is_border { border.unwrap() } else { color };
                self.fb[idx] = Self::blend(self.fb[idx], col);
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

    pub(crate) fn render_with_chunks(
        &mut self,
        items: &[DisplayItem],
        interner: &Interner,
        damage: &Damage,
        sys: Option<&dyn TextSystem>,
        chunk_y: Option<&[(f32, f32)]>,
    ) {
        if damage.is_empty() {
            return;
        }
        let fb_rect = Rect::new(0.0, 0.0, self.w as f32, self.h as f32);
        // Chunk bounds are only valid for bitmap text (shaped glyphs may overhang).
        let chunks = if sys.is_none() { chunk_y } else { None };
        for &dr in &damage.rects {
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
                self.fill(clip, self.clear, 0.0, None, clip);
            }
            if let Some(cy) = chunks {
                for (ci, &(min_y, max_y)) in cy.iter().enumerate() {
                    if max_y <= clip.y || min_y >= clip.bottom() {
                        continue;
                    }
                    let start = ci * SCENE_CHUNK_SIZE;
                    let end = (start + SCENE_CHUNK_SIZE).min(items.len());
                    for item in &items[start..end] {
                        self.paint_item(item, interner, clip, sys);
                    }
                }
            } else {
                for item in items {
                    self.paint_item(item, interner, clip, sys);
                }
            }
        }
    }

    #[inline]
    fn paint_item(
        &mut self,
        item: &DisplayItem,
        interner: &Interner,
        clip: Rect,
        sys: Option<&dyn TextSystem>,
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
                self.fill(*rect, *color, *radius, *border, clip);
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
                self.draw_text(t, interner, clip, sys);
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
                self.fill(
                    *rect,
                    tint,
                    *radius,
                    Some(Color::WHITE.with_alpha(80)),
                    clip,
                );
            }
        }
    }

    fn draw_text(
        &mut self,
        t: &TextItem,
        interner: &Interner,
        clip: Rect,
        sys: Option<&dyn TextSystem>,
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
                    let py1 = (cy1.ceil() as i32).min(fb_h);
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
                                let px1 = (cx1.ceil() as i32).min(fb_w);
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
                                        let off = py * stride;
                                        for px in px0..px1 {
                                            self.fb[off + px] = value;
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
                        self.fill(
                            Rect::new(x, t.origin.y + row_h, adv * 0.8, line_h - 2.0 * row_h),
                            t.color,
                            0.0,
                            Some(t.color),
                            clip,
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
                            let idx = (iy as u32 * self.w + ix as u32) as usize;
                            let a = if t.color.a == 255 {
                                a
                            } else {
                                ((u16::from(a) * u16::from(t.color.a) + 127) / 255) as u8
                            };
                            let col = Color { a, ..t.color };
                            self.fb[idx] = Self::blend(self.fb[idx], col);
                            self.pixels_written += 1;
                        }
                    }
                    x += g.advance;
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
                            self.fill(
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
                            );
                        }
                    }
                }
            } else if ch != ' ' {
                self.fill(
                    Rect::new(x, t.origin.y + row_h, adv * 0.8, line_h - 2.0 * row_h),
                    t.color,
                    0.0,
                    Some(t.color),
                    clip,
                );
            }
            x += adv;
        }
    }

    pub fn write_ppm(&self, path: &str) -> std::io::Result<()> {
        let mut f = std::fs::File::create(path)?;
        write!(f, "P6\n{} {}\n255\n", self.w, self.h)?;
        let mut row = Vec::with_capacity((self.w * 3) as usize);
        for y in 0..self.h {
            row.clear();
            for x in 0..self.w {
                let c = Color::from_argb(self.fb[(y * self.w + x) as usize]);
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
    fn terminal_device_emits_ansi_with_text() {
        let mut inr = Interner::new();
        let tid = inr.get_or_intern("hello terminal");
        let items = vec![
            DisplayItem::Rect {
                rect: Rect::new(0.0, 0.0, 80.0, 16.0),
                color: Color::rgb(10, 20, 30),
                radius: 0.0,
                border: None,
            },
            DisplayItem::Text(TextItem {
                origin: Point::new(8.0, 0.0),
                text: tid,
                size: 14.0,
                color: Color::WHITE,
            }),
        ];
        let mut dev = TerminalDevice::new(Vec::<u8>::new(), 80, 24);
        dev.draw(&[], &items, &inr);
        let out1 = String::from_utf8(dev.out.clone()).unwrap();
        assert!(
            out1.contains("\x1b[48;2;10;20;30m"),
            "bg escape missing: {out1:?}"
        );
        assert!(out1.contains("\x1b[2J"), "first draw clears: {out1:?}");
        assert!(
            out1.contains('h') && out1.contains('o'),
            "text cells: {out1:?}"
        );
        dev.draw(&[], &items, &inr);
        let out2 = String::from_utf8(dev.out[out1.len()..].to_vec()).unwrap();
        assert!(
            !out2.contains("\x1b[2J"),
            "identical frame must not clear: {out2:?}"
        );
        assert!(
            out2.len() < 32,
            "identical frame emits ~nothing, got {out2:?}"
        );
    }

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
        full.draw_text(&text, &inr, Rect::new(0.0, 0.0, 650.0, 35.0), None);
        let mut clipped = CpuRenderer::new(650, 35, Color::BLACK);
        clipped.draw_text(&text, &inr, Rect::new(585.0, 22.0, 20.0, 2.0), None);
        assert!(clipped.pixels_written > 0);
        for y in 22..24 {
            for x in 585..605 {
                assert_eq!(clipped.pixel(x, y), full.pixel(x, y));
            }
        }
        let n = clipped.pixels_written;
        clipped.draw_text(&text, &inr, Rect::new(585.0, 25.0, 20.0, 2.0), None);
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
        for (rect, radius, clip) in cases {
            let mut fast = CpuRenderer::new(40, 30, Color::BLACK);
            fast.fill(rect, Color::WHITE, radius, None, clip);
            let mut expected_written = 0u64;
            let r = rect.intersect(clip);
            let x0 = r.x.max(0.0) as i32;
            let y0 = r.y.max(0.0) as i32;
            let x1 = (r.right().ceil() as i32).min(40);
            let y1 = (r.bottom().ceil() as i32).min(30);
            for y in 0..30 {
                for x in 0..40 {
                    let inside = x >= x0
                        && x < x1
                        && y >= y0
                        && y < y1
                        && rounded_contains(rect, radius, x as f32 + 0.5, y as f32 + 0.5);
                    if inside {
                        expected_written += 1;
                    }
                    assert_eq!(
                        fast.pixel(x as u32, y as u32),
                        if inside { Color::WHITE } else { Color::BLACK },
                        "mismatch at ({x},{y}) for {rect:?} r={radius}"
                    );
                }
            }
            assert_eq!(fast.pixels_written, expected_written);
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
