//! Scanline-painting prototypes: the same sample string
//! painted into an ARGB framebuffer by (a) the core 5×7 bitmap painter,
//! (b) embedded-graphics `FONT_6X10` (feature `embedded-graphics`), and
//! (c) fontdue rasterization of a TTF (feature `fontdue`). Metrics are
//! static font bytes, pixel writes, and wall time. The external painters
//! are gated by their respective features.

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
    let items = [DisplayItem::Text(TextItem {
        origin: Point::new(0.0, 0.0),
        text: interner.get_or_intern(text),
        size: 14.0,
        color: Color::WHITE,
    })];
    let mut damage = Damage::default();
    damage.add(Rect::new(0.0, 0.0, w as f32, h as f32));
    let mut renderer = CpuRenderer::from_pixels(w, h, Color::BLACK, fb).expect("fb size");
    renderer.render(&items, interner, &damage);
    renderer.pixels_written
}

/// Prototype: the sample string drawn with embedded-graphics' `FONT_6X10`.
#[cfg(feature = "embedded-graphics")]
pub mod embedded_graphics_eval {
    use core::convert::Infallible;
    use embedded_graphics::mono_font::{ascii::FONT_6X10, MonoTextStyle};
    use embedded_graphics::pixelcolor::Rgb888;
    use embedded_graphics::prelude::*;
    use embedded_graphics::text::Text;

    /// ARGB framebuffer counting every pixel write.
    pub struct CountingSurface<'a> {
        /// ARGB pixels, row-major.
        pub fb: &'a mut [u32],
        /// Width in pixels.
        pub width: u32,
        /// Height in pixels.
        pub height: u32,
        /// Pixel writes so far.
        pub writes: u64,
    }

    impl DrawTarget for CountingSurface<'_> {
        type Color = Rgb888;
        type Error = Infallible;
        fn draw_iter<I: IntoIterator<Item = Pixel<Rgb888>>>(
            &mut self,
            pixels: I,
        ) -> Result<(), Infallible> {
            for Pixel(Point { x, y }, c) in pixels {
                if x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height {
                    self.fb[(y as u32 * self.width + x as u32) as usize] = 0xff00_0000
                        | (u32::from(c.r()) << 16)
                        | (u32::from(c.g()) << 8)
                        | u32::from(c.b());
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
        let s = FONT_6X10.image.size();
        ((s.width * s.height) as usize).div_ceil(8)
    }

    /// Paint `text` white at (0, 10); returns counted pixel writes.
    pub fn paint(fb: &mut [u32], width: u32, height: u32, text: &str) -> u64 {
        let mut surface = CountingSurface {
            fb,
            width,
            height,
            writes: 0,
        };
        Text::new(
            text,
            Point::new(0, 10),
            MonoTextStyle::new(&FONT_6X10, Rgb888::WHITE),
        )
        .draw(&mut surface)
        .expect("infallible draw");
        surface.writes
    }
}

/// Prototype: the sample string rasterized with fontdue.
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
        let (mut writes, mut glyph_bytes, mut x) = (0u64, 0usize, 0.0f32);
        for ch in text.chars() {
            let (m, cov) = font.rasterize(ch, px);
            glyph_bytes += m.width * m.height;
            if m.width > 0 {
                for (i, &c) in cov.iter().enumerate().filter(|(_, &c)| c != 0) {
                    let (dx, dy) = (
                        x as i32 + m.xmin + (i % m.width) as i32,
                        10 + m.ymin + (i / m.width) as i32,
                    );
                    if dx >= 0 && dy >= 0 && (dx as u32) < w && (dy as u32) < h {
                        let fg = u32::from(c);
                        fb[(dy as u32 * w + dx as u32) as usize] =
                            0xff00_0000 | (fg << 16) | (fg << 8) | fg;
                        writes += 1;
                    }
                }
            }
            x += m.advance_width;
        }
        (writes, glyph_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const SAMPLE: &str = "Hello, World! 123";

    #[test]
    fn core_bitmap_baseline_measures() {
        let mut fb = vec![0u32; 200 * 24];
        assert!(paint_core_bitmap(&mut fb, 200, 24, SAMPLE, &mut Interner::new()) > 0);
        assert!(fb.iter().any(|&p| p != 0));
    }

    #[cfg(feature = "embedded-graphics")]
    #[test]
    fn embedded_graphics_measures_against_core() {
        let mut fb = vec![0u32; 200 * 24];
        assert!(embedded_graphics_eval::paint(&mut fb, 200, 24, SAMPLE) > 0);
        assert!(embedded_graphics_eval::font_bytes() > 0 && fb.iter().any(|&p| p != 0));
    }

    #[cfg(feature = "fontdue")]
    #[test]
    fn fontdue_measures_against_core() {
        const FONT: &[u8] =
            include_bytes!("../../../vendor/sctk-adwaita/src/title/Cantarell-Regular.ttf");
        let mut fb = vec![0u32; 200 * 24];
        let (writes, glyph_bytes) = fontdue_eval::paint(&mut fb, 200, 24, SAMPLE, FONT, 14.0);
        assert!(writes > 0 && glyph_bytes > 0 && fb.iter().any(|&p| p != 0));
    }
}
