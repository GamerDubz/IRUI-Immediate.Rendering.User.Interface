//! Parley text layout backend (feature `parley-text`): Fontique font
//! discovery/fallback + HarfRust shaping via parley's `LayoutContext`.
//! Measurement (incl. wrapped via `break_all_lines`) — glyph rasterization
//! still goes through the bitmap atlas or cosmic-text/swash (`glyph()`
//! returns `None`), so pair with `shaped-text` when rendered glyphs must
//! match shaped advances exactly.

use irui_core::core::{Size, TextSystem};
use parley::{FontContext, LayoutContext, StyleProperty};
use std::sync::Mutex;

/// Text system backed by Parley (Fontique fonts, HarfRust shaping, Skrifa outlines).
pub struct ParleyTextSystem {
    inner: Mutex<(FontContext, LayoutContext<u32>)>,
}

impl ParleyTextSystem {
    /// Loads the system font collection. Slow; create once and share.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new((FontContext::new(), LayoutContext::<u32>::new())),
        }
    }
    fn layout_size(&self, text: &str, font_size: f32, max_w: Option<f32>) -> Size {
        let mut inner = self.inner.lock().expect("parley lock poisoned");
        let (fcx, lcx) = &mut *inner;
        let mut b = lcx.ranged_builder(fcx, text, 1.0, false);
        b.push_default(StyleProperty::FontSize(font_size));
        let mut layout = b.build(text);
        layout.break_all_lines(max_w);
        Size::new(layout.width(), layout.height())
    }
}

impl Default for ParleyTextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSystem for ParleyTextSystem {
    fn measure(&self, text: &str, font_size: f32) -> Size {
        if text.is_empty() {
            return Size::new(0.0, font_size * 1.25);
        }
        self.layout_size(text, font_size, None)
    }
    fn measure_wrapped(&self, text: &str, font_size: f32, max_w: f32) -> Size {
        if max_w <= 0.0 {
            return self.measure(text, font_size);
        }
        self.layout_size(text, font_size, Some(max_w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parley_measures_proportionally() {
        let sys = ParleyTextSystem::new();
        let (wide, narrow) = (sys.measure("WWWW", 16.0), sys.measure("iiii", 16.0));
        assert!(wide.w > narrow.w * 1.8 && wide.h >= 16.0);
        let text = "alpha beta gamma delta";
        let wrapped = sys.measure_wrapped(text, 16.0, 60.0);
        // A word wider than the wrap width can't be broken, so the limit is
        // the wider of the two. Which one wins depends on the system font.
        let widest_word = text
            .split(' ')
            .map(|w| sys.measure(w, 16.0).w)
            .fold(0.0, f32::max);
        assert!(
            wrapped.w <= 60.5f32.max(widest_word + 0.5),
            "{wrapped:?} widest word {widest_word}"
        );
        assert!(
            wrapped.h > 20.0,
            "text should wrap onto several lines: {wrapped:?}"
        );
    }
}
