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
    fn add(&mut self, w: u64) {
        self.hash = (self.hash.rotate_left(5) ^ w).wrapping_mul(FX_SEED);
    }
}
impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.hash
    }
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut buf = [0u8; 8];
            buf[..chunk.len()].copy_from_slice(chunk);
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

/// Slab arena with free-list reuse. `reset()` keeps capacity: steady-state
/// frames allocate nothing after warm-up.
pub struct Arena<T> {
    slots: Vec<Option<T>>,
    gens: Vec<u32>,
    free: Vec<usize>,
    alive: usize,
}
impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            gens: Vec::new(),
            free: Vec::new(),
            alive: 0,
        }
    }
}
impl<T> Arena<T> {
    pub fn alloc(&mut self, v: T) -> usize {
        self.alive += 1;
        if let Some(i) = self.free.pop() {
            self.slots[i] = Some(v);
            i
        } else {
            self.slots.push(Some(v));
            self.gens.push(0);
            self.slots.len() - 1
        }
    }
    /// Issue a generational handle for a live slot.
    pub fn handle(&self, i: usize) -> Option<GenHandle> {
        if i < self.slots.len() && self.slots[i].is_some() {
            Some(GenHandle {
                idx: i as u32,
                gen: self.gens[i],
            })
        } else {
            None
        }
    }
    pub fn get_gen(&self, h: GenHandle) -> Option<&T> {
        let i = h.idx as usize;
        if i < self.slots.len() && self.gens[i] == h.gen {
            self.slots[i].as_ref()
        } else {
            None
        }
    }
    pub fn get_gen_mut(&mut self, h: GenHandle) -> Option<&mut T> {
        let i = h.idx as usize;
        if i < self.slots.len() && self.gens[i] == h.gen {
            self.slots[i].as_mut()
        } else {
            None
        }
    }
    pub fn get(&self, i: usize) -> &T {
        self.slots[i].as_ref().expect("arena: dead slot")
    }
    pub fn get_mut(&mut self, i: usize) -> &mut T {
        self.slots[i].as_mut().expect("arena: dead slot")
    }
    pub fn alive(&self) -> usize {
        self.alive
    }
    pub fn iter_alive(&self) -> impl Iterator<Item = (usize, &T)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|v| (i, v)))
    }
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }
    /// Mark every slot free without releasing capacity. Generations of
    /// freed slots bump, invalidating outstanding `GenHandle`s.
    pub fn reset(&mut self) {
        for (i, s) in self.slots.iter_mut().enumerate() {
            if s.take().is_some() {
                self.gens[i] = self.gens[i].wrapping_add(1);
                self.free.push(i);
            }
        }
        self.alive = 0;
    }
}

// ---------------------------------------------------------------- interner

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct InternId(pub u32);

#[derive(Default)]
pub struct Interner {
    map: FastMap<String, InternId>,
    strs: Vec<String>,
}
impl Interner {
    pub fn new() -> Self {
        let mut s = Self::default();
        s.get_or_intern(""); // id 0 = empty sentinel
        s
    }
    pub fn get_or_intern(&mut self, s: &str) -> InternId {
        if let Some(&id) = self.map.get(s) {
            return id;
        }
        let id = InternId(self.strs.len() as u32);
        self.strs.push(s.to_owned());
        self.map.insert(self.strs.last().unwrap().clone(), id);
        id
    }
    pub fn resolve(&self, id: InternId) -> &str {
        &self.strs[id.0 as usize]
    }
    pub fn find(&self, s: &str) -> Option<InternId> {
        self.map.get(s).copied()
    }
    /// Id `get_or_intern(s)` will return, without interning. Lets immediate-mode
    /// widgets compute their stable node id (for last-frame hit-testing)
    /// before the node is pushed.
    pub fn peek_id(&self, s: &str) -> InternId {
        self.map
            .get(s)
            .copied()
            .unwrap_or(InternId(self.strs.len() as u32))
    }
    pub fn len(&self) -> usize {
        self.strs.len()
    }
    pub fn is_empty(&self) -> bool {
        self.strs.is_empty()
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

fn bidi_class(ch: char) -> BidiClass {
    match ch as u32 {
        0x30..=0x39 => BidiClass::EN,
        0x0660..=0x0669 | 0x06F0..=0x06F9 => BidiClass::AN,
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => BidiClass::R,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFD | 0xFE70..=0xFEFF => {
            BidiClass::AL
        }
        _ if ch.is_alphabetic() => BidiClass::L,
        _ => BidiClass::N,
    }
}

/// Reorder `text` from logical to visual order for per-character glyph
/// drawing (M7). Implements the implicit-level core of the Unicode bidi
/// algorithm (rules W/N/I/L1 simplified): paragraph direction from the
/// first strong character, neutral runs resolved by their neighbours,
/// levels assigned, then level-by-level run reversal. No explicit
/// embedding/override controls and no bracket mirroring — those need the
/// shaped glyph-run seam (see PLAN M7). Pure-LTR text (the common case)
/// returns the input unallocated.
pub fn visual_order(text: &str) -> alloc::borrow::Cow<'_, str> {
    use alloc::borrow::Cow;
    // Fast path: no RTL/Arabic-Indic digits => no odd levels => no reorder.
    if !text
        .chars()
        .any(|c| matches!(bidi_class(c), BidiClass::R | BidiClass::AL | BidiClass::AN))
    {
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
            let candidate = if cur.is_empty() {
                word.to_owned()
            } else {
                format!("{cur} {word}")
            };
            if measure(&candidate) <= max_w || cur.is_empty() {
                if measure(&candidate) > max_w && cur.is_empty() {
                    // Single over-long word: break by characters.
                    let mut chunk = String::new();
                    for ch in word.chars() {
                        let next: String = chunk.chars().chain(core::iter::once(ch)).collect();
                        if measure(&next) <= max_w || chunk.is_empty() {
                            chunk = next;
                        } else {
                            lines.push(chunk);
                            chunk = ch.to_string();
                        }
                    }
                    cur = chunk;
                } else {
                    cur = candidate;
                }
            } else {
                lines.push(core::mem::take(&mut cur));
                cur = word.to_owned();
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
        shape_text(text, font_size).size
    }
}

/// `(text, font_size)` -> shaped text. This is the cache that makes repeated
/// frames measure text in O(1) regardless of string length growth.
#[derive(Default)]
pub struct TextCache {
    map: FastMap<(InternId, u32, u32), Rc<ShapedText>>,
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
    }
    pub fn system(&self) -> Option<&dyn TextSystem> {
        self.sys.as_deref()
    }
}
impl TextCache {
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
        if let Some(v) = self.map.get(&key) {
            self.hits += 1;
            return v.size;
        }
        self.misses += 1;
        let size = sys.measure(interner.resolve(text), font_size);
        // Cache via a ShapedText carrying just the size (glyphs unused here).
        self.map.insert(
            key,
            Rc::new(ShapedText {
                glyphs: Vec::new(),
                size,
            }),
        );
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
        if let Some(v) = self.map.get(&key) {
            self.hits += 1;
            return v.size;
        }
        self.misses += 1;
        let resolved = interner.resolve(text);
        let size = match &self.sys {
            Some(sys) => sys.measure_wrapped(resolved, font_size, max_w),
            None => {
                let lines = wrap_lines(resolved, max_w, |s| shape_text(s, font_size).size.w);
                let w = lines
                    .iter()
                    .map(|l| shape_text(l, font_size).size.w)
                    .fold(0.0f32, f32::max);
                Size::new(w, font_size * 1.25 * lines.len().max(1) as f32)
            }
        };
        self.map.insert(
            key,
            Rc::new(ShapedText {
                glyphs: Vec::new(),
                size,
            }),
        );
        size
    }
    /// Uncached width of an arbitrary string (wrap rendering only).
    pub fn measure_any(&self, s: &str, font_size: f32) -> f32 {
        match &self.sys {
            Some(sys) => sys.measure(s, font_size).w,
            None => shape_text(s, font_size).size.w,
        }
    }
    pub fn clear(&mut self) {
        self.map.clear();
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// Discrete editing keys (platform-filled; see `FrameInput::key`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Left,
    Right,
    Home,
    End,
    Delete,
    Tab,
    BackTab,
}

/// Cursor-based multi-line text buffer for editor widgets (a `String` with a
/// byte cursor; a rope replaces it at very large scales — see PLAN M7).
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
    pub fn insert_str(&mut self, s: &str) {
        self.cursor = self.cursor.min(self.text.len());
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }
    pub fn backspace(&mut self) {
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
        if self.cursor > 0 {
            self.cursor -= self.text[..self.cursor]
                .chars()
                .next_back()
                .map(|c| c.len_utf8())
                .unwrap_or(0);
        }
    }
    pub fn move_right(&mut self) {
        if self.cursor < self.text.len() {
            self.cursor += self.text[self.cursor..]
                .chars()
                .next()
                .map(|c| c.len_utf8())
                .unwrap_or(0);
        }
    }
    pub fn move_home(&mut self) {
        self.cursor = self.text[..self.cursor]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);
    }
    pub fn move_end(&mut self) {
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
            // Focus traversal is handled by App, not the editor buffer.
            KeyAction::Tab | KeyAction::BackTab => {}
        }
    }
}

// ---------------------------------------------------------------- reactive signals (Slint-style properties)

// Registries are process-global by design (signal ids are global).
// Default `std` feature: thread-locals (exact historical behaviour).
// no_std fallback: unsynchronized `OnceCell<UnsafeCell<…>>` statics —
// sound only under the crate's single-threaded contract (MCU/wasm
// targets have one execution thread); multi-threaded use requires
// the std feature.
#[cfg(feature = "std")]
thread_local! {
    static SIGNAL_VERSIONS: RefCell<FastMap<u64, u64>> = RefCell::new(FastMap::default());
    static TRACK_STACK: RefCell<Vec<Vec<(u64, u64)>>> = const { RefCell::new(Vec::new()) };
    static NEXT_SIGNAL: RefCell<u64> = const { RefCell::new(1) };
    static WAKERS: RefCell<Vec<alloc::sync::Arc<dyn Fn() + Send + Sync>>> =
        const { RefCell::new(Vec::new()) };
}

/// no_std registry cell. `unsafe impl Sync` is sound only under the
/// single-threaded contract above: on MCU/wasm targets there is one
/// execution thread, so the cell is never accessed concurrently.
/// Multi-threaded targets must use the default `std` feature.
#[cfg(not(feature = "std"))]
struct NsCell<T>(core::cell::UnsafeCell<T>);

#[cfg(not(feature = "std"))]
unsafe impl<T> Sync for NsCell<T> {}

#[cfg(not(feature = "std"))]
impl<T> NsCell<T> {
    fn get(&self) -> &T {
        // SAFETY: single-threaded contract (see above).
        unsafe { &*self.0.get() }
    }
}

#[cfg(not(feature = "std"))]
static SIGNAL_VERSIONS_NS: NsCell<RefCell<FastMap<u64, u64>>> =
    NsCell(core::cell::UnsafeCell::new(RefCell::new(FastMap::new())));
#[cfg(not(feature = "std"))]
static TRACK_STACK_NS: NsCell<RefCell<Vec<Vec<(u64, u64)>>>> =
    NsCell(core::cell::UnsafeCell::new(RefCell::new(Vec::new())));
#[cfg(not(feature = "std"))]
static NEXT_SIGNAL_NS: NsCell<RefCell<u64>> = NsCell(core::cell::UnsafeCell::new(RefCell::new(1)));
#[cfg(not(feature = "std"))]
static WAKERS_NS: NsCell<RefCell<Vec<alloc::sync::Arc<dyn Fn() + Send + Sync>>>> =
    NsCell(core::cell::UnsafeCell::new(RefCell::new(Vec::new())));

fn with_versions<R>(f: impl FnOnce(&RefCell<FastMap<u64, u64>>) -> R) -> R {
    #[cfg(feature = "std")]
    return SIGNAL_VERSIONS.with(f);
    #[cfg(not(feature = "std"))]
    return f(SIGNAL_VERSIONS_NS.get());
}

fn with_track_stack<R>(f: impl FnOnce(&RefCell<Vec<Vec<(u64, u64)>>>) -> R) -> R {
    #[cfg(feature = "std")]
    return TRACK_STACK.with(f);
    #[cfg(not(feature = "std"))]
    return f(TRACK_STACK_NS.get());
}

fn with_wakers<R>(
    f: impl FnOnce(&RefCell<Vec<alloc::sync::Arc<dyn Fn() + Send + Sync>>>) -> R,
) -> R {
    #[cfg(feature = "std")]
    return WAKERS.with(f);
    #[cfg(not(feature = "std"))]
    return f(WAKERS_NS.get());
}

fn with_next_signal<R>(f: impl FnOnce(&RefCell<u64>) -> R) -> R {
    #[cfg(feature = "std")]
    return NEXT_SIGNAL.with(f);
    #[cfg(not(feature = "std"))]
    return f(NEXT_SIGNAL_NS.get());
}

/// Register a callback invoked whenever any `Signal` actually changes value.
/// This is the idle-wakeup trigger: a platform loop (see `run_windowed`)
/// registers a waker that requests a redraw, so the event loop can sleep
/// (`ControlFlow::Wait`) instead of running view+hash at refresh rate.
/// Immediate-mode view execution stays the primary model; signals decide
/// *when* to wake, the structural hash decides *what* to repaint.
pub fn register_wakeup<F: Fn() + Send + Sync + 'static>(f: F) {
    with_wakers(|w| w.borrow_mut().push(alloc::sync::Arc::new(f)));
}

fn run_wakeups() {
    let cbs: Vec<_> = with_wakers(|w| w.borrow().clone());
    for cb in cbs {
        cb();
    }
}

fn next_signal_id() -> u64 {
    with_next_signal(|n| {
        let mut n = n.borrow_mut();
        let v = *n;
        *n += 1;
        v
    })
}

pub fn signal_version(id: u64) -> u64 {
    with_versions(|m| m.borrow().get(&id).copied().unwrap_or(0))
}

/// Run `f` while recording every `Signal::get`. Returns the deps snapshot
/// `(signal_id, version)` the app compares against next frame.
pub fn track<T>(f: impl FnOnce() -> T) -> (T, Vec<(u64, u64)>) {
    with_track_stack(|s| s.borrow_mut().push(Vec::new()));
    let out = f();
    let deps = with_track_stack(|s| s.borrow_mut().pop().unwrap());
    (out, deps)
}

pub fn deps_changed(deps: &[(u64, u64)]) -> bool {
    deps.iter().any(|&(id, v)| signal_version(id) != v)
}

/// A reactive property. `get()` inside a tracked view registers a dependency;
/// `set()` bumps the version only when the value actually changes, so
/// equal-value writes never trigger repaint (Slint binding semantics).
#[derive(Debug)]
pub struct Signal<T> {
    id: u64,
    inner: Rc<RefCell<(T, u64)>>,
}
impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            inner: Rc::clone(&self.inner),
        }
    }
}
impl<T: Clone + PartialEq> Signal<T> {
    pub fn new(initial: T) -> Self {
        let id = next_signal_id();
        with_versions(|m| {
            m.borrow_mut().insert(id, 0);
        });
        Self {
            id,
            inner: Rc::new(RefCell::new((initial, 0))),
        }
    }
    pub fn get(&self) -> T {
        let (v, ver) = self.inner.borrow().clone();
        with_track_stack(|s| {
            let mut s = s.borrow_mut();
            if let Some(top) = s.last_mut() {
                if !top.iter().any(|&(i, _)| i == self.id) {
                    top.push((self.id, ver));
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
        let ver = inner.1;
        drop(inner);
        with_versions(|m| {
            m.borrow_mut().insert(self.id, ver);
        });
        run_wakeups();
    }
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        let mut inner = self.inner.borrow_mut();
        let old = inner.0.clone();
        f(&mut inner.0);
        if inner.0 != old {
            inner.1 += 1;
            let ver = inner.1;
            drop(inner);
            with_versions(|m| {
                m.borrow_mut().insert(self.id, ver);
            });
            run_wakeups();
        }
    }
    pub fn version(&self) -> u64 {
        self.inner.borrow().1
    }
    pub fn id(&self) -> u64 {
        self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn visual_order_bidi_cases() {
        use std::borrow::Cow;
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
}
