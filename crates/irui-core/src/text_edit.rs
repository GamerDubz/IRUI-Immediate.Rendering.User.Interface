//! Editing model shared by every IRUI text widget.
//!
//! [`EditState`] holds a caret, an optional selection anchor and an
//! undo/redo history, and applies edits to any [`TextBuffer`]. It is
//! headless and `no_std`, so tests (and agents) can drive it directly; the
//! `Ui` text widgets keep one per field and feed it keys, text, clipboard
//! commands and IME events.
//!
//! Offsets are UTF-8 byte offsets. Every operation first clamps them to the
//! buffer and to char boundaries, so a buffer changed behind the state's back
//! can never make an edit panic. Caret movement steps by whatever
//! [`Segmenter`] is passed in: [`CharSegmenter`] here, grapheme clusters when
//! the front end enables its `grapheme` feature.

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;

/// Text storage an [`EditState`] can edit.
pub trait TextBuffer {
    /// The whole text. Borrowed for contiguous buffers.
    fn text(&self) -> Cow<'_, str>;
    /// Replace `range` (byte offsets on char boundaries) with `with`.
    fn replace(&mut self, range: Range<usize>, with: &str);
}

impl TextBuffer for String {
    fn text(&self) -> Cow<'_, str> {
        Cow::Borrowed(self)
    }
    fn replace(&mut self, range: Range<usize>, with: &str) {
        self.replace_range(range, with);
    }
}

impl TextBuffer for crate::core::TextEditor {
    fn text(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.text)
    }
    fn replace(&mut self, range: Range<usize>, with: &str) {
        self.text.replace_range(range, with);
    }
}

/// Where the caret may stop: chars by default, grapheme clusters with the
/// front end's `grapheme` feature.
pub trait Segmenter {
    /// The boundary before `at` (0 at the start).
    fn prev(&self, text: &str, at: usize) -> usize;
    /// The boundary after `at` (`text.len()` at the end).
    fn next(&self, text: &str, at: usize) -> usize;
}

/// Steps one Unicode scalar value at a time.
#[derive(Debug, Clone, Copy, Default)]
pub struct CharSegmenter;

impl Segmenter for CharSegmenter {
    fn prev(&self, text: &str, at: usize) -> usize {
        let at = text.floor_char_boundary(at);
        text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
    }
    fn next(&self, text: &str, at: usize) -> usize {
        let at = text.floor_char_boundary(at);
        text[at..]
            .chars()
            .next()
            .map_or(text.len(), |c| at + c.len_utf8())
    }
}

/// Modifier state that changes how editing keys behave.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyMods {
    /// Extend the selection instead of moving the caret.
    pub shift: bool,
    /// Move or delete by word (Ctrl on Windows/Linux, Option on macOS).
    pub word: bool,
}

/// Clipboard and history shortcuts, already mapped from the platform's
/// keys (Ctrl+C or Cmd+C, and so on) by the input layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditCommand {
    /// Select the whole text.
    SelectAll,
    /// Copy the selection.
    Copy,
    /// Copy and delete the selection.
    Cut,
    /// Undo the last edit.
    Undo,
    /// Redo the last undone edit.
    Redo,
}

/// Caret movements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// One caret stop left (word with `KeyMods::word`).
    Left,
    /// One caret stop right (word with `KeyMods::word`).
    Right,
    /// Start of the current line.
    Home,
    /// End of the current line.
    End,
    /// Previous line, same column.
    Up,
    /// Next line, same column.
    Down,
    /// Start of the buffer.
    Start,
    /// End of the buffer.
    EndOfText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    /// Never merges with the next edit.
    None,
    Typing,
    Backspace,
    Delete,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EditRec<P> {
    at: P,
    removed: String,
    inserted: String,
    before: (P, Option<P>),
    after: (P, Option<P>),
}

/// Shared caret, selection, and coalescing undo/redo engine used by both
/// [`EditState`] (byte offsets) and [`DocEdit`](crate::text_doc::DocEdit) (line/column).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EditCore<P, S> {
    pub(crate) cursor: P,
    pub(crate) anchor: Option<P>,
    undo: Vec<EditRec<P>>,
    redo: Vec<EditRec<P>>,
    stamp: Option<S>,
    group: Option<Group>,
    pub(crate) goal_col: Option<usize>,
}

impl<P: Default, S> Default for EditCore<P, S> {
    fn default() -> Self {
        Self {
            cursor: P::default(),
            anchor: None,
            undo: Vec::new(),
            redo: Vec::new(),
            stamp: None,
            group: None,
            goal_col: None,
        }
    }
}

impl<P: Copy + Ord + Default, S> EditCore<P, S> {
    pub(crate) fn selection(&self) -> (P, P) {
        let a = self.anchor.unwrap_or(self.cursor);
        (a.min(self.cursor), a.max(self.cursor))
    }

    pub(crate) fn has_selection(&self) -> bool {
        self.anchor.is_some_and(|a| a != self.cursor)
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub(crate) fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.stamp = None;
        self.group = None;
    }

    pub(crate) fn discard_stale(&mut self, same: impl FnOnce(&S) -> bool) {
        if self.stamp.as_ref().is_some_and(|s| !same(s)) {
            self.clear_history();
        }
    }

    pub(crate) fn clamp_with(&mut self, clamp: impl Fn(P) -> P) {
        self.cursor = clamp(self.cursor);
        self.anchor = self.anchor.map(clamp).filter(|&a| a != self.cursor);
    }

    pub(crate) fn set_cursor_raw(&mut self, at: P, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = at;
        if self.anchor == Some(at) {
            self.anchor = None;
        }
        self.group = None;
        self.goal_col = None;
    }

    pub(crate) fn collapse_selection(&mut self, to_start: bool) -> bool {
        if !self.has_selection() {
            return false;
        }
        let (a, b) = self.selection();
        self.set_cursor_raw(if to_start { a } else { b }, false);
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_edit(
        &mut self,
        from: P,
        to: P,
        removed: String,
        with: &str,
        stamp: S,
        group: Group,
        allow_typing_merge: bool,
        end_of: impl Fn(P, &str) -> P,
    ) {
        let before = (self.cursor, self.anchor);
        self.stamp = Some(stamp);
        self.cursor = end_of(from, with);
        self.anchor = None;
        self.goal_col = None;
        self.redo.clear();
        let after = (self.cursor, None);
        let merged = match (self.group, self.undo.last_mut()) {
            (Some(g), Some(last)) if g == group && group != Group::None => match group {
                Group::Typing
                    if allow_typing_merge
                        && removed.is_empty()
                        && end_of(last.at, &last.inserted) == from
                        && !(with.starts_with(char::is_whitespace)
                            && !last.inserted.ends_with(char::is_whitespace)) =>
                {
                    last.inserted.push_str(with);
                    last.after = after;
                    true
                }
                Group::Backspace if with.is_empty() && to == last.at => {
                    last.removed.insert_str(0, &removed);
                    last.at = from;
                    last.after = after;
                    true
                }
                Group::Delete if with.is_empty() && from == last.at => {
                    last.removed.push_str(&removed);
                    last.after = after;
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if !merged {
            if self.undo.len() == UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.undo.push(EditRec {
                at: from,
                removed,
                inserted: with.into(),
                before,
                after,
            });
        }
        self.group = Some(group);
    }

    pub(crate) fn step_history(
        &mut self,
        undo: bool,
        apply: impl FnOnce(P, &str, &str) -> Option<S>,
    ) -> bool {
        let Some(e) = (if undo {
            self.undo.pop()
        } else {
            self.redo.pop()
        }) else {
            return false;
        };
        let (cur, new, pos) = if undo {
            (&e.inserted, &e.removed, e.before)
        } else {
            (&e.removed, &e.inserted, e.after)
        };
        let Some(stamp) = apply(e.at, cur, new) else {
            self.clear_history();
            return false;
        };
        self.stamp = Some(stamp);
        (self.cursor, self.anchor) = pos;
        self.group = None;
        self.goal_col = None;
        if undo {
            self.redo.push(e);
        } else {
            self.undo.push(e);
        }
        true
    }
}

/// Most undo steps kept per field.
pub const UNDO_LIMIT: usize = 512;

/// Caret, selection and undo history for one text field.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditState {
    core: EditCore<usize, String>,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

/// Start of the word before `at`, skipping whitespace first.
pub fn prev_word_boundary(text: &str, at: usize) -> usize {
    let mut it = text[..text.floor_char_boundary(at)]
        .char_indices()
        .rev()
        .peekable();
    while it.next_if(|&(_, c)| class(c) == Class::Space).is_some() {}
    let Some(&(mut start, c)) = it.peek() else {
        return 0;
    };
    let k = class(c);
    for (i, c) in it {
        if class(c) != k {
            break;
        }
        start = i;
    }
    start
}

/// End of the word after `at`, skipping whitespace first.
pub fn next_word_boundary(text: &str, at: usize) -> usize {
    let at = text.floor_char_boundary(at);
    let mut it = text[at..].char_indices().peekable();
    while it.next_if(|&(_, c)| class(c) == Class::Space).is_some() {}
    let Some(&(_, c)) = it.peek() else {
        return text.len();
    };
    let k = class(c);
    for (i, c) in it {
        if class(c) != k {
            return at + i;
        }
    }
    text.len()
}

/// The word (or run of spaces or punctuation) around `at`, for double-click.
pub fn word_at(text: &str, at: usize) -> Range<usize> {
    let at = text.floor_char_boundary(at);
    let Some(c) = text[at..]
        .chars()
        .next()
        .or_else(|| text[..at].chars().next_back())
    else {
        return at..at;
    };
    let k = class(c);
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|&(_, c)| class(c) == k)
        .last()
        .map_or(at, |(i, _)| i);
    let end = text[at..]
        .char_indices()
        .find(|&(_, c)| class(c) != k)
        .map_or(text.len(), |(i, _)| at + i);
    start..end
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}
fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

/// Where a text field draws its text, shared by the scene builder (caret,
/// selection) and the `Ui` (click-to-caret, IME candidate placement) so the
/// two always agree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldGeom {
    /// Left edge of the text.
    pub x: f32,
    /// Top of the first line.
    pub y: f32,
    /// Width available for text.
    pub inner_w: f32,
    /// Height of one line.
    pub line_h: f32,
    /// Text has line breaks: top-aligned rows instead of one centred line.
    pub multiline: bool,
    /// Single-line horizontal scroll that keeps the caret visible.
    pub scroll: f32,
}

/// Measures a string at the field's font size.
pub type Measure<'m> = &'m dyn Fn(&str) -> crate::geom::Size;

impl FieldGeom {
    /// Layout for `text` in `rect`. `caret` is set when the field is focused;
    /// a single-line field then scrolls to keep it in view.
    pub fn new(
        rect: crate::geom::Rect,
        style: &crate::geom::Style,
        text: &str,
        caret: Option<usize>,
        measure: Measure<'_>,
    ) -> Self {
        let x = rect.x + style.padding.left.max(8.0);
        let inner_w =
            (rect.w - style.padding.left.max(8.0) - style.padding.right.max(8.0)).max(1.0);
        let line_h = style.font_size * 1.25;
        if text.contains('\n') {
            let y = rect.y + style.padding.top.max(6.0);
            return Self {
                x,
                y,
                inner_w,
                line_h,
                multiline: true,
                scroll: 0.0,
            };
        }
        let y = rect.y + (rect.h - measure(text).h) / 2.0;
        let scroll = caret.map_or(0.0, |c| {
            (measure(&text[..text.floor_char_boundary(c)]).w - inner_w + 2.0).max(0.0)
        });
        Self {
            x,
            y,
            inner_w,
            line_h,
            multiline: false,
            scroll,
        }
    }

    /// The line holding byte `at`: (index, start byte).
    pub fn line_of(text: &str, at: usize) -> (usize, usize) {
        let at = text.floor_char_boundary(at);
        (text[..at].matches('\n').count(), line_start(text, at))
    }

    /// Caret rectangle (1.5 px wide) at byte `at`.
    pub fn caret_rect(&self, text: &str, at: usize, measure: Measure<'_>) -> crate::geom::Rect {
        let at = text.floor_char_boundary(at);
        let (line, ls) = Self::line_of(text, at);
        let x = self.x + measure(&text[ls..at]).w - self.scroll;
        let x = x.clamp(self.x, self.x + self.inner_w);
        crate::geom::Rect::new(x, self.y + line as f32 * self.line_h, 1.5, self.line_h)
    }

    /// The byte offset nearest to point `(px, py)`.
    pub fn hit(&self, text: &str, px: f32, py: f32, measure: Measure<'_>) -> usize {
        let (ls, le) = if self.multiline {
            let line =
                (((py - self.y) / self.line_h).max(0.0) as usize).min(text.matches('\n').count());
            let ls = text
                .split_inclusive('\n')
                .take(line)
                .map(str::len)
                .sum::<usize>();
            (ls, line_end(text, ls))
        } else {
            (0, text.len())
        };
        ls + nearest_boundary(&text[ls..le], px - self.x + self.scroll, measure)
    }
}

/// Char boundary of `line` whose prefix width is nearest `x` (binary search,
/// so long lines cost O(log n) measurements and zero heap allocations).
pub fn nearest_boundary(line: &str, x: f32, measure: Measure<'_>) -> usize {
    if x <= 0.0 || line.is_empty() {
        return 0;
    }
    #[inline]
    fn prev_char_boundary(s: &str, mut i: usize) -> usize {
        if i == 0 {
            return 0;
        }
        i -= 1;
        while i > 0 && !s.is_char_boundary(i) {
            i -= 1;
        }
        i
    }
    #[inline]
    fn next_char_boundary(s: &str, mut i: usize) -> usize {
        if i >= s.len() {
            return s.len();
        }
        i += 1;
        while i < s.len() && !s.is_char_boundary(i) {
            i += 1;
        }
        i
    }
    let len = line.len();
    // Invariant: `lo` and `hi` are valid char boundaries with `measure(&line[..lo]).w <= x`
    // (or `lo == 0`) and `hi >= lo`.
    let (mut lo, mut hi) = (0usize, len);
    while lo < hi {
        let mid_raw = lo + (hi - lo).div_ceil(2);
        let mut mid = mid_raw;
        while mid > lo && !line.is_char_boundary(mid) {
            mid -= 1;
        }
        if mid == lo {
            mid = next_char_boundary(line, lo);
        }
        if measure(&line[..mid]).w <= x {
            lo = mid;
        } else {
            hi = prev_char_boundary(line, mid);
        }
    }
    let next = next_char_boundary(line, lo);
    if next == lo {
        return lo;
    }
    let (a, b) = (measure(&line[..lo]).w, measure(&line[..next]).w);
    if b - x < x - a {
        next
    } else {
        lo
    }
}

impl EditState {
    /// A state with the caret at `cursor` and no selection.
    pub fn new(cursor: usize) -> Self {
        Self {
            core: EditCore {
                cursor,
                ..EditCore::default()
            },
        }
    }

    /// Caret byte offset.
    pub fn cursor(&self) -> usize {
        self.core.cursor
    }
    /// Selection anchor, if text is selected.
    pub fn anchor(&self) -> Option<usize> {
        self.core.anchor
    }
    /// The selected byte range (empty at the caret when nothing is selected).
    pub fn selection(&self) -> Range<usize> {
        let (a, b) = self.core.selection();
        a..b
    }
    /// Whether any text is selected.
    pub fn has_selection(&self) -> bool {
        self.core.has_selection()
    }
    /// Whether there is an edit to undo.
    pub fn can_undo(&self) -> bool {
        self.core.can_undo()
    }
    /// Whether there is an undone edit to redo.
    pub fn can_redo(&self) -> bool {
        self.core.can_redo()
    }
    /// Drop the undo and redo history.
    pub fn clear_history(&mut self) {
        self.core.clear_history();
    }

    /// Clamp the caret and anchor to `text`.
    pub fn clamp(&mut self, text: &str) {
        self.core.clamp_with(|p| text.floor_char_boundary(p));
    }

    /// Put the caret at `at`; with `extend`, keep or start a selection.
    pub fn set_cursor(&mut self, text: &str, at: usize, extend: bool) {
        self.core
            .set_cursor_raw(text.floor_char_boundary(at), extend);
    }

    /// Select `range` with the caret at its end.
    pub fn select(&mut self, text: &str, range: Range<usize>) {
        self.set_cursor(text, range.start, false);
        self.set_cursor(text, range.end, true);
    }

    /// Select the whole text.
    pub fn select_all(&mut self, text: &str) {
        self.select(text, 0..text.len());
    }

    /// The selected text, if any.
    pub fn selected_text<'t>(&self, text: &'t str) -> Option<&'t str> {
        let r = self.selection();
        let r = text.floor_char_boundary(r.start)..text.floor_char_boundary(r.end);
        (!r.is_empty()).then(|| &text[r])
    }

    /// Move the caret. With `mods.shift` the selection grows; with
    /// `mods.word` Left/Right jump by word. Without shift, Left/Right first
    /// collapse an existing selection to its edge.
    pub fn move_caret(&mut self, text: &str, motion: Motion, mods: KeyMods, seg: &dyn Segmenter) {
        self.clamp(text);
        let goal = self.core.goal_col.take();
        if !mods.shift
            && matches!(motion, Motion::Left | Motion::Right)
            && self.core.collapse_selection(motion == Motion::Left)
        {
            return;
        }
        let c = self.core.cursor;
        let mut keep_goal = None;
        let to = match motion {
            Motion::Left if mods.word => prev_word_boundary(text, c),
            Motion::Right if mods.word => next_word_boundary(text, c),
            Motion::Left => seg.prev(text, c),
            Motion::Right => seg.next(text, c),
            Motion::Home => line_start(text, c),
            Motion::End => line_end(text, c),
            Motion::Start => 0,
            Motion::EndOfText => text.len(),
            Motion::Up | Motion::Down => {
                let ls = line_start(text, c);
                let col = goal.unwrap_or_else(|| text[ls..c].chars().count());
                keep_goal = Some(col);
                let target = if motion == Motion::Up {
                    (ls > 0).then(|| line_start(text, ls - 1))
                } else {
                    let le = line_end(text, c);
                    (le < text.len()).then_some(le + 1)
                };
                match target {
                    Some(t) => {
                        let le = line_end(text, t);
                        text[t..le]
                            .char_indices()
                            .nth(col)
                            .map_or(le, |(i, _)| t + i)
                    }
                    None if motion == Motion::Up => 0,
                    None => text.len(),
                }
            }
        };
        self.set_cursor(text, to, mods.shift);
        self.core.goal_col = keep_goal;
    }

    fn apply(&mut self, buf: &mut dyn TextBuffer, range: Range<usize>, with: &str, group: Group) {
        let text = buf.text();
        self.core.discard_stale(|edited| edited == text.as_ref());
        let removed = String::from(&text[range.clone()]);
        drop(text);
        buf.replace(range.clone(), with);
        let stamp = buf.text().into_owned();
        self.core.record_edit(
            range.start,
            range.end,
            removed,
            with,
            stamp,
            group,
            true,
            |at, s| at + s.len(),
        );
    }

    fn insert_as(&mut self, buf: &mut dyn TextBuffer, s: &str, group: Group) -> bool {
        let text = buf.text();
        self.clamp(&text);
        let r = self.selection();
        drop(text);
        if s.is_empty() && r.is_empty() {
            return false;
        }
        self.apply(buf, r, s, group);
        true
    }

    /// Type `s` at the caret, replacing the selection. Consecutive typing
    /// merges into one undo step, split at word starts.
    pub fn insert(&mut self, buf: &mut dyn TextBuffer, s: &str) -> bool {
        self.insert_as(buf, s, Group::Typing)
    }

    /// Insert `s` as its own undo step (paste, IME commit, drop).
    pub fn paste(&mut self, buf: &mut dyn TextBuffer, s: &str) -> bool {
        self.insert_as(buf, s, Group::None)
    }

    fn delete_dir(
        &mut self,
        buf: &mut dyn TextBuffer,
        back: bool,
        word: bool,
        seg: &dyn Segmenter,
    ) -> bool {
        let text = buf.text();
        self.clamp(&text);
        let mut r = self.selection();
        let group = if !r.is_empty() {
            Group::None
        } else {
            let c = self.core.cursor;
            r = match (back, word) {
                (true, true) => prev_word_boundary(&text, c)..c,
                (true, false) => seg.prev(&text, c)..c,
                (false, true) => c..next_word_boundary(&text, c),
                (false, false) => c..seg.next(&text, c),
            };
            if back {
                Group::Backspace
            } else {
                Group::Delete
            }
        };
        drop(text);
        if r.is_empty() {
            return false;
        }
        self.apply(buf, r, "", group);
        true
    }

    /// Delete the selection, or what is before the caret.
    pub fn backspace(&mut self, buf: &mut dyn TextBuffer, word: bool, seg: &dyn Segmenter) -> bool {
        self.delete_dir(buf, true, word, seg)
    }

    /// Delete the selection, or what is after the caret.
    pub fn delete(&mut self, buf: &mut dyn TextBuffer, word: bool, seg: &dyn Segmenter) -> bool {
        self.delete_dir(buf, false, word, seg)
    }

    /// Remove and return the selected text.
    pub fn cut(&mut self, buf: &mut dyn TextBuffer) -> Option<String> {
        let text = buf.text();
        self.clamp(&text);
        let s: String = self.selected_text(&text)?.into();
        drop(text);
        let r = self.selection();
        self.apply(buf, r, "", Group::None);
        Some(s)
    }

    fn step(&mut self, buf: &mut dyn TextBuffer, undo: bool) -> bool {
        let text = buf.text();
        self.core.discard_stale(|edited| edited == text.as_ref());
        drop(text);
        self.core.step_history(undo, |at, cur, new| {
            let r = at..at + cur.len();
            if buf.text().get(r.clone()) != Some(cur) {
                return None;
            }
            buf.replace(r, new);
            Some(buf.text().into_owned())
        })
    }

    /// Undo the last edit; `false` if none or the text changed underneath.
    pub fn undo(&mut self, buf: &mut dyn TextBuffer) -> bool {
        self.step(buf, true)
    }
    /// Redo the last undone edit.
    pub fn redo(&mut self, buf: &mut dyn TextBuffer) -> bool {
        self.step(buf, false)
    }

    /// Text to draw while an IME composition is open: the preedit replaces
    /// the selection. Returns the preview, the caret inside it and the
    /// preedit's byte range. `preedit_cursor` is the IME's caret inside the
    /// preedit, if it reported one.
    pub fn preedit_preview(
        &self,
        text: &str,
        preedit: &str,
        preedit_cursor: Option<usize>,
    ) -> (String, usize, Range<usize>) {
        let r = self.selection();
        let (s, e) = (
            text.floor_char_boundary(r.start),
            text.floor_char_boundary(r.end),
        );
        let mut out = String::with_capacity(text.len() + preedit.len());
        out.push_str(&text[..s]);
        out.push_str(preedit);
        out.push_str(&text[e..]);
        let caret = s + preedit_cursor.map_or(preedit.len(), |c| preedit.floor_char_boundary(c));
        (out, caret, s..s + preedit.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    const SEG: CharSegmenter = CharSegmenter;
    const NO: KeyMods = KeyMods {
        shift: false,
        word: false,
    };
    const SHIFT: KeyMods = KeyMods {
        shift: true,
        word: false,
    };
    const WORD: KeyMods = KeyMods {
        shift: false,
        word: true,
    };

    fn typed(s: &str) -> (String, EditState) {
        let (mut b, mut st) = (String::new(), EditState::default());
        for c in s.chars() {
            st.insert(&mut b, c.encode_utf8(&mut [0; 4]));
        }
        (b, st)
    }

    #[test]
    fn selection_replace_and_collapse() {
        let mut b = String::from("hello world");
        let mut st = EditState::new(5);
        st.move_caret(&b.clone(), Motion::Home, SHIFT, &SEG);
        assert_eq!(st.selected_text(&b), Some("hello"));
        st.insert(&mut b, "bye");
        assert_eq!(
            (b.as_str(), st.cursor(), st.has_selection()),
            ("bye world", 3, false)
        );
        st.move_caret(&b.clone(), Motion::Right, SHIFT, &SEG);
        st.move_caret(&b.clone(), Motion::Right, SHIFT, &SEG);
        assert_eq!(st.selection(), 3..5);
        st.move_caret(&b.clone(), Motion::Left, NO, &SEG);
        assert_eq!((st.cursor(), st.has_selection()), (3, false));
        st.select_all(&b);
        assert_eq!(st.selected_text(&b), Some("bye world"));
        st.backspace(&mut b, false, &SEG);
        assert!(b.is_empty() && st.cursor() == 0);
        // Selecting back over the anchor collapses to nothing.
        let t = "ab";
        let mut st = EditState::new(1);
        st.move_caret(t, Motion::Right, SHIFT, &SEG);
        st.move_caret(t, Motion::Left, SHIFT, &SEG);
        assert!(!st.has_selection() && st.anchor().is_none());
    }

    #[test]
    fn word_motion_and_deletion() {
        let t = "let x_1 = foo(bar);  ";
        assert_eq!(next_word_boundary(t, 0), 3);
        assert_eq!(next_word_boundary(t, 3), 7);
        assert_eq!(next_word_boundary(t, 7), 9);
        assert_eq!(prev_word_boundary(t, t.len()), 17);
        assert_eq!(prev_word_boundary(t, 13), 10);
        assert_eq!(prev_word_boundary(t, 0), 0);
        assert_eq!(word_at(t, 5), 4..7);
        assert_eq!(word_at("", 0), 0..0);
        assert_eq!(word_at("ab", 2), 0..2);
        let mut b = String::from("one two  three");
        let mut st = EditState::new(b.len());
        st.backspace(&mut b, true, &SEG);
        assert_eq!(b, "one two  ");
        st.backspace(&mut b, true, &SEG);
        assert_eq!(b, "one ");
        st.move_caret(&b.clone(), Motion::Start, NO, &SEG);
        st.delete(&mut b, true, &SEG);
        assert_eq!(b, " ");
        let mut st = EditState::new(0);
        st.move_caret("a b", Motion::Right, WORD, &SEG);
        assert_eq!(st.cursor(), 1);
    }

    #[test]
    fn vertical_motion_keeps_goal_column() {
        let t = "abcdef\nxy\nlonger line";
        let mut st = EditState::new(5);
        st.move_caret(t, Motion::Down, NO, &SEG);
        assert_eq!(st.cursor(), 9); // end of "xy"
        st.move_caret(t, Motion::Down, NO, &SEG);
        assert_eq!(st.cursor(), 15); // column 5 restored
        st.move_caret(t, Motion::Down, NO, &SEG);
        assert_eq!(st.cursor(), t.len());
        st.move_caret(t, Motion::Up, SHIFT, &SEG);
        assert_eq!(st.selected_text(t), Some("\nlonger line"));
        let mut st = EditState::new(2);
        st.move_caret(t, Motion::Up, NO, &SEG);
        assert_eq!(st.cursor(), 0);
        st.move_caret("é\nab", Motion::End, NO, &SEG);
        st.move_caret("é\nab", Motion::Down, NO, &SEG);
        assert_eq!(st.cursor(), 4);
    }

    #[test]
    fn undo_redo_coalesces_typing_by_word() {
        let (mut b, mut st) = typed("hello world");
        assert_eq!(b, "hello world");
        assert!(st.undo(&mut b));
        assert_eq!((b.as_str(), st.cursor()), ("hello", 5));
        assert!(st.undo(&mut b));
        assert_eq!(b, "");
        assert!(!st.undo(&mut b));
        assert!(st.redo(&mut b) && st.redo(&mut b));
        assert_eq!((b.as_str(), st.cursor()), ("hello world", 11));
        assert!(!st.redo(&mut b));
        // Backspaces merge; a caret move splits the group.
        st.backspace(&mut b, false, &SEG);
        st.backspace(&mut b, false, &SEG);
        st.move_caret(&b.clone(), Motion::Start, NO, &SEG);
        st.delete(&mut b, false, &SEG);
        st.delete(&mut b, false, &SEG);
        assert_eq!(b, "llo wor");
        st.undo(&mut b);
        assert_eq!((b.as_str(), st.cursor()), ("hello wor", 0));
        st.undo(&mut b);
        assert_eq!((b.as_str(), st.cursor()), ("hello world", 11));
        // A new edit drops the redo branch.
        st.insert(&mut b, "!");
        assert!(!st.can_redo());
    }

    #[test]
    fn undo_restores_selection_and_paste_is_one_step() {
        let mut b = String::from("abc");
        let mut st = EditState::default();
        st.select(&b.clone(), 0..2);
        st.paste(&mut b, "XYZ");
        st.paste(&mut b, "Q");
        assert_eq!(b, "XYZQc");
        st.undo(&mut b);
        assert_eq!(b, "XYZc");
        st.undo(&mut b);
        assert_eq!((b.as_str(), st.selection()), ("abc", 0..2));
        let cut = st.cut(&mut b);
        assert_eq!((cut.as_deref(), b.as_str()), (Some("ab"), "c"));
        assert_eq!(st.cut(&mut b), None);
        st.undo(&mut b);
        assert_eq!(b, "abc");
    }

    #[test]
    fn foreign_changes_never_panic() {
        let (_, mut st) = typed("héllo");
        let mut b = "x".to_string();
        assert!(!st.undo(&mut b) && !st.can_redo() && !st.can_undo());
        st.insert(&mut b, "y");
        assert_eq!(b, "xy");
        let mut st = EditState::new(99);
        st.backspace(&mut b, false, &SEG);
        assert_eq!(b, "x");
        let mut st = EditState::new(2); // inside 'é'
        let mut b = String::from("aé");
        st.delete(&mut b, false, &SEG);
        assert_eq!(b, "a");
        assert_eq!(st.selected_text("ab"), None);
    }

    #[test]
    fn undo_and_redo_ignore_history_after_app_replaces_text() {
        let mut state = EditState::new(0);
        let mut text = String::from("original");
        state.select_all(&text);
        assert_eq!(state.cut(&mut text).as_deref(), Some("original"));
        text = String::from("replacement");
        assert!(!state.undo(&mut text));
        assert_eq!(text, "replacement");

        state.select_all(&text);
        assert!(state.insert(&mut text, "new"));
        assert!(state.undo(&mut text));
        text.push('!');
        assert!(!state.redo(&mut text));
        assert_eq!(text, "replacement!");
    }

    #[test]
    fn undo_history_is_bounded() {
        let mut b = String::new();
        let mut st = EditState::default();
        for _ in 0..UNDO_LIMIT + 10 {
            st.paste(&mut b, "a");
        }
        let mut n = 0;
        while st.undo(&mut b) {
            n += 1;
        }
        assert_eq!((n, b.len()), (UNDO_LIMIT, 10));
    }

    #[test]
    fn field_geometry_hit_and_caret_agree() {
        use crate::geom::{Rect, Size, Style};
        let m = |s: &str| Size::new(s.chars().count() as f32 * 10.0, 20.0);
        let st = Style::default();
        let r = Rect::new(0.0, 0.0, 116.0, 30.0);
        let g = FieldGeom::new(r, &st, "hello", Some(5), &m);
        assert_eq!(
            (g.x, g.y, g.inner_w, g.scroll, g.multiline),
            (8.0, 5.0, 100.0, 0.0, false)
        );
        assert_eq!(g.hit("hello", 8.0 + 24.0, 10.0, &m), 2);
        assert_eq!(g.hit("hello", 8.0 + 26.0, 10.0, &m), 3);
        assert_eq!(g.hit("hello", -5.0, 10.0, &m), 0);
        assert_eq!(g.hit("hello", 500.0, 10.0, &m), 5);
        assert_eq!(g.caret_rect("hello", 3, &m).x, 38.0);
        // A long line scrolls so the caret stays inside the box.
        let long = "x".repeat(30);
        let g = FieldGeom::new(r, &st, &long, Some(30), &m);
        assert_eq!(g.scroll, 202.0);
        assert!(g.caret_rect(&long, 30, &m).x <= g.x + g.inner_w);
        assert_eq!(g.hit(&long, g.x + g.inner_w, 10.0, &m), 30);
        let g = FieldGeom::new(r, &st, &long, None, &m);
        assert_eq!(g.scroll, 0.0);
        // Multi-line: rows from the top padding.
        let t = "ab\nhello\nz";
        let g = FieldGeom::new(r, &st, t, Some(0), &m);
        assert!(g.multiline && g.y == 6.0);
        assert_eq!(g.hit(t, 8.0 + 21.0, 6.0 + 17.5 + 1.0, &m), 5);
        assert_eq!(g.hit(t, 8.0, 500.0, &m), t.len() - 1);
        assert_eq!(g.caret_rect(t, 5, &m), Rect::new(28.0, 23.5, 1.5, 17.5));
        assert_eq!(FieldGeom::line_of(t, t.len()), (2, 9));
    }

    #[test]
    fn preedit_replaces_selection_in_preview() {
        let mut st = EditState::new(1);
        st.set_cursor("aé!", 3, true);
        let (p, caret, r) = st.preedit_preview("aé!", "にほ", Some(3));
        assert_eq!((p.as_str(), caret, &p[r]), ("aにほ!", 4, "にほ"));
        let (_, caret, _) = st.preedit_preview("aé!", "にほ", None);
        assert_eq!(caret, 7);
    }
}
