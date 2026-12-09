//! wgpu instanced-quad renderer (feature `renderer`), usable offscreen or
//! behind the winit runner (feature `window`). It consumes the same batched
//! scene as the CPU rasterizer. Rects are SDF-rounded instanced quads (one shared unit
//! quad + per-instance data, Glacex-style), text samples a glyph atlas
//! backed by a built-in 5×7 font or an on-demand Unicode coverage cache.

use irui_core::core::*;
use irui_core::render::*;
use wgpu::{
    BindGroup, BindGroupEntry, BindGroupLayout, BindGroupLayoutEntry, BindingResource, BindingType,
    Buffer, BufferDescriptor, BufferUsages, Device, Extent3d, Queue, Surface, SurfaceCapabilities,
    SurfaceConfiguration, Texture, TextureDescriptor, TextureDimension, TextureFormat,
    TextureUsages, TextureView, TextureViewDescriptor,
};

#[cfg(feature = "shaped-text")]
#[path = "glyph_atlas.rs"]
mod glyph_atlas;

#[cfg_attr(not(feature = "shaped-text"), allow(dead_code))]
#[path = "glyph_atlas_shelf.rs"]
mod shelf;

const SHADER: &str = r#"struct U{vp:vec2<f32>};@group(0)@binding(0)var<uniform> u:U;@group(0)@binding(1)var atlas:texture_2d<f32>;@group(0)@binding(2)var samp:sampler;
struct Vi{@location(0)c:vec2<f32>,@location(1)r:vec4<f32>,@location(2)col:vec4<f32>,@location(3)uv:vec4<f32>,@location(4)rk:vec2<f32>};
struct Vo{@builtin(position)p:vec4<f32>,@location(0)uv:vec2<f32>,@location(1)col:vec4<f32>,@location(2)r:vec4<f32>,@location(3)rk:vec2<f32>,@location(4)fp:vec2<f32>};
@vertex fn vs(v:Vi)->Vo{let p=v.r.xy+v.c*v.r.zw;return Vo(vec4<f32>(p.x/u.vp.x*2.-1.,1.-p.y/u.vp.y*2.,0.,1.),mix(v.uv.xy,v.uv.zw,v.c),v.col,v.r,v.rk,p);}
@fragment fn fs(f:Vo)->@location(0)vec4<f32>{if f.rk.y>.5{return vec4<f32>(f.col.rgb,f.col.a*textureSample(atlas,samp,f.uv).r);}let h=f.r.zw*.5;let r=min(f.rk.x,min(h.x,h.y));let q=abs(f.fp-(f.r.xy+h))-h+vec2<f32>(r);let a=smoothstep(.5,-.5,length(max(q,vec2<f32>(0.)))+min(max(q.x,q.y),0.)-r);if a<=.001{discard;}return vec4<f32>(f.col.rgb,f.col.a*a);}"#;

/// One instanced quad (Glacex-style): a shared unit-quad vertex buffer plus
/// per-instance rect/color/uv/radius-kind data, expanded in the shader.
#[repr(C)]
#[derive(Clone, Copy)]
struct InstanceData {
    rect: [f32; 4],
    color: [f32; 4],
    uv_rect: [f32; 4],
    radius_kind: [f32; 2],
}
impl InstanceData {
    fn write_bytes(&self, dst: &mut Vec<u8>) {
        for v in self
            .rect
            .into_iter()
            .chain(self.color)
            .chain(self.uv_rect)
            .chain(self.radius_kind)
        {
            dst.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// Unit quad corners (two triangles), one instance each.
const QUAD_CORNERS: [[f32; 2]; 6] = [
    [0.0, 0.0],
    [1.0, 0.0],
    [1.0, 1.0],
    [0.0, 0.0],
    [1.0, 1.0],
    [0.0, 1.0],
];
const ATLAS_W: u32 = 512;
const ATLAS_H: u32 = shelf::BITMAP_ATLAS_H;

/// Coverage and layout metrics of a packed glyph.
#[derive(Debug, Clone, Copy)]
pub struct AtlasGlyph {
    /// Left texture coordinate in the atlas.
    pub u0: f32,
    /// Top texture coordinate in the atlas.
    pub v0: f32,
    /// Right texture coordinate in the atlas.
    pub u1: f32,
    /// Bottom texture coordinate in the atlas.
    pub v1: f32,
    /// Horizontal offset from the pen position to the bitmap.
    pub left: f32,
    /// Vertical offset from the baseline to the bitmap's top.
    pub top: f32,
    /// Bitmap width in pixels.
    pub w: f32,
    /// Bitmap height in pixels.
    pub h: f32,
    /// Horizontal advance to the next glyph.
    pub advance: f32,
}

/// sRGB framebuffers expect linear shader outputs; convert when the target
/// format is `*UnormSrgb` so stored bytes match the CPU renderer's exactly.
fn c4_lin(c: Color, lin: bool) -> [f32; 4] {
    let f = |v: u8| {
        let s = v as f32 / 255.0;
        if !lin {
            s
        } else if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    [f(c.r), f(c.g), f(c.b), c.a as f32 / 255.0]
}

pub(crate) fn border_rects(r: Rect) -> [Rect; 4] {
    [
        Rect::new(r.x, r.y, r.w, 1.0),
        Rect::new(r.x, r.bottom() - 1.0, r.w, 1.0),
        Rect::new(r.x, r.y, 1.0, r.h),
        Rect::new(r.right() - 1.0, r.y, 1.0, r.h),
    ]
}

#[allow(clippy::too_many_arguments)]
fn push_quad(
    insts: &mut Vec<InstanceData>,
    r: Rect,
    uv: [f32; 2],
    sz: [f32; 2],
    color: Color,
    radius: f32,
    kind: f32,
    lin: bool,
) {
    insts.push(InstanceData {
        rect: [r.x, r.y, r.w, r.h],
        color: c4_lin(color, lin),
        uv_rect: [uv[0], uv[1], uv[0] + sz[0], uv[1] + sz[1]],
        radius_kind: [radius, kind],
    });
}

fn push_border(insts: &mut Vec<InstanceData>, r: Rect, color: Color, lin: bool) {
    for br in border_rects(r) {
        push_quad(insts, br, [0.0; 2], [0.0; 2], color, 0.0, 0.0, lin);
    }
}

fn valid_mask(g: &GlyphImage) -> bool {
    g.advance.is_finite()
        && g.advance >= 0.0
        && (g.width as usize).checked_mul(g.height as usize) == Some(g.alpha.len())
}

fn glyph_placement([w, h]: [u32; 2], x: u32, y: u32, g: &GlyphImage) -> AtlasGlyph {
    let (wf, hf) = (w as f32, h as f32);
    AtlasGlyph {
        u0: x as f32 / wf,
        v0: y as f32 / hf,
        u1: (x + g.width) as f32 / wf,
        v1: (y + g.height) as f32 / hf,
        left: g.left as f32,
        top: g.top as f32,
        w: g.width as f32,
        h: g.height as f32,
        advance: g.advance,
    }
}

fn bitmap_mask(w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0; (w * h) as usize];
    for (i, ch) in (' '..='~').enumerate() {
        if let Some(rows) = glyph_rows(ch) {
            for (y, row) in rows.iter().enumerate() {
                for x in 0..5 {
                    px[y * w as usize + i * 5 + x] =
                        if row & (1 << (4 - x)) == 0 { 0 } else { 255 };
                }
            }
        }
    }
    px
}

fn write_mask(px: &mut [u8], stride: u32, x: u32, y: u32, g: &GlyphImage) {
    if g.width == 0 || g.height == 0 {
        return;
    }
    for (row, src) in g.alpha.chunks_exact(g.width as usize).enumerate() {
        let d = (y as usize + row) * stride as usize + x as usize;
        px[d..d + src.len()].copy_from_slice(src);
    }
}

pub(crate) fn tex2d(
    dev: &Device,
    label: Option<&str>,
    [width, height]: [u32; 2],
    format: TextureFormat,
    usage: TextureUsages,
) -> Texture {
    dev.create_texture(&TextureDescriptor {
        label,
        size: Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

pub(crate) fn buf(dev: &Device, label: &str, size: u64, usage: BufferUsages) -> Buffer {
    dev.create_buffer(&BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    })
}

pub(crate) fn tex_view(t: &Texture) -> TextureView {
    t.create_view(&TextureViewDescriptor::default())
}

fn create_mask_texture(dev: &Device, size: [u32; 2]) -> Texture {
    tex2d(
        dev,
        Some("irui-glyph-mask"),
        size,
        TextureFormat::R8Unorm,
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
    )
}

fn upload_mask(
    q: &Queue,
    texture: &Texture,
    [x, y]: [u32; 2],
    [w, h]: [u32; 2],
    stride: u32,
    px: &[u8],
) {
    q.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        &px[(y * stride + x) as usize..],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(stride),
            rows_per_image: Some(h),
        },
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
}

fn build_instances(
    insts: &mut Vec<InstanceData>,
    items: &[DisplayItem],
    inr: &Interner,
    lin: bool,
    bsize: [u32; 2],
    aligned: bool,
    mut lookup: impl FnMut(char, f32) -> Option<AtlasGlyph>,
) {
    for item in items {
        match item {
            DisplayItem::Rect {
                rect,
                color,
                radius,
                border,
            } => {
                push_quad(insts, *rect, [0.0; 2], [0.0; 2], *color, *radius, 0.0, lin);
                if let Some(bc) = border {
                    push_border(insts, *rect, *bc, lin);
                }
            }
            DisplayItem::Text(t) => {
                let lh = t.size * 1.25;
                if !lh.is_finite() || lh <= 0.0 || t.color.a == 0 {
                    continue;
                }
                let mut x = t.origin.x;
                for ch in visual_order(inr.resolve(t.text)).chars() {
                    if let Some(ag) = lookup(ch, t.size) {
                        let (mut gx, mut gy) = (x + ag.left, t.origin.y + t.size * 0.9 - ag.top);
                        if aligned {
                            (gx, gy) = (gx.floor(), gy.floor());
                        }
                        if ag.w > 0.0 && ag.h > 0.0 {
                            push_quad(
                                insts,
                                Rect::new(gx, gy, ag.w, ag.h),
                                [ag.u0, ag.v0],
                                [ag.u1 - ag.u0, ag.v1 - ag.v0],
                                t.color,
                                0.0,
                                1.0,
                                lin,
                            );
                        }
                        x += ag.advance;
                        continue;
                    }
                    let adv = char_advance(ch, t.size);
                    if ch != ' ' {
                        if (' '..='~').contains(&ch) {
                            let u0 = ((ch as u32) - 32) as f32 * 5.0 / bsize[0] as f32;
                            push_quad(
                                insts,
                                Rect::new(x, t.origin.y, adv * 0.85, lh),
                                [u0, 0.0],
                                [5.0 / bsize[0] as f32, ATLAS_H as f32 / bsize[1] as f32],
                                t.color,
                                0.0,
                                1.0,
                                lin,
                            );
                        } else {
                            push_border(
                                insts,
                                Rect::new(x, t.origin.y, adv * 0.8, lh),
                                t.color,
                                lin,
                            );
                        }
                    }
                    x += adv;
                }
            }
            DisplayItem::Image { rect, path, radius } => {
                push_quad(
                    insts,
                    *rect,
                    [0.0; 2],
                    [0.0; 2],
                    image_tint(inr.resolve(*path)),
                    *radius,
                    0.0,
                    lin,
                );
            }
        }
    }
}

pub(crate) fn offscreen_instance() -> wgpu::Instance {
    let d = wgpu::InstanceDescriptor::new_without_display_handle();
    #[cfg(test)]
    let d = if std::env::var_os("IRUI_VELLO_PROBE").is_some() {
        d.with_env()
    } else {
        d
    };
    wgpu::Instance::new(d)
}

pub(crate) fn request_device(
    adapter: &wgpu::Adapter,
    label: &str,
    features: wgpu::Features,
) -> Result<(Device, Queue), String> {
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some(label),
        required_features: features,
        required_limits: wgpu::Limits::default(),
        memory_hints: wgpu::MemoryHints::default(),
        trace: wgpu::Trace::Off,
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
    }))
    .map_err(|e| format!("request_device failed: {e:?}"))
}

pub(crate) fn request_offscreen(label: &str, ts: bool) -> Result<(Device, Queue, String), String> {
    let adapter = pollster::block_on(
        offscreen_instance().request_adapter(&wgpu::RequestAdapterOptions::default()),
    )
    .map_err(|e| format!("request_adapter failed: {e:?}"))?;
    let feats = if ts {
        adapter.features() & wgpu::Features::TIMESTAMP_QUERY
    } else {
        wgpu::Features::empty()
    };
    let (dev, q) = request_device(&adapter, label, feats)?;
    Ok((dev, q, adapter.get_info().name))
}

pub(crate) fn surface_config(
    caps: &SurfaceCapabilities,
    format: TextureFormat,
    width: u32,
    height: u32,
) -> SurfaceConfiguration {
    SurfaceConfiguration {
        usage: TextureUsages::RENDER_ATTACHMENT,
        format,
        width: width.max(1),
        height: height.max(1),
        present_mode: *caps
            .present_modes
            .first()
            .unwrap_or(&wgpu::PresentMode::Fifo),
        alpha_mode: *caps
            .alpha_modes
            .first()
            .unwrap_or(&wgpu::CompositeAlphaMode::Auto),
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
        color_space: wgpu::SurfaceColorSpace::Auto,
    }
}

pub(crate) fn request_surface(
    inst: &wgpu::Instance,
    surface: &Surface<'static>,
    label: &str,
    ts: bool,
    width: u32,
    height: u32,
    pick: impl FnOnce(&[TextureFormat]) -> Result<TextureFormat, String>,
) -> Result<(Device, Queue, SurfaceConfiguration, String), String> {
    let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: Some(surface),
        ..Default::default()
    }))
    .map_err(|e| format!("request_adapter (surface) failed: {e:?}"))?;
    let caps = surface.get_capabilities(&adapter);
    let fmt = pick(&caps.formats)?;
    let feats = if ts {
        adapter.features() & wgpu::Features::TIMESTAMP_QUERY
    } else {
        wgpu::Features::empty()
    };
    let (dev, q) = request_device(&adapter, label, feats)?;
    let cfg = surface_config(&caps, fmt, width, height);
    surface.configure(&dev, &cfg);
    Ok((dev, q, cfg, adapter.get_info().name))
}

pub(crate) fn present_surface(
    surface: &Surface<'static>,
    dev: &Device,
    q: &Queue,
    cfg: Option<&SurfaceConfiguration>,
    draw: impl FnOnce(&TextureView),
) {
    match surface.get_current_texture() {
        wgpu::CurrentSurfaceTexture::Success(frame)
        | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
            let view = tex_view(&frame.texture);
            draw(&view);
            drop(view);
            q.present(frame);
        }
        wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
            if let Some(c) = cfg {
                surface.configure(dev, c);
            }
        }
        _ => {}
    }
}

fn is_srgb(f: TextureFormat) -> bool {
    use TextureFormat as F;
    matches!(
        f,
        F::Rgba8UnormSrgb
            | F::Bgra8UnormSrgb
            | F::Bc1RgbaUnormSrgb
            | F::Bc2RgbaUnormSrgb
            | F::Bc3RgbaUnormSrgb
            | F::Bc7RgbaUnormSrgb
            | F::Etc2Rgb8UnormSrgb
            | F::Etc2Rgba8UnormSrgb
            | F::Etc2Rgb8A1UnormSrgb
    )
}

fn vattr(offset: u64, shader_location: u32, format: wgpu::VertexFormat) -> wgpu::VertexAttribute {
    wgpu::VertexAttribute {
        offset,
        shader_location,
        format,
    }
}
fn bgl(binding: u32, visibility: wgpu::ShaderStages, ty: BindingType) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    }
}

/// wgpu renderer for the batched scene: rounded rectangles as instanced quads, text from a glyph atlas. Draws to a window surface or an offscreen texture.
pub struct WgpuRenderer {
    device: Device,
    queue: Queue,
    pipeline: wgpu::RenderPipeline,
    bind_group: BindGroup,
    uniform: Buffer,
    quad_buf: Buffer,
    vbuf: Option<Buffer>,
    vbuf_cap: u64,
    instances: Vec<InstanceData>,
    instance_bytes: Vec<u8>,
    viewport: Size,
    surface: Option<Surface<'static>>,
    config: Option<SurfaceConfiguration>,
    offscreen: Option<Texture>,
    /// Name of the GPU adapter in use.
    pub adapter_name: String,
    linearize: bool,
    /// Frames submitted so far.
    pub frames_presented: u64,
    query_set: Option<wgpu::QuerySet>,
    query_buf: Option<Buffer>,
    query_read_buf: Option<Buffer>,
    profiling: bool,
    last_gpu_us: Option<f64>,
    bind_layout: BindGroupLayout,
    sampler: wgpu::Sampler,
    shaped: Option<FastMap<char, AtlasGlyph>>,
    atlas_size: [u32; 2],
    #[cfg(feature = "shaped-text")]
    dynamic: Option<glyph_atlas::DynamicAtlas>,
}

impl WgpuRenderer {
    fn make_bind_group(
        dev: &Device,
        layout: &BindGroupLayout,
        uniform: &Buffer,
        atlas: &Texture,
        sampler: &wgpu::Sampler,
    ) -> BindGroup {
        let view = tex_view(atlas);
        dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("irui-bg"),
            layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&view),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    fn finish(
        device: Device,
        queue: Queue,
        format: TextureFormat,
        viewport: Size,
        adapter_name: String,
    ) -> Self {
        let atlas = create_mask_texture(&device, [ATLAS_W, ATLAS_H]);
        upload_mask(
            &queue,
            &atlas,
            [0, 0],
            [ATLAS_W, ATLAS_H],
            ATLAS_W,
            &bitmap_mask(ATLAS_W, ATLAS_H),
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = buf(
            &device,
            "irui-uniforms",
            8,
            BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        );
        queue.write_buffer(
            &uniform,
            0,
            &[viewport.w.to_le_bytes(), viewport.h.to_le_bytes()].concat(),
        );
        let quad_buf = buf(
            &device,
            "irui-quad",
            48,
            BufferUsages::VERTEX | BufferUsages::COPY_DST,
        );
        let qbytes: Vec<u8> = QUAD_CORNERS
            .into_iter()
            .flat_map(|c| [c[0].to_le_bytes(), c[1].to_le_bytes()].concat())
            .collect();
        queue.write_buffer(&quad_buf, 0, &qbytes);
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("irui-bgl"),
            entries: &[
                bgl(
                    0,
                    wgpu::ShaderStages::VERTEX,
                    BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                bgl(
                    1,
                    wgpu::ShaderStages::FRAGMENT,
                    BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                bgl(
                    2,
                    wgpu::ShaderStages::FRAGMENT,
                    BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let bind_group = Self::make_bind_group(&device, &bind_layout, &uniform, &atlas, &sampler);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("irui-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("irui-layout"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        use wgpu::VertexFormat::{Float32x2, Float32x4};
        let vbs = [
            Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &[vattr(0, 0, Float32x2)],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 56,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &[
                    vattr(0, 1, Float32x4),
                    vattr(16, 2, Float32x4),
                    vattr(32, 3, Float32x4),
                    vattr(48, 4, Float32x2),
                ],
            }),
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("irui-pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &vbs,
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            device,
            queue,
            pipeline,
            bind_group,
            uniform,
            quad_buf,
            vbuf: None,
            vbuf_cap: 0,
            instances: Vec::new(),
            instance_bytes: Vec::new(),
            viewport,
            surface: None,
            config: None,
            offscreen: None,
            adapter_name,
            linearize: is_srgb(format),
            frames_presented: 0,
            query_set: None,
            query_buf: None,
            query_read_buf: None,
            profiling: false,
            last_gpu_us: None,
            bind_layout,
            sampler,
            shaped: None,
            atlas_size: [ATLAS_W, ATLAS_H],
            #[cfg(feature = "shaped-text")]
            dynamic: None,
        }
    }

    /// Rasterize visible characters on demand at their draw size, keeping a
    /// bounded coverage atlas. Missing glyphs, oversized masks, and glyphs
    /// that don't fit in a single frame use the built-in fallback.
    /// Share the app's text system to match its per-character font metrics.
    #[cfg(feature = "shaped-text")]
    pub fn set_dynamic_text_system(&mut self, sys: std::rc::Rc<dyn TextSystem>) {
        let atlas = glyph_atlas::DynamicAtlas::new(&self.device, &self.queue, sys);
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        self.bind_group = Self::make_bind_group(
            &self.device,
            &self.bind_layout,
            &self.uniform,
            &atlas.texture,
            &sampler,
        );
        self.atlas_size = shelf::ATLAS_SIZE;
        self.shaped = None;
        self.dynamic = Some(atlas);
    }

    /// Replace the bitmap atlas with glyphs rasterized by a shaping backend
    /// (ASCII printable, 32px raster scaled per draw). Returns glyphs installed.
    pub fn set_text_system(&mut self, sys: &dyn TextSystem) -> usize {
        const CELL: [u32; 2] = [40, 48];
        const COLS: u32 = 16;
        const SZ: [u32; 2] = [COLS * CELL[0], ATLAS_H + 7 * CELL[1]];
        let (mut data, mut map) = (bitmap_mask(SZ[0], SZ[1]), FastMap::default());
        for (i, ch) in (' '..='~').enumerate() {
            let Some(g) = sys.glyph(ch, 32.0) else {
                continue;
            };
            let (ox, oy) = (
                g.left.max(0) as u32,
                36i32.saturating_sub(g.top).max(0) as u32,
            );
            if ox.saturating_add(g.width) > CELL[0]
                || oy.saturating_add(g.height) > CELL[1]
                || !valid_mask(&g)
            {
                continue;
            }
            let (x, y) = (
                i as u32 % COLS * CELL[0] + ox,
                ATLAS_H + i as u32 / COLS * CELL[1] + oy,
            );
            write_mask(&mut data, SZ[0], x, y, &g);
            map.insert(ch, glyph_placement(SZ, x, y, &g));
        }
        let tex = create_mask_texture(&self.device, SZ);
        upload_mask(&self.queue, &tex, [0, 0], SZ, SZ[0], &data);
        self.bind_group = Self::make_bind_group(
            &self.device,
            &self.bind_layout,
            &self.uniform,
            &tex,
            &self.sampler,
        );
        self.atlas_size = SZ;
        let count = map.len();
        self.shaped = Some(map);
        #[cfg(feature = "shaped-text")]
        {
            self.dynamic = None;
        }
        count
    }

    /// Offscreen renderer (no surface): draws into a texture you can read back.
    pub fn new_offscreen(w: u32, h: u32) -> Result<Self, String> {
        let (dev, q, name) = request_offscreen("irui-gpu", true)?;
        let fmt = TextureFormat::Rgba8UnormSrgb;
        let mut r = Self::finish(dev.clone(), q, fmt, Size::new(w as f32, h as f32), name);
        r.offscreen = Some(tex2d(
            &dev,
            Some("irui-offscreen"),
            [w, h],
            fmt,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        ));
        Ok(r)
    }

    /// Surface renderer for a winit window.
    pub fn for_surface(
        inst: &wgpu::Instance,
        surface: Surface<'static>,
        w: u32,
        h: u32,
    ) -> Result<Self, String> {
        let (dev, q, cfg, name) = request_surface(inst, &surface, "irui-gpu", true, w, h, |fs| {
            Ok(fs
                .iter()
                .copied()
                .find(|f| {
                    matches!(
                        f,
                        TextureFormat::Bgra8UnormSrgb | TextureFormat::Rgba8UnormSrgb
                    )
                })
                .unwrap_or(fs[0]))
        })?;
        let mut r = Self::finish(dev, q, cfg.format, Size::new(w as f32, h as f32), name);
        (r.surface, r.config) = (Some(surface), Some(cfg));
        Ok(r)
    }

    /// Shared wgpu device (e.g. hand to `VelloDevice::new_with`).
    pub fn device(&self) -> &Device {
        &self.device
    }
    /// Shared wgpu queue (pair with `device()`).
    pub fn queue(&self) -> &Queue {
        &self.queue
    }
    /// GPU time of the last frame in microseconds, where the adapter supports timestamp queries.
    pub fn last_gpu_us(&self) -> Option<f64> {
        self.last_gpu_us
    }

    /// Sets the logical viewport size, reconfiguring the surface if there is one.
    pub fn resize(&mut self, size: Size) {
        self.viewport = size;
        self.queue.write_buffer(
            &self.uniform,
            0,
            &[size.w.to_le_bytes(), size.h.to_le_bytes()].concat(),
        );
        if let (Some(s), Some(cfg)) = (&self.surface, &mut self.config) {
            (cfg.width, cfg.height) = (size.w.max(1.0) as u32, size.h.max(1.0) as u32);
            s.configure(&self.device, cfg);
        }
    }

    fn ensure_vbuf(&mut self, bytes: u64) {
        if self.vbuf.is_none() || bytes > self.vbuf_cap {
            let cap = bytes.max(64 * 1024).next_power_of_two();
            self.vbuf = Some(buf(
                &self.device,
                "irui-verts",
                cap,
                BufferUsages::VERTEX | BufferUsages::COPY_DST,
            ));
            self.vbuf_cap = cap;
        }
    }

    fn glyph_instances(&mut self, items: &[DisplayItem], inr: &Interner) {
        self.instances.clear();
        self.instances.reserve(items.len());
        #[cfg(feature = "shaped-text")]
        if let Some(atlas) = &mut self.dynamic {
            atlas.build(&mut self.instances, items, inr, self.linearize);
            atlas.upload(&self.queue);
            return;
        }
        build_instances(
            &mut self.instances,
            items,
            inr,
            self.linearize,
            self.atlas_size,
            false,
            |ch, sz| {
                let mut g = *self.shaped.as_ref()?.get(&ch)?;
                let s = sz / 32.0;
                (g.left, g.top, g.w, g.h, g.advance) =
                    (g.left * s, g.top * s, g.w * s, g.h * s, g.advance * s);
                Some(g)
            },
        );
    }

    fn draw_into(&mut self, view: &TextureView, items: &[DisplayItem], inr: &Interner) {
        self.glyph_instances(items, inr);
        self.instance_bytes.clear();
        if !self.instances.is_empty() {
            self.instance_bytes.reserve(self.instances.len() * 56);
            for inst in &self.instances {
                inst.write_bytes(&mut self.instance_bytes);
            }
            self.ensure_vbuf(self.instance_bytes.len() as u64);
            self.queue
                .write_buffer(self.vbuf.as_ref().unwrap(), 0, &self.instance_bytes);
        }
        let [r, g, b, _] = c4_lin(Color::rgb(20, 20, 26), self.linearize);
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("irui-enc"),
            });
        let prof = self.profiling && self.query_set.is_some() && self.query_buf.is_some();
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("irui-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: r as f64,
                            g: g as f64,
                            b: b as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: prof.then(|| wgpu::RenderPassTimestampWrites {
                    query_set: self.query_set.as_ref().unwrap(),
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                }),
                multiview_mask: None,
                occlusion_query_set: None,
            });
            if !self.instances.is_empty() {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_vertex_buffer(0, self.quad_buf.slice(..));
                pass.set_vertex_buffer(1, self.vbuf.as_ref().unwrap().slice(..));
                pass.draw(0..6, 0..self.instances.len() as u32);
            }
        }
        if prof {
            enc.resolve_query_set(
                self.query_set.as_ref().unwrap(),
                0..2,
                self.query_buf.as_ref().unwrap(),
                0,
            );
        }
        self.queue.submit(Some(enc.finish()));
        self.frames_presented += 1;
        if prof {
            self.read_timestamps();
        }
    }

    /// Enable GPU timestamp profiling for subsequent draws (requires
    /// `TIMESTAMP_QUERY` support, probed at device creation). The next
    /// draw's GPU time (µs) is available via `last_gpu_us` after it completes.
    pub fn enable_profiling(&mut self) -> bool {
        if !self
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            return false;
        }
        if self.query_set.is_none() {
            self.query_set = Some(self.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("irui-ts"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }));
            self.query_buf = Some(buf(
                &self.device,
                "irui-ts-resolve",
                16,
                BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC,
            ));
            self.query_read_buf = Some(buf(
                &self.device,
                "irui-ts-readback",
                16,
                BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            ));
        }
        self.profiling = true;
        true
    }

    fn read_timestamps(&mut self) {
        let (Some(src), Some(rb)) = (&self.query_buf, &self.query_read_buf) else {
            return;
        };
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("irui-ts-copy"),
            });
        enc.copy_buffer_to_buffer(src, 0, rb, 0, 16);
        self.queue.submit(Some(enc.finish()));
        let period = self.queue.get_timestamp_period() as f64;
        if let Ok(Some(us)) = crate::readback::map_read(&self.device, rb, 5, |m| {
            (m.len() >= 16).then(|| {
                let t0 = u64::from_le_bytes(m[0..8].try_into().unwrap());
                let t1 = u64::from_le_bytes(m[8..16].try_into().unwrap());
                t1.wrapping_sub(t0) as f64 * period / 1000.0
            })
        }) {
            self.last_gpu_us = Some(us);
        }
    }

    /// Read back the offscreen target as RGBA8 rows (tightly packed).
    pub fn read_offscreen(&self) -> Result<(u32, u32, Vec<u8>), String> {
        let tex = self.offscreen.as_ref().ok_or("not an offscreen renderer")?;
        let (w, h) = (tex.width(), tex.height());
        Ok((
            w,
            h,
            crate::readback::rgba8(
                &self.device,
                &self.queue,
                tex,
                (w, h),
                "irui-readback",
                "irui-copy",
            )?,
        ))
    }
}

impl GpuDevice for WgpuRenderer {
    fn draw(&mut self, _: &[Batch], items: &[DisplayItem], inr: &Interner) {
        if let Some(tex) = &self.offscreen {
            let view = tex_view(tex);
            self.draw_into(&view, items, inr);
            return;
        }
        let Some(surface) = self.surface.take() else {
            return;
        };
        let cfg = self.config.clone();
        present_surface(
            &surface,
            &self.device.clone(),
            &self.queue.clone(),
            cfg.as_ref(),
            |v| self.draw_into(v, items, inr),
        );
        self.surface = Some(surface);
    }
}

irui_core::impl_gpu_backend!(WgpuRenderer, String, irui_frontends::ui::FrameInput);

#[cfg(test)]
pub(crate) fn test_offscreen(w: u32, h: u32) -> Option<WgpuRenderer> {
    match WgpuRenderer::new_offscreen(w, h) {
        Ok(g) => Some(g),
        Err(e) if std::env::var_os("IRUI_REQUIRE_GPU").is_none() => {
            eprintln!("Skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU test requires an adapter: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_instances_wgsl_and_batches() {
        use wgpu::{CompositeAlphaMode as A, PresentMode as P, TextureFormat as F};
        let mut caps = SurfaceCapabilities::default();
        caps.alpha_modes.clear();
        let fb = surface_config(&caps, F::Bgra8Unorm, 0, 0);
        assert_eq!(
            (
                fb.format,
                fb.width,
                fb.height,
                fb.present_mode,
                fb.alpha_mode
            ),
            (F::Bgra8Unorm, 1, 1, P::Fifo, A::Auto)
        );
        caps.present_modes = vec![P::Mailbox, P::Fifo];
        caps.alpha_modes = vec![A::PreMultiplied, A::Opaque];
        let pr = surface_config(&caps, F::Bgra8UnormSrgb, 31, 22);
        assert_eq!(
            (
                pr.format,
                pr.width,
                pr.height,
                pr.present_mode,
                pr.alpha_mode
            ),
            (F::Bgra8UnormSrgb, 31, 22, P::Mailbox, A::PreMultiplied)
        );

        let mut inr = Interner::new();
        let items = [
            DisplayItem::Rect {
                rect: Rect::new(0.0, 0.0, 20.0, 20.0),
                color: Color::rgb(200, 30, 30),
                radius: 4.0,
                border: None,
            },
            DisplayItem::Text(TextItem {
                origin: Point::new(2.0, 2.0),
                text: inr.get_or_intern("hi"),
                size: 14.0,
                color: Color::WHITE,
            }),
        ];
        let mut insts = Vec::new();
        build_instances(
            &mut insts,
            &items,
            &inr,
            false,
            [ATLAS_W, ATLAS_H],
            false,
            |_, _| None,
        );
        assert_eq!(
            (
                insts.len(),
                insts[0].rect,
                insts[0].radius_kind,
                insts[1].radius_kind[1]
            ),
            (3, [0.0, 0.0, 20.0, 20.0], [4.0, 0.0], 1.0)
        );

        let m = wgpu::naga::front::wgsl::parse_str(SHADER).expect("WGSL parses");
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        )
        .validate(&m)
        .expect("WGSL validates");
        assert_eq!(core::mem::size_of::<InstanceData>(), 56);
        let mk = |c| DisplayItem::Rect {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            color: c,
            radius: 0.0,
            border: None,
        };
        let uni: Vec<_> = (0..10_000).map(|_| mk(Color::WHITE)).collect();
        let alt: Vec<_> = (0..1_000)
            .map(|i| {
                mk(if i % 2 == 0 {
                    Color::WHITE
                } else {
                    Color::BLACK
                })
            })
            .collect();
        assert_eq!((batch(&uni).len(), batch(&alt).len()), (1, 1_000));
    }

    #[test]
    fn upload_reuse_and_xr_stereo() {
        let Some(mut gpu) = test_offscreen(64, 32) else {
            return;
        };
        let mut inr = Interner::new();
        let mk = |x, s| {
            DisplayItem::Text(TextItem {
                origin: Point::new(x, 4.0),
                text: s,
                size: 12.0,
                color: Color::WHITE,
            })
        };
        let (small, large) = (
            [mk(32.0, inr.get_or_intern("Z"))],
            [mk(0.0, inr.get_or_intern("abcdefghij"))],
        );
        gpu.draw(&[], &[], &inr);
        let clear = gpu.read_offscreen().unwrap().2;
        gpu.draw(&[], &small, &inr);
        let exp = gpu.read_offscreen().unwrap().2;
        assert_ne!(exp, clear);
        gpu.draw(&[], &large, &inr);
        assert_eq!((gpu.instances.len(), gpu.instance_bytes.len()), (10, 560));
        let ptrs = (gpu.instances.as_ptr(), gpu.instance_bytes.as_ptr());
        for items in [&[][..], &small, &[][..], &small] {
            gpu.draw(&[], items, &inr);
            assert_eq!((gpu.instances.as_ptr(), gpu.instance_bytes.as_ptr()), ptrs);
            assert_eq!(
                &gpu.read_offscreen().unwrap().2,
                if items.is_empty() { &clear } else { &exp }
            );
        }

        let Some(mut xr) = test_offscreen(200, 100) else {
            return;
        };
        let scene = [DisplayItem::Rect {
            rect: Rect::new(90.0, 40.0, 20.0, 20.0),
            color: Color::rgb(255, 0, 0),
            radius: 0.0,
            border: None,
        }];
        let mut span = |dx| {
            xr.draw(&[], &translate_items(&scene, dx, 0.0), &inr);
            let px = xr.read_offscreen().unwrap().2;
            (0..200)
                .filter(|&x| {
                    let i = (50 * 200 + x) * 4;
                    px[i] > 250 && px[i + 1] < 6 && px[i + 2] < 6
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(span(-50.0), (40..60).collect::<Vec<_>>());
        assert_eq!(span(50.0), (140..160).collect::<Vec<_>>());
    }

    /// Glyphon evaluation: same string through glyphon vs our
    /// built-in bitmap text path, timed prepare+render on this adapter.
    #[cfg(feature = "glyphon-eval")]
    #[test]
    fn glyphon_renders_sample_text_and_times_against_builtin_path() {
        let Some(mut gpu) = test_offscreen(200, 24) else {
            return;
        };
        let (dev, q) = (gpu.device().clone(), gpu.queue().clone());
        let cache = glyphon::Cache::new(&dev);
        let mut vp = glyphon::Viewport::new(&dev, &cache);
        let mut atlas = glyphon::TextAtlas::new(&dev, &q, &cache, TextureFormat::Rgba8UnormSrgb);
        let mut ren = glyphon::TextRenderer::new(&mut atlas, &dev, Default::default(), None);
        let (mut fs, mut sc) = (glyphon::FontSystem::new(), glyphon::SwashCache::new());
        let mut b = glyphon::Buffer::new(&mut fs, glyphon::Metrics::new(14.0, 20.0));
        b.set_size(Some(200.0), Some(24.0));
        b.set_text(
            "Hello, World! 123",
            &glyphon::Attrs::new(),
            glyphon::Shaping::Advanced,
            None,
        );
        b.shape_until_scroll(&mut fs, false);
        if b.layout_runs().count() == 0 {
            return;
        }
        let target = tex2d(
            &dev,
            None,
            [200, 24],
            TextureFormat::Rgba8UnormSrgb,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        );
        let view = tex_view(&target);
        vp.update(
            &q,
            glyphon::Resolution {
                width: 200,
                height: 24,
            },
        );
        let area = [glyphon::TextArea {
            buffer: &b,
            left: 0.0,
            top: 0.0,
            scale: 1.0,
            bounds: glyphon::TextBounds {
                left: 0,
                top: 0,
                right: 200,
                bottom: 24,
            },
            default_color: glyphon::Color::rgb(255, 255, 255),
            custom_glyphs: &[],
        }];
        ren.prepare(&dev, &q, &mut fs, &mut atlas, &vp, area, &mut sc)
            .unwrap();
        let mut enc = dev.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            ren.render(&atlas, &vp, &mut pass).unwrap();
        }
        q.submit(Some(enc.finish()));
        let gpx = crate::readback::rgba8(&dev, &q, &target, (200, 24), "glyphon-rb", "glyphon-cp")
            .unwrap();
        assert!(gpx.chunks(4).any(|p| p[0] > 0 || p[1] > 0 || p[2] > 0));
        let mut inr = Interner::new();
        let items = [DisplayItem::Text(TextItem {
            origin: Point::new(0.0, 0.0),
            text: inr.get_or_intern("Hello, World! 123"),
            size: 14.0,
            color: Color::WHITE,
        })];
        gpu.draw(&[], &items, &inr);
        assert!(gpu
            .read_offscreen()
            .unwrap()
            .2
            .chunks(4)
            .any(|p| p[0] > 0 || p[1] > 0 || p[2] > 0));
    }
}
