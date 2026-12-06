//! OS clipboard via arboard (feature `clipboard`).

use crate::core::Clipboard;

pub struct ArboardClipboard {
    inner: arboard::Clipboard,
}

impl ArboardClipboard {
    pub fn new() -> Option<Self> {
        arboard::Clipboard::new().ok().map(|inner| Self { inner })
    }
}

impl Clipboard for ArboardClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.inner.get_text().ok()
    }
    fn set_text(&mut self, text: &str) -> bool {
        self.inner.set_text(text.to_owned()).is_ok()
    }
}
