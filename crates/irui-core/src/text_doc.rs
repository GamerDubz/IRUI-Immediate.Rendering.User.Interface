//! Line-indexed documents and their editing engine, for the editor and
//! log-view widget (`Ui::text_view`).
//!
//! [`EditState`](crate::text_edit::EditState) works on one contiguous string,
//! which is right for form fields but copies the whole text per keystroke.
//! Here positions are `(line, byte column)` pairs, so every caret move and
//! single-line edit touches one line, whatever the document's size. A
//! [`Document`] can be the built-in [`Lines`] (also a capped log buffer) or a
//! rope (`irui-layout`'s `rope` feature).

use crate::text_edit::{next_word_boundary, prev_word_boundary, KeyMods, Segmenter};
use alloc::borrow::Cow;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

/// Identity of one version of a document's contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentRevision(usize);

impl DocumentRevision {
    /// A fresh revision for a new document or after changing its text.
    pub fn fresh() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A place in a document: line index and byte offset within that line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    /// Line index, from 0.
    pub line: usize,
    /// Byte offset within the line.
    pub col: usize,
}

impl Pos {
    /// Position at `line`, byte `col`.
    pub const fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

/// Text stored as lines.
pub trait Document {
    /// The current text revision. Change it after any content mutation.
    fn revision(&self) -> DocumentRevision;
    /// Number of lines; at least 1 (an empty document has one empty line).
    fn line_count(&self) -> usize;
    /// Line `i` without its line break; empty when out of range.
    fn line(&self, i: usize) -> Cow<'_, str>;
    /// Replace `from..to` (`from <= to`, both valid) with `with`, which may
    /// contain `\n`. Returns `false`, changing nothing, if the document is
    /// read-only.
    fn replace(&mut self, from: Pos, to: Pos, with: &str) -> bool;
    /// Lines dropped from the front since creation (capped logs). Views use
    /// it to keep the caret and scroll on the same text.
    fn dropped_lines(&self) -> u64 {
        0
    }
    /// The text between two positions, lines joined by `\n`.
    fn text_range(&self, from: Pos, to: Pos) -> String {
        let mut out = String::new();
        for i in from.line..=to.line.min(self.line_count().saturating_sub(1)) {
            let l = self.line(i);
            let s = if i == from.line {
                from.col.min(l.len())
            } else {
                0
            };
            let e = if i == to.line {
                to.col.min(l.len())
            } else {
                l.len()
            };
            if i > from.line {
                out.push('\n');
            }
            out.push_str(l.get(s..e.max(s)).unwrap_or(""));
        }
        out
    }
}

/// Lines in a ring buffer: an editable document, or with
/// [`with_max_lines`](Self::with_max_lines) an append-only log that drops
/// its oldest lines.
#[derive(Debug, Clone)]
pub struct Lines {
    revision: DocumentRevision,
    lines: VecDeque<String>,
    max_lines: Option<usize>,
    dropped: u64,
    read_only: bool,
}

impl PartialEq for Lines {
    fn eq(&self, other: &Self) -> bool {
        self.lines == other.lines
            && self.max_lines == other.max_lines
            && self.dropped == other.dropped
            && self.read_only == other.read_only
    }
}

impl Default for Lines {
    fn default() -> Self {
        Self::new()
    }
}

impl Lines {
    /// An empty document (one empty line).
    pub fn new() -> Self {
        Self {
            revision: DocumentRevision::fresh(),
            lines: VecDeque::from([String::new()]),
            max_lines: None,
            dropped: 0,
            read_only: false,
        }
    }
    /// A document holding `text`, split at `\n`.
    pub fn from_text(text: &str) -> Self {
        let mut l = Self::new();
        l.lines = text.split('\n').map(String::from).collect();
        l
    }
    /// Keep at most `n` lines, dropping the oldest on append.
    pub fn with_max_lines(mut self, n: usize) -> Self {
        self.max_lines = Some(n.max(1));
        if self.lines.len() > n.max(1) {
            self.trim();
            self.revision = DocumentRevision::fresh();
        }
        self
    }
    /// Refuse edits through [`Document::replace`] (appends still work).
    pub fn read_only(mut self, yes: bool) -> Self {
        self.read_only = yes;
        self
    }
    /// Whether `Document::replace` refuses edits.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }
    /// Append text at the end, like writing to a stream: `\n` starts a new
    /// line. `append("a\nb")` extends the last line with `a`, then starts `b`.
    pub fn append(&mut self, text: &str) {
        let mut parts = text.split('\n');
        if let (Some(first), Some(last)) = (parts.next(), self.lines.back_mut()) {
            last.push_str(first);
        }
        self.lines.extend(parts.map(String::from));
        self.trim();
        if !text.is_empty() {
            self.revision = DocumentRevision::fresh();
        }
    }
    /// Append one complete line (adds the line break for you).
    pub fn push_line(&mut self, line: &str) {
        let last = self.lines.back_mut().expect("at least one line");
        last.push_str(line);
        self.lines.push_back(String::new());
        self.trim();
        self.revision = DocumentRevision::fresh();
    }
    fn trim(&mut self) {
        if let Some(max) = self.max_lines {
            while self.lines.len() > max {
                self.lines.pop_front();
                self.dropped += 1;
            }
        }
    }
    /// The whole text, lines joined by `\n`.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (i, l) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(l);
        }
        out
    }
}

impl Document for Lines {
    fn revision(&self) -> DocumentRevision {
        self.revision
    }
    fn line_count(&self) -> usize {
        self.lines.len()
    }
    fn line(&self, i: usize) -> Cow<'_, str> {
        Cow::Borrowed(self.lines.get(i).map_or("", String::as_str))
    }
    fn dropped_lines(&self) -> u64 {
        self.dropped
    }
    fn replace(&mut self, from: Pos, to: Pos, with: &str) -> bool {
        if self.read_only {
            return false;
        }
        let tail = String::from(&self.lines[to.line][to.col..]);
        let mut parts = with.split('\n');
        let first = parts.next().unwrap_or("");
        let head = &mut self.lines[from.line];
        head.truncate(from.col);
        head.push_str(first);
        let rest: Vec<&str> = parts.collect();
        if from.line != to.line {
            self.lines.drain(from.line + 1..=to.line);
        }
        if rest.is_empty() {
            self.lines[from.line].push_str(&tail);
        } else {
            let n = rest.len();
            let mut new = rest.into_iter().enumerate().map(|(i, p)| {
                let mut s = String::from(p);
                if i + 1 == n {
                    s.push_str(&tail);
                }
                s
            });
            if n <= 16 {
                // A few lines (Enter, small paste): shift the shorter side.
                for (k, s) in new.enumerate() {
                    self.lines.insert(from.line + 1 + k, s);
                }
            } else {
                let after = self.lines.split_off(from.line + 1);
                self.lines.extend(new.by_ref());
                self.lines.extend(after);
            }
        }
        self.revision = DocumentRevision::fresh();
        true
    }
}

/// Position just after `s` when inserted at `at`.
pub fn end_of_insert(at: Pos, s: &str) -> Pos {
    match s.rfind('\n') {
        None => Pos::new(at.line, at.col + s.len()),
        Some(i) => Pos::new(at.line + s.matches('\n').count(), s.len() - i - 1),
    }
}

/// Caret movements in a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocMotion {
    /// One character (grapheme with the `grapheme` feature) left, or word with `word`.
    Left,
    /// One character right, or word with `word`.
    Right,
    /// First non-space of the line, then column 0.
    Home,
    /// End of the line.
    End,
    /// Previous line, same column.
    Up,
    /// Next line, same column.
    Down,
    /// Up or down by this many lines (Page Up/Down).
    PageUp(usize),
    /// Down by this many lines (Page Down).
    PageDown(usize),
    /// Start of the document.
    Start,
    /// End of the document.
    EndOfDoc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    None,
    Typing,
    Backspace,
    Delete,
}

#[derive(Debug, Clone, PartialEq)]
struct Rec {
    from: Pos,
    removed: String,
    inserted: String,
    before: (Pos, Option<Pos>),
    after: (Pos, Option<Pos>),
}

/// Caret, selection and undo history over a [`Document`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocEdit {
    cursor: Pos,
    anchor: Option<Pos>,
    goal: Option<usize>,
    undo: Vec<Rec>,
    redo: Vec<Rec>,
    revision: Option<DocumentRevision>,
    group: Option<Group>,
}

fn floor(s: &str, at: usize) -> usize {
    let mut at = at.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl DocEdit {
    /// Caret position.
    pub fn cursor(&self) -> Pos {
        self.cursor
    }
    /// Selection anchor, if text is selected.
    pub fn anchor(&self) -> Option<Pos> {
        self.anchor
    }
    /// Ordered selection (empty at the caret when nothing is selected).
    pub fn selection(&self) -> (Pos, Pos) {
        let a = self.anchor.unwrap_or(self.cursor);
        (a.min(self.cursor), a.max(self.cursor))
    }
    /// Whether any text is selected.
    pub fn has_selection(&self) -> bool {
        self.anchor.is_some_and(|a| a != self.cursor)
    }
    /// Whether there is an edit to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    /// Drop the undo and redo history.
    pub fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.revision = None;
        self.group = None;
    }

    fn discard_stale_history(&mut self, doc: &dyn Document) {
        if self
            .revision
            .is_some_and(|revision| revision != doc.revision())
        {
            self.clear_history();
        }
    }

    /// `p` moved onto the document: valid line, char boundary.
    pub fn clamp_pos(doc: &dyn Document, p: Pos) -> Pos {
        let line = p.line.min(doc.line_count().saturating_sub(1));
        Pos::new(line, floor(&doc.line(line), p.col))
    }

    /// Move the caret and anchor onto valid positions of `doc`.
    pub fn clamp(&mut self, doc: &dyn Document) {
        self.cursor = Self::clamp_pos(doc, self.cursor);
        self.anchor = self
            .anchor
            .map(|a| Self::clamp_pos(doc, a))
            .filter(|&a| a != self.cursor);
    }

    /// Shift positions after the document dropped `n` lines from its front.
    pub fn lines_dropped(&mut self, n: usize) {
        fn shift(p: Pos, n: usize) -> Pos {
            p.line
                .checked_sub(n)
                .map_or(Pos::default(), |l| Pos::new(l, p.col))
        }
        self.cursor = shift(self.cursor, n);
        self.anchor = self.anchor.map(|a| shift(a, n));
        self.clear_history();
    }

    /// Put the caret at `p`; with `extend`, keep or start a selection.
    pub fn set_cursor(&mut self, doc: &dyn Document, p: Pos, extend: bool) {
        let p = Self::clamp_pos(doc, p);
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = p;
        if self.anchor == Some(p) {
            self.anchor = None;
        }
        self.goal = None;
        self.group = None;
    }

    /// Select the whole document.
    pub fn select_all(&mut self, doc: &dyn Document) {
        let last = doc.line_count().saturating_sub(1);
        self.set_cursor(doc, Pos::default(), false);
        self.set_cursor(doc, Pos::new(last, doc.line(last).len()), true);
    }

    /// The selected text, lines joined by `\n`.
    pub fn selected_text(&self, doc: &dyn Document) -> Option<String> {
        let (a, b) = self.selection();
        (a != b).then(|| doc.text_range(a, b))
    }

    fn step(doc: &dyn Document, p: Pos, motion: DocMotion, word: bool, seg: &dyn Segmenter) -> Pos {
        let last = doc.line_count().saturating_sub(1);
        let line = doc.line(p.line);
        match motion {
            DocMotion::Left if p.col == 0 => {
                if p.line == 0 {
                    p
                } else {
                    Pos::new(p.line - 1, doc.line(p.line - 1).len())
                }
            }
            DocMotion::Right if p.col >= line.len() => {
                if p.line >= last {
                    p
                } else {
                    Pos::new(p.line + 1, 0)
                }
            }
            DocMotion::Left if word => Pos::new(p.line, prev_word_boundary(&line, p.col)),
            DocMotion::Right if word => Pos::new(p.line, next_word_boundary(&line, p.col)),
            DocMotion::Left => Pos::new(p.line, seg.prev(&line, p.col)),
            DocMotion::Right => Pos::new(p.line, seg.next(&line, p.col)),
            DocMotion::Home => {
                // Smart home: first non-space, then column 0.
                let indent = line.len() - line.trim_start().len();
                Pos::new(p.line, if p.col == indent { 0 } else { indent })
            }
            DocMotion::End => Pos::new(p.line, line.len()),
            DocMotion::Start => Pos::default(),
            DocMotion::EndOfDoc => Pos::new(last, doc.line(last).len()),
            DocMotion::Up | DocMotion::Down | DocMotion::PageUp(_) | DocMotion::PageDown(_) => {
                unreachable!("vertical motions keep a goal column")
            }
        }
    }

    /// Move the caret; `mods.shift` extends the selection, `mods.word`
    /// jumps words (Left/Right) or to the document ends (Home/End).
    pub fn move_caret(
        &mut self,
        doc: &dyn Document,
        motion: DocMotion,
        mods: KeyMods,
        seg: &dyn Segmenter,
    ) {
        self.clamp(doc);
        let goal = self.goal.take();
        let p = self.cursor;
        if !mods.shift
            && self.has_selection()
            && matches!(motion, DocMotion::Left | DocMotion::Right)
        {
            let (a, b) = self.selection();
            self.set_cursor(doc, if motion == DocMotion::Left { a } else { b }, false);
            return;
        }
        let vertical = match motion {
            DocMotion::Up => Some(-1isize),
            DocMotion::Down => Some(1),
            DocMotion::PageUp(n) => Some(-(n.max(1) as isize)),
            DocMotion::PageDown(n) => Some(n.max(1) as isize),
            _ => None,
        };
        let (to, keep) = match (vertical, motion) {
            (Some(d), _) => {
                let line = doc.line(p.line);
                let col = goal.unwrap_or_else(|| line[..floor(&line, p.col)].chars().count());
                let last = doc.line_count().saturating_sub(1) as isize;
                let target = p.line as isize + d;
                let to = if target < 0 {
                    Pos::default()
                } else if target > last {
                    Pos::new(last as usize, doc.line(last as usize).len())
                } else {
                    let t = doc.line(target as usize);
                    Pos::new(
                        target as usize,
                        t.char_indices().nth(col).map_or(t.len(), |(i, _)| i),
                    )
                };
                (to, Some(col))
            }
            (None, DocMotion::Home) if mods.word => (Pos::default(), None),
            (None, DocMotion::End) if mods.word => {
                (Self::step(doc, p, DocMotion::EndOfDoc, false, seg), None)
            }
            (None, m) => (Self::step(doc, p, m, mods.word, seg), None),
        };
        self.set_cursor(doc, to, mods.shift);
        self.goal = keep;
    }

    fn apply(
        &mut self,
        doc: &mut dyn Document,
        from: Pos,
        to: Pos,
        with: &str,
        group: Group,
    ) -> bool {
        self.discard_stale_history(doc);
        let removed = doc.text_range(from, to);
        if !doc.replace(from, to, with) {
            return false;
        }
        self.revision = Some(doc.revision());
        let before = (self.cursor, self.anchor);
        self.cursor = end_of_insert(from, with);
        self.anchor = None;
        self.goal = None;
        self.redo.clear();
        let after = (self.cursor, None);
        let merged = match (self.group, self.undo.last_mut()) {
            (Some(g), Some(last)) if g == group && group != Group::None => match group {
                Group::Typing
                    if removed.is_empty()
                        && !with.contains('\n')
                        && end_of_insert(last.from, &last.inserted) == from
                        && !(with.starts_with(char::is_whitespace)
                            && !last.inserted.ends_with(char::is_whitespace)) =>
                {
                    last.inserted.push_str(with);
                    last.after = after;
                    true
                }
                Group::Backspace if with.is_empty() && to == last.from => {
                    last.removed.insert_str(0, &removed);
                    last.from = from;
                    last.after = after;
                    true
                }
                Group::Delete if with.is_empty() && from == last.from => {
                    last.removed.push_str(&removed);
                    last.after = after;
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if !merged {
            if self.undo.len() == crate::text_edit::UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.undo.push(Rec {
                from,
                removed,
                inserted: with.into(),
                before,
                after,
            });
        }
        self.group = Some(group);
        true
    }

    fn insert_as(&mut self, doc: &mut dyn Document, s: &str, group: Group) -> bool {
        self.clamp(doc);
        let (a, b) = self.selection();
        if s.is_empty() && a == b {
            return false;
        }
        self.apply(doc, a, b, s, group)
    }

    /// Type `s` at the caret (replacing the selection); merges per word.
    pub fn insert(&mut self, doc: &mut dyn Document, s: &str) -> bool {
        self.insert_as(doc, s, Group::Typing)
    }
    /// Insert `s` as one undo step.
    pub fn paste(&mut self, doc: &mut dyn Document, s: &str) -> bool {
        self.insert_as(doc, s, Group::None)
    }

    fn delete_dir(
        &mut self,
        doc: &mut dyn Document,
        back: bool,
        word: bool,
        seg: &dyn Segmenter,
    ) -> bool {
        self.clamp(doc);
        let (mut a, mut b) = self.selection();
        let group = if a != b {
            Group::None
        } else {
            let m = if back {
                DocMotion::Left
            } else {
                DocMotion::Right
            };
            let p = Self::step(doc, self.cursor, m, word, seg);
            (a, b) = (p.min(self.cursor), p.max(self.cursor));
            if back {
                Group::Backspace
            } else {
                Group::Delete
            }
        };
        a != b && self.apply(doc, a, b, "", group)
    }

    /// Delete the selection, or what is before the caret (joins lines at column 0).
    pub fn backspace(&mut self, doc: &mut dyn Document, word: bool, seg: &dyn Segmenter) -> bool {
        self.delete_dir(doc, true, word, seg)
    }
    /// Delete the selection, or what is after the caret (joins lines at line end).
    pub fn delete(&mut self, doc: &mut dyn Document, word: bool, seg: &dyn Segmenter) -> bool {
        self.delete_dir(doc, false, word, seg)
    }

    /// Remove and return the selected text.
    pub fn cut(&mut self, doc: &mut dyn Document) -> Option<String> {
        self.clamp(doc);
        let s = self.selected_text(doc)?;
        let (a, b) = self.selection();
        self.apply(doc, a, b, "", Group::None).then_some(s)
    }

    fn undo_step(&mut self, doc: &mut dyn Document, undo: bool) -> bool {
        self.discard_stale_history(doc);
        let Some(r) = (if undo {
            self.undo.pop()
        } else {
            self.redo.pop()
        }) else {
            return false;
        };
        let (cur, new, pos) = if undo {
            (&r.inserted, &r.removed, r.before)
        } else {
            (&r.removed, &r.inserted, r.after)
        };
        let end = end_of_insert(r.from, cur);
        let fits = end.line < doc.line_count()
            && doc.line(end.line).len() >= end.col
            && doc.text_range(r.from, end) == *cur;
        if !fits || !doc.replace(r.from, end, new) {
            self.clear_history();
            return false;
        }
        self.revision = Some(doc.revision());
        (self.cursor, self.anchor) = pos;
        self.group = None;
        self.goal = None;
        if undo {
            self.redo.push(r)
        } else {
            self.undo.push(r)
        }
        true
    }

    /// Undo the last edit; `false` if none or the document changed underneath.
    pub fn undo(&mut self, doc: &mut dyn Document) -> bool {
        self.undo_step(doc, true)
    }
    /// Redo the last undone edit.
    pub fn redo(&mut self, doc: &mut dyn Document) -> bool {
        self.undo_step(doc, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_edit::CharSegmenter;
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

    #[test]
    fn lines_replace_and_ranges() {
        let mut d = Lines::from_text("one\ntwo\nthree");
        assert_eq!(d.line_count(), 3);
        assert!(d.replace(Pos::new(0, 1), Pos::new(2, 2), "X\nY"));
        assert_eq!(d.text(), "oX\nYree");
        assert!(d.replace(Pos::new(1, 0), Pos::new(1, 0), "a\nb\nc\n"));
        assert_eq!(d.text(), "oX\na\nb\nc\nYree");
        assert_eq!(d.text_range(Pos::new(0, 1), Pos::new(2, 1)), "X\na\nb");
        assert!(d.replace(Pos::new(0, 0), Pos::new(4, 4), ""));
        assert_eq!((d.text(), d.line_count()), ("".to_string(), 1));
        assert_eq!(d.line(99), "");
        let mut ro = Lines::from_text("x").read_only(true);
        assert!(!ro.replace(Pos::default(), Pos::new(0, 1), "y"));
        ro.append("y\nz");
        assert_eq!(ro.text(), "xy\nz");
        assert_eq!(end_of_insert(Pos::new(3, 4), "ab"), Pos::new(3, 6));
        assert_eq!(end_of_insert(Pos::new(3, 4), "ab\ncde\nf"), Pos::new(5, 1));
    }

    #[test]
    fn capped_log_drops_oldest() {
        let mut log = Lines::new().with_max_lines(3);
        for i in 0..5 {
            log.push_line(&i.to_string());
        }
        // Lines: "3", "4", "" (the open line after the last break).
        assert_eq!((log.text(), log.dropped_lines()), ("3\n4\n".to_string(), 3));
        let mut ed = DocEdit::default();
        ed.set_cursor(&log, Pos::new(2, 0), false);
        ed.lines_dropped(1);
        assert_eq!(ed.cursor(), Pos::new(1, 0));
        ed.lines_dropped(5);
        assert_eq!(ed.cursor(), Pos::default());
    }

    #[test]
    fn undo_after_cut_does_not_edit_a_replacement_document() {
        let mut edit = DocEdit::default();
        let mut doc = Lines::from_text("original");
        edit.select_all(&doc);
        assert_eq!(edit.cut(&mut doc).as_deref(), Some("original"));
        doc = Lines::from_text("replacement");
        assert!(!edit.undo(&mut doc));
        assert_eq!(doc.text(), "replacement");
    }

    #[test]
    fn editing_across_lines_with_undo() {
        let mut d = Lines::from_text("fn main() {\n    body\n}");
        let mut e = DocEdit::default();
        e.set_cursor(&d, Pos::new(1, 8), false);
        e.insert(&mut d, "\n");
        e.insert(&mut d, "    x");
        assert_eq!(d.text(), "fn main() {\n    body\n    x\n}");
        // Backspace at column 0 joins lines.
        e.set_cursor(&d, Pos::new(2, 0), false);
        e.backspace(&mut d, false, &SEG);
        assert_eq!(
            (d.text_range(Pos::new(1, 0), Pos::new(1, 99)), e.cursor()),
            ("    body    x".into(), Pos::new(1, 8))
        );
        e.undo(&mut d);
        e.undo(&mut d);
        e.undo(&mut d);
        assert_eq!(d.text(), "fn main() {\n    body\n}");
        assert!(e.redo(&mut d));
        assert_eq!(d.line_count(), 4);
        // Multi-line selection, copy and cut.
        e.set_cursor(&d, Pos::new(0, 3), false);
        e.move_caret(&d, DocMotion::Down, SHIFT, &SEG);
        e.move_caret(&d, DocMotion::Down, SHIFT, &SEG);
        assert_eq!(
            e.selected_text(&d).as_deref(),
            Some("main() {\n    body\n   ")
        );
        let cut = e.cut(&mut d).unwrap();
        assert!(cut.starts_with("main"));
        assert_eq!(d.text(), "fn  x\n}");
        e.undo(&mut d);
        assert_eq!(d.line_count(), 4);
        // A foreign edit invalidates history without panicking.
        let mut other = Lines::from_text("z");
        assert!(!e.undo(&mut other) && !e.can_undo());
    }

    #[test]
    fn motions_wrap_lines_and_keep_goal_column() {
        let d = Lines::from_text("abcdef\n  xy\n\nlonger line");
        let mut e = DocEdit::default();
        e.set_cursor(&d, Pos::new(0, 5), false);
        e.move_caret(&d, DocMotion::Down, NO, &SEG);
        assert_eq!(e.cursor(), Pos::new(1, 4));
        e.move_caret(&d, DocMotion::Down, NO, &SEG);
        e.move_caret(&d, DocMotion::Down, NO, &SEG);
        assert_eq!(e.cursor(), Pos::new(3, 5));
        e.move_caret(&d, DocMotion::PageUp(10), NO, &SEG);
        assert_eq!(e.cursor(), Pos::default());
        e.move_caret(&d, DocMotion::PageDown(2), NO, &SEG);
        assert_eq!(e.cursor(), Pos::new(2, 0));
        e.move_caret(&d, DocMotion::Left, NO, &SEG);
        assert_eq!(e.cursor(), Pos::new(1, 4));
        e.move_caret(&d, DocMotion::Right, NO, &SEG);
        assert_eq!(e.cursor(), Pos::new(2, 0));
        e.set_cursor(&d, Pos::new(1, 4), false);
        e.move_caret(&d, DocMotion::Home, NO, &SEG);
        assert_eq!(e.cursor(), Pos::new(1, 2)); // smart home: indent first
        e.move_caret(&d, DocMotion::Home, NO, &SEG);
        assert_eq!(e.cursor(), Pos::new(1, 0));
        e.move_caret(
            &d,
            DocMotion::End,
            KeyMods {
                shift: false,
                word: true,
            },
            &SEG,
        );
        assert_eq!(e.cursor(), Pos::new(3, 11));
        e.select_all(&d);
        assert_eq!(e.selected_text(&d).unwrap(), d.text());
        e.set_cursor(&d, Pos::new(9, 99), false);
        assert_eq!(e.cursor(), Pos::new(3, 11));
    }

    #[test]
    fn million_line_document_edits_stay_local() {
        let mut d = Lines::new();
        for i in 0..1_000_000 {
            d.push_line(&alloc::format!("line {i}"));
        }
        assert_eq!(d.line_count(), 1_000_001);
        let mut e = DocEdit::default();
        e.set_cursor(&d, Pos::new(500_000, 4), false);
        e.insert(&mut d, "!");
        e.insert(&mut d, "\n");
        assert_eq!(
            (d.line(500_000), d.line(500_001)),
            ("line!".into(), " 500000".into())
        );
        e.move_caret(&d, DocMotion::EndOfDoc, NO, &SEG);
        assert_eq!(e.cursor(), Pos::new(1_000_001, 0));
        e.undo(&mut d);
        e.undo(&mut d);
        assert_eq!(d.line(500_000), "line 500000");
    }
}
