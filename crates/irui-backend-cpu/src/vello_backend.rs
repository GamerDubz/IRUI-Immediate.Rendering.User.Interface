//! vello_cpu software backend (feature `vello-cpu`): renders the same
//! `DisplayItem` scene through vello_cpu's `RenderContext` into a `Pixmap`
//! (rects via `fill_rect` with premultiplied paints; text via the built-in
//! bitmap glyphs composited onto the pixmap afterwards — vello_cpu's own
//! glyph pipeline needs a font to shape against, which is the
//! `shaped-text`/parley backends' job).

use irui_core::backend::{Frame, IRUIBackend};
use irui_core::core::*;
use irui_core::render::*;
use vello_cpu::{Pixmap, RenderContext, Resources};

pub struct VelloCpuDevice {
    pub width: u16,
    pub height: u16,
    pub pixmap: Pixmap,
    resources: Resources,
    pub frames: u64,
}

impl VelloCpuDevice {
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            pixmap: Pixmap::new(width, height),
            width,
            height,
            resources: Resources::new(),
            frames: 0,
        }
    }

    /// Current pixmap as packed ARGB (matching `CpuRenderer`'s framebuffer).
    pub fn framebuffer_argb(&self) -> Vec<u32> {
        self.pixmap
            .data()
            .iter()
            .map(|p| ((p.a as u32) << 24) | ((p.r as u32) << 16) | ((p.g as u32) << 8) | p.b as u32)
            .collect()
    }

    fn paint(c: Color) -> vello_cpu::peniko::Color {
        vello_cpu::peniko::Color::from_rgba8(c.r, c.g, c.b, c.a)
    }
}

impl GpuDevice for VelloCpuDevice {
    fn draw(&mut self, _batches: &[Batch], items: &[DisplayItem], interner: &Interner) {
        let mut ctx = RenderContext::new(self.width, self.height);
        // Clear via a full-canvas rect (RenderContext starts transparent).
        ctx.set_paint(Self::paint(Color::from_hex(0x14141a)));
        ctx.fill_rect(&vello_cpu::kurbo::Rect::new(
            0.0,
            0.0,
            self.width as f64,
            self.height as f64,
        ));
        for item in items {
            match item {
                DisplayItem::Rect { rect, color, .. } => {
                    ctx.set_paint(Self::paint(*color));
                    ctx.fill_rect(&vello_cpu::kurbo::Rect::new(
                        rect.x as f64,
                        rect.y as f64,
                        rect.right() as f64,
                        rect.bottom() as f64,
                    ));
                }
                DisplayItem::Image { rect, path, .. } => {
                    let s = interner.resolve(*path);
                    let h = fnv1a(0x811c_9dc5, s.as_bytes());
                    let tint = Color::rgb(
                        60 + (h % 140) as u8,
                        60 + ((h >> 8) % 140) as u8,
                        60 + ((h >> 16) % 140) as u8,
                    );
                    ctx.set_paint(Self::paint(tint));
                    ctx.fill_rect(&vello_cpu::kurbo::Rect::new(
                        rect.x as f64,
                        rect.y as f64,
                        rect.right() as f64,
                        rect.bottom() as f64,
                    ));
                }
                DisplayItem::Text(_) => {} // composited below
            }
        }
        ctx.flush();
        let mut target = Pixmap::new(self.width, self.height);
        ctx.render(&mut target, &mut self.resources);

        // Text pass: bitmap glyphs (same shapes as CpuRenderer) alpha-blended
        // into the pixmap as premultiplied pixels.
        let w = self.width as usize;
        for item in items {
            let DisplayItem::Text(t) = item else { continue };
            let s = interner.resolve(t.text).to_owned();
            let visual = visual_order(&s);
            let line_h = t.size * 1.25;
            let row_h = line_h / 7.0;
            let mut x = t.origin.x;
            for ch in visual.chars() {
                let adv = char_advance(ch, t.size);
                if let Some(rows) = glyph_rows(ch) {
                    let cell_w = adv / 5.0;
                    for (row, &bits) in rows.iter().enumerate() {
                        for col in 0..5 {
                            if bits & (1u8 << (4 - col)) == 0 {
                                continue;
                            }
                            let px = (x + col as f32 * cell_w) as i32;
                            let py = (t.origin.y + row as f32 * row_h) as i32;
                            if px < 0
                                || py < 0
                                || px >= self.width as i32
                                || py >= self.height as i32
                            {
                                continue;
                            }
                            let idx = py as usize * w + px as usize;
                            let p = &mut target.data_mut()[idx];
                            let a = t.color.a as u32;
                            p.r = (((t.color.r as u32 * a) / 255) + p.r as u32 * (255 - a) / 255)
                                as u8;
                            p.g = (((t.color.g as u32 * a) / 255) + p.g as u32 * (255 - a) / 255)
                                as u8;
                            p.b = (((t.color.b as u32 * a) / 255) + p.b as u32 * (255 - a) / 255)
                                as u8;
                            p.a = 255;
                        }
                    }
                }
                x += adv;
            }
        }
        self.pixmap = target;
        self.frames += 1;
    }
}

/// Layer-4 contract (P1.5): delegates to `GpuDevice::draw`; damage
/// rects accepted, full repaint per frame.
impl IRUIBackend for VelloCpuDevice {
    type Error = core::convert::Infallible;
    type Input = irui_frontends::ui::FrameInput;
    fn render_frame(&mut self, frame: &Frame<'_>) -> Result<(), Self::Error> {
        GpuDevice::draw(self, frame.batches, frame.items, frame.interner);
        Ok(())
    }
    fn poll_events(&mut self, _out: &mut Vec<Self::Input>) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vello_cpu_matches_cpu_pixels() {
        let mut inr = Interner::new();
        let tid = inr.get_or_intern("hi");
        let items = vec![
            DisplayItem::Rect {
                rect: Rect::new(0.0, 0.0, 20.0, 20.0),
                color: Color::rgb(200, 30, 30),
                radius: 0.0,
                border: None,
            },
            DisplayItem::Text(TextItem {
                origin: Point::new(2.0, 2.0),
                text: tid,
                size: 14.0,
                color: Color::WHITE,
            }),
        ];
        let mut dev = VelloCpuDevice::new(40, 20);
        dev.draw(&[], &items, &inr);
        let fb = dev.framebuffer_argb();
        assert_eq!(
            fb[0],
            Color::rgb(200, 30, 30).to_argb(),
            "rect pixel via vello_cpu"
        );
        assert_eq!(
            fb[39],
            Color::from_hex(0x14141a).to_argb(),
            "clear pixel at (39,0)"
        );
        assert_eq!(dev.frames, 1);
    }

    #[test]
    fn irui_backend_renders_frame() {
        let inr = Interner::new();
        let items = [DisplayItem::Rect {
            rect: Rect::new(0.0, 0.0, 20.0, 20.0),
            color: Color::rgb(200, 30, 30),
            radius: 0.0,
            border: None,
        }];
        let mut dev = VelloCpuDevice::new(20, 20);
        let frame = Frame {
            items: &items,
            batches: &[],
            interner: &inr,
            damage_rects: &[],
        };
        dev.render_frame(&frame).unwrap();
        assert_eq!(dev.frames, 1);
        assert_eq!(dev.framebuffer_argb()[0], Color::rgb(200, 30, 30).to_argb());
    }
}
