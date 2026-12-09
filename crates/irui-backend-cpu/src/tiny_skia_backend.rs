//! tiny-skia CPU backend (feature `tiny-skia`): paints the scene into a
//! persistent `Pixmap`. `draw` repaints everything; `render_damage`
//! repaints into scratch and copies only damaged rows across — the
//! damage-scoped present path (compare `CpuRenderer`'s clipped repaint).

use irui_core::core::*;
use irui_core::render::*;
use tiny_skia::{Color as SkColor, Paint, Pixmap, Rect as SkRect, Shader, Transform};

/// CPU device that paints the scene with tiny-skia (anti-aliased shapes).
pub struct TinySkiaDevice {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The painted image, premultiplied RGBA.
    pub pixmap: Pixmap,
    /// Frames drawn so far.
    pub frames: u64,
}

fn fill(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: Color) {
    if let Some(r) = SkRect::from_xywh(x, y, w, h) {
        let p = Paint {
            shader: Shader::SolidColor(SkColor::from_rgba8(c.r, c.g, c.b, c.a)),
            anti_alias: true,
            ..Default::default()
        };
        pm.fill_rect(r, &p, Transform::identity(), None);
    }
}

impl TinySkiaDevice {
    /// A device with a transparent `width` × `height` pixmap. Panics if either is zero.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            pixmap: Pixmap::new(width, height).expect("tiny-skia pixmap size"),
            width,
            height,
            frames: 0,
        }
    }

    /// The pixmap as packed `0xAARRGGBB`, matching [`irui_core::render::CpuRenderer`].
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

    fn paint_into(pm: &mut Pixmap, items: &[DisplayItem], inr: &Interner) {
        fill(
            pm,
            0.0,
            0.0,
            pm.width() as f32,
            pm.height() as f32,
            Color::from_hex(0x14141a),
        );
        for item in items {
            match item {
                DisplayItem::Rect { rect, color, .. } => {
                    fill(pm, rect.x, rect.y, rect.w, rect.h, *color)
                }
                DisplayItem::Image { rect, path, .. } => fill(
                    pm,
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    image_tint(inr.resolve(*path)),
                ),
                DisplayItem::Text(t) => {
                    for_each_glyph_cell(t, inr, |x, y, w, h| fill(pm, x, y, w, h, t.color))
                }
            }
        }
    }

    /// Repaint only `damage` regions: rasterize to scratch, copy damaged
    /// rows into the persistent pixmap.
    pub fn render_damage(&mut self, items: &[DisplayItem], inr: &Interner, damage: &[Rect]) {
        if damage.iter().all(Rect::is_empty) {
            self.frames += 1;
            return;
        }
        let mut scratch = Pixmap::new(self.width, self.height).expect("scratch pixmap");
        Self::paint_into(&mut scratch, items, inr);
        let (w, src, dst) = (
            self.width as usize,
            scratch.pixels(),
            self.pixmap.pixels_mut(),
        );
        for r in damage.iter().filter(|r| !r.is_empty()) {
            let y0 = (r.y.max(0.0) as u32).min(self.height);
            let y1 = (r.bottom().ceil() as u32).min(self.height);
            let x0 = (r.x.max(0.0) as u32).min(self.width) as usize;
            let x1 = (r.right().ceil() as u32).min(self.width) as usize;
            for y in y0..y1 {
                let s = y as usize * w + x0;
                dst[s..y as usize * w + x1].copy_from_slice(&src[s..y as usize * w + x1]);
            }
        }
        self.frames += 1;
    }
}

impl GpuDevice for TinySkiaDevice {
    fn draw(&mut self, _: &[Batch], items: &[DisplayItem], inr: &Interner) {
        Self::paint_into(&mut self.pixmap, items, inr);
        self.frames += 1;
    }
}

irui_core::impl_gpu_backend!(
    TinySkiaDevice,
    core::convert::Infallible,
    irui_frontends::ui::FrameInput
);

#[cfg(test)]
mod tests {
    use super::*;
    use irui_core::backend::{Frame, IRUIBackend};

    #[test]
    fn tiny_skia_draw_damage_and_backend() {
        let mut inr = Interner::new();
        let tid = inr.get_or_intern("hi");
        let rect = |r, c| DisplayItem::Rect {
            rect: r,
            color: c,
            radius: 0.0,
            border: None,
        };
        let scene = |c| {
            vec![
                rect(Rect::new(0.0, 0.0, 20.0, 20.0), c),
                DisplayItem::Text(TextItem {
                    origin: Point::new(24.0, 2.0),
                    text: tid,
                    size: 14.0,
                    color: Color::WHITE,
                }),
            ]
        };
        let (red, blue) = (Color::rgb(200, 30, 30), Color::rgb(30, 30, 200));
        let mut dev = TinySkiaDevice::new(40, 20);
        dev.draw(&[], &scene(red), &inr);
        assert_eq!(dev.framebuffer_argb()[82], red.to_argb());
        dev.render_damage(&scene(blue), &inr, &[Rect::new(0.0, 0.0, 20.0, 20.0)]);
        let fb = dev.framebuffer_argb();
        assert_eq!(
            (fb[82], fb[119]),
            (blue.to_argb(), Color::from_hex(0x14141a).to_argb())
        );

        let (mut d2, mut exp) = (TinySkiaDevice::new(8, 8), TinySkiaDevice::new(8, 8));
        d2.draw(&[], &[], &inr);
        let r = Rect::new(2.25, 3.25, 2.5, 2.5);
        let items = [rect(r, Color::WHITE)];
        exp.draw(&[], &items, &inr);
        assert_ne!(d2.pixmap.pixels()[44], exp.pixmap.pixels()[44]);
        d2.render_damage(&items, &inr, &[Rect::new(6.0, 3.0, -2.0, 3.0), r]);
        assert_eq!(d2.pixmap.pixels(), exp.pixmap.pixels());

        let mut d3 = TinySkiaDevice::new(20, 20);
        let it = [rect(Rect::new(2.0, 2.0, 10.0, 10.0), red)];
        d3.render_frame(&Frame {
            items: &it,
            batches: &[],
            interner: &inr,
            damage_rects: &[],
        })
        .unwrap();
        assert_eq!((d3.frames, d3.framebuffer_argb()[105]), (1, red.to_argb()));
    }
}
