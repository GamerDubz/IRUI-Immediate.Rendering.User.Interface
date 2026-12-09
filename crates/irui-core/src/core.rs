//! Geometry, colour, style, arena, string interning, reactive signals, text metrics.
//!
//! The optimisation story lives here: everything per-frame is arena-allocated or
//! interned, signals carry versions so views can be skipped entirely, and text
//! measurement is cached by (interned string, font size).

use alloc::borrow::ToOwned;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;
use core::hash::{BuildHasher, Hasher};

/// FxHash-style hasher: std SipHash is needlessly slow for our integer-keyed
/// per-frame maps (node ids, layout keys). Not DoS-resistant; internal only.
#[derive(Default)]
pub struct FastHasher {
    hash: u64,
}
const FX_SEED: u64 = 0x517c_c1b7_2722_0a95;
impl FastHasher {
    #[inline(always)]
    fn add(&mut self, w: u64) {
        self.hash = (self.hash.rotate_left(5) ^ w).wrapping_mul(FX_SEED);
    }
}
impl Hasher for FastHasher {
    #[inline(always)]
    fn finish(&self) -> u64 {
        self.hash
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.add(u64::from_le_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rem.len()].copy_from_slice(rem);
            self.add(u64::from_le_bytes(buf));
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.add(n as u64);
    }
    fn write_u16(&mut self, n: u16) {
        self.add(n as u64);
    }
    fn write_u32(&mut self, n: u32) {
        self.add(n as u64);
    }
    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }
    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }
    fn write_i32(&mut self, n: i32) {
        self.add(n as u64);
    }
    fn write_i64(&mut self, n: i64) {
        self.add(n as u64);
    }
}
#[derive(Default, Clone)]
pub struct BuildFastHasher;
impl BuildHasher for BuildFastHasher {
    type Hasher = FastHasher;
    fn build_hasher(&self) -> FastHasher {
        FastHasher::default()
    }
}
/// Integer-keyed map for hot paths. std builds: FxHash-style HashMap.
/// no_std builds: BTreeMap (`alloc::collections::HashMap` is behind an
/// unstable path on this toolchain) — same API surface we use, sorted
/// iteration order; std behaviour is unchanged.
#[cfg(feature = "std")]
pub type FastMap<K, V> = std::collections::HashMap<K, V, BuildFastHasher>;
#[cfg(not(feature = "std"))]
pub type FastMap<K, V> = alloc::collections::BTreeMap<K, V>;
use alloc::rc::Rc;

pub use crate::geom::*;

// ---------------------------------------------------------------- arena

/// Generational handle into an `Arena` (slotmap-style): stale handles
/// (slot reused since issue) resolve to `None` instead of the wrong value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GenHandle {
    pub idx: u32,
    pub gen: u32,
}

/// Contiguous bump arena with generation counter. `reset()` keeps capacity and
/// runs in O(1) for non-Drop types: steady-state frames allocate nothing and
/// keep sequential memory locality.
pub struct Arena<T> {
    slots: Vec<T>,
    generation: u32,
}
impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            generation: 0,
        }
    }
}
impl<T> Arena<T> {
    #[inline]
    pub fn alloc(&mut self, v: T) -> usize {
        let i = self.slots.len();
        self.slots.push(v);
        i
    }
    /// Issue a generational handle for a live slot.
    #[inline]
    pub fn handle(&self, i: usize) -> Option<GenHandle> {
        if i < self.slots.len() {
            Some(GenHandle {
                idx: i as u32,
                gen: self.generation,
            })
        } else {
            None
        }
    }
    #[inline]
    pub fn get_gen(&self, h: GenHandle) -> Option<&T> {
        if h.gen == self.generation {
            self.slots.get(h.idx as usize)
        } else {
            None
        }
    }
    #[inline]
    pub fn get_gen_mut(&mut self, h: GenHandle) -> Option<&mut T> {
        if h.gen == self.generation {
            self.slots.get_mut(h.idx as usize)
        } else {
            None
        }
    }
    #[inline(always)]
    pub fn get(&self, i: usize) -> &T {
        &self.slots[i]
    }
    #[inline(always)]
    pub fn get_mut(&mut self, i: usize) -> &mut T {
        &mut self.slots[i]
    }
    #[inline(always)]
    pub fn as_slice(&self) -> &[T] {
        &self.slots
    }
    #[inline(always)]
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        &mut self.slots
    }
    #[inline]
    pub fn alive(&self) -> usize {
        self.slots.len()
    }
    #[inline]
    pub fn iter_alive(&self) -> impl Iterator<Item = (usize, &T)> {
        self.slots.iter().enumerate()
    }
    #[inline]
    pub fn capacity(&self) -> usize {
        self.slots.capacity()
    }
    /// Clear all slots without releasing capacity. Bumps generation,
    /// invalidating all outstanding `GenHandle`s.
    #[inline]
    pub fn reset(&mut self) {
        self.slots.clear();
        self.generation = self.generation.wrapping_add(1);
    }
}

// ---------------------------------------------------------------- interner

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct InternId(pub u32);

#[inline]
fn hash_str(s: &str) -> u64 {
    let mut h = FastHasher::default();
    h.write(s.as_bytes());
    h.write_usize(s.len());
    h.finish()
}

#[derive(Clone, Copy)]
struct InternEntry {
    hash: u64,
    start: usize,
    end: usize,
}

/// Flat-buffer string interner with open-addressing hash table and sequential
/// hit predictor: zero per-string heap allocations, O(1) empty-string fast
/// path, and zero-hash sequential hits when views emit strings in stable order.
pub struct Interner {
    buf: String,
    entries: Vec<InternEntry>,
    /// Power-of-2 open-addressing table storing `id + 1` (0 = empty).
    table: Vec<u32>,
    /// Last returned id for sequential-order prediction (`last_hit + 1`).
    last_hit: u32,
}
impl Default for Interner {
    fn default() -> Self {
        Self {
            buf: String::new(),
            entries: Vec::new(),
            table: vec![0; 64],
            last_hit: 0,
        }
    }
}
impl Interner {
    pub fn new() -> Self {
        let mut s = Self::default();
        s.get_or_intern(""); // id 0 = empty sentinel
        s
    }
    #[inline]
    fn rehash(&mut self) {
        let new_cap = (self.table.len() * 2).max(64);
        let mask = new_cap - 1;
        let mut new_table = vec![0u32; new_cap];
        for (id, e) in self.entries.iter().enumerate() {
            let mut slot = (e.hash as usize) & mask;
            while new_table[slot] != 0 {
                slot = (slot + 1) & mask;
            }
            new_table[slot] = id as u32 + 1;
        }
        self.table = new_table;
    }
    #[inline]
    pub fn get_or_intern(&mut self, s: &str) -> InternId {
        if s.is_empty() && self.entries.first().is_some_and(|e| e.start == e.end) {
            return InternId(0);
        }
        let sb = s.as_bytes();
        // Fast sequential prediction: views emit strings in the same order
        // across frames, so `last_hit + 1` hits without hashing or probing.
        let next = self.last_hit as usize + 1;
        if next < self.entries.len() {
            let e = self.entries[next];
            if (e.end - e.start) == sb.len() && &self.buf.as_bytes()[e.start..e.end] == sb {
                self.last_hit = next as u32;
                return InternId(next as u32);
            }
        }
        let h = hash_str(s);
        let mask = self.table.len() - 1;
        let mut slot = (h as usize) & mask;
        loop {
            let entry = self.table[slot];
            if entry == 0 {
                break;
            }
            let id = (entry - 1) as usize;
            let e = self.entries[id];
            if e.hash == h
                && (e.end - e.start) == sb.len()
                && &self.buf.as_bytes()[e.start..e.end] == sb
            {
                self.last_hit = id as u32;
                return InternId(id as u32);
            }
            slot = (slot + 1) & mask;
        }
        let id = self.entries.len() as u32;
        let start = self.buf.len();
        self.buf.push_str(s);
        let end = self.buf.len();
        self.entries.push(InternEntry {
            hash: h,
            start,
            end,
        });
        if (self.entries.len() * 2) >= self.table.len() {
            self.rehash();
        } else {
            self.table[slot] = id + 1;
        }
        self.last_hit = id;
        InternId(id)
    }
    #[inline(always)]
    pub fn resolve(&self, id: InternId) -> &str {
        let e = self.entries[id.0 as usize];
        &self.buf[e.start..e.end]
    }
    #[inline]
    pub fn find(&self, s: &str) -> Option<InternId> {
        if s.is_empty() && self.entries.first().is_some_and(|e| e.start == e.end) {
            return Some(InternId(0));
        }
        let sb = s.as_bytes();
        let h = hash_str(s);
        let mask = self.table.len() - 1;
        let mut slot = (h as usize) & mask;
        loop {
            let entry = self.table[slot];
            if entry == 0 {
                return None;
            }
            let id = (entry - 1) as usize;
            let e = self.entries[id];
            if e.hash == h
                && (e.end - e.start) == sb.len()
                && &self.buf.as_bytes()[e.start..e.end] == sb
            {
                return Some(InternId(id as u32));
            }
            slot = (slot + 1) & mask;
        }
    }
    /// Id `get_or_intern(s)` will return, without interning. Lets immediate-mode
    /// widgets compute their stable node id (for last-frame hit-testing)
    /// before the node is pushed.
    #[inline]
    pub fn peek_id(&self, s: &str) -> InternId {
        self.find(s).unwrap_or(InternId(self.entries.len() as u32))
    }
    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

// ---------------------------------------------------------------- text metrics + cache

#[derive(Debug, Clone)]
pub struct Glyph {
    pub ch: char,
    pub advance: f32,
}
#[derive(Debug, Clone)]
pub struct ShapedText {
    pub glyphs: Vec<Glyph>,
    pub size: Size,
}

/// Width model until a real font backend (cosmic-text / DirectWrite) is plugged
/// in through `TextSystem`. Monospace-ish: 0.6em ASCII, 1.0em wide CJK.
pub fn char_advance(ch: char, font_size: f32) -> f32 {
    let em = if (ch as u32) >= 0x1100 { 1.0 } else { 0.6 };
    font_size * em
}

#[derive(Clone, Copy, PartialEq)]
enum BidiClass {
    L,
    R,
    AL,
    EN,
    AN,
    N,
}

#[inline]
fn rtl_class(ch: char) -> Option<BidiClass> {
    Some(match ch as u32 {
        0x0660..=0x0669 | 0x06F0..=0x06F9 => BidiClass::AN,
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => BidiClass::R,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFD | 0xFE70..=0xFEFF => {
            BidiClass::AL
        }
        _ => return None,
    })
}

// UTF-8 leading bytes covering the ranges in rtl_class; false positives
// take the exact scalar check. Continuation bytes cannot match.
fn maybe_rtl(text: &str) -> bool {
    let (chunks, tail) = text.as_bytes().as_chunks::<32>();
    let has_prefix = |bytes: &[u8]| {
        bytes
            .iter()
            .any(|&b| matches!(b, 0xD6..=0xDD | 0xE0 | 0xEF))
    };
    chunks
        .iter()
        .any(|chunk| !chunk.is_ascii() && has_prefix(chunk))
        || has_prefix(tail)
}

fn bidi_class(ch: char) -> BidiClass {
    rtl_class(ch).unwrap_or_else(|| match ch {
        '0'..='9' => BidiClass::EN,
        _ if ch.is_alphabetic() => BidiClass::L,
        _ => BidiClass::N,
    })
}

/// Reorder `text` from logical to visual order for per-character glyph
/// drawing. Implements the implicit-level core of the Unicode bidi
/// algorithm (rules W/N/I/L1 simplified): paragraph direction from the
/// first strong character, neutral runs resolved by their neighbours,
/// levels assigned, then level-by-level run reversal. No explicit
/// embedding/override controls and no bracket mirroring — those need the
/// shaped glyph-run interface. Pure-LTR text (the common case)
/// returns the input unallocated.
#[inline]
pub fn visual_order(text: &str) -> alloc::borrow::Cow<'_, str> {
    use alloc::borrow::Cow;
    // Fast path: pure ASCII is always LTR (SIMD check in std).
    if text.is_ascii() {
        return Cow::Borrowed(text);
    }
    // Fast path: no RTL/Arabic-Indic digits => no odd levels => no reorder.
    if !maybe_rtl(text) || !text.chars().any(|c| rtl_class(c).is_some()) {
        return Cow::Borrowed(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let classes: Vec<BidiClass> = chars.iter().map(|&c| bidi_class(c)).collect();
    let para: u8 = classes
        .iter()
        .find_map(|&c| match c {
            BidiClass::L => Some(0),
            BidiClass::R | BidiClass::AL => Some(1),
            _ => None,
        })
        .unwrap_or(0);
    #[derive(Clone, Copy, PartialEq)]
    enum T {
        L,
        R,
    }
    let strong = |c: BidiClass| match c {
        BidiClass::L => Some(T::L),
        BidiClass::R | BidiClass::AL | BidiClass::EN | BidiClass::AN => Some(T::R),
        BidiClass::N => None,
    };
    let para_t = if para == 0 { T::L } else { T::R };
    let types: Vec<T> = classes.iter().filter_map(|&c| strong(c)).collect();
    let mut resolved: Vec<T> = Vec::with_capacity(classes.len());
    let mut ti = 0usize;
    let mut i = 0usize;
    // Resolve neutrals run by run (N1/N2 simplified, brackets untouched).
    while i < classes.len() {
        if classes[i] != BidiClass::N {
            resolved.push(types[ti]);
            ti += 1;
            i += 1;
            continue;
        }
        let start = i;
        while i < classes.len() && classes[i] == BidiClass::N {
            i += 1;
        }
        let before = if start == 0 {
            para_t
        } else {
            resolved[start - 1]
        };
        let after = types.get(ti).copied().unwrap_or(para_t);
        let t = if before == after { before } else { para_t };
        resolved.extend(core::iter::repeat_n(t, i - start));
    }
    let levels: Vec<u8> = classes
        .iter()
        .zip(&resolved)
        .map(|(&c, &t)| match c {
            BidiClass::EN | BidiClass::AN => 2,
            BidiClass::R | BidiClass::AL => 1,
            // L and neutrals-resolved-to-L: 0 in LTR para, 2 in RTL para.
            // Neutrals resolved to R get level 1.
            _ => match t {
                T::L => {
                    if para == 0 {
                        0
                    } else {
                        2
                    }
                }
                T::R => 1,
            },
        })
        .collect();
    let mut order: Vec<usize> = (0..chars.len()).collect();
    let max_level = levels.iter().copied().max().unwrap_or(0);
    let min_odd = levels.iter().copied().filter(|l| l % 2 == 1).min();
    if let Some(low) = min_odd {
        let mut lvl = max_level;
        while lvl >= low && lvl > 0 {
            let mut s = 0usize;
            while s < order.len() {
                if levels[order[s]] < lvl {
                    s += 1;
                    continue;
                }
                let mut e = s + 1;
                while e < order.len() && levels[order[e]] >= lvl {
                    e += 1;
                }
                order[s..e].reverse();
                s = e;
            }
            lvl -= 1;
        }
    }
    Cow::Owned(order.iter().map(|&i| chars[i]).collect())
}

/// Zero-allocation size measurement for the built-in advance model.
#[inline]
pub fn measure_text_size(text: &str, font_size: f32) -> Size {
    let bytes = text.as_bytes();
    // Fast path for ASCII single-line strings (99% of UI labels).
    if text.is_ascii() {
        let mut max_len = 0usize;
        let mut line_len = 0usize;
        let mut lines = 1usize;
        for &b in bytes {
            if b == b'\n' {
                if line_len > max_len {
                    max_len = line_len;
                }
                line_len = 0;
                lines += 1;
            } else {
                line_len += 1;
            }
        }
        if line_len > max_len {
            max_len = line_len;
        }
        return Size::new(
            max_len as f32 * (font_size * 0.6),
            font_size * 1.25 * lines as f32,
        );
    }
    let mut w = 0.0f32;
    let mut line_w = 0.0f32;
    let mut lines = 1usize;
    for ch in text.chars() {
        if ch == '\n' {
            w = w.max(line_w);
            line_w = 0.0;
            lines += 1;
            continue;
        }
        line_w += char_advance(ch, font_size);
    }
    w = w.max(line_w);
    Size::new(w, font_size * 1.25 * lines as f32)
}

pub fn shape_text(text: &str, font_size: f32) -> ShapedText {
    let mut glyphs = Vec::with_capacity(text.len());
    let mut w = 0.0f32;
    let mut line_w = 0.0f32;
    let mut lines = 1usize;
    for ch in text.chars() {
        if ch == '\n' {
            w = w.max(line_w);
            line_w = 0.0;
            lines += 1;
            continue;
        }
        let a = char_advance(ch, font_size);
        glyphs.push(Glyph { ch, advance: a });
        line_w += a;
    }
    w = w.max(line_w);
    ShapedText {
        glyphs,
        size: Size::new(w, font_size * 1.25 * lines as f32),
    }
}

/// Greedy word-wrap: split `text` into lines fitting `max_w` measured by
/// `measure` (width of a candidate line). Words longer than a line are
/// broken by characters. `max_w <= 0` means no wrapping.
pub fn wrap_lines<F: Fn(&str) -> f32>(text: &str, max_w: f32, measure: F) -> Vec<String> {
    if max_w <= 0.0 || text.is_empty() {
        return vec![text.to_owned()];
    }
    let mut lines: Vec<String> = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut cur = String::new();
        for word in paragraph.split(' ') {
            let prefix = cur.len();
            if prefix != 0 {
                cur.push(' ');
            }
            cur.push_str(word);
            if measure(&cur) <= max_w || prefix == 0 {
                if measure(&cur) > max_w && prefix == 0 {
                    cur = String::new();
                    for ch in word.chars() {
                        let end = cur.len();
                        cur.push(ch);
                        if !(measure(&cur) <= max_w || end == 0) {
                            cur.truncate(end);
                            lines.push(cur);
                            cur = ch.to_string();
                        }
                    }
                }
            } else {
                cur.truncate(prefix);
                // A rejected long word must not leave its capacity in this line.
                if cur.capacity() > prefix.saturating_mul(2).saturating_add(32) {
                    cur.shrink_to_fit();
                }
                lines.push(core::mem::replace(&mut cur, word.to_owned()));
            }
        }
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Pluggable text shaping/measuring backend (cosmic-text, HarfRust+Skrifa as
/// in CPUI, DirectWrite, ...). IRUI's built-in `DefaultTextSystem` uses the
/// monospace-ish advance model; swap this to change measurement without
/// touching layout. Note: one `TextCache` should serve one system.
pub trait TextSystem {
    fn measure(&self, text: &str, font_size: f32) -> Size;
    /// Measure with word-wrapping at `max_w`. Default: greedy wrap over
    /// `measure`; backends with real line layout (cosmic-text) override.
    fn measure_wrapped(&self, text: &str, font_size: f32, max_w: f32) -> Size {
        if max_w <= 0.0 {
            return self.measure(text, font_size);
        }
        let lines = wrap_lines(text, max_w, |s| self.measure(s, font_size).w);
        let w = lines
            .iter()
            .map(|l| self.measure(l, font_size).w)
            .fold(0.0f32, f32::max);
        Size::new(w, font_size * 1.25 * lines.len().max(1) as f32)
    }
    /// Rasterize one glyph at `px` font size (coverage alpha, row-major).
    /// `None` falls back to the built-in bitmap font.
    fn glyph(&self, _ch: char, _px: f32) -> Option<GlyphImage> {
        None
    }
    /// Whether this instance always returns the same glyph for a scalar
    /// and size, independent of prior calls. Defaults to false for plugins.
    #[doc(hidden)]
    fn stable_glyphs(&self) -> bool {
        false
    }
    /// Vector outline of one glyph at `px` size `(advance, commands)`,
    /// pixel space relative to the glyph origin, y down from the baseline.
    /// `None` = bitmap-only backend (vector-text devices like vello skip
    /// or fall back). Default: none.
    fn glyph_outline(&self, _ch: char, _px: f32) -> Option<(f32, Vec<OutlineCmd>)> {
        None
    }
}

/// OS clipboard seam (arboard implementation behind the `clipboard` feature).
pub trait Clipboard: Send {
    fn get_text(&mut self) -> Option<String>;
    fn set_text(&mut self, text: &str) -> bool;
}

/// Native file-dialog seam (rfd implementation behind the `file-dialog`
/// feature). Calls block on the platform dialog: invoke from `update`/
/// event handling, never from `view`. `None` means cancelled/dismissed.
/// std-only: `PathBuf` has no `alloc` equivalent.
#[cfg(feature = "std")]
pub trait FileDialog: Send {
    fn open_file(&self, title: &str) -> Option<std::path::PathBuf>;
    fn save_file(&self, title: &str) -> Option<std::path::PathBuf>;
    fn open_folder(&self, title: &str) -> Option<std::path::PathBuf>;
}

/// One outline command of a glyph (backend-neutral path segment).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutlineCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

/// A rasterized glyph: coverage `alpha` is `width*height` bytes, `left` is the
/// bearing from the glyph origin, `top` is pixels above the baseline.
#[derive(Debug, Clone)]
pub struct GlyphImage {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub advance: f32,
    pub alpha: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct DefaultTextSystem;

impl TextSystem for DefaultTextSystem {
    fn measure(&self, text: &str, font_size: f32) -> Size {
        measure_text_size(text, font_size)
    }
}

/// `(text, font_size)` -> measured/shaped text. This is the cache that makes
/// repeated frames measure text in O(1) regardless of string length growth.
#[derive(Default)]
pub struct TextCache {
    map: FastMap<(InternId, u32, u32), Rc<ShapedText>>,
    sizes: FastMap<(InternId, u32, u32), Size>,
    pub hits: u64,
    pub misses: u64,
    sys: Option<Rc<dyn TextSystem>>,
}
impl TextCache {
    /// Use a custom shaping backend for measurement (and glyph rasterization
    /// where the backend provides it). Clears cached measurements.
    pub fn set_system(&mut self, sys: Rc<dyn TextSystem>) {
        self.sys = Some(sys);
        self.map.clear();
        self.sizes.clear();
    }
    pub fn system(&self) -> Option<&dyn TextSystem> {
        self.sys.as_deref()
    }
}
impl TextCache {
    /// Fast zero-allocation size measurement, cached by `(InternId, font_size)`.
    #[inline]
    pub fn measure_size(&mut self, interner: &Interner, text: InternId, font_size: f32) -> Size {
        let key = (text, font_size.to_bits(), 0);
        if let Some(&sz) = self.sizes.get(&key) {
            self.hits += 1;
            return sz;
        }
        self.misses += 1;
        let resolved = interner.resolve(text);
        let size = match &self.sys {
            Some(sys) => sys.measure(resolved, font_size),
            None => measure_text_size(resolved, font_size),
        };
        self.sizes.insert(key, size);
        size
    }
    pub fn measure_str(
        &mut self,
        interner: &Interner,
        text: InternId,
        font_size: f32,
    ) -> Rc<ShapedText> {
        let key = (text, font_size.to_bits(), 0);
        if let Some(v) = self.map.get(&key) {
            self.hits += 1;
            return Rc::clone(v);
        }
        self.misses += 1;
        let shaped = match &self.sys {
            Some(sys) => Rc::new(ShapedText {
                glyphs: Vec::new(),
                size: sys.measure(interner.resolve(text), font_size),
            }),
            None => Rc::new(shape_text(interner.resolve(text), font_size)),
        };
        self.sizes.insert(key, shaped.size);
        self.map.insert(key, Rc::clone(&shaped));
        shaped
    }
    /// Measure through a custom `TextSystem`, caching by the same key as
    /// `measure_str` (use one system per cache).
    pub fn measure_with(
        &mut self,
        sys: &dyn TextSystem,
        interner: &Interner,
        text: InternId,
        font_size: f32,
    ) -> Size {
        let key = (text, font_size.to_bits(), 0);
        if let Some(&sz) = self.sizes.get(&key) {
            self.hits += 1;
            return sz;
        }
        self.misses += 1;
        let size = sys.measure(interner.resolve(text), font_size);
        self.sizes.insert(key, size);
        size
    }
    /// Wrapped measurement (word-wrap at `max_w`), cached by width bits.
    /// Uses the installed system if any, else the built-in model.
    pub fn measure_wrapped_str(
        &mut self,
        interner: &Interner,
        text: InternId,
        font_size: f32,
        max_w: f32,
    ) -> Size {
        let key = (text, font_size.to_bits(), max_w.to_bits());
        if let Some(&sz) = self.sizes.get(&key) {
            self.hits += 1;
            return sz;
        }
        self.misses += 1;
        let resolved = interner.resolve(text);
        let size = match &self.sys {
            Some(sys) => sys.measure_wrapped(resolved, font_size, max_w),
            None => {
                let lines = wrap_lines(resolved, max_w, |s| measure_text_size(s, font_size).w);
                let w = lines
                    .iter()
                    .map(|l| measure_text_size(l, font_size).w)
                    .fold(0.0f32, f32::max);
                Size::new(w, font_size * 1.25 * lines.len().max(1) as f32)
            }
        };
        self.sizes.insert(key, size);
        size
    }
    /// Uncached width of an arbitrary string (wrap rendering only).
    #[inline]
    pub fn measure_any(&self, s: &str, font_size: f32) -> f32 {
        match &self.sys {
            Some(sys) => sys.measure(s, font_size).w,
            None => measure_text_size(s, font_size).w,
        }
    }
    pub fn clear(&mut self) {
        self.map.clear();
        self.sizes.clear();
    }
    pub fn len(&self) -> usize {
        self.sizes.len().max(self.map.len())
    }
    pub fn is_empty(&self) -> bool {
        self.sizes.is_empty() && self.map.is_empty()
    }
}

/// Discrete keys (platform-filled; see `FrameInput::key`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Left,
    Right,
    Home,
    End,
    Delete,
    Tab,
    BackTab,
    Enter,
    Space,
    PageUp,
    PageDown,
}

/// Cursor-based multi-line text buffer for editor widgets (a `String` with a
/// byte cursor; the optional rope-backed editor supports larger documents).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextEditor {
    pub text: String,
    pub cursor: usize,
}
impl TextEditor {
    pub fn new(text: String) -> Self {
        let cursor = text.len();
        Self { text, cursor }
    }
    /// `text` is public, so the app may have shortened it (e.g. cleared after
    /// send) since the cursor was set; every edit starts from a valid cursor.
    fn clamp_cursor(&mut self) {
        self.cursor = self.text.floor_char_boundary(self.cursor);
    }
    pub fn insert_str(&mut self, s: &str) {
        self.clamp_cursor();
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }
    pub fn backspace(&mut self) {
        self.clamp_cursor();
        if self.cursor > 0 {
            let prev = self.text[..self.cursor]
                .chars()
                .next_back()
                .map(|c| c.len_utf8())
                .unwrap_or(0);
            self.cursor -= prev;
            self.text.drain(self.cursor..self.cursor + prev);
        }
    }
    pub fn delete(&mut self) {
        self.clamp_cursor();
        if self.cursor < self.text.len() {
            let next = self.text[self.cursor..]
                .chars()
                .next()
                .map(|c| c.len_utf8())
                .unwrap_or(0);
            self.text.drain(self.cursor..self.cursor + next);
        }
    }
    pub fn move_left(&mut self) {
        self.clamp_cursor();
        if self.cursor > 0 {
            self.cursor -= self.text[..self.cursor]
                .chars()
                .next_back()
                .map(|c| c.len_utf8())
                .unwrap_or(0);
        }
    }
    pub fn move_right(&mut self) {
        self.clamp_cursor();
        if self.cursor < self.text.len() {
            self.cursor += self.text[self.cursor..]
                .chars()
                .next()
                .map(|c| c.len_utf8())
                .unwrap_or(0);
        }
    }
    pub fn move_home(&mut self) {
        self.clamp_cursor();
        self.cursor = self.text[..self.cursor]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);
    }
    pub fn move_end(&mut self) {
        self.clamp_cursor();
        self.cursor = self.text[self.cursor..]
            .find('\n')
            .map(|i| self.cursor + i)
            .unwrap_or(self.text.len());
    }
    pub fn line_count(&self) -> usize {
        self.text.matches('\n').count() + 1
    }
    pub fn apply_key(&mut self, key: KeyAction) {
        match key {
            KeyAction::Left => self.move_left(),
            KeyAction::Right => self.move_right(),
            KeyAction::Home => self.move_home(),
            KeyAction::End => self.move_end(),
            KeyAction::Delete => self.delete(),
            // Focus traversal and paging are handled outside the editor buffer.
            KeyAction::Tab
            | KeyAction::BackTab
            | KeyAction::Enter
            | KeyAction::Space
            | KeyAction::PageUp
            | KeyAction::PageDown => {}
        }
    }
}

// ---------------------------------------------------------------- reactive signals (Slint-style properties)

#[cfg(feature = "std")]
thread_local! {
    static SIGNAL_VERSIONS: RefCell<FastMap<u64, u64>> = RefCell::new(FastMap::default());
    static TRACK_STACK: RefCell<Vec<Vec<(u64, u64)>>> = const { RefCell::new(Vec::new()) };
    static NEXT_SIGNAL: RefCell<u64> = const { RefCell::new(1) };
    static WAKERS: RefCell<Vec<alloc::sync::Arc<dyn Fn() + Send + Sync>>> =
        const { RefCell::new(Vec::new()) };
}

/// Register a callback invoked whenever any `Signal` actually changes value.
/// This is the idle-wakeup trigger: a platform loop (see `run_windowed`)
/// registers a waker that requests a redraw, so the event loop can sleep
/// (`ControlFlow::Wait`) instead of running view+hash at refresh rate.
/// Immediate-mode view execution stays the primary model; signals decide
/// *when* to wake, the structural hash decides *what* to repaint.
#[cfg(feature = "std")]
pub fn register_wakeup<F: Fn() + Send + Sync + 'static>(f: F) {
    WAKERS.with(|w| w.borrow_mut().push(alloc::sync::Arc::new(f)));
}

#[cfg(feature = "std")]
fn run_wakeups() {
    let cbs: Vec<_> = WAKERS.with(|w| w.borrow().clone());
    for cb in cbs {
        cb();
    }
}

#[cfg(feature = "std")]
fn next_signal_id() -> u64 {
    NEXT_SIGNAL.with(|n| {
        let mut n = n.borrow_mut();
        let v = *n;
        *n += 1;
        v
    })
}

#[cfg(feature = "std")]
pub fn signal_version(id: u64) -> u64 {
    SIGNAL_VERSIONS.with(|m| m.borrow().get(&id).copied().unwrap_or(0))
}

/// Run `f` while recording every `Signal::get`. Returns the deps snapshot
/// `(signal_id, version)` the app compares against next frame.
#[cfg(feature = "std")]
pub fn track<T>(f: impl FnOnce() -> T) -> (T, Vec<(u64, u64)>) {
    let mut deps = Vec::new();
    let out = track_into(&mut deps, f);
    (out, deps)
}

/// Like [`track`], reusing `deps`'s allocation across frames.
#[cfg(feature = "std")]
#[inline]
pub fn track_into<T>(deps: &mut Vec<(u64, u64)>, f: impl FnOnce() -> T) -> T {
    deps.clear();
    let buf = core::mem::take(deps);
    TRACK_STACK.with(|s| s.borrow_mut().push(buf));
    let out = f();
    *deps = TRACK_STACK.with(|s| s.borrow_mut().pop().unwrap());
    out
}

#[cfg(feature = "std")]
pub fn deps_changed(deps: &[(u64, u64)]) -> bool {
    deps.iter().any(|&(id, v)| signal_version(id) != v)
}

/// A reactive property. `get()` inside a tracked view registers a dependency;
/// `set()` bumps the version only when the value actually changes, so
/// equal-value writes never trigger repaint (Slint binding semantics).
#[derive(Debug)]
pub struct Signal<T> {
    #[cfg(feature = "std")]
    id: u64,
    inner: Rc<RefCell<(T, u64)>>,
}
impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        Self {
            #[cfg(feature = "std")]
            id: self.id,
            inner: Rc::clone(&self.inner),
        }
    }
}
impl<T: Clone + PartialEq> Signal<T> {
    pub fn new(initial: T) -> Self {
        #[cfg(feature = "std")]
        let id = next_signal_id();
        #[cfg(feature = "std")]
        SIGNAL_VERSIONS.with(|m| {
            m.borrow_mut().insert(id, 0);
        });
        Self {
            #[cfg(feature = "std")]
            id,
            inner: Rc::new(RefCell::new((initial, 0))),
        }
    }
    pub fn get(&self) -> T {
        let (v, _version) = self.inner.borrow().clone();
        #[cfg(feature = "std")]
        TRACK_STACK.with(|s| {
            let mut s = s.borrow_mut();
            if let Some(top) = s.last_mut() {
                if !top.iter().any(|&(i, _)| i == self.id) {
                    top.push((self.id, _version));
                }
            }
        });
        v
    }
    pub fn peek(&self) -> T {
        self.inner.borrow().0.clone()
    }
    pub fn set(&self, v: T) {
        let mut inner = self.inner.borrow_mut();
        if inner.0 == v {
            return;
        }
        inner.0 = v;
        inner.1 += 1;
        #[cfg(feature = "std")]
        let ver = inner.1;
        drop(inner);
        #[cfg(feature = "std")]
        SIGNAL_VERSIONS.with(|m| {
            m.borrow_mut().insert(self.id, ver);
        });
        #[cfg(feature = "std")]
        run_wakeups();
    }
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        let mut inner = self.inner.borrow_mut();
        let old = inner.0.clone();
        f(&mut inner.0);
        if inner.0 != old {
            inner.1 += 1;
            #[cfg(feature = "std")]
            let ver = inner.1;
            drop(inner);
            #[cfg(feature = "std")]
            SIGNAL_VERSIONS.with(|m| {
                m.borrow_mut().insert(self.id, ver);
            });
            #[cfg(feature = "std")]
            run_wakeups();
        }
    }
    pub fn version(&self) -> u64 {
        self.inner.borrow().1
    }
    #[cfg(feature = "std")]
    pub fn id(&self) -> u64 {
        self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_wrap_does_not_keep_rejected_word_capacity_in_short_lines() {
        let long = "é".repeat(4096);
        let lines = wrap_lines(&format!("a {long}"), 2.0, |s| s.chars().count() as f32);
        assert_eq!(lines, ["a", long.as_str()]);
        assert!(lines[0].capacity() <= 34);
    }

    #[test]
    fn word_wrap_keeps_measurement_inputs_and_multibyte_splits() {
        use core::cell::RefCell;
        let calls = RefCell::new(Vec::new());
        let lines = wrap_lines("ééé x  z\n", 2.0, |sample| {
            calls.borrow_mut().push(sample.to_owned());
            sample.chars().count() as f32
        });
        assert_eq!(lines, ["éé", "é", "x ", "z", ""]);
        assert_eq!(
            calls.into_inner(),
            ["ééé", "ééé", "é", "éé", "ééé", "é x", "x ", "x ", "x  z"]
        );
    }

    #[cfg(not(feature = "std"))]
    #[test]
    fn local_signal_supports_shared_value_and_versions() {
        let signal = Signal::new(1);
        let alias = signal.clone();
        alias.set(1);
        assert_eq!(signal.version(), 0);
        alias.update(|value| *value += 1);
        assert_eq!((signal.get(), signal.version()), (2, 1));
    }

    #[test]
    fn empty_after_nonempty_keeps_its_own_id() {
        let mut interner = Interner::default();
        let first = interner.get_or_intern("first");
        assert_eq!(interner.find(""), None);
        let empty = interner.get_or_intern("");
        assert_ne!(first, empty);
        assert_eq!(interner.resolve(empty), "");
        assert_eq!(interner.find(""), Some(empty));
    }

    #[test]
    fn interner_dedups() {
        let mut i = Interner::new();
        let a = i.get_or_intern("hello");
        let b = i.get_or_intern("hello");
        assert_eq!(a, b);
        assert_eq!(i.resolve(a), "hello");
        assert_eq!(i.len(), 2); // "" + "hello"
    }

    #[test]
    fn generational_handles_invalidate_on_reuse() {
        let mut a: Arena<i32> = Arena::default();
        let i = a.alloc(7);
        let h = a.handle(i).unwrap();
        assert_eq!(a.get_gen(h), Some(&7));
        a.reset();
        assert_eq!(a.get_gen(h), None, "stale handle after reset");
        let j = a.alloc(9);
        assert_eq!(a.get_gen(h), None, "stale even after slot reuse");
        let h2 = a.handle(j).unwrap();
        assert_eq!(a.get_gen(h2), Some(&9));
        *a.get_gen_mut(h2).unwrap() = 10;
        assert_eq!(*a.get(j), 10);
    }

    #[test]
    fn arena_reuses_slots_after_reset() {
        let mut a: Arena<i32> = Arena::default();
        let x = a.alloc(1);
        let y = a.alloc(2);
        assert_ne!(x, y);
        let cap = a.capacity();
        a.reset();
        assert_eq!(a.alive(), 0);
        let z = a.alloc(3);
        assert_eq!(a.capacity(), cap, "reset must not grow capacity");
        assert_eq!(*a.get(z), 3);
    }

    #[cfg(feature = "std")]
    #[test]
    fn signal_only_bumps_on_real_change_and_tracks() {
        let s = Signal::new(1i32);
        let (v, deps) = track(|| s.get());
        assert_eq!(v, 1);
        assert_eq!(deps.len(), 1);
        assert!(!deps_changed(&deps));
        s.set(1); // equal: no bump
        assert!(!deps_changed(&deps));
        s.set(2);
        assert!(deps_changed(&deps));
    }

    #[cfg(feature = "std")]
    #[test]
    fn signal_change_fires_wakeups_only_on_real_change() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let count = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&count);
        register_wakeup(move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        let s = Signal::new(10i32);
        let before = count.load(Ordering::SeqCst);
        s.set(10); // equal: no wakeup
        assert_eq!(count.load(Ordering::SeqCst), before);
        s.set(11);
        assert!(
            count.load(Ordering::SeqCst) > before,
            "real change wakes the loop"
        );
    }

    #[test]
    fn text_cache_hits() {
        let mut i = Interner::new();
        let t = i.get_or_intern("cached");
        let mut c = TextCache::default();
        let _ = c.measure_str(&i, t, 14.0);
        let _ = c.measure_str(&i, t, 14.0);
        assert_eq!(c.hits, 1);
        assert_eq!(c.misses, 1);
    }

    #[test]
    fn utf8_prefilter_covers_all_rtl_scalars() {
        let mut split = "x".repeat(31);
        split.push('א');
        assert!(maybe_rtl(&split));
        for ch in (0..=0x10_FFFF).filter_map(char::from_u32) {
            if rtl_class(ch).is_some() {
                assert!(maybe_rtl(ch.encode_utf8(&mut [0; 4])));
            }
        }
    }

    #[test]
    fn visual_order_bidi_cases() {
        use alloc::borrow::Cow;
        // Pure LTR: borrowed, unchanged.
        let s = "hello 123";
        assert!(matches!(visual_order(s), Cow::Borrowed(_)));
        assert_eq!(visual_order(s).as_ref(), s);
        // Pure Hebrew (logical alef-bet-gimel): visual order is reversed.
        assert_eq!(visual_order("אבג").as_ref(), "גבא");
        // LTR paragraph with an embedded Hebrew run.
        assert_eq!(visual_order("ab אבג cd").as_ref(), "ab גבא cd");
        // RTL paragraph: Hebrew first logical => rightmost visual; the
        // digit run stays LTR and lands leftmost.
        assert_eq!(visual_order("אבג 123").as_ref(), "123 גבא");
        // RTL paragraph with trailing Latin: Latin lands leftmost.
        assert_eq!(visual_order("אבג ab").as_ref(), "ab גבא");
        // Arabic letters behave like Hebrew (AL class).
        assert_eq!(visual_order("اب ت").as_ref(), "ت با");
    }

    #[test]
    fn rect_ops() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 5.0, 10.0, 10.0);
        assert_eq!(a.union(b), Rect::new(0.0, 0.0, 15.0, 15.0));
        assert_eq!(a.intersect(b), Rect::new(5.0, 5.0, 5.0, 5.0));
        assert!(a.contains(Point::new(9.0, 9.0)));
        assert!(!a.contains(Point::new(10.0, 0.0)));
    }

    #[test]
    fn text_editor_survives_text_shortened_behind_its_cursor() {
        // A chat box clears its text after send; the next key must not panic
        for key in [
            KeyAction::Left,
            KeyAction::Right,
            KeyAction::Home,
            KeyAction::End,
            KeyAction::Delete,
        ] {
            let mut ed = TextEditor::new("hello world".into());
            ed.text = "hi".into();
            ed.apply_key(key);
            assert!(ed.cursor <= 2, "{key:?} left cursor at {}", ed.cursor);
        }
        let mut ed = TextEditor::new("hello".into());
        ed.text.clear();
        ed.backspace();
        assert_eq!((ed.text.as_str(), ed.cursor), ("", 0));

        // A cursor left inside a multi-byte character snaps back to its start
        let mut ed = TextEditor::new("ab".into());
        ed.text = "é!".into();
        ed.cursor = 1;
        ed.insert_str("x");
        assert_eq!(ed.text, "xé!");
        ed.cursor = 2;
        ed.backspace();
        assert_eq!(ed.text, "é!");
    }
}
