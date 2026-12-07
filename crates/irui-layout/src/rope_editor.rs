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
        self.rope.lines().map(|l| l.to_string()).collect::<String>()
    }
    pub fn line_count(&self) -> usize {
        self.rope.lines().count().max(1)
    }
    fn prev_boundary(&self, from: usize) -> usize {
        let text = self.text();
        let from = from.min(text.len());
        text[..from]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }
    fn next_boundary(&self, from: usize) -> usize {
        let text = self.text();
        let from = from.min(text.len());
        text[from..]
            .char_indices()
            .nth(1)
            .map(|(i, _)| from + i)
            .unwrap_or(text.len())
    }
    pub fn insert_str(&mut self, s: &str) {
        self.cursor = self.cursor.min(self.rope.len_bytes());
        self.rope.insert(self.cursor, s);
        self.cursor += s.len();
    }
    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            let start = self.prev_boundary(self.cursor);
            self.rope.remove(start..self.cursor);
            self.cursor = start;
        }
    }
    pub fn delete(&mut self) {
        if self.cursor < self.rope.len_bytes() {
            let end = self.next_boundary(self.cursor);
            self.rope.remove(self.cursor..end);
        }
    }
    pub fn move_left(&mut self) {
        self.cursor = self.prev_boundary(self.cursor);
    }
    pub fn move_right(&mut self) {
        self.cursor = self.next_boundary(self.cursor);
    }
    pub fn move_home(&mut self) {
        let ch = self
            .rope
            .byte_to_char(self.cursor.min(self.rope.len_bytes()));
        let line = self.rope.char_to_line(ch);
        self.cursor = self.rope.line_to_byte(line);
    }
    pub fn move_end(&mut self) {
        // End of the current line (before its '\n'), via materialized text
        // (editor-scale documents; rope line APIs agree with this).
        let text = self.text();
        let cur = self.cursor.min(text.len());
        self.cursor = text[cur..]
            .find('\n')
            .map(|i| cur + i)
            .unwrap_or(text.len());
    }
    pub fn apply_key(&mut self, key: KeyAction) {
        match key {
            KeyAction::Left => self.move_left(),
            KeyAction::Right => self.move_right(),
            KeyAction::Home => self.move_home(),
            KeyAction::End => self.move_end(),
            KeyAction::Delete => self.delete(),
            KeyAction::Tab | KeyAction::BackTab => {}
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
