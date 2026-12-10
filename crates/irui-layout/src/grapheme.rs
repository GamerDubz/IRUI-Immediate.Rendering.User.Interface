//! Grapheme-aware cursor movement (feature `grapheme`): Left/Right/
//! Backspace/Delete step by grapheme cluster (UAX #29 extended grapheme
//! clusters via `unicode-segmentation`) instead of by char, for BOTH
//! editors. Segmentation lives here in Layer 3 — `irui-core` stays
//! dependency-free; frontends opt in via their `grapheme` feature.

use core::ops::Range;
use irui_core::core::TextEditor;
use unicode_segmentation::UnicodeSegmentation;

/// Byte index of the grapheme boundary strictly before `byte`
/// (0 when `byte` is at or before the first boundary).
pub fn prev_grapheme_boundary(text: &str, byte: usize) -> usize {
    let byte = text.floor_char_boundary(byte);
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .take_while(|&i| i < byte)
        .last()
        .unwrap_or(0)
}

/// Byte index of the grapheme boundary strictly after `byte`
/// (`text.len()` when already at the last boundary).
pub fn next_grapheme_boundary(text: &str, byte: usize) -> usize {
    let byte = text.floor_char_boundary(byte);
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .find(|&i| i > byte)
        .unwrap_or(text.len())
}

fn removal_range(text: &str, cursor: usize, backspace: bool) -> Range<usize> {
    let c = text.floor_char_boundary(cursor);
    text.grapheme_indices(true)
        .map(|(s, g)| s..s + g.len())
        .find(|r| {
            if backspace {
                r.start < c && c <= r.end
            } else {
                r.contains(&c)
            }
        })
        .unwrap_or(c..c)
}

/// Grapheme-stepping edits for both editor buffers.
pub trait GraphemeEdit {
    /// Moves the cursor back one grapheme cluster.
    fn move_left_grapheme(&mut self);
    /// Moves the cursor forward one grapheme cluster.
    fn move_right_grapheme(&mut self);
    /// Deletes the grapheme cluster before the cursor.
    fn backspace_grapheme(&mut self);
    /// Deletes the grapheme cluster after the cursor.
    fn delete_grapheme(&mut self);
}

impl GraphemeEdit for TextEditor {
    fn move_left_grapheme(&mut self) {
        self.cursor = prev_grapheme_boundary(&self.text, self.cursor);
    }
    fn move_right_grapheme(&mut self) {
        self.cursor = next_grapheme_boundary(&self.text, self.cursor);
    }
    fn backspace_grapheme(&mut self) {
        let r = removal_range(&self.text, self.cursor, true);
        self.cursor = r.start;
        self.text.drain(r);
    }
    fn delete_grapheme(&mut self) {
        let r = removal_range(&self.text, self.cursor, false);
        self.cursor = r.start;
        self.text.drain(r);
    }
}

#[cfg(feature = "rope")]
impl GraphemeEdit for crate::rope_editor::RopeEditor {
    fn move_left_grapheme(&mut self) {
        let (base, win) = self.local_window();
        let rel = self.cursor.saturating_sub(base).min(win.len());
        self.cursor = base + prev_grapheme_boundary(&win, rel);
    }
    fn move_right_grapheme(&mut self) {
        let (base, win) = self.local_window();
        let rel = self.cursor.saturating_sub(base).min(win.len());
        self.cursor = base + next_grapheme_boundary(&win, rel);
    }
    fn backspace_grapheme(&mut self) {
        let (base, win) = self.local_window();
        let rel = self.cursor.saturating_sub(base).min(win.len());
        let r = removal_range(&win, rel, true);
        self.remove_bytes((base + r.start)..(base + r.end));
    }
    fn delete_grapheme(&mut self) {
        let (base, win) = self.local_window();
        let rel = self.cursor.saturating_sub(base).min(win.len());
        let r = removal_range(&win, rel, false);
        self.remove_bytes((base + r.start)..(base + r.end));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str =
        "ae\u{301}\u{1f1fa}\u{1f1f8}\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\r\nb";

    #[test]
    fn grapheme_boundaries_and_editing() {
        for edit in [TextEditor::backspace_grapheme, TextEditor::delete_grapheme] {
            let mut ed = TextEditor::new("ae\u{301}b".into());
            ed.cursor = 2;
            edit(&mut ed);
            assert_eq!((ed.text.as_str(), ed.cursor), ("ab", 1));
        }
        assert_eq!(
            (
                SAMPLE.graphemes(true).count(),
                prev_grapheme_boundary(SAMPLE, SAMPLE.len())
            ),
            (6, SAMPLE.len() - 1)
        );
        let mut ed = TextEditor::new(SAMPLE.into());
        ed.backspace_grapheme();
        assert!(ed.text.ends_with("\r\n"));
        ed.backspace_grapheme();
        assert!(!ed.text.contains('\r'));

        let mut ed = TextEditor::new("ae\u{301}".into());
        ed.move_left_grapheme();
        assert_eq!(ed.cursor, 1);
        ed.backspace_grapheme();
        assert_eq!(ed.text, "e\u{301}");

        let mut ed = TextEditor::new(SAMPLE.into());
        ed.cursor = 0;
        let mut steps = 0;
        while ed.cursor < ed.text.len() {
            let b = ed.cursor;
            ed.move_right_grapheme();
            assert!(ed.cursor > b);
            steps += 1;
        }
        assert_eq!(steps, 6);
        ed.delete_grapheme();
        ed.cursor = 0;
        ed.delete_grapheme();
        assert!(ed.text.starts_with('e') && ed.cursor == 0);

        #[cfg(feature = "rope")]
        {
            use crate::rope_editor::RopeEditor;
            for edit in [RopeEditor::backspace_grapheme, RopeEditor::delete_grapheme] {
                let mut ed = RopeEditor::new("ae\u{301}b".into());
                ed.cursor = 2;
                edit(&mut ed);
                assert_eq!((ed.text(), ed.cursor), ("ab".into(), 1));
            }
            let mut ed = RopeEditor::new(SAMPLE.into());
            ed.backspace_grapheme();
            assert!(ed.text().ends_with("\r\n"));
            ed.backspace_grapheme();
            assert!(!ed.text().contains('\r'));
            ed.cursor = SAMPLE.len();
            ed.move_left_grapheme();
            let mut t = RopeEditor::new("ae\u{301}".into());
            t.move_left_grapheme();
            assert_eq!((t.cursor, t.text().as_str()), (1, "ae\u{301}"));
        }
    }
}
