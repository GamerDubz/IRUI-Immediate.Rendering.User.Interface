//! Real text shaping backend (feature `shaped-text`): cosmic-text for
//! measurement (HarfBuzz-class shaping with system-font fallback) and swash
//! for glyph rasterization. Install with `App::set_text_system(Rc::new(
//! CosmicTextSystem::new()))`; the CPU renderer and the wgpu glyph atlas then
//! draw real glyphs instead of the built-in 5×7 bitmap font.
//!
//! `FontSystem::new()` scans system fonts (up to ~1s) — create once, share.

use crate::core::{GlyphImage, OutlineCmd, Size, TextSystem};
use cosmic_text::{Attrs, Buffer, CacheKey, FontSystem, Metrics, Shaping, SwashCache, Wrap};
use std::sync::Mutex;

struct Inner {
    fs: FontSystem,
    cache: SwashCache,
}

pub struct CosmicTextSystem {
    inner: Mutex<Inner>,
}

impl CosmicTextSystem {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                fs: FontSystem::new(),
                cache: SwashCache::new(),
            }),
        }
    }

    fn shape(inner: &mut Inner, text: &str, font_size: f32) -> Buffer {
        Self::shape_wrap(inner, text, font_size, Wrap::None, 1_000_000.0)
    }

    fn shape_wrap(inner: &mut Inner, text: &str, font_size: f32, wrap: Wrap, width: f32) -> Buffer {
        let line_h = font_size * 1.25;
        let mut buf = Buffer::new(&mut inner.fs, Metrics::new(font_size, line_h));
        buf.set_wrap(wrap);
        buf.set_size(Some(width), Some(1_000_000.0));
        buf.set_text(text, &Attrs::new(), Shaping::Advanced, None);
        buf.shape_until_scroll(&mut inner.fs, false);
        buf
    }
}

impl Default for CosmicTextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl CosmicTextSystem {
    /// Vector outline of one glyph at `px` size: `(advance, commands)` in
    /// pixel space relative to the glyph origin (pen position), y down from
    /// the baseline (font-space y is negated, so ascenders are negative).
    /// Callers translate by `(x, baseline)`.
    fn outline_for(&self, ch: char, px: f32) -> Option<(f32, Vec<OutlineCmd>)> {
        let mut inner = self.inner.lock().expect("cosmic-text lock poisoned");
        let mut tmp = [0u8; 4];
        let s = ch.encode_utf8(&mut tmp);
        let buf = Self::shape(&mut inner, s, px);
        let run = buf.layout_runs().next()?;
        let g = run.glyphs.first()?;
        let (key, _, _) = CacheKey::new(
            g.font_id,
            g.glyph_id,
            px,
            (0.0, 0.0),
            g.font_weight,
            g.cache_key_flags,
        );
        use cosmic_text::Command;
        let Inner { fs, cache } = &mut *inner;
        let cmds = cache.get_outline_commands(fs, key)?.to_owned();
        let out = cmds
            .iter()
            .map(|c| match c {
                Command::MoveTo(p) => OutlineCmd::MoveTo(p.x, -p.y),
                Command::LineTo(p) => OutlineCmd::LineTo(p.x, -p.y),
                Command::QuadTo(c, p) => OutlineCmd::QuadTo(c.x, -c.y, p.x, -p.y),
                Command::CurveTo(c1, c2, p) => {
                    OutlineCmd::CubicTo(c1.x, -c1.y, c2.x, -c2.y, p.x, -p.y)
                }
                Command::Close => OutlineCmd::Close,
            })
            .collect();
        Some((g.w, out))
    }
}

impl TextSystem for CosmicTextSystem {
    fn glyph_outline(&self, ch: char, px: f32) -> Option<(f32, Vec<OutlineCmd>)> {
        self.outline_for(ch, px)
    }

    fn measure(&self, text: &str, font_size: f32) -> Size {
        if text.is_empty() {
            return Size::new(0.0, font_size * 1.25);
        }
        let mut inner = self.inner.lock().expect("cosmic-text lock poisoned");
        let buf = Self::shape(&mut inner, text, font_size);
        let mut w = 0.0f32;
        let mut lines = 0usize;
        for run in buf.layout_runs() {
            w = w.max(run.line_w);
            lines += 1;
        }
        Size::new(w, font_size * 1.25 * lines.max(1) as f32)
    }

    fn measure_wrapped(&self, text: &str, font_size: f32, max_w: f32) -> Size {
        if max_w <= 0.0 {
            return self.measure(text, font_size);
        }
        let mut inner = self.inner.lock().expect("cosmic-text lock poisoned");
        let buf = Self::shape_wrap(&mut inner, text, font_size, Wrap::Word, max_w);
        let mut w = 0.0f32;
        let mut lines = 0usize;
        for run in buf.layout_runs() {
            w = w.max(run.line_w);
            lines += 1;
        }
        Size::new(w.min(max_w), font_size * 1.25 * lines.max(1) as f32)
    }

    fn glyph(&self, ch: char, px: f32) -> Option<GlyphImage> {
        let mut inner = self.inner.lock().expect("cosmic-text lock poisoned");
        let mut tmp = [0u8; 4];
        let s = ch.encode_utf8(&mut tmp);
        let buf = Self::shape(&mut inner, s, px);
        let run = buf.layout_runs().next()?;
        let g = run.glyphs.first()?;
        let (key, _, _) = CacheKey::new(
            g.font_id,
            g.glyph_id,
            px,
            (0.0, 0.0),
            g.font_weight,
            g.cache_key_flags,
        );
        let Inner { fs, cache } = &mut *inner;
        let img = cache.get_image(fs, key).as_ref()?.clone();
        let (w, h) = (img.placement.width, img.placement.height);
        // Mask content is 1 byte/pixel coverage. Colour glyphs (emoji,
        // CBDT/COLR bitmaps) arrive as RGBA: synthesize coverage from the
        // max channel so they render (tinted) instead of falling back.
        let alpha = if img.data.len() == (w * h) as usize {
            img.data
        } else if img.data.len() == (w * h * 4) as usize {
            img.data
                .chunks(4)
                .map(|px| px[0].max(px[1]).max(px[2]))
                .collect()
        } else {
            return None;
        };
        Some(GlyphImage {
            width: w,
            height: h,
            left: img.placement.left,
            top: img.placement.top,
            advance: g.w,
            alpha,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosmic_measures_and_rasterizes() {
        let sys = CosmicTextSystem::new();
        let size = sys.measure("Hello, Fusion!", 16.0);
        assert!(size.w > 40.0, "shaped width should be real, got {}", size.w);
        assert!(size.h >= 20.0);
        // Proportional font: "iiii" is much narrower than "WWWW" at same size —
        // the bitmap model's monospace advance cannot express this.
        let narrow = sys.measure("iiii", 16.0).w;
        let wide = sys.measure("WWWW", 16.0).w;
        assert!(wide > narrow * 2.0, "iiii={narrow} WWWW={wide}");
        let g = sys.glyph('A', 32.0).expect("glyph A rasterizes");
        assert!(g.width > 0 && g.height > 0 && g.advance > 0.0);
        assert_eq!(g.alpha.len(), (g.width * g.height) as usize);
        assert!(g.alpha.iter().any(|&a| a > 128), "glyph has solid coverage");
        assert!(sys
            .glyph(' ', 16.0)
            .is_none_or(|g| g.alpha.iter().all(|&a| a == 0)));
        let (adv, cmds) = sys.glyph_outline('A', 32.0).expect("glyph A outline");
        assert!(adv > 0.0);
        assert!(cmds.iter().any(|c| matches!(c, OutlineCmd::Close)));
        assert!(cmds.iter().any(|c| matches!(c, OutlineCmd::MoveTo(..))));
        for c in &cmds {
            let ys: &[f32] = match c {
                OutlineCmd::MoveTo(_, y) | OutlineCmd::LineTo(_, y) => &[*y],
                OutlineCmd::QuadTo(_, y1, _, y2) => &[*y1, *y2],
                OutlineCmd::CubicTo(_, y1, _, y2, _, y3) => &[*y1, *y2, *y3],
                OutlineCmd::Close => &[],
            };
            assert!(
                ys.iter().all(|y| y.abs() <= 64.0),
                "outline y in px range: {c:?}"
            );
        }
    }
}
