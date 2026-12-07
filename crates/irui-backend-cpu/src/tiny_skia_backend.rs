//! tiny-skia CPU backend (feature `tiny-skia`): paints the scene into a
//! persistent `Pixmap`. `draw` repaints everything; `render_damage`
//! repaints into scratch and copies only damaged rows across — the
//! damage-scoped present path (compare `CpuRenderer`'s clipped repaint).

use irui_core::backend::{Frame, IRUIBackend};
use irui_core::core::*;
use irui_core::render::*;
use tiny_skia::{Color as SkColor, Paint, Pixmap, Rect as SkRect, Shader, Transform};

pub struct TinySkiaDevice {
    pub width: u32,
    pub height: u32,
    pub pixmap: Pixmap,
    pub frames: u64,
}

fn paint(c: Color) -> Paint<'static> {
    Paint {
        shader: Shader::SolidColor(SkColor::from_rgba8(c.r, c.g, c.b, c.a)),
        anti_alias: true,
        ..Default::default()
    }
}

impl TinySkiaDevice {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            pixmap: Pixmap::new(width, height).expect("tiny-skia pixmap size"),
            width,
            height,
            frames: 0,
        }
    }

    pub fn framebuffer_argb(&self) -> Vec<u32> {
        self.pixmap
            .pixels()
            .iter()
            .map(|p| {
                ((p.alpha() as u32) << 24)
                    | ((p.red() as u32) << 16)
                    | ((p.green() as u32) << 8)
                    | p.blue() as u32
            })
            .collect()
    }

    fn paint_into(pixmap: &mut Pixmap, items: &[DisplayItem], interner: &Interner) {
        let w = pixmap.width();
        let h = pixmap.height();
        if let Some(bg) = SkRect::from_xywh(0.0, 0.0, w as f32, h as f32) {
            pixmap.fill_rect(
                bg,
                &paint(Color::from_hex(0x14141a)),
                Transform::identity(),
                None,
            );
        }
        for item in items {
            match item {
                DisplayItem::Rect { rect, color, .. } => {
                    if let Some(r) = SkRect::from_xywh(rect.x, rect.y, rect.w, rect.h) {
                        pixmap.fill_rect(r, &paint(*color), Transform::identity(), None);
                    }
                }
                DisplayItem::Image { rect, path, .. } => {
                    let s = interner.resolve(*path);
                    let hs = fnv1a(0x811c_9dc5, s.as_bytes());
                    let tint = Color::rgb(
                        60 + (hs % 140) as u8,
                        60 + ((hs >> 8) % 140) as u8,
                        60 + ((hs >> 16) % 140) as u8,
                    );
                    if let Some(r) = SkRect::from_xywh(rect.x, rect.y, rect.w, rect.h) {
                        pixmap.fill_rect(r, &paint(tint), Transform::identity(), None);
                    }
                }
                DisplayItem::Text(t) => {
                    let visual = visual_order(interner.resolve(t.text));
                    let line_h = t.size * 1.25;
                    let row_h = line_h / 7.0;
                    let mut x = t.origin.x;
                    for ch in visual.chars() {
                        let adv = char_advance(ch, t.size);
                        if let Some(rows) = glyph_rows(ch) {
                            let cell_w = adv / 5.0;
                            for (row, &bits) in rows.iter().enumerate() {
                                for col in 0..5 {
                                    if bits & (1u8 << (4 - col)) != 0 {
                                        if let Some(r) = SkRect::from_xywh(
                                            x + col as f32 * cell_w,
                                            t.origin.y + row as f32 * row_h,
                                            cell_w * 0.85,
                                            row_h * 0.85,
                                        ) {
                                            pixmap.fill_rect(
                                                r,
                                                &paint(t.color),
                                                Transform::identity(),
                                                None,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        x += adv;
                    }
                }
            }
        }
    }

    /// Repaint only `damage` regions: rasterize to scratch, copy damaged
    /// rows into the persistent pixmap.
    pub fn render_damage(&mut self, items: &[DisplayItem], interner: &Interner, damage: &[Rect]) {
        if damage.iter().all(Rect::is_empty) {
            self.frames += 1;
            return;
        }
        let mut scratch = Pixmap::new(self.width, self.height).expect("scratch pixmap");
        Self::paint_into(&mut scratch, items, interner);
        let w = self.width as usize;
        let src = scratch.pixels();
        let dst = self.pixmap.pixels_mut();
        for r in damage.iter().filter(|r| !r.is_empty()) {
            let y0 = (r.y.max(0.0) as u32).min(self.height);
            let y1 = (r.bottom().ceil() as u32).min(self.height);
            let x0 = (r.x.max(0.0) as u32).min(self.width) as usize;
            let x1 = (r.right().ceil() as u32).min(self.width) as usize;
            for y in y0..y1 {
                let start = y as usize * w + x0;
                let end = y as usize * w + x1;
                dst[start..end].copy_from_slice(&src[start..end]);
            }
        }
        self.frames += 1;
    }
}

impl GpuDevice for TinySkiaDevice {
    fn draw(&mut self, _batches: &[Batch], items: &[DisplayItem], interner: &Interner) {
        Self::paint_into(&mut self.pixmap, items, interner);
        self.frames += 1;
    }
}

/// Layer-4 contract (P1.5): delegates to `GpuDevice::draw`; damage
/// rects accepted, full repaint (use `render_damage` directly for
/// damage-scoped present).
impl IRUIBackend for TinySkiaDevice {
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
    fn tiny_skia_matches_and_damage_is_scoped() {
        let mut inr = Interner::new();
        let tid = inr.get_or_intern("hi");
        let scene = |color: Color| {
            vec![
                DisplayItem::Rect {
                    rect: Rect::new(0.0, 0.0, 20.0, 20.0),
                    color,
                    radius: 0.0,
                    border: None,
                },
                DisplayItem::Text(TextItem {
                    origin: Point::new(24.0, 2.0),
                    text: tid,
                    size: 14.0,
                    color: Color::WHITE,
                }),
            ]
        };
        let mut dev = TinySkiaDevice::new(40, 20);
        dev.draw(&[], &scene(Color::rgb(200, 30, 30)), &inr);
        let fb = dev.framebuffer_argb();
        assert_eq!(
            fb[2 * 40 + 2],
            Color::rgb(200, 30, 30).to_argb(),
            "rect pixel"
        );
        // Damage only the left half with a blue rect: right side must keep
        // the previously painted red/white content (damage-scoped copy).
        let blue = scene(Color::rgb(30, 30, 200));
        dev.render_damage(&blue, &inr, &[Rect::new(0.0, 0.0, 20.0, 20.0)]);
        let fb = dev.framebuffer_argb();
        assert_eq!(
            fb[2 * 40 + 2],
            Color::rgb(30, 30, 200).to_argb(),
            "damaged region updated"
        );
        assert_eq!(
            fb[2 * 40 + 39],
            Color::from_hex(0x14141a).to_argb(),
            "undamaged region preserved (clear bg)"
        );
    }

    #[test]
    fn fractional_damage_copies_trailing_pixels_and_ignores_empty_rects() {
        let mut dev = TinySkiaDevice::new(8, 8);
        let inr = Interner::new();
        dev.draw(&[], &[], &inr);
        let rect = Rect::new(2.25, 3.25, 2.5, 2.5);
        let items = [DisplayItem::Rect {
            rect,
            color: Color::WHITE,
            radius: 0.0,
            border: None,
        }];
        let mut expected = TinySkiaDevice::new(8, 8);
        expected.draw(&[], &items, &inr);
        // The right/bottom fractional extents touch column 4 and row 5.
        assert_ne!(
            dev.pixmap.pixels()[5 * 8 + 4],
            expected.pixmap.pixels()[5 * 8 + 4]
        );
        dev.render_damage(&items, &inr, &[Rect::new(6.0, 3.0, -2.0, 3.0), rect]);
        assert_eq!(dev.pixmap.pixels(), expected.pixmap.pixels());
    }

    #[test]
    fn irui_backend_renders_frame() {
        let inr = Interner::new();
        let items = [DisplayItem::Rect {
            rect: Rect::new(2.0, 2.0, 10.0, 10.0),
            color: Color::rgb(200, 30, 30),
            radius: 0.0,
            border: None,
        }];
        let mut dev = TinySkiaDevice::new(20, 20);
        let frame = Frame {
            items: &items,
            batches: &[],
            interner: &inr,
            damage_rects: &[],
        };
        dev.render_frame(&frame).unwrap();
        assert_eq!(dev.frames, 1);
        assert_eq!(
            dev.framebuffer_argb()[5 * 20 + 5],
            Color::rgb(200, 30, 30).to_argb()
        );
    }
}
