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
    let byte = text.floor_char_boundary(byte.min(text.len()));
    let mut prev = 0;
    for (i, _) in text.grapheme_indices(true) {
        if i >= byte {
            break;
        }
        prev = i;
    }
    prev
}

/// Byte index of the grapheme boundary strictly after `byte`
/// (`text.len()` when already at the last boundary).
pub fn next_grapheme_boundary(text: &str, byte: usize) -> usize {
    let byte = text.floor_char_boundary(byte.min(text.len()));
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .find(|&i| i > byte)
        .unwrap_or(text.len())
}

fn removal_range(text: &str, cursor: usize, backspace: bool) -> Range<usize> {
    let cursor = text.floor_char_boundary(cursor);
    text.grapheme_indices(true)
        .map(|(start, cluster)| start..start + cluster.len())
        .find(|range| {
            if backspace {
                range.start < cursor && cursor <= range.end
            } else {
                range.contains(&cursor)
            }
        })
        .unwrap_or(cursor..cursor)
}

/// Grapheme-stepping edits for both editor buffers.
pub trait GraphemeEdit {
    fn move_left_grapheme(&mut self);
    fn move_right_grapheme(&mut self);
    fn backspace_grapheme(&mut self);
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
        let range = removal_range(&self.text, self.cursor, true);
        self.cursor = range.start;
        self.text.drain(range);
    }
    fn delete_grapheme(&mut self) {
        let range = removal_range(&self.text, self.cursor, false);
        self.cursor = range.start;
        self.text.drain(range);
    }
}

#[cfg(feature = "rope")]
impl GraphemeEdit for crate::rope_editor::RopeEditor {
    fn move_left_grapheme(&mut self) {
        self.cursor = prev_grapheme_boundary(&self.text(), self.cursor);
    }
    fn move_right_grapheme(&mut self) {
        self.cursor = next_grapheme_boundary(&self.text(), self.cursor);
    }
    fn backspace_grapheme(&mut self) {
        self.remove_bytes(removal_range(&self.text(), self.cursor, true));
    }
    fn delete_grapheme(&mut self) {
        self.remove_bytes(removal_range(&self.text(), self.cursor, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_the_whole_cluster_when_the_cursor_is_inside_it() {
        for edit in [TextEditor::backspace_grapheme, TextEditor::delete_grapheme] {
            let mut editor = TextEditor::new("ae\u{301}b".into());
            editor.cursor = 2;
            edit(&mut editor);
            assert_eq!((editor.text.as_str(), editor.cursor), ("ab", 1));
        }
    }

    #[cfg(feature = "rope")]
    #[test]
    fn rope_removes_the_whole_cluster_when_the_cursor_is_inside_it() {
        use crate::rope_editor::RopeEditor;

        for edit in [RopeEditor::backspace_grapheme, RopeEditor::delete_grapheme] {
            let mut editor = RopeEditor::new("ae\u{301}b".into());
            editor.cursor = 2;
            edit(&mut editor);
            assert_eq!((editor.text(), editor.cursor), ("ab".into(), 1));
        }
    }

    // "a" + decomposed é (e + combining acute) + flag (regional-indicator
    // pair) + ZWJ family + CRLF + "b": 6 graphemes, 10 chars.
    const SAMPLE: &str =
        "ae\u{301}\u{1f1fa}\u{1f1f8}\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\r\nb";

    #[test]
    fn boundaries_skip_combining_flags_zwj_and_crlf() {
        let graphemes: Vec<&str> = SAMPLE.graphemes(true).collect();
        assert_eq!(graphemes.len(), 6, "{graphemes:?}");
        assert_eq!(
            prev_grapheme_boundary(SAMPLE, SAMPLE.len()),
            SAMPLE.len() - 1
        );
        // Backspace from the end removes "b", then CRLF as one cluster.
        let mut ed = TextEditor::new(SAMPLE.into());
        ed.backspace_grapheme();
        assert!(ed.text.ends_with("\r\n"));
        ed.backspace_grapheme();
        assert!(
            !ed.text.contains('\r'),
            "CRLF removed as one grapheme: {:?}",
            ed.text
        );
        // One move_left from the end of "ae\u{301}": whole é cluster.
        let mut ed = TextEditor::new("ae\u{301}".into());
        ed.move_left_grapheme();
        assert_eq!(ed.cursor, "a".len());
        ed.backspace_grapheme();
        assert_eq!(
            ed.text, "e\u{301}",
            "backspace removed only the 'a' before the cursor"
        );
    }

    #[test]
    fn movement_and_delete_step_by_cluster() {
        let mut ed = TextEditor::new(SAMPLE.into());
        ed.cursor = 0;
        let mut steps = 0;
        while ed.cursor < ed.text.len() {
            let before = ed.cursor;
            ed.move_right_grapheme();
            assert!(ed.cursor > before, "must progress");
            steps += 1;
        }
        assert_eq!(steps, 6);
        ed.delete_grapheme(); // at end: no-op
        ed.cursor = 0;
        ed.delete_grapheme(); // removes "a"
        assert!(ed.text.starts_with('e'));
        assert_eq!(ed.cursor, 0);
    }

    #[cfg(feature = "rope")]
    #[test]
    fn rope_editor_steps_by_grapheme_too() {
        use crate::rope_editor::RopeEditor;
        let mut ed = RopeEditor::new(SAMPLE.into());
        ed.backspace_grapheme();
        assert!(ed.text().ends_with("\r\n"));
        ed.backspace_grapheme();
        assert!(!ed.text().contains('\r'));
        ed.cursor = SAMPLE.len();
        // cursor beyond new text end clamps through boundary helpers.
        ed.move_left_grapheme();
        let mut text = RopeEditor::new("ae\u{301}".into());
        text.move_left_grapheme();
        assert_eq!(text.cursor, "a".len());
        assert_eq!(text.text(), "ae\u{301}");
    }
}
