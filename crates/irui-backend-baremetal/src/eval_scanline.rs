//! P3.3 scanline-painting evaluation prototypes: the same sample string
//! painted into an ARGB framebuffer by (a) the core 5×7 bitmap painter,
//! (b) embedded-graphics `FONT_6X10` (feature `embedded-graphics`), and
//! (c) fontdue rasterization of a TTF (feature `fontdue`). Metrics are
//! static font bytes, pixel writes, and wall time; findings are recorded
//! in PLAN.md P3.3. Nothing here is on a default build path.

use irui_core::core::{Color, Interner, Point, Rect};
use irui_core::render::{CpuRenderer, DisplayItem, TextItem};
use irui_core::tree::Damage;

/// Static bytes of the core FONT5X7 table: 95 glyphs × 7 rows × 1 byte.
pub const CORE_FONT_BYTES: usize = 95 * 7;

/// Paint `text` at the origin with the core bitmap painter; returns the
/// renderer's counted pixel writes (scaled fills count their area).
pub fn paint_core_bitmap(
    fb: &mut [u32],
    w: u32,
    h: u32,
    text: &str,
    interner: &mut Interner,
) -> u64 {
    let id = interner.get_or_intern(text);
    let items = [DisplayItem::Text(TextItem {
        origin: Point::new(0.0, 0.0),
        text: id,
        size: 14.0,
        color: Color::WHITE,
    })];
    let mut damage = Damage::default();
    damage.add(Rect::new(0.0, 0.0, w as f32, h as f32));
    let mut renderer = CpuRenderer::from_pixels(w, h, Color::BLACK, fb).expect("fb size");
    renderer.render(&items, interner, &damage);
    renderer.pixels_written
}

#[cfg(feature = "embedded-graphics")]
pub mod embedded_graphics_eval {
    use core::convert::Infallible;
    use embedded_graphics::mono_font::{ascii::FONT_6X10, MonoTextStyle};
    use embedded_graphics::pixelcolor::Rgb888;
    use embedded_graphics::prelude::*;
    use embedded_graphics::text::Text;

    /// ARGB framebuffer counting every pixel write.
    pub struct CountingSurface<'a> {
        pub fb: &'a mut [u32],
        pub width: u32,
        pub height: u32,
        pub writes: u64,
    }

    impl DrawTarget for CountingSurface<'_> {
        type Color = Rgb888;
        type Error = Infallible;

        fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
        where
            I: IntoIterator<Item = Pixel<Self::Color>>,
        {
            for Pixel(Point { x, y }, color) in pixels {
                if x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height {
                    let idx = (y as u32 * self.width + x as u32) as usize;
                    self.fb[idx] = 0xff00_0000
                        | ((u32::from(color.r())) << 16)
                        | ((u32::from(color.g())) << 8)
                        | u32::from(color.b());
                    self.writes += 1;
                }
            }
            Ok(())
        }
    }

    impl OriginDimensions for CountingSurface<'_> {
        fn size(&self) -> Size {
            Size::new(self.width, self.height)
        }
    }

    /// Packed bitmap bytes of FONT_6X10 (1 bit per pixel).
    pub fn font_bytes() -> usize {
        let size = FONT_6X10.image.size();
        ((size.width * size.height) as usize).div_ceil(8)
    }

    /// Paint `text` white at (0, 10); returns counted pixel writes.
    pub fn paint(fb: &mut [u32], w: u32, h: u32, text: &str) -> u64 {
        let mut surface = CountingSurface {
            fb,
            width: w,
            height: h,
            writes: 0,
        };
        let style = MonoTextStyle::new(&FONT_6X10, Rgb888::WHITE);
        Text::new(text, Point::new(0, 10), style)
            .draw(&mut surface)
            .expect("infallible draw");
        surface.writes
    }
}

#[cfg(feature = "fontdue")]
pub mod fontdue_eval {
    use fontdue::{Font, FontSettings};

    /// Paint `text` white with coverage blending at baseline y=10;
    /// returns (nonzero-coverage writes, summed glyph raster bytes).
    pub fn paint(
        fb: &mut [u32],
        w: u32,
        h: u32,
        text: &str,
        font_bytes: &[u8],
        px: f32,
    ) -> (u64, usize) {
        let font = Font::from_bytes(font_bytes, FontSettings::default()).expect("parse TTF");
        let mut writes = 0u64;
        let mut glyph_bytes = 0usize;
        let mut x = 0.0f32;
        for ch in text.chars() {
            let (metrics, coverage) = font.rasterize(ch, px);
            glyph_bytes += metrics.width * metrics.height;
            if metrics.width > 0 {
                for (i, &cov) in coverage.iter().enumerate() {
                    if cov == 0 {
                        continue;
                    }
                    let dx = x as i32 + metrics.xmin + (i % metrics.width) as i32;
                    let dy = 10 + metrics.ymin + (i / metrics.width) as i32;
                    if dx >= 0 && dy >= 0 && (dx as u32) < w && (dy as u32) < h {
                        let idx = (dy as u32 * w + dx as u32) as usize;
                        let fg = u32::from(cov);
                        fb[idx] = 0xff00_0000 | (fg << 16) | (fg << 8) | fg;
                        writes += 1;
                    }
                }
            }
            x += metrics.advance_width;
        }
        (writes, glyph_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use std::eprintln;

    const SAMPLE: &str = "Hello, World! 123";

    fn timed<T>(mut f: impl FnMut() -> T) -> (T, u128) {
        let start = std::time::Instant::now();
        let out = f();
        (out, start.elapsed().as_micros())
    }

    #[test]
    fn core_bitmap_baseline_measures() {
        let mut fb = vec![0u32; 200 * 24];
        let mut inr = Interner::new();
        let (writes, micros) = timed(|| paint_core_bitmap(&mut fb, 200, 24, SAMPLE, &mut inr));
        eprintln!("core bitmap: font_bytes={CORE_FONT_BYTES} writes={writes} micros={micros}");
        assert!(writes > 0);
        assert!(fb.iter().any(|&p| p != 0), "glyphs painted");
    }

    #[cfg(feature = "embedded-graphics")]
    #[test]
    fn embedded_graphics_measures_against_core() {
        use embedded_graphics_eval::{font_bytes, paint};
        let mut fb = vec![0u32; 200 * 24];
        let (writes, micros) = timed(|| paint(&mut fb, 200, 24, SAMPLE));
        eprintln!(
            "embedded-graphics FONT_6X10: font_bytes={} writes={writes} micros={micros}",
            font_bytes()
        );
        assert!(writes > 0);
        assert!(fb.iter().any(|&p| p != 0), "glyphs painted");
    }

    #[cfg(feature = "fontdue")]
    #[test]
    fn fontdue_measures_against_core() {
        use fontdue_eval::paint;
        const FONT_BYTES: &[u8] =
            include_bytes!("../../../vendor/sctk-adwaita/src/title/Cantarell-Regular.ttf");
        let mut fb = vec![0u32; 200 * 24];
        let ((writes, glyph_bytes), micros) =
            timed(|| paint(&mut fb, 200, 24, SAMPLE, FONT_BYTES, 14.0));
        let (_, parse_micros) = timed(|| {
            fontdue::Font::from_bytes(FONT_BYTES, fontdue::FontSettings::default())
                .expect("parse TTF")
        });
        eprintln!(
            "fontdue Cantarell: font_bytes={} glyph_raster_bytes={glyph_bytes} writes={writes} micros={micros} parse_micros={parse_micros}",
            FONT_BYTES.len()
        );
        assert!(writes > 0);
        assert!(glyph_bytes > 0);
        assert!(fb.iter().any(|&p| p != 0), "glyphs painted");
    }
}
