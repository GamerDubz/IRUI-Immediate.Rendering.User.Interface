//! Real window + GPU backend (feature `window`): winit event loop feeding
//! `FrameInput`, and a wgpu renderer consuming the same batched scene as the
//! CPU rasterizer. Rects are SDF-rounded instanced quads (one shared unit
//! quad + per-instance data, Glacex-style), text samples a glyph atlas
//! backed by a built-in 5×7 font or an on-demand Unicode coverage cache.

use crate::core::*;
use crate::render::*;
use crate::ui::{App, FrameInput, Program};
use std::sync::Arc;

#[cfg(feature = "shaped-text")]
#[path = "gpu/glyph_atlas.rs"]
mod glyph_atlas;

const SHADER: &str = r#"
struct Uniforms { viewport: vec2<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VsIn {
    @location(0) corner: vec2<f32>,
    @location(1) rect: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) uv_rect: vec4<f32>,
    @location(4) radius_kind: vec2<f32>,
};
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) rect: vec4<f32>,
    @location(3) radius_kind: vec2<f32>,
    @location(4) frag_pos: vec2<f32>,
};

@vertex
fn vs(v: VsIn) -> VsOut {
    let pos = v.rect.xy + v.corner * v.rect.zw;
    var o: VsOut;
    o.clip = vec4<f32>(pos.x / u.viewport.x * 2.0 - 1.0, 1.0 - pos.y / u.viewport.y * 2.0, 0.0, 1.0);
    o.uv = mix(v.uv_rect.xy, v.uv_rect.zw, v.corner);
    o.color = v.color;
    o.rect = v.rect;
    o.radius_kind = v.radius_kind;
    o.frag_pos = pos;
    return o;
}

fn sd_round_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs(f: VsOut) -> @location(0) vec4<f32> {
    if f.radius_kind.y > 0.5 {
        let tex = textureSample(atlas, samp, f.uv);
        return vec4<f32>(f.color.rgb, f.color.a * tex.r);
    }
    let half = f.rect.zw * 0.5;
    let center = f.rect.xy + half;
    let r = min(f.radius_kind.x, min(half.x, half.y));
    let d = sd_round_box(f.frag_pos - center, half, r);
    let a = smoothstep(0.5, -0.5, d);
    if a <= 0.001 { discard; }
    return vec4<f32>(f.color.rgb, f.color.a * a);
}
"#;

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
    fn bytes(&self) -> [u8; 56] {
        let mut out = [0u8; 56];
        let put = |out: &mut [u8; 56], off: usize, vals: &[f32]| {
            for (i, v) in vals.iter().enumerate() {
                let o = off + i * 4;
                out[o..o + 4].copy_from_slice(&v.to_le_bytes());
            }
        };
        put(&mut out, 0, &self.rect);
        put(&mut out, 16, &self.color);
        put(&mut out, 32, &self.uv_rect);
        put(&mut out, 48, &self.radius_kind);
        out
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

/// sRGB framebuffers expect linear shader outputs; convert when the target
/// format is `*UnormSrgb` so stored bytes match the CPU renderer's exactly.
fn c4_lin(c: Color, linearize: bool) -> [f32; 4] {
    let f = |v: u8| {
        let s = v as f32 / 255.0;
        if linearize {
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        } else {
            s
        }
    };
    [f(c.r), f(c.g), f(c.b), c.a as f32 / 255.0]
}

#[allow(clippy::too_many_arguments)]
fn push_quad(
    insts: &mut Vec<InstanceData>,
    rect: Rect,
    uv: [f32; 2],
    uv_size: [f32; 2],
    color: Color,
    radius: f32,
    kind: f32,
    linearize: bool,
) {
    insts.push(InstanceData {
        rect: [rect.x, rect.y, rect.w, rect.h],
        color: c4_lin(color, linearize),
        uv_rect: [uv[0], uv[1], uv[0] + uv_size[0], uv[1] + uv_size[1]],
        radius_kind: [radius, kind],
    });
}

const ATLAS_W: u32 = 512;
const ATLAS_H: u32 = 7;

/// Coverage and layout metrics of a packed glyph.
#[derive(Debug, Clone, Copy)]
pub struct AtlasGlyph {
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
    pub left: f32,
    pub top: f32,
    pub w: f32,
    pub h: f32,
    pub advance: f32,
}

fn valid_mask(g: &GlyphImage) -> bool {
    g.advance.is_finite()
        && g.advance >= 0.0
        && (g.width as usize).checked_mul(g.height as usize) == Some(g.alpha.len())
}

fn glyph_placement(size: [u32; 2], x: u32, y: u32, g: &GlyphImage) -> AtlasGlyph {
    let [w, h] = size.map(|n| n as f32);
    AtlasGlyph {
        u0: x as f32 / w,
        v0: y as f32 / h,
        u1: (x + g.width) as f32 / w,
        v1: (y + g.height) as f32 / h,
        left: g.left as f32,
        top: g.top as f32,
        w: g.width as f32,
        h: g.height as f32,
        advance: g.advance,
    }
}

fn bitmap_mask(w: u32, h: u32) -> Vec<u8> {
    let mut pixels = vec![0; (w * h) as usize];
    for (i, ch) in (' '..='~').enumerate() {
        if let Some(rows) = glyph_rows(ch) {
            for (y, row) in rows.iter().enumerate() {
                for x in 0..5 {
                    pixels[y * w as usize + i * 5 + x] =
                        if row & (1 << (4 - x)) == 0 { 0 } else { 255 };
                }
            }
        }
    }
    pixels
}

fn write_mask(pixels: &mut [u8], stride: u32, x: u32, y: u32, g: &GlyphImage) {
    if g.width == 0 || g.height == 0 {
        return;
    }
    for (row, src) in g.alpha.chunks_exact(g.width as usize).enumerate() {
        let dst = (y as usize + row) * stride as usize + x as usize;
        pixels[dst..dst + src.len()].copy_from_slice(src);
    }
}

fn create_mask_texture(device: &wgpu::Device, [width, height]: [u32; 2]) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("irui-glyph-mask"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn upload_mask(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    [x, y]: [u32; 2],
    [width, height]: [u32; 2],
    stride: u32,
    pixels: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        &pixels[(y * stride + x) as usize..],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(stride),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

fn build_instances(
    insts: &mut Vec<InstanceData>,
    items: &[DisplayItem],
    interner: &Interner,
    linearize: bool,
    bitmap_size: [u32; 2],
    pixel_aligned: bool,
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
                push_quad(
                    insts,
                    *rect,
                    [0.0, 0.0],
                    [0.0, 0.0],
                    *color,
                    *radius,
                    0.0,
                    linearize,
                );
                if let Some(bc) = border {
                    let t = 1.0;
                    for br in [
                        Rect::new(rect.x, rect.y, rect.w, t),
                        Rect::new(rect.x, rect.bottom() - t, rect.w, t),
                        Rect::new(rect.x, rect.y, t, rect.h),
                        Rect::new(rect.right() - t, rect.y, t, rect.h),
                    ] {
                        push_quad(insts, br, [0.0, 0.0], [0.0, 0.0], *bc, 0.0, 0.0, linearize);
                    }
                }
            }
            DisplayItem::Text(t) => {
                let line_h = t.size * 1.25;
                if !line_h.is_finite() || line_h <= 0.0 || t.color.a == 0 {
                    continue;
                }
                let visual = visual_order(interner.resolve(t.text));
                let mut x = t.origin.x;
                for ch in visual.chars() {
                    if let Some(ag) = lookup(ch, t.size) {
                        let baseline = t.origin.y + t.size * 0.9;
                        let mut gx = x + ag.left;
                        let mut gy = baseline - ag.top;
                        if pixel_aligned {
                            // CPU places one texel per pixel, clipping before
                            // truncation. Flooring also handles negative bearings.
                            gx = gx.floor();
                            gy = gy.floor();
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
                                linearize,
                            );
                        }
                        x += ag.advance;
                        continue;
                    }
                    let adv = char_advance(ch, t.size);
                    if ch == ' ' {
                        x += adv;
                        continue;
                    }
                    if (' '..='~').contains(&ch) {
                        let idx = (ch as u32) - 32;
                        let u0 = idx as f32 * 5.0 / bitmap_size[0] as f32;
                        let qw = adv * 0.85;
                        push_quad(
                            insts,
                            Rect::new(x, t.origin.y, qw, line_h),
                            [u0, 0.0],
                            [
                                5.0 / bitmap_size[0] as f32,
                                ATLAS_H as f32 / bitmap_size[1] as f32,
                            ],
                            t.color,
                            0.0,
                            1.0,
                            linearize,
                        );
                    } else {
                        // hollow block, matching the CPU fallback shape
                        let br = Rect::new(x, t.origin.y, adv * 0.8, line_h);
                        for edge in [
                            Rect::new(br.x, br.y, br.w, 1.0),
                            Rect::new(br.x, br.bottom() - 1.0, br.w, 1.0),
                            Rect::new(br.x, br.y, 1.0, br.h),
                            Rect::new(br.right() - 1.0, br.y, 1.0, br.h),
                        ] {
                            push_quad(
                                insts,
                                edge,
                                [0.0, 0.0],
                                [0.0, 0.0],
                                t.color,
                                0.0,
                                0.0,
                                linearize,
                            );
                        }
                    }
                    x += adv;
                }
            }
            DisplayItem::Image { rect, path, radius } => {
                // must match the CPU tint derivation in render.rs
                let s = interner.resolve(*path);
                let h = fnv1a(0x811c_9dc5, s.as_bytes());
                let tint = Color::rgb(
                    60 + (h % 140) as u8,
                    60 + ((h >> 8) % 140) as u8,
                    60 + ((h >> 16) % 140) as u8,
                );
                push_quad(
                    insts,
                    *rect,
                    [0.0, 0.0],
                    [0.0, 0.0],
                    tint,
                    *radius,
                    0.0,
                    linearize,
                );
            }
        }
    }
}

fn timestamp_if_supported(adapter: &wgpu::Adapter) -> wgpu::Features {
    if adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
        wgpu::Features::TIMESTAMP_QUERY
    } else {
        wgpu::Features::empty()
    }
}

fn is_srgb_format(f: wgpu::TextureFormat) -> bool {
    use wgpu::TextureFormat as F;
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

pub struct WgpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    quad_buf: wgpu::Buffer,
    vbuf: Option<wgpu::Buffer>,
    vbuf_cap: u64,
    viewport: Size,
    surface: Option<wgpu::Surface<'static>>,
    config: Option<wgpu::SurfaceConfiguration>,
    offscreen: Option<wgpu::Texture>,
    pub adapter_name: String,
    linearize: bool,
    pub frames_presented: u64,
    query_set: Option<wgpu::QuerySet>,
    query_buf: Option<wgpu::Buffer>,
    query_read_buf: Option<wgpu::Buffer>,
    profiling: bool,
    last_gpu_us: Option<f64>,
    bind_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    shaped: Option<FastMap<char, AtlasGlyph>>,
    atlas_size: [u32; 2],
    #[cfg(feature = "shaped-text")]
    dynamic: Option<glyph_atlas::DynamicAtlas>,
}

impl WgpuRenderer {
    fn finish(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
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
        let atlas_view = atlas.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("irui-uniforms"),
            size: 8,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(
            &uniform,
            0,
            &[viewport.w.to_le_bytes(), viewport.h.to_le_bytes()].concat(),
        );
        let quad_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("irui-quad"),
            size: 48,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        {
            let mut bytes = Vec::with_capacity(48);
            for c in QUAD_CORNERS {
                bytes.extend_from_slice(&c[0].to_le_bytes());
                bytes.extend_from_slice(&c[1].to_le_bytes());
            }
            queue.write_buffer(&quad_buf, 0, &bytes);
        }
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("irui-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("irui-bg"),
            layout: &bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("irui-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("irui-layout"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let vertex_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &[wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x2,
                }],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 56,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &[
                    wgpu::VertexAttribute {
                        offset: 0,
                        shader_location: 1,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                    wgpu::VertexAttribute {
                        offset: 16,
                        shader_location: 2,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                    wgpu::VertexAttribute {
                        offset: 32,
                        shader_location: 3,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                    wgpu::VertexAttribute {
                        offset: 48,
                        shader_location: 4,
                        format: wgpu::VertexFormat::Float32x2,
                    },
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
                buffers: &vertex_buffers,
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
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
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
            viewport,
            surface: None,
            config: None,
            offscreen: None,
            adapter_name,
            linearize: is_srgb_format(format),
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

    fn bind_atlas(&mut self, atlas: &wgpu::Texture, sampler: &wgpu::Sampler) {
        let view = atlas.create_view(&wgpu::TextureViewDescriptor::default());
        self.bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("irui-bg"),
            layout: &self.bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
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
        self.bind_atlas(&atlas.texture, &sampler);
        self.atlas_size = glyph_atlas::ATLAS_SIZE;
        self.shaped = None;
        self.dynamic = Some(atlas);
    }

    /// Replace the bitmap atlas with glyphs rasterized by a shaping backend
    /// (ASCII printable, 32px raster scaled per draw). Returns glyphs installed.
    pub fn set_text_system(&mut self, sys: &dyn TextSystem) -> usize {
        const PX: f32 = 32.0;
        const CELL_W: u32 = 40;
        const CELL_H: u32 = 48;
        const COLS: u32 = 16;
        const TW: u32 = COLS * CELL_W;
        const TH: u32 = ATLAS_H + 7 * CELL_H;
        const BASELINE: i32 = 36;
        let mut data = bitmap_mask(TW, TH);
        let mut map = FastMap::default();
        for (i, ch) in (' '..='~').enumerate() {
            let Some(g) = sys.glyph(ch, PX) else { continue };
            let off_x = g.left.max(0) as u32;
            let off_y = BASELINE.saturating_sub(g.top).max(0) as u32;
            if off_x.saturating_add(g.width) > CELL_W
                || off_y.saturating_add(g.height) > CELL_H
                || !valid_mask(&g)
            {
                continue;
            }
            let x = i as u32 % COLS * CELL_W + off_x;
            let y = ATLAS_H + i as u32 / COLS * CELL_H + off_y;
            write_mask(&mut data, TW, x, y, &g);
            map.insert(ch, glyph_placement([TW, TH], x, y, &g));
        }
        let size = [TW, TH];
        let texture = create_mask_texture(&self.device, size);
        upload_mask(&self.queue, &texture, [0, 0], size, TW, &data);
        self.bind_atlas(&texture, &self.sampler.clone());
        self.atlas_size = size;
        let count = map.len();
        self.shaped = Some(map);
        #[cfg(feature = "shaped-text")]
        {
            self.dynamic = None;
        }
        count
    }

    /// Offscreen renderer (no surface): draws into a texture you can read back.
    pub fn new_offscreen(width: u32, height: u32) -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .map_err(|e| format!("request_adapter failed: {e:?}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("irui-gpu"),
            required_features: timestamp_if_supported(&adapter),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .map_err(|e| format!("request_device failed: {e:?}"))?;
        let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut r = Self::finish(
            device.clone(),
            queue,
            fmt,
            Size::new(width as f32, height as f32),
            adapter.get_info().name.clone(),
        );
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("irui-offscreen"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        r.offscreen = Some(tex);
        Ok(r)
    }

    /// Surface renderer for a winit window.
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
                    wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
                )
            })
            .unwrap_or(caps.formats[0]);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("irui-gpu"),
            required_features: timestamp_if_supported(&adapter),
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
        let mut r = Self::finish(
            device,
            queue,
            format,
            Size::new(width as f32, height as f32),
            adapter.get_info().name.clone(),
        );
        r.surface = Some(surface);
        r.config = Some(config);
        Ok(r)
    }

    /// Shared wgpu device (e.g. hand to `VelloDevice::new_with`).
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Shared wgpu queue (pair with `device()`).
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub fn resize(&mut self, size: Size) {
        self.viewport = size;
        self.queue.write_buffer(
            &self.uniform,
            0,
            &[size.w.to_le_bytes(), size.h.to_le_bytes()].concat(),
        );
        if let (Some(s), Some(cfg)) = (&self.surface, &mut self.config) {
            cfg.width = size.w.max(1.0) as u32;
            cfg.height = size.h.max(1.0) as u32;
            s.configure(&self.device, cfg);
        }
    }

    fn ensure_vbuf(&mut self, bytes: u64) {
        if self.vbuf.is_none() || bytes > self.vbuf_cap {
            let cap = (bytes.max(64 * 1024)).next_power_of_two();
            self.vbuf = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("irui-verts"),
                size: cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.vbuf_cap = cap;
        }
    }

    fn glyph_instances(
        &mut self,
        insts: &mut Vec<InstanceData>,
        items: &[DisplayItem],
        interner: &Interner,
    ) {
        #[cfg(feature = "shaped-text")]
        if let Some(atlas) = &mut self.dynamic {
            atlas.build(insts, items, interner, self.linearize);
            atlas.upload(&self.queue);
            return;
        }
        build_instances(
            insts,
            items,
            interner,
            self.linearize,
            self.atlas_size,
            false,
            |ch, size| {
                let mut g = *self.shaped.as_ref()?.get(&ch)?;
                let scale = size / 32.0;
                g.left *= scale;
                g.top *= scale;
                g.w *= scale;
                g.h *= scale;
                g.advance *= scale;
                Some(g)
            },
        );
    }

    fn draw_into(&mut self, view: &wgpu::TextureView, items: &[DisplayItem], interner: &Interner) {
        let mut insts = Vec::with_capacity(items.len());
        self.glyph_instances(&mut insts, items, interner);
        if !insts.is_empty() {
            let mut bytes = Vec::with_capacity(insts.len() * 56);
            for v in &insts {
                bytes.extend_from_slice(&v.bytes());
            }
            self.ensure_vbuf(bytes.len() as u64);
            self.queue
                .write_buffer(self.vbuf.as_ref().unwrap(), 0, &bytes);
        }
        let [r, g, b, _] = c4_lin(Color::rgb(20, 20, 26), self.linearize);
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("irui-enc"),
            });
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
                timestamp_writes: match (&self.query_set, self.profiling) {
                    (Some(qs), true) => Some(wgpu::RenderPassTimestampWrites {
                        query_set: qs,
                        beginning_of_pass_write_index: Some(0),
                        end_of_pass_write_index: Some(1),
                    }),
                    _ => None,
                },
                multiview_mask: None,
                occlusion_query_set: None,
            });
            if !insts.is_empty() {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_vertex_buffer(0, self.quad_buf.slice(..));
                pass.set_vertex_buffer(1, self.vbuf.as_ref().unwrap().slice(..));
                pass.draw(0..6, 0..insts.len() as u32);
            }
        }
        let profiling = self.profiling && self.query_set.is_some() && self.query_buf.is_some();
        if profiling {
            enc.resolve_query_set(
                self.query_set.as_ref().unwrap(),
                0..2,
                self.query_buf.as_ref().unwrap(),
                0,
            );
        }
        self.queue.submit(Some(enc.finish()));
        self.frames_presented += 1;
        if profiling {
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
            self.query_buf = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("irui-ts-resolve"),
                size: 16,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }));
            self.query_read_buf = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("irui-ts-readback"),
                size: 16,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        self.profiling = true;
        true
    }

    pub fn last_gpu_us(&self) -> Option<f64> {
        self.last_gpu_us
    }

    fn read_timestamps(&mut self) {
        let (Some(src), Some(buf)) = (&self.query_buf, &self.query_read_buf) else {
            return;
        };
        {
            let mut enc = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("irui-ts-copy"),
                });
            enc.copy_buffer_to_buffer(src, 0, buf, 0, 16);
            self.queue.submit(Some(enc.finish()));
        }
        let buf = buf.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match rx.try_recv() {
                Ok(Ok(())) => break,
                Ok(Err(_)) => return,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if std::time::Instant::now() > deadline {
                        return;
                    }
                    let _ = self.device.poll(wgpu::PollType::Poll);
                    std::thread::yield_now();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
            }
        }
        let period = self.queue.get_timestamp_period();
        let mapped = buf
            .slice(..)
            .get_mapped_range()
            .expect("timestamp readback");
        if mapped.len() >= 16 {
            let t0 = u64::from_le_bytes(mapped[0..8].try_into().unwrap());
            let t1 = u64::from_le_bytes(mapped[8..16].try_into().unwrap());
            self.last_gpu_us = Some((t1.wrapping_sub(t0)) as f64 * period as f64 / 1000.0);
        }
        drop(mapped);
        buf.unmap();
    }

    /// Read back the offscreen target as RGBA8 rows (tightly packed).
    pub fn read_offscreen(&self) -> Result<(u32, u32, Vec<u8>), String> {
        let tex = self.offscreen.as_ref().ok_or("not an offscreen renderer")?;
        let (w, h) = (tex.width(), tex.height());
        let row_pitch = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("irui-readback"),
            size: (row_pitch * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("irui-copy"),
            });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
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
        Ok((w, h, out))
    }
}

impl GpuDevice for WgpuRenderer {
    fn draw(&mut self, _batches: &[Batch], items: &[DisplayItem], interner: &Interner) {
        if let Some(tex) = &self.offscreen {
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            self.draw_into(&view, items, interner);
            return;
        }
        let Some(surface) = &self.surface else { return };
        match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                self.draw_into(&view, items, interner);
                drop(view);
                self.queue.present(frame);
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                if let (Some(s), Some(cfg)) = (&self.surface, &self.config) {
                    s.configure(&self.device, cfg);
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- winit runner

use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowAttributes, WindowId};

/// User event posted by the signal waker (see `register_wakeup`): a
/// `Signal::set` from any thread wakes the loop to request a redraw, so idle
/// apps sleep in `ControlFlow::Wait` instead of spinning view+hash.
#[derive(Debug)]
pub struct IruiWake;

#[deprecated(note = "Use IruiWake instead")]
pub use IruiWake as FusionWake;

/// Internal event-loop user event: signal wakeups + (optionally) AccessKit
/// adapter events delivered through the loop proxy.
#[derive(Debug)]
pub enum RunnerEvent {
    Wake,
    #[cfg(feature = "accesskit-winit")]
    A11y(accesskit_winit::Event),
}

#[cfg(feature = "accesskit-winit")]
impl From<accesskit_winit::Event> for RunnerEvent {
    fn from(ev: accesskit_winit::Event) -> Self {
        RunnerEvent::A11y(ev)
    }
}

// Match FrameInput's physical-pixel coordinates for touchpads and convert
// discrete wheel lines into a short, predictable distance.
fn wheel_pixels(delta: winit::event::MouseScrollDelta) -> f32 {
    use winit::event::MouseScrollDelta;
    match delta {
        MouseScrollDelta::LineDelta(_, y) => -y * 28.0,
        MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
    }
}

struct Runner<P: Program> {
    model: Option<P::Model>,
    title: String,
    size: Size,
    app: Option<App<P>>,
    window: Option<Arc<Window>>,
    renderer: Option<WgpuRenderer>,
    mouse: Option<Point>,
    mouse_down: bool,
    click_edge: bool,
    scroll_y: f32,
    text: String,
    backspace: bool,
    /// Set from `IRUI_SMOKE_SECONDS`: exit after this long (smoke runs).
    deadline: Option<std::time::Instant>,
    waker_registered: bool,
    proxy: Option<winit::event_loop::EventLoopProxy<RunnerEvent>>,
    #[cfg(feature = "ui-events-winit")]
    reducer: ui_events_winit::WindowEventReducer,
    #[cfg(feature = "ui-events-winit")]
    ui_input: crate::input::UiEventsInput,
    #[cfg(feature = "accesskit-winit")]
    adapter: Option<accesskit_winit::Adapter>,
    #[cfg(feature = "accesskit-winit")]
    pending_click: Option<NodeId>,
    modifiers: winit::keyboard::ModifiersState,
    pending_paste: Option<String>,
    pending_key: Option<crate::core::KeyAction>,
    pending_comp: Option<String>,
    pending_commit: Option<String>,
}

impl<P: Program> Runner<P> {
    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

impl<P: Program> ApplicationHandler<RunnerEvent> for Runner<P> {
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: RunnerEvent) {
        match event {
            RunnerEvent::Wake => self.request_redraw(),
            #[cfg(feature = "accesskit-winit")]
            RunnerEvent::A11y(ev) => {
                use accesskit_winit::WindowEvent as A11yEvent;
                match ev.window_event {
                    A11yEvent::InitialTreeRequested => {
                        if let (Some(app), Some(adapter)) = (&self.app, &mut self.adapter) {
                            let upd = crate::extend::build_accesskit_tree_update(app);
                            adapter.update_if_active(move || upd);
                        }
                    }
                    A11yEvent::ActionRequested(req) => match req.action {
                        accesskit::Action::Click => {
                            self.pending_click = Some(req.target_node.0);
                            self.request_redraw();
                        }
                        accesskit::Action::Focus => {
                            if let Some(app) = &mut self.app {
                                app.set_focus_by_id(Some(req.target_node.0));
                            }
                            self.request_redraw();
                        }
                        _ => {}
                    },
                    A11yEvent::AccessibilityDeactivated => {}
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(d) = self.deadline {
            if std::time::Instant::now() >= d {
                event_loop.exit();
                return;
            }
            // Poll mode + periodic redraw so the deadline is observed and the
            // surface keeps presenting during smoke runs.
            self.request_redraw();
            return;
        }
        // Sleep until the app's next scheduled wakeup (animation/timer), if
        // any; the deadline expiry itself produces a redraw.
        match self.app.as_ref().and_then(|a| a.wake_deadline()) {
            Some(t) => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(t));
                if std::time::Instant::now() >= t {
                    self.request_redraw();
                }
            }
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.waker_registered {
            self.waker_registered = true;
            if let Some(proxy) = self.proxy.clone() {
                let _ = event_loop;
                crate::core::register_wakeup(move || {
                    let _ = proxy.send_event(RunnerEvent::Wake);
                });
            }
        }
        let size = self.size;
        let mut attrs = WindowAttributes::default()
            .with_title(self.title.clone())
            .with_inner_size(winit::dpi::PhysicalSize::new(size.w as u32, size.h as u32));
        if self.deadline.is_some() {
            // Smoke runs: raise above other windows so captures see the surface.
            attrs = attrs.with_window_level(winit::window::WindowLevel::AlwaysOnTop);
        }
        #[cfg(feature = "accesskit-winit")]
        {
            // AccessKit adapter must be created before first show.
            attrs = attrs.with_visible(false);
        }
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                eprintln!("irui: failed to create window: {e}");
                event_loop.exit();
                return;
            }
        };
        let phys = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = match instance.create_surface(window.clone()) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("irui: create_surface failed: {e:?}");
                event_loop.exit();
                return;
            }
        };
        match WgpuRenderer::for_surface(&instance, surface, phys.width, phys.height) {
            Ok(mut r) => {
                r.resize(Size::new(phys.width as f32, phys.height as f32));
                println!(
                    "irui windowed: adapter={:?} surface={}x{} deadline={:?}",
                    r.adapter_name,
                    phys.width,
                    phys.height,
                    self.deadline.is_some()
                );
                self.renderer = Some(r);
            }
            Err(e) => {
                eprintln!("irui: wgpu init failed: {e}");
                event_loop.exit();
                return;
            }
        }
        self.app = Some(App::new(
            self.model.take().expect("model set once"),
            Size::new(phys.width as f32, phys.height as f32),
        ));
        #[cfg(feature = "shaped-text")]
        {
            let sys = std::rc::Rc::new(crate::shaping::CosmicTextSystem::new());
            if let Some(app) = &mut self.app {
                app.set_text_system(sys.clone());
            }
            if let Some(renderer) = &mut self.renderer {
                renderer.set_dynamic_text_system(sys);
            }
        }
        #[cfg(feature = "accesskit-winit")]
        {
            if let Some(proxy) = self.proxy.clone() {
                let mut adapter =
                    accesskit_winit::Adapter::with_event_loop_proxy(event_loop, &window, proxy);
                if let (Some(app), Some(renderer)) = (&mut self.app, &mut self.renderer) {
                    let _ = app.frame_with(&FrameInput::default(), renderer);
                    let upd = crate::extend::build_accesskit_tree_update(app);
                    adapter.update_if_active(move || upd);
                }
                self.adapter = Some(adapter);
                println!("irui windowed: accesskit adapter installed");
            }
            window.set_visible(true);
        }
        self.window = Some(window);
        self.request_redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        #[cfg(feature = "accesskit-winit")]
        if let (Some(adapter), Some(window)) = (&mut self.adapter, &self.window) {
            adapter.process_event(window, &event);
        }
        #[cfg(feature = "ui-events-winit")]
        {
            let sf = self
                .window
                .as_ref()
                .map(|w| w.scale_factor())
                .unwrap_or(1.0);
            if let Some(ui_events_winit::WindowEventTranslation::Pointer(ev)) =
                self.reducer.reduce(sf, &event)
            {
                self.ui_input.on_pointer_event(&ev);
            }
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(s) => {
                if s.width == 0 || s.height == 0 {
                    return;
                }
                let size = Size::new(s.width as f32, s.height as f32);
                if let Some(app) = &mut self.app {
                    app.resize(size);
                }
                if let Some(r) = &mut self.renderer {
                    r.resize(size);
                }
                self.request_redraw();
            }
            WindowEvent::CursorLeft { .. } => self.mouse = None,
            WindowEvent::MouseWheel { delta, .. } => {
                if self.mouse.is_some() {
                    self.scroll_y += wheel_pixels(delta);
                    self.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = Some(Point::new(position.x as f32, position.y as f32));
                self.request_redraw();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                self.mouse_down = true;
                self.click_edge = true;
                self.request_redraw();
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.mouse_down = false;
                self.request_redraw();
            }
            WindowEvent::KeyboardInput { event: key, .. } => {
                use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
                if key.state != ElementState::Pressed {
                    return;
                }
                if key.logical_key == Key::Named(NamedKey::Escape) {
                    event_loop.exit();
                    return;
                }
                if key.physical_key == PhysicalKey::Code(KeyCode::Backspace) {
                    self.backspace = true;
                }
                self.pending_key = match key.physical_key {
                    PhysicalKey::Code(KeyCode::Tab) => Some(if self.modifiers.shift_key() {
                        crate::core::KeyAction::BackTab
                    } else {
                        crate::core::KeyAction::Tab
                    }),
                    PhysicalKey::Code(KeyCode::ArrowLeft) => Some(crate::core::KeyAction::Left),
                    PhysicalKey::Code(KeyCode::ArrowRight) => Some(crate::core::KeyAction::Right),
                    PhysicalKey::Code(KeyCode::Home) => Some(crate::core::KeyAction::Home),
                    PhysicalKey::Code(KeyCode::End) => Some(crate::core::KeyAction::End),
                    PhysicalKey::Code(KeyCode::Delete) => Some(crate::core::KeyAction::Delete),
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) if !key.repeat => {
                        Some(crate::core::KeyAction::Enter)
                    }
                    PhysicalKey::Code(KeyCode::Space) if !key.repeat => {
                        Some(crate::core::KeyAction::Space)
                    }
                    _ => None,
                };
                #[cfg(feature = "clipboard")]
                if key.physical_key == PhysicalKey::Code(KeyCode::KeyV)
                    && self.modifiers.control_key()
                {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        if let Ok(text) = cb.get_text() {
                            self.pending_paste = Some(text);
                        }
                    }
                }
                if let Some(t) = &key.text {
                    for ch in t.chars() {
                        if ch == '\n' || !ch.is_control() {
                            self.text.push(ch);
                        }
                    }
                }
                self.request_redraw();
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
            }
            WindowEvent::Ime(ime) => {
                use winit::event::Ime;
                match ime {
                    Ime::Commit(s) => {
                        self.pending_commit = Some(s);
                        self.pending_comp = None;
                    }
                    Ime::Preedit(s, _) if s.is_empty() => self.pending_comp = None,
                    Ime::Preedit(s, _) => self.pending_comp = Some(s),
                    _ => {}
                }
                self.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let (Some(app), Some(renderer)) = (&mut self.app, &mut self.renderer) else {
                    return;
                };
                let (mouse, click_edge) = (self.mouse, self.click_edge);
                #[cfg(feature = "ui-events-winit")]
                let (mouse, click_edge, mouse_down) = {
                    let acc = self.ui_input.take();
                    (
                        acc.mouse.or(mouse),
                        click_edge || acc.click_edge,
                        acc.mouse_down,
                    )
                };
                #[cfg(not(feature = "ui-events-winit"))]
                let mouse_down = self.mouse_down;
                let mouse = if self.scroll_y != 0.0 {
                    self.mouse
                } else {
                    mouse
                };
                let input = FrameInput {
                    mouse,
                    click_edge,
                    mouse_down,
                    scroll_y: std::mem::take(&mut self.scroll_y),
                    text: std::mem::take(&mut self.text),
                    backspace: self.backspace,
                    paste: self.pending_paste.take(),
                    ime_composition: self.pending_comp.clone(),
                    ime_commit: self.pending_commit.take(),
                    key: self.pending_key.take(),
                    #[cfg(feature = "accesskit-winit")]
                    access_click: self.pending_click.take(),
                    #[cfg(not(feature = "accesskit-winit"))]
                    access_click: None,
                };
                self.click_edge = false;
                self.backspace = false;
                app.frame_with(&input, renderer);
                #[cfg(feature = "accesskit-winit")]
                if self.adapter.is_some() {
                    let upd = crate::extend::build_accesskit_tree_update(app);
                    if let Some(adapter) = &mut self.adapter {
                        adapter.update_if_active(move || upd);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Open a real window and run the Elm loop until closed. Coordinates are
/// physical pixels (text sizes are in device pixels; scale-factor handling is
/// the caller's `App::resize`).
pub fn run_windowed<P: Program>(
    model: P::Model,
    title: &str,
    size: Size,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut runner = Runner::<P> {
        model: Some(model),
        title: title.to_owned(),
        size,
        app: None,
        window: None,
        renderer: None,
        mouse: None,
        mouse_down: false,
        click_edge: false,
        scroll_y: 0.0,
        text: String::new(),
        backspace: false,
        deadline: std::env::var("IRUI_SMOKE_SECONDS")
            .or_else(|_| std::env::var("FUSION_SMOKE_SECONDS"))
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .map(|s| std::time::Instant::now() + std::time::Duration::from_secs_f64(s)),
        waker_registered: false,
        proxy: None,
        #[cfg(feature = "accesskit-winit")]
        adapter: None,
        #[cfg(feature = "accesskit-winit")]
        pending_click: None,
        #[cfg(feature = "ui-events-winit")]
        reducer: ui_events_winit::WindowEventReducer::default(),
        #[cfg(feature = "ui-events-winit")]
        ui_input: crate::input::UiEventsInput::new(),
        modifiers: winit::keyboard::ModifiersState::empty(),
        pending_paste: None,
        pending_key: None,
        pending_comp: None,
        pending_commit: None,
    };
    let event_loop = EventLoop::<RunnerEvent>::with_user_event().build()?;
    runner.proxy = Some(event_loop.create_proxy());
    if runner.deadline.is_some() {
        event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);
    }
    event_loop.run_app(&mut runner)?;
    Ok(())
}

// ---------------------------------------------------------------- CPU window (softbuffer)

// A surface buffer of age 1 already contains the last presented frame.
// Older/new buffers still need all pixels populated before submission.
#[cfg(feature = "softbuffer")]
fn prepare_cpu_present(
    target: &mut [u32],
    source: &[u32],
    size: (u32, u32),
    age: u8,
    force_full: bool,
    damage: &[Rect],
) -> Vec<softbuffer::Rect> {
    use std::num::NonZeroU32;
    let (width, height) = size;
    let mut rectangles = Vec::new();
    if !force_full {
        for r in damage {
            if ![r.x, r.y, r.right(), r.bottom()]
                .iter()
                .all(|v| v.is_finite())
            {
                rectangles.clear();
                break;
            }
            // Match the rasterizer's coverage: floor the origin, ceil the
            // right/bottom, then clip to the actual framebuffer dimensions.
            let (x, y) = ((r.x as u32).min(width), (r.y as u32).min(height));
            let right = (r.right().ceil() as u32).min(width);
            let bottom = (r.bottom().ceil() as u32).min(height);
            if let (Some(w), Some(h)) = (
                NonZeroU32::new(right.saturating_sub(x)),
                NonZeroU32::new(bottom.saturating_sub(y)),
            ) {
                if !r.is_empty() {
                    rectangles.push(softbuffer::Rect {
                        x,
                        y,
                        width: w,
                        height: h,
                    });
                }
            }
        }
    }
    let copy_pixels = |target: &mut [u32], source: &[u32]| {
        for (out, pixel) in target.iter_mut().zip(source) {
            *out = pixel & 0x00ff_ffff;
        }
    };
    let damage_pixels = rectangles.iter().fold(0u64, |sum, r| {
        sum.saturating_add(u64::from(r.width.get()) * u64::from(r.height.get()))
    });
    let partial = age == 1
        && !rectangles.is_empty()
        && damage_pixels < u64::from(width) * u64::from(height) / 2;
    if partial {
        for r in &rectangles {
            for y in r.y..r.y + r.height.get() {
                let start = y as usize * width as usize + r.x as usize;
                let end = start + r.width.get() as usize;
                copy_pixels(&mut target[start..end], &source[start..end]);
            }
        }
    } else {
        copy_pixels(target, source);
    }
    rectangles
}

#[cfg(feature = "softbuffer")]
#[derive(Default)]
struct PresentRetry(Option<std::time::Instant>);

#[cfg(feature = "softbuffer")]
impl PresentRetry {
    fn after_present(&mut self, success: bool) {
        const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(100);
        self.0 = (!success).then(|| std::time::Instant::now() + RETRY_DELAY);
    }

    fn wake_deadline(&self, app: Option<std::time::Instant>) -> Option<std::time::Instant> {
        self.0.into_iter().chain(app).min()
    }
}

#[cfg(all(test, feature = "softbuffer"))]
mod cpu_present_tests {
    use super::*;

    #[test]
    fn failed_present_wakes_an_idle_window_until_success() {
        let mut retry = PresentRetry::default();
        let now = std::time::Instant::now();
        retry.after_present(false);
        assert!(retry.wake_deadline(None).unwrap() > now);
        assert_eq!(retry.wake_deadline(Some(now)), Some(now));
        retry.after_present(true);
        assert_eq!(retry.wake_deadline(None), None);
    }

    #[test]
    fn preserves_undamaged_pixels_and_copies_fractional_coverage() {
        let mut target = [0x0000_00ff; 48];
        let source = [0x9aff_0012; 48];
        let mut expected = target;
        for y in 1..3 {
            for x in 0..3 {
                expected[y * 8 + x] = 0x00ff_0012;
            }
        }
        let rects = prepare_cpu_present(
            &mut target,
            &source,
            (8, 6),
            1,
            false,
            &[
                Rect::new(-0.3, 1.5, 2.5, 1.1),
                Rect::new(12.0, 1.0, 5.0, 5.0),
            ],
        );
        assert_eq!(rects.len(), 1);
        assert_eq!(
            (
                rects[0].x,
                rects[0].y,
                rects[0].width.get(),
                rects[0].height.get()
            ),
            (0, 1, 3, 2)
        );
        assert_eq!(target, expected);
    }

    #[test]
    fn populates_old_buffers_and_retries_as_full_frames() {
        for (age, retry) in [(0, false), (2, false), (1, true)] {
            let mut target = [0xffff_ffff; 16];
            let source = [0xe211_2233; 16];
            let rects = prepare_cpu_present(
                &mut target,
                &source,
                (4, 4),
                age,
                retry,
                &[Rect::new(0.0, 0.0, 1.0, 1.0)],
            );
            assert_eq!(target, [0x0011_2233; 16]);
            assert_eq!(rects.is_empty(), retry);
        }
    }
}

/// Zero-GPU windowed path (feature `softbuffer`): winit events in, the
/// software CPU framebuffer blitted straight to the window. Same
/// `FrameInput` pipeline as the wgpu runner — no GPU required. Under
/// feature `accesskit-winit` it also feeds the live platform accessibility
/// tree (initial tree, per-frame updates, Click/Focus actions), like the
/// wgpu runner.
#[cfg(feature = "softbuffer")]
pub fn run_windowed_cpu<P: Program>(
    model: P::Model,
    title: &str,
    size: Size,
) -> Result<(), Box<dyn std::error::Error>> {
    struct CpuRunner<P: Program> {
        model: Option<P::Model>,
        title: String,
        size: Size,
        app: Option<App<P>>,
        window: Option<Arc<Window>>,
        surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
        force_full_present: bool,
        retry: PresentRetry,
        mouse: Option<Point>,
        mouse_down: bool,
        click_edge: bool,
        scroll_y: f32,
        text: String,
        backspace: bool,
        modifiers: winit::keyboard::ModifiersState,
        pending_paste: Option<String>,
        pending_key: Option<crate::core::KeyAction>,
        pending_comp: Option<String>,
        pending_commit: Option<String>,
        deadline: Option<std::time::Instant>,
        waker_registered: bool,
        proxy: Option<winit::event_loop::EventLoopProxy<RunnerEvent>>,
        #[cfg(feature = "accesskit-winit")]
        adapter: Option<accesskit_winit::Adapter>,
        #[cfg(feature = "accesskit-winit")]
        pending_click: Option<NodeId>,
        #[cfg(feature = "ui-events-winit")]
        reducer: ui_events_winit::WindowEventReducer,
        #[cfg(feature = "ui-events-winit")]
        ui_input: crate::input::UiEventsInput,
    }
    impl<P: Program> CpuRunner<P> {
        fn request_redraw(&self) {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        fn present(&mut self) -> bool {
            let (Some(surface), Some(app)) = (&mut self.surface, &self.app) else {
                return false;
            };
            let (Some(width), Some(height)) = (
                std::num::NonZeroU32::new(app.renderer.w),
                std::num::NonZeroU32::new(app.renderer.h),
            ) else {
                return false;
            };
            if self.force_full_present && surface.resize(width, height).is_err() {
                return false;
            }
            let Ok(mut buffer) = surface.buffer_mut() else {
                return false;
            };
            let size = (buffer.width().get(), buffer.height().get());
            if size != (app.renderer.w, app.renderer.h) {
                return false;
            }
            let age = buffer.age();
            let damage = prepare_cpu_present(
                &mut buffer,
                &app.renderer.fb,
                size,
                age,
                self.force_full_present,
                app.last_damage_rects(),
            );
            let result = if damage.is_empty() {
                buffer.present()
            } else {
                buffer.present_with_damage(&damage)
            };
            result.is_ok()
        }
    }
    impl<P: Program> ApplicationHandler<RunnerEvent> for CpuRunner<P> {
        fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: RunnerEvent) {
            match event {
                RunnerEvent::Wake => self.request_redraw(),
                #[cfg(feature = "accesskit-winit")]
                RunnerEvent::A11y(ev) => {
                    use accesskit_winit::WindowEvent as A11yEvent;
                    match ev.window_event {
                        A11yEvent::InitialTreeRequested => {
                            if let (Some(app), Some(adapter)) = (&self.app, &mut self.adapter) {
                                let upd = crate::extend::build_accesskit_tree_update(app);
                                adapter.update_if_active(move || upd);
                            }
                        }
                        A11yEvent::ActionRequested(req) => match req.action {
                            accesskit::Action::Click => {
                                self.pending_click = Some(req.target_node.0);
                                self.request_redraw();
                            }
                            accesskit::Action::Focus => {
                                if let Some(app) = &mut self.app {
                                    app.set_focus_by_id(Some(req.target_node.0));
                                }
                                self.request_redraw();
                            }
                            _ => {}
                        },
                        A11yEvent::AccessibilityDeactivated => {}
                    }
                }
            }
        }
        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            if let Some(d) = self.deadline {
                if std::time::Instant::now() >= d {
                    event_loop.exit();
                    return;
                }
                self.request_redraw();
                return;
            }
            match self
                .retry
                .wake_deadline(self.app.as_ref().and_then(|a| a.wake_deadline()))
            {
                Some(t) => {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(t));
                    if std::time::Instant::now() >= t {
                        self.request_redraw();
                    }
                }
                None => event_loop.set_control_flow(ControlFlow::Wait),
            }
        }
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            if !self.waker_registered {
                self.waker_registered = true;
                if let Some(proxy) = self.proxy.clone() {
                    crate::core::register_wakeup(move || {
                        let _ = proxy.send_event(RunnerEvent::Wake);
                    });
                }
            }
            let size = self.size;
            let mut attrs = WindowAttributes::default()
                .with_title(self.title.clone())
                .with_inner_size(winit::dpi::PhysicalSize::new(size.w as u32, size.h as u32));
            if self.deadline.is_some() {
                attrs = attrs.with_window_level(winit::window::WindowLevel::AlwaysOnTop);
            }
            #[cfg(feature = "accesskit-winit")]
            {
                // AccessKit adapter must be created before first show.
                attrs = attrs.with_visible(false);
            }
            let window = match event_loop.create_window(attrs) {
                Ok(w) => Arc::new(w),
                Err(e) => {
                    eprintln!("irui-cpu: create_window failed: {e}");
                    event_loop.exit();
                    return;
                }
            };
            let phys = window.inner_size();
            let context = match softbuffer::Context::new(window.clone()) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("irui-cpu: softbuffer context failed: {e:?}");
                    event_loop.exit();
                    return;
                }
            };
            let mut surface = match softbuffer::Surface::new(&context, window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("irui-cpu: softbuffer surface failed: {e:?}");
                    event_loop.exit();
                    return;
                }
            };
            let _ = surface.resize(
                std::num::NonZeroU32::new(phys.width.max(1)).unwrap(),
                std::num::NonZeroU32::new(phys.height.max(1)).unwrap(),
            );
            // Keep the context alive inside the surface's backend by leaking
            // it into a static-ish slot on the runner via the surface itself:
            // softbuffer surfaces borrow the context only at construction in
            // 0.4 (owned dispatch internally), so dropping ours is fine.
            drop(context);
            self.surface = Some(surface);
            self.app = Some(App::new(
                self.model.take().expect("model set once"),
                Size::new(phys.width as f32, phys.height as f32),
            ));
            #[cfg(feature = "accesskit-winit")]
            {
                if let Some(proxy) = self.proxy.clone() {
                    let mut adapter =
                        accesskit_winit::Adapter::with_event_loop_proxy(event_loop, &window, proxy);
                    if let Some(app) = &mut self.app {
                        app.frame(&FrameInput::default());
                        let upd = crate::extend::build_accesskit_tree_update(app);
                        adapter.update_if_active(move || upd);
                    }
                    self.adapter = Some(adapter);
                    println!("irui windowed-cpu: accesskit adapter installed");
                }
                window.set_visible(true);
            }
            #[cfg(feature = "shaped-text")]
            if let Some(app) = &mut self.app {
                app.set_text_system(std::rc::Rc::new(crate::shaping::CosmicTextSystem::new()));
            }
            println!(
                "irui windowed-cpu: softbuffer surface={}x{}",
                phys.width, phys.height
            );
            self.window = Some(window);
            self.request_redraw();
        }
        fn window_event(
            &mut self,
            event_loop: &ActiveEventLoop,
            _id: WindowId,
            event: WindowEvent,
        ) {
            #[cfg(feature = "accesskit-winit")]
            if let (Some(adapter), Some(window)) = (&mut self.adapter, &self.window) {
                adapter.process_event(window, &event);
            }
            #[cfg(feature = "ui-events-winit")]
            {
                let sf = self
                    .window
                    .as_ref()
                    .map(|w| w.scale_factor())
                    .unwrap_or(1.0);
                if let Some(ui_events_winit::WindowEventTranslation::Pointer(ev)) =
                    self.reducer.reduce(sf, &event)
                {
                    self.ui_input.on_pointer_event(&ev);
                }
            }
            match event {
                WindowEvent::CloseRequested => event_loop.exit(),
                WindowEvent::Resized(s) => {
                    if s.width == 0 || s.height == 0 {
                        return;
                    }
                    self.force_full_present = true;
                    let size = Size::new(s.width as f32, s.height as f32);
                    if let Some(app) = &mut self.app {
                        app.resize(size);
                    }
                    self.request_redraw();
                }
                WindowEvent::CursorLeft { .. } => self.mouse = None,
                WindowEvent::MouseWheel { delta, .. } => {
                    if self.mouse.is_some() {
                        self.scroll_y += wheel_pixels(delta);
                        self.request_redraw();
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    self.mouse = Some(Point::new(position.x as f32, position.y as f32));
                    self.request_redraw();
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    self.mouse_down = true;
                    self.click_edge = true;
                    self.request_redraw();
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Left,
                    ..
                } => {
                    self.mouse_down = false;
                    self.request_redraw();
                }
                WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
                WindowEvent::Ime(ime) => {
                    use winit::event::Ime;
                    match ime {
                        Ime::Commit(s) => {
                            self.pending_commit = Some(s);
                            self.pending_comp = None;
                        }
                        Ime::Preedit(s, _) if s.is_empty() => self.pending_comp = None,
                        Ime::Preedit(s, _) => self.pending_comp = Some(s),
                        _ => {}
                    }
                    self.request_redraw();
                }
                WindowEvent::KeyboardInput { event: key, .. } => {
                    use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
                    if key.state != ElementState::Pressed {
                        return;
                    }
                    if key.logical_key == Key::Named(NamedKey::Escape) {
                        event_loop.exit();
                        return;
                    }
                    if key.physical_key == PhysicalKey::Code(KeyCode::Backspace) {
                        self.backspace = true;
                    }
                    self.pending_key = match key.physical_key {
                        PhysicalKey::Code(KeyCode::Tab) => Some(if self.modifiers.shift_key() {
                            crate::core::KeyAction::BackTab
                        } else {
                            crate::core::KeyAction::Tab
                        }),
                        PhysicalKey::Code(KeyCode::ArrowLeft) => Some(crate::core::KeyAction::Left),
                        PhysicalKey::Code(KeyCode::ArrowRight) => {
                            Some(crate::core::KeyAction::Right)
                        }
                        PhysicalKey::Code(KeyCode::Home) => Some(crate::core::KeyAction::Home),
                        PhysicalKey::Code(KeyCode::End) => Some(crate::core::KeyAction::End),
                        PhysicalKey::Code(KeyCode::Delete) => Some(crate::core::KeyAction::Delete),
                        PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) if !key.repeat => {
                            Some(crate::core::KeyAction::Enter)
                        }
                        PhysicalKey::Code(KeyCode::Space) if !key.repeat => {
                            Some(crate::core::KeyAction::Space)
                        }
                        _ => None,
                    };
                    #[cfg(feature = "clipboard")]
                    if key.physical_key == PhysicalKey::Code(KeyCode::KeyV)
                        && self.modifiers.control_key()
                    {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            if let Ok(text) = cb.get_text() {
                                self.pending_paste = Some(text);
                            }
                        }
                    }
                    if let Some(t) = &key.text {
                        for ch in t.chars() {
                            if ch == '\n' || !ch.is_control() {
                                self.text.push(ch);
                            }
                        }
                    }
                    self.request_redraw();
                }
                WindowEvent::RedrawRequested => {
                    let Some(app) = &mut self.app else { return };
                    let (mouse, click_edge) = (self.mouse, self.click_edge);
                    #[cfg(feature = "ui-events-winit")]
                    let (mouse, click_edge, mouse_down) = {
                        let acc = self.ui_input.take();
                        (
                            acc.mouse.or(mouse),
                            click_edge || acc.click_edge,
                            acc.mouse_down,
                        )
                    };
                    #[cfg(not(feature = "ui-events-winit"))]
                    let mouse_down = self.mouse_down;
                    let mouse = if self.scroll_y != 0.0 {
                        self.mouse
                    } else {
                        mouse
                    };
                    let input = FrameInput {
                        mouse,
                        click_edge,
                        mouse_down,
                        scroll_y: std::mem::take(&mut self.scroll_y),
                        text: std::mem::take(&mut self.text),
                        backspace: self.backspace,
                        paste: self.pending_paste.take(),
                        ime_composition: self.pending_comp.clone(),
                        ime_commit: self.pending_commit.take(),
                        key: self.pending_key.take(),
                        #[cfg(feature = "accesskit-winit")]
                        access_click: self.pending_click.take(),
                        #[cfg(not(feature = "accesskit-winit"))]
                        access_click: None,
                    };
                    self.click_edge = false;
                    self.backspace = false;
                    let stats = app.frame(&input);
                    #[cfg(feature = "accesskit-winit")]
                    if self.adapter.is_some() {
                        let upd = crate::extend::build_accesskit_tree_update(app);
                        if let Some(adapter) = &mut self.adapter {
                            adapter.update_if_active(move || upd);
                        }
                    }
                    if !stats.skipped || self.force_full_present {
                        let success = self.present();
                        self.force_full_present = !success;
                        self.retry.after_present(success);
                    }
                }
                _ => {}
            }
        }
    }

    let mut runner = CpuRunner::<P> {
        model: Some(model),
        title: title.to_owned(),
        size,
        app: None,
        window: None,
        surface: None,
        force_full_present: true,
        retry: PresentRetry::default(),
        mouse: None,
        mouse_down: false,
        click_edge: false,
        scroll_y: 0.0,
        text: String::new(),
        backspace: false,
        modifiers: winit::keyboard::ModifiersState::empty(),
        pending_paste: None,
        pending_key: None,
        pending_comp: None,
        pending_commit: None,
        deadline: std::env::var("IRUI_SMOKE_SECONDS")
            .or_else(|_| std::env::var("FUSION_SMOKE_SECONDS"))
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .map(|s| std::time::Instant::now() + std::time::Duration::from_secs_f64(s)),
        waker_registered: false,
        proxy: None,
        #[cfg(feature = "accesskit-winit")]
        adapter: None,
        #[cfg(feature = "accesskit-winit")]
        pending_click: None,
        #[cfg(feature = "ui-events-winit")]
        reducer: ui_events_winit::WindowEventReducer::default(),
        #[cfg(feature = "ui-events-winit")]
        ui_input: crate::input::UiEventsInput::new(),
    };
    let event_loop = EventLoop::<RunnerEvent>::with_user_event().build()?;
    runner.proxy = Some(event_loop.create_proxy());
    if runner.deadline.is_some() {
        event_loop.set_control_flow(ControlFlow::Poll);
    }
    event_loop.run_app(&mut runner)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instances_are_one_per_quad_not_per_vertex() {
        let mut inr = Interner::new();
        let tid = inr.get_or_intern("hi");
        let items = vec![
            DisplayItem::Rect {
                rect: Rect::new(0.0, 0.0, 20.0, 20.0),
                color: Color::rgb(200, 30, 30),
                radius: 4.0,
                border: None,
            },
            DisplayItem::Text(TextItem {
                origin: Point::new(2.0, 2.0),
                text: tid,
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
        // 1 rect + 2 bitmap glyphs = 3 instances (was 18 expanded vertices).
        assert_eq!(insts.len(), 3);
        assert_eq!(insts[0].rect, [0.0, 0.0, 20.0, 20.0]);
        assert_eq!(insts[0].radius_kind, [4.0, 0.0]);
        assert_eq!(insts[1].radius_kind[1], 1.0, "text kind");
    }
}
