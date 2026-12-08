//! GPU vello backend (feature `vello`): encodes the same `DisplayItem`
//! scene into a `vello::Scene` (rects as kurbo shapes, rounded rects via
//! `RoundedRect`, text as vector outlines from `TextSystem::glyph_outline`
//! when a shaping system is installed) and renders it to an offscreen
//! wgpu texture. Images use the same deterministic tint as the other
//! backends (placeholder parity — there is no texture upload path yet).

use irui_core::backend::{Frame, IRUIBackend};
use irui_core::core::*;
use irui_core::render::*;
use kurbo::{
    Affine, BezPath, Point as KPoint, Rect as KRect, RoundedRect, RoundedRectRadii, Shape,
};
use std::rc::Rc;
use vello::peniko::{Color as VkColor, Fill};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};

pub struct VelloDevice {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    texture: wgpu::Texture,
    surface: Option<wgpu::Surface<'static>>,
    config: Option<wgpu::SurfaceConfiguration>,
    blitter: Option<wgpu::util::TextureBlitter>,
    pub width: u32,
    pub height: u32,
    pub frames: u64,
    text: Option<Rc<dyn TextSystem>>,
}

fn target_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("irui-vello-target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn paint(c: Color) -> VkColor {
    VkColor::from_rgba8(c.r, c.g, c.b, c.a)
}

fn fill_shape(scene: &mut Scene, color: Color, shape: &impl Shape) {
    scene.fill(Fill::NonZero, Affine::IDENTITY, paint(color), None, shape);
}

fn fill_rect(scene: &mut Scene, rect: Rect, radius: f32, color: Color) {
    let kr = KRect::new(
        rect.x as f64,
        rect.y as f64,
        rect.right() as f64,
        rect.bottom() as f64,
    );
    if radius > 0.0 {
        let r = radius as f64;
        let rr = RoundedRect::new(
            kr.x0,
            kr.y0,
            kr.x1,
            kr.y1,
            RoundedRectRadii::new(r, r, r, r),
        );
        fill_shape(scene, color, &rr);
    } else {
        fill_shape(scene, color, &kr);
    }
}

/// Backend-neutral glyph outline -> kurbo path at `(x, baseline)`.
fn outline_path(cmds: &[OutlineCmd], x: f32, baseline: f32) -> BezPath {
    let p = |cx: f32, cy: f32| KPoint::new((x + cx) as f64, (baseline + cy) as f64);
    let mut path = BezPath::new();
    for c in cmds {
        match *c {
            OutlineCmd::MoveTo(cx, cy) => path.move_to(p(cx, cy)),
            OutlineCmd::LineTo(cx, cy) => path.line_to(p(cx, cy)),
            OutlineCmd::QuadTo(cx1, cy1, cx2, cy2) => {
                path.quad_to(p(cx1, cy1), p(cx2, cy2));
            }
            OutlineCmd::CubicTo(cx1, cy1, cx2, cy2, cx3, cy3) => {
                path.curve_to(p(cx1, cy1), p(cx2, cy2), p(cx3, cy3));
            }
            OutlineCmd::Close => path.close_path(),
        }
    }
    path
}

impl VelloDevice {
    /// Offscreen vello renderer on its own wgpu device.
    pub fn new_offscreen(width: u32, height: u32) -> Result<Self, String> {
        let descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        // Allow the Windows GPU probes to select a compiler and validation
        // settings without changing app defaults or coverage.
        #[cfg(test)]
        let descriptor = descriptor.with_env();
        let instance = wgpu::Instance::new(descriptor);
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .map_err(|e| format!("request_adapter failed: {e:?}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("irui-vello"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .map_err(|e| format!("request_device failed: {e:?}"))?;
        Self::new_with(device, queue, width, height)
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
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("request_adapter (surface) failed: {e:?}"))?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
                )
            })
            .ok_or("no non-srgb surface format for vello blit")?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("irui-vello"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .map_err(|e| format!("request_device failed: {e:?}"))?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: caps
                .present_modes
                .first()
                .copied()
                .unwrap_or(wgpu::PresentMode::Fifo),
            alpha_mode: caps
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &config);
        let blitter = wgpu::util::TextureBlitter::new(&device, format);
        let mut dev = Self::new_with(device, queue, width, height)?;
        dev.surface = Some(surface);
        dev.config = Some(config);
        dev.blitter = Some(blitter);
        Ok(dev)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
        self.texture = target_texture(&self.device, self.width, self.height);
        if let (Some(s), Some(cfg)) = (&self.surface, &mut self.config) {
            cfg.width = self.width;
            cfg.height = self.height;
            s.configure(&self.device, cfg);
        }
    }

    fn present(&self, src: &wgpu::TextureView) {
        let (Some(surface), Some(blitter)) = (&self.surface, &self.blitter) else {
            return;
        };
        match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let mut enc = self
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("irui-vello-blit"),
                    });
                blitter.copy(&self.device, &mut enc, src, &view);
                self.queue.submit(Some(enc.finish()));
                drop(view);
                self.queue.present(frame);
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                if let Some(cfg) = &self.config {
                    surface.configure(&self.device, cfg);
                }
            }
            _ => {}
        }
    }

    /// Install a text system; glyphs with vector outlines render as paths.
    pub fn set_text_system(&mut self, sys: Rc<dyn TextSystem>) {
        self.text = Some(sys);
    }

    /// Read back the offscreen target as RGBA8 rows (tightly packed).
    pub fn read_rgba8(&self) -> Result<Vec<u8>, String> {
        let (w, h) = (self.width, self.height);
        let row_pitch = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("irui-vello-readback"),
            size: (row_pitch * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("irui-vello-copy"),
            });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_pitch),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(enc.finish()));
        let (tx, rx) = std::sync::mpsc::channel();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match rx.try_recv() {
                Ok(Ok(())) => break,
                Ok(Err(e)) => return Err(format!("map failed: {e:?}")),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if std::time::Instant::now() > deadline {
                        return Err("readback timed out".into());
                    }
                    let _ = self.device.poll(wgpu::PollType::Poll);
                    std::thread::yield_now();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Err("map channel closed".into())
                }
            }
        }
        let mapped = buf.slice(..).get_mapped_range().expect("readback mapping");
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in mapped.chunks(row_pitch as usize) {
            out.extend_from_slice(&row[..(w * 4) as usize]);
        }
        drop(mapped);
        buf.unmap();
        Ok(out)
    }
}

impl GpuDevice for VelloDevice {
    fn draw(&mut self, _batches: &[Batch], items: &[DisplayItem], interner: &Interner) {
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
                        let t = 1.0;
                        for br in [
                            Rect::new(rect.x, rect.y, rect.w, t),
                            Rect::new(rect.x, rect.bottom() - t, rect.w, t),
                            Rect::new(rect.x, rect.y, t, rect.h),
                            Rect::new(rect.right() - t, rect.y, t, rect.h),
                        ] {
                            fill_rect(&mut scene, br, 0.0, *bc);
                        }
                    }
                }
                DisplayItem::Image { rect, path, radius } => {
                    // Same placeholder tint derivation as render.rs/gpu.rs.
                    let s = interner.resolve(*path);
                    let hs = fnv1a(0x811c_9dc5, s.as_bytes());
                    let tint = Color::rgb(
                        60 + (hs % 140) as u8,
                        60 + ((hs >> 8) % 140) as u8,
                        60 + ((hs >> 16) % 140) as u8,
                    );
                    fill_rect(&mut scene, *rect, *radius, tint);
                }
                DisplayItem::Text(t) => {
                    let Some(sys) = &self.text else {
                        if self.frames == 0 {
                            eprintln!("irui vello: Text items present but no text system installed (VelloDevice::set_text_system) - text skipped");
                        }
                        continue;
                    };
                    let s = interner.resolve(t.text);
                    let visual = visual_order(s);
                    let baseline = t.origin.y + t.size * 0.9;
                    let mut x = t.origin.x;
                    for ch in visual.chars() {
                        match sys.glyph_outline(ch, t.size) {
                            Some((adv, cmds)) => {
                                if !cmds.is_empty() {
                                    let path = outline_path(&cmds, x, baseline);
                                    fill_shape(&mut scene, t.color, &path);
                                }
                                x += adv;
                            }
                            None => {
                                x += char_advance(ch, t.size);
                            }
                        }
                    }
                }
            }
        }
        let view = self
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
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
        if self.surface.is_some() {
            self.present(&view);
        }
        self.frames += 1;
    }
}

/// Layer-4 contract (P1.4): delegates to `GpuDevice::draw`. Damage
/// rects are accepted but currently ignored — vello re-renders the
/// whole scene into its target texture per frame.
impl IRUIBackend for VelloDevice {
    type Error = String;
    type Input = irui_frontends::ui::FrameInput;
    fn render_frame(&mut self, frame: &Frame<'_>) -> Result<(), String> {
        GpuDevice::draw(self, frame.batches, frame.items, frame.interner);
        Ok(())
    }
    fn poll_events(&mut self, _out: &mut Vec<Self::Input>) -> Result<(), String> {
        // Events arrive via the push-based winit runner (see `runner`
        // in this crate); this device owns no event source.
        Ok(())
    }
}

#[cfg(feature = "shaped-text")]
#[cfg(test)]
mod tests {
    use super::*;
    use irui_layout::shaping::CosmicTextSystem;

    #[test]
    fn vello_gpu_renders_rect_and_vector_text() {
        let mut inr = Interner::new();
        let tid = inr.get_or_intern("A");
        let items = vec![
            DisplayItem::Rect {
                rect: Rect::new(0.0, 0.0, 20.0, 20.0),
                color: Color::rgb(200, 30, 30),
                radius: 4.0,
                border: None,
            },
            DisplayItem::Text(TextItem {
                origin: Point::new(24.0, 2.0),
                text: tid,
                size: 14.0,
                color: Color::WHITE,
            }),
        ];
        let mut dev = VelloDevice::new_offscreen(48, 20).expect("vello offscreen device");
        dev.set_text_system(Rc::new(CosmicTextSystem::new()));
        dev.draw(&[], &items, &inr);
        assert_eq!(dev.frames, 1);
        let px = dev.read_rgba8().expect("readback");
        let at = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * 48 + x) * 4) as usize;
            px[i..i + 4].try_into().unwrap()
        };
        assert_eq!(at(2, 2), [200, 30, 30, 255], "rounded-rect interior pixel");
        assert_eq!(at(47, 19), [0x14, 0x14, 0x1a, 255], "clear pixel");
        // 'A' outline path covers some pixels in the text cell (24..48, 0..20).
        let ink = (0..20u32)
            .flat_map(|y| (24..48u32).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let c = at(x, y);
                c[0] > 200 && c[1] > 200 && c[2] > 200
            })
            .count();
        assert!(ink > 10, "vector 'A' rendered ({ink} ink pixels)");
    }

    #[cfg(feature = "window")]
    #[test]
    fn vello_gpu_shares_quad_pipeline_device() {
        let inr = Interner::new();
        let items = vec![DisplayItem::Rect {
            rect: Rect::new(0.0, 0.0, 20.0, 20.0),
            color: Color::rgb(30, 30, 200),
            radius: 0.0,
            border: None,
        }];
        eprintln!("shared GPU test: creating quad renderer without timestamp queries");
        let quad = crate::gpu::WgpuRenderer::new_offscreen_without_timestamps(40, 20)
            .expect("quad renderer without timestamp features");
        assert!(!quad
            .device()
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY));
        eprintln!(
            "shared GPU test: creating Vello on {:?}",
            quad.device().adapter_info()
        );
        let mut dev = VelloDevice::new_with(quad.device().clone(), quad.queue().clone(), 40, 20)
            .expect("vello on shared device");
        eprintln!("shared GPU test: submitting draw");
        dev.draw(&[], &items, &inr);
        eprintln!("shared GPU test: waiting for draw before issuing readback");
        quad.device()
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(std::time::Duration::from_secs(10)),
            })
            .expect("shared draw completes before readback");
        eprintln!("shared GPU test: reading pixels");
        let px = dev.read_rgba8().expect("readback");
        assert_eq!(
            &px[0..4],
            &[30, 30, 200, 255],
            "rect pixel on shared device"
        );
        drop(px);
        eprintln!("shared GPU test: dropping Vello");
        drop(dev);
        eprintln!("shared GPU test: dropping quad renderer");
        drop(quad);
        eprintln!("shared GPU test: cleanup finished");
    }

    #[test]
    fn irui_backend_renders_offscreen_frame() {
        let inr = Interner::new();
        let items = vec![DisplayItem::Rect {
            rect: Rect::new(0.0, 0.0, 20.0, 20.0),
            color: Color::rgb(200, 30, 30),
            radius: 4.0,
            border: None,
        }];
        let mut dev = VelloDevice::new_offscreen(48, 20).expect("vello offscreen device");
        let frame = Frame {
            items: &items,
            batches: &batch(&items),
            interner: &inr,
            damage_rects: &[],
        };
        dev.render_frame(&frame).expect("render_frame");
        let mut events = Vec::new();
        dev.poll_events(&mut events).expect("poll_events");
        assert!(events.is_empty());
        let px = dev.read_rgba8().expect("readback");
        let i = ((2 * 48 + 2) * 4) as usize;
        assert_eq!(&px[i..i + 4], &[200, 30, 30, 255], "rect pixel via trait");
    }
}
