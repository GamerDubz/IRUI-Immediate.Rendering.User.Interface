//! Rope-backed multi-line editor buffer (feature `rope`, ropey):
//! same cursor/editing semantics as `TextEditor` (String-backed) but O(log n)
//! edits on large documents. Convert with `to_string` via `text()`.

use irui_core::core::KeyAction;
use ropey::Rope;

#[derive(Debug, Clone)]
pub struct RopeEditor {
    rope: Rope,
    pub cursor: usize, // byte offset, always on a char boundary
}

impl RopeEditor {
    pub fn new(text: String) -> Self {
        let cursor = text.len();
        Self {
            rope: Rope::from_str(&text),
            cursor,
        }
    }
    pub fn text(&self) -> String {
        String::from(&self.rope)
    }
    pub fn line_count(&self) -> usize {
        self.rope.lines().count().max(1)
    }
    fn cursor_char(&self) -> usize {
        self.rope
            .byte_to_char(self.cursor.min(self.rope.len_bytes()))
    }
    pub fn insert_str(&mut self, s: &str) {
        let index = self.cursor_char();
        self.cursor = self.rope.char_to_byte(index) + s.len();
        self.rope.insert(index, s);
    }
    pub fn backspace(&mut self) {
        let index = self.cursor_char();
        let previous = index.saturating_sub(1);
        self.rope.remove(previous..index);
        self.cursor = self.rope.char_to_byte(previous);
    }
    pub fn delete(&mut self) {
        let index = self.cursor_char();
        self.cursor = self.rope.char_to_byte(index);
        if index < self.rope.len_chars() {
            self.rope.remove(index..index + 1);
        }
    }
    #[cfg(feature = "grapheme")]
    pub(crate) fn remove_bytes(&mut self, range: core::ops::Range<usize>) {
        let start = self.rope.byte_to_char(range.start);
        let end = self.rope.byte_to_char(range.end);
        self.rope.remove(start..end);
        self.cursor = range.start;
    }
    pub fn move_left(&mut self) {
        self.cursor = self.rope.char_to_byte(self.cursor_char().saturating_sub(1));
    }
    pub fn move_right(&mut self) {
        self.cursor = self
            .rope
            .char_to_byte((self.cursor_char() + 1).min(self.rope.len_chars()));
    }
    pub fn move_home(&mut self) {
        let ch = self
            .rope
            .byte_to_char(self.cursor.min(self.rope.len_bytes()));
        let line = self.rope.char_to_line(ch);
        self.cursor = self.rope.line_to_byte(line);
    }
    pub fn move_end(&mut self) {
        let len = self.rope.len_bytes();
        let start = self.cursor.min(len);
        // Starting inside a UTF-8 scalar cannot skip a newline: LF is ASCII.
        self.cursor = self
            .rope
            .bytes_at(start)
            .position(|b| b == b'\n')
            .map_or(len, |offset| start + offset);
    }
    pub fn apply_key(&mut self, key: KeyAction) {
        match key {
            KeyAction::Left => self.move_left(),
            KeyAction::Right => self.move_right(),
            KeyAction::Home => self.move_home(),
            KeyAction::End => self.move_end(),
            KeyAction::Delete => self.delete(),
            KeyAction::Tab
            | KeyAction::BackTab
            | KeyAction::Enter
            | KeyAction::Space
            | KeyAction::PageUp
            | KeyAction::PageDown => {}
        }
    }
}

impl Default for RopeEditor {
    fn default() -> Self {
        Self::new(String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_multibyte_text_at_byte_cursors() {
        let mut ed = RopeEditor::new("é界".into());
        ed.insert_str("!");
        ed.cursor = 3;
        ed.delete();
        assert_eq!((ed.text(), ed.cursor), ("é!".into(), 2));
        ed.backspace();
        assert_eq!((ed.text(), ed.cursor), ("!".into(), 0));
    }

    #[test]
    fn move_end_matches_the_original_search_at_every_byte() {
        for text in [
            String::new(),
            "aé界\r\nline\u{2028}after separator\nlast".to_owned(),
            format!("{}\nend\n", "é界".repeat(480)),
        ] {
            let mut editor = RopeEditor::new(text.clone());
            assert_eq!(editor.text(), text);
            for cursor in 0..=text.len() + 2 {
                editor.cursor = cursor;
                editor.move_end();
                let cur = text.floor_char_boundary(cursor);
                assert_eq!(
                    editor.cursor,
                    text[cur..].find('\n').map_or(text.len(), |i| cur + i)
                );
            }
        }
    }

    #[test]
    fn rope_editor_edits_like_text_editor() {
        let mut ed = RopeEditor::new("hello\nworld".into());
        assert_eq!(ed.line_count(), 2);
        ed.move_home();
        assert_eq!(ed.cursor, 6, "home = start of line 2 (byte 6)");
        ed.insert_str("brave ");
        assert_eq!(ed.text(), "hello\nbrave world");
        ed.backspace();
        assert_eq!(ed.text(), "hello\nbraveworld");
        ed.move_end();
        assert_eq!(ed.cursor, ed.rope.len_bytes());
        ed.delete(); // at end: no-op
        assert_eq!(ed.line_count(), 2);
    }
}
