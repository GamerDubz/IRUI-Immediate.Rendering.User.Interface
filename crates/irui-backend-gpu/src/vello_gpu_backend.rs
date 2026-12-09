//! GPU vello backend (feature `vello`): encodes the same `DisplayItem`
//! scene into a `vello::Scene` (rects as kurbo shapes, rounded rects via
//! `RoundedRect`, text as vector outlines from `TextSystem::glyph_outline`
//! when a shaping system is installed) and renders it to an offscreen
//! wgpu texture. Images use the same deterministic tint as the other
//! backends (placeholder parity — there is no texture upload path yet).

use crate::gpu::{
    border_rects, present_surface, request_offscreen, request_surface, tex2d, tex_view,
};
use irui_core::core::*;
use irui_core::render::*;
use kurbo::{
    Affine, BezPath, Point as KPoint, Rect as KRect, RoundedRect, RoundedRectRadii, Shape,
};
use std::rc::Rc;
use vello::peniko::{Color as VkColor, Fill};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};

/// GPU device that renders the scene with vello's compute pipeline.
pub struct VelloDevice {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    texture: wgpu::Texture,
    surface: Option<wgpu::Surface<'static>>,
    config: Option<wgpu::SurfaceConfiguration>,
    blitter: Option<wgpu::util::TextureBlitter>,
    /// Target width in pixels.
    pub width: u32,
    /// Target height in pixels.
    pub height: u32,
    /// Frames drawn so far.
    pub frames: u64,
    text: Option<Rc<dyn TextSystem>>,
}

fn target_texture(dev: &wgpu::Device, w: u32, h: u32) -> wgpu::Texture {
    tex2d(
        dev,
        Some("irui-vello-target"),
        [w, h],
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING,
    )
}

fn paint(c: Color) -> VkColor {
    VkColor::from_rgba8(c.r, c.g, c.b, c.a)
}
fn fill_shape(scene: &mut Scene, color: Color, shape: &impl Shape) {
    scene.fill(Fill::NonZero, Affine::IDENTITY, paint(color), None, shape);
}
fn fill_rect(scene: &mut Scene, r: Rect, radius: f32, color: Color) {
    let kr = KRect::new(r.x as f64, r.y as f64, r.right() as f64, r.bottom() as f64);
    if radius > 0.0 {
        let rad = radius as f64;
        fill_shape(
            scene,
            color,
            &RoundedRect::new(
                kr.x0,
                kr.y0,
                kr.x1,
                kr.y1,
                RoundedRectRadii::from_single_radius(rad),
            ),
        );
    } else {
        fill_shape(scene, color, &kr);
    }
}

/// Backend-neutral glyph outline -> kurbo path at `(x, baseline)`.
fn outline_path(cmds: &[OutlineCmd], x: f32, baseline: f32) -> BezPath {
    let p = |cx: f32, cy: f32| KPoint::new((x + cx) as f64, (baseline + cy) as f64);
    let mut path = BezPath::new();
    for &c in cmds {
        match c {
            OutlineCmd::MoveTo(a, b) => path.move_to(p(a, b)),
            OutlineCmd::LineTo(a, b) => path.line_to(p(a, b)),
            OutlineCmd::QuadTo(a, b, c, d) => path.quad_to(p(a, b), p(c, d)),
            OutlineCmd::CubicTo(a, b, c, d, e, f) => path.curve_to(p(a, b), p(c, d), p(e, f)),
            OutlineCmd::Close => path.close_path(),
        }
    }
    path
}

impl VelloDevice {
    /// Offscreen vello renderer on its own wgpu device.
    pub fn new_offscreen(w: u32, h: u32) -> Result<Self, String> {
        let (dev, q, _) = request_offscreen("irui-vello", false)?;
        Self::new_with(dev, q, w, h)
    }

    /// Offscreen vello renderer on a caller-shared wgpu device/queue (e.g.
    /// the quad pipeline's — same wgpu major since the wgpu-30 unification).
    pub fn new_with(
        device: wgpu::Device,
        queue: wgpu::Queue,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let renderer = Renderer::new(
            &device,
            RendererOptions {
                use_cpu: false,
                antialiasing_support: AaSupport::area_only(),
                num_init_threads: None,
                pipeline_cache: None,
            },
        )
        .map_err(|e| format!("vello renderer failed: {e:?}"))?;
        let texture = target_texture(&device, width, height);
        Ok(Self {
            device,
            queue,
            renderer,
            texture,
            surface: None,
            config: None,
            blitter: None,
            width,
            height,
            frames: 0,
            text: None,
        })
    }

    /// Surface renderer for a winit window: vello renders into an
    /// intermediate texture (its compute fine stage needs a storage
    /// binding, which surface textures can't provide), then blits to the
    /// surface — the same pattern as vello's own `util::RenderSurface`.
    pub fn for_surface(
        inst: &wgpu::Instance,
        surface: wgpu::Surface<'static>,
        w: u32,
        h: u32,
    ) -> Result<Self, String> {
        let (dev, q, cfg, _) = request_surface(inst, &surface, "irui-vello", false, w, h, |fs| {
            fs.iter()
                .copied()
                .find(|f| {
                    matches!(
                        f,
                        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
                    )
                })
                .ok_or_else(|| "no non-srgb surface format for vello blit".into())
        })?;
        let blitter = wgpu::util::TextureBlitter::new(&dev, cfg.format);
        let mut v = Self::new_with(dev, q, w, h)?;
        (v.surface, v.config, v.blitter) = (Some(surface), Some(cfg), Some(blitter));
        Ok(v)
    }

    /// Resizes the render target and surface (minimum 1 × 1).
    pub fn resize(&mut self, w: u32, h: u32) {
        (self.width, self.height) = (w.max(1), h.max(1));
        self.texture = target_texture(&self.device, self.width, self.height);
        if let (Some(s), Some(cfg)) = (&self.surface, &mut self.config) {
            (cfg.width, cfg.height) = (self.width, self.height);
            s.configure(&self.device, cfg);
        }
    }

    /// Install a text system; glyphs with vector outlines render as paths.
    pub fn set_text_system(&mut self, sys: Rc<dyn TextSystem>) {
        self.text = Some(sys);
    }

    /// Read back the offscreen target as RGBA8 rows (tightly packed).
    pub fn read_rgba8(&self) -> Result<Vec<u8>, String> {
        crate::readback::rgba8(
            &self.device,
            &self.queue,
            &self.texture,
            (self.width, self.height),
            "irui-vello-readback",
            "irui-vello-copy",
        )
    }
}

impl GpuDevice for VelloDevice {
    fn draw(&mut self, _: &[Batch], items: &[DisplayItem], inr: &Interner) {
        let mut scene = Scene::new();
        for item in items {
            match item {
                DisplayItem::Rect {
                    rect,
                    color,
                    radius,
                    border,
                } => {
                    fill_rect(&mut scene, *rect, *radius, *color);
                    if let Some(bc) = border {
                        for br in border_rects(*rect) {
                            fill_rect(&mut scene, br, 0.0, *bc);
                        }
                    }
                }
                DisplayItem::Image { rect, path, radius } => {
                    fill_rect(&mut scene, *rect, *radius, image_tint(inr.resolve(*path)));
                }
                DisplayItem::Text(t) => {
                    let Some(sys) = &self.text else {
                        if self.frames == 0 {
                            eprintln!("irui vello: Text items present but no text system installed (VelloDevice::set_text_system) - text skipped");
                        }
                        continue;
                    };
                    let mut x = t.origin.x;
                    for ch in visual_order(inr.resolve(t.text)).chars() {
                        match sys.glyph_outline(ch, t.size) {
                            Some((adv, cmds)) => {
                                if !cmds.is_empty() {
                                    fill_shape(
                                        &mut scene,
                                        t.color,
                                        &outline_path(&cmds, x, t.origin.y + t.size * 0.9),
                                    );
                                }
                                x += adv;
                            }
                            None => x += char_advance(ch, t.size),
                        }
                    }
                }
            }
        }
        let view = tex_view(&self.texture);
        let params = RenderParams {
            base_color: paint(Color::from_hex(0x14141a)),
            width: self.width,
            height: self.height,
            antialiasing_method: AaConfig::Area,
        };
        if let Err(e) =
            self.renderer
                .render_to_texture(&self.device, &self.queue, &scene, &view, &params)
        {
            eprintln!("irui vello: render failed: {e:?}");
            return;
        }
        if let (Some(surface), Some(blitter)) = (&self.surface, &self.blitter) {
            present_surface(
                surface,
                &self.device,
                &self.queue,
                self.config.as_ref(),
                |dst| {
                    let mut enc =
                        self.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("irui-vello-blit"),
                            });
                    blitter.copy(&self.device, &mut enc, &view, dst);
                    self.queue.submit(Some(enc.finish()));
                },
            );
        }
        self.frames += 1;
    }
}

irui_core::impl_gpu_backend!(VelloDevice, String, irui_frontends::ui::FrameInput);

#[cfg(feature = "shaped-text")]
#[cfg(test)]
mod tests {
    use super::*;
    use irui_core::backend::{Frame, IRUIBackend};
    use irui_layout::shaping::CosmicTextSystem;

    #[test]
    fn vello_gpu_renders_shared_readback_and_backend() {
        let mut inr = Interner::new();
        let items = [
            DisplayItem::Rect {
                rect: Rect::new(0.0, 0.0, 20.0, 20.0),
                color: Color::rgb(200, 30, 30),
                radius: 4.0,
                border: None,
            },
            DisplayItem::Text(TextItem {
                origin: Point::new(24.0, 2.0),
                text: inr.get_or_intern("A"),
                size: 14.0,
                color: Color::WHITE,
            }),
        ];
        let mut dev = VelloDevice::new_offscreen(48, 20).unwrap();
        dev.set_text_system(Rc::new(CosmicTextSystem::new()));
        dev.render_frame(&Frame {
            items: &items,
            batches: &batch(&items),
            interner: &inr,
            damage_rects: &[],
        })
        .unwrap();
        let mut ev = Vec::new();
        dev.poll_events(&mut ev).unwrap();
        assert!(ev.is_empty() && dev.frames == 1);
        let px = dev.read_rgba8().unwrap();
        let at = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * 48 + x) * 4) as usize;
            px[i..i + 4].try_into().unwrap()
        };
        assert_eq!(
            (at(2, 2), at(47, 19)),
            ([200, 30, 30, 255], [0x14, 0x14, 0x1a, 255])
        );
        assert!(
            (0..20u32)
                .flat_map(|y| (24..48u32).map(move |x| (x, y)))
                .filter(|&(x, y)| at(x, y)[0] > 200)
                .count()
                > 10
        );

        let mut quad = crate::gpu::WgpuRenderer::new_offscreen(65, 3).unwrap();
        let mut vello =
            VelloDevice::new_with(quad.device().clone(), quad.queue().clone(), 65, 3).unwrap();
        let rows = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]];
        let strip = std::array::from_fn::<_, 3, _>(|y| DisplayItem::Rect {
            rect: Rect::new(0.0, y as f32, 65.0, 1.0),
            color: Color::rgb(rows[y][0], rows[y][1], rows[y][2]),
            radius: 0.0,
            border: None,
        });
        quad.draw(&[], &strip, &inr);
        vello.draw(&[], &strip, &inr);
        let exp: Vec<_> = rows.into_iter().flat_map(|r| r.repeat(65)).collect();
        assert_eq!(quad.read_offscreen().unwrap().2, exp);
        assert_eq!(vello.read_rgba8().unwrap(), exp);
    }
}
