//! Parley text layout backend (feature `parley-text`): Fontique font
//! discovery/fallback + HarfRust shaping via parley's `LayoutContext`.
//! Measurement (incl. wrapped via `break_all_lines`) — glyph rasterization
//! still goes through the bitmap atlas or cosmic-text/swash (`glyph()`
//! returns `None`), so pair with `shaped-text` when rendered glyphs must
//! match shaped advances exactly.

use irui_core::core::{Size, TextSystem};
use parley::{FontContext, LayoutContext, StyleProperty};
use std::sync::Mutex;

pub struct ParleyTextSystem {
    inner: Mutex<(FontContext, LayoutContext<u32>)>,
}

impl ParleyTextSystem {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new((FontContext::new(), LayoutContext::<u32>::new())),
        }
    }

    fn layout_size(
        inner: &mut (FontContext, LayoutContext<u32>),
        text: &str,
        font_size: f32,
        max_w: Option<f32>,
    ) -> Size {
        let (fcx, lcx) = inner;
        let mut builder = lcx.ranged_builder(fcx, text, 1.0, false);
        builder.push_default(StyleProperty::FontSize(font_size));
        let mut layout = builder.build(text);
        // Parley finalizes line widths/heights only when lines are broken.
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
        let mut inner = self.inner.lock().expect("parley lock poisoned");
        Self::layout_size(&mut inner, text, font_size, None)
    }

    fn measure_wrapped(&self, text: &str, font_size: f32, max_w: f32) -> Size {
        if max_w <= 0.0 {
            return self.measure(text, font_size);
        }
        let mut inner = self.inner.lock().expect("parley lock poisoned");
        Self::layout_size(&mut inner, text, font_size, Some(max_w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parley_measures_proportionally() {
        let sys = ParleyTextSystem::new();
        let wide = sys.measure("WWWW", 16.0);
        let narrow = sys.measure("iiii", 16.0);
        assert!(wide.w > narrow.w * 1.8, "WWWW={} iiii={}", wide.w, narrow.w);
        assert!(wide.h >= 16.0);
        let wrapped = sys.measure_wrapped("alpha beta gamma delta", 16.0, 60.0);
        assert!(
            wrapped.w <= 60.5 && wrapped.h > 20.0,
            "wrapped: {wrapped:?}"
        );
    }
}
