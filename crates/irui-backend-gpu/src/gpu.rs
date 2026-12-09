//! Real window + GPU backend (feature `window`): winit event loop feeding
//! `FrameInput`, and a wgpu renderer consuming the same batched scene as the
//! CPU rasterizer. Rects are SDF-rounded instanced quads (one shared unit
//! quad + per-instance data, Glacex-style), text samples a glyph atlas
//! backed by a built-in 5×7 font or an on-demand Unicode coverage cache.

use irui_core::backend::{Frame, IRUIBackend};
use irui_core::core::*;
use irui_core::render::*;

#[cfg(feature = "shaped-text")]
#[path = "glyph_atlas.rs"]
mod glyph_atlas;

#[cfg_attr(not(feature = "shaped-text"), allow(dead_code))]
#[path = "glyph_atlas_shelf.rs"]
mod shelf;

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
const ATLAS_H: u32 = shelf::BITMAP_ATLAS_H;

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

pub(crate) fn offscreen_instance() -> wgpu::Instance {
    let descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    // Only the opt-in diagnostic runs should inherit wgpu settings.
    #[cfg(test)]
    let descriptor = if std::env::var_os("IRUI_VELLO_PROBE").is_some() {
        descriptor.with_env()
    } else {
        descriptor
    };
    wgpu::Instance::new(descriptor)
}

pub(crate) fn device_desc(label: &str, features: wgpu::Features) -> wgpu::DeviceDescriptor<'_> {
    wgpu::DeviceDescriptor {
        label: Some(label),
        required_features: features,
        required_limits: wgpu::Limits::default(),
        memory_hints: wgpu::MemoryHints::default(),
        trace: wgpu::Trace::Off,
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
    }
}

// Each renderer chooses its compatible format before configuring.
pub(crate) fn surface_config(
    caps: &wgpu::SurfaceCapabilities,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> wgpu::SurfaceConfiguration {
    wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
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
    instances: Vec<InstanceData>,
    instance_bytes: Vec<u8>,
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
            instances: Vec::new(),
            instance_bytes: Vec::new(),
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
        self.atlas_size = shelf::ATLAS_SIZE;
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
        let instance = offscreen_instance();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .map_err(|e| format!("request_adapter failed: {e:?}"))?;
        let desc = device_desc("irui-gpu", timestamp_if_supported(&adapter));
        let (device, queue) = pollster::block_on(adapter.request_device(&desc))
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
        let desc = device_desc("irui-gpu", timestamp_if_supported(&adapter));
        let (device, queue) = pollster::block_on(adapter.request_device(&desc))
            .map_err(|e| format!("request_device failed: {e:?}"))?;
        let config = surface_config(&caps, format, width, height);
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

    fn glyph_instances(&mut self, items: &[DisplayItem], interner: &Interner) {
        self.instances.clear();
        self.instances.reserve(items.len());
        #[cfg(feature = "shaped-text")]
        if let Some(atlas) = &mut self.dynamic {
            atlas.build(&mut self.instances, items, interner, self.linearize);
            atlas.upload(&self.queue);
            return;
        }
        build_instances(
            &mut self.instances,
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
        self.glyph_instances(items, interner);
        self.instance_bytes.clear();
        if !self.instances.is_empty() {
            self.instance_bytes.reserve(self.instances.len() * 56);
            for instance in &self.instances {
                self.instance_bytes.extend_from_slice(&instance.bytes());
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
            if !self.instances.is_empty() {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.set_vertex_buffer(0, self.quad_buf.slice(..));
                pass.set_vertex_buffer(1, self.vbuf.as_ref().unwrap().slice(..));
                pass.draw(0..6, 0..self.instances.len() as u32);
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

impl IRUIBackend for WgpuRenderer {
    type Error = String;
    type Input = irui_frontends::ui::FrameInput;
    fn render_frame(&mut self, frame: &Frame<'_>) -> Result<(), String> {
        GpuDevice::draw(self, frame.batches, frame.items, frame.interner);
        Ok(())
    }
    fn poll_events(&mut self, _out: &mut Vec<Self::Input>) -> Result<(), String> {
        // Events arrive via the push-based winit runner (see `runner`);
        // this device owns no event source.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_config_keeps_mode_order_and_caller_format() {
        use wgpu::{CompositeAlphaMode as Alpha, PresentMode as Present, TextureFormat as Format};
        let mut caps = wgpu::SurfaceCapabilities::default();
        caps.alpha_modes.clear();
        let linear = Format::Bgra8Unorm;
        let fallback = surface_config(&caps, linear, 0, 0);
        assert_eq!(fallback.format, linear);
        assert_eq!((fallback.width, fallback.height), (1, 1));
        assert_eq!(fallback.present_mode, Present::Fifo);
        assert_eq!(fallback.alpha_mode, Alpha::Auto);
        caps.present_modes = vec![Present::Mailbox, Present::Fifo];
        caps.alpha_modes = vec![Alpha::PreMultiplied, Alpha::Opaque];
        let srgb = Format::Bgra8UnormSrgb;
        let preferred = surface_config(&caps, srgb, 31, 22);
        assert_eq!(preferred.format, srgb);
        assert_eq!((preferred.width, preferred.height), (31, 22));
        assert_eq!(preferred.present_mode, caps.present_modes[0]);
        assert_eq!(preferred.alpha_mode, caps.alpha_modes[0]);
    }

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

    #[test]
    fn shader_parses_and_validates_without_gpu() {
        // The custom WGSL is otherwise only validated when a GPU device
        // is created; naga checks it on any host.
        let module = wgpu::naga::front::wgsl::parse_str(SHADER).expect("WGSL parses");
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        );
        validator.validate(&module).expect("WGSL validates");
        eprintln!(
            "wgsl metrics: shader_bytes={} instance_stride={}",
            SHADER.len(),
            core::mem::size_of::<InstanceData>()
        );
    }

    #[test]
    fn instance_stride_and_batch_shape() {
        assert_eq!(core::mem::size_of::<InstanceData>(), 56);
        let rect = |color: Color| DisplayItem::Rect {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            color,
            radius: 0.0,
            border: None,
        };
        let uniform: Vec<_> = (0..10_000).map(|_| rect(Color::WHITE)).collect();
        assert_eq!(
            batch(&uniform).len(),
            1,
            "uniform run collapses to one draw"
        );
        let alternating: Vec<_> = (0..1_000)
            .map(|i| {
                rect(if i % 2 == 0 {
                    Color::WHITE
                } else {
                    Color::BLACK
                })
            })
            .collect();
        assert_eq!(
            batch(&alternating).len(),
            1_000,
            "alternating colours break batches"
        );
        eprintln!("batch metrics: 10k uniform items -> 1 batch; 1k alternating -> 1000 batches");
    }

    #[test]
    fn frame_upload_reuses_storage_without_retaining_old_pixels() {
        let mut gpu = match WgpuRenderer::new_offscreen(64, 32) {
            Ok(gpu) => gpu,
            Err(err) if std::env::var_os("IRUI_REQUIRE_GPU").is_none() => {
                eprintln!("Skipping GPU readback: {err}");
                return;
            }
            Err(err) => panic!("GPU test requires an adapter: {err}"),
        };
        let mut interner = Interner::new();
        let item = |x, text| {
            DisplayItem::Text(TextItem {
                origin: Point::new(x, 4.0),
                text,
                size: 12.0,
                color: Color::WHITE,
            })
        };
        let small = [item(32.0, interner.get_or_intern("Z"))];
        let large = [item(0.0, interner.get_or_intern("abcdefghij"))];
        gpu.draw(&[], &[], &interner);
        let clear = gpu.read_offscreen().unwrap().2;
        gpu.draw(&[], &small, &interner);
        let expected = gpu.read_offscreen().unwrap().2;
        assert_ne!(expected, clear);
        gpu.draw(&[], &large, &interner);
        assert_ne!(gpu.read_offscreen().unwrap().2, expected);
        assert_eq!(gpu.instances.len(), 10);
        assert_eq!(gpu.instance_bytes.len(), 10 * 56);
        let storage = (gpu.instances.as_ptr(), gpu.instance_bytes.as_ptr());
        let capacity = (gpu.instances.capacity(), gpu.instance_bytes.capacity());
        for items in [&[][..], &small, &[][..], &small] {
            gpu.draw(&[], items, &interner);
            assert_eq!(
                (gpu.instances.as_ptr(), gpu.instance_bytes.as_ptr()),
                storage
            );
            assert_eq!(
                (gpu.instances.capacity(), gpu.instance_bytes.capacity()),
                capacity
            );
            assert_eq!(gpu.instances.len(), items.len());
            assert_eq!(gpu.instance_bytes.len(), items.len() * 56);
            let pixels = gpu.read_offscreen().unwrap().2;
            assert_eq!(&pixels, if items.is_empty() { &clear } else { &expected });
        }
    }

    #[test]
    fn xr_stereo_pair_translates_on_offscreen_gpu() {
        // XR evaluation prototype: per-eye translated copies of
        // the same scene through the offscreen wgpu path. Skips without
        // an adapter, like the other GPU tests.
        let mut gpu = match WgpuRenderer::new_offscreen(200, 100) {
            Ok(gpu) => gpu,
            Err(err) if std::env::var_os("IRUI_REQUIRE_GPU").is_none() => {
                eprintln!("Skipping XR stereo GPU test: {err}");
                return;
            }
            Err(err) => panic!("GPU test requires an adapter: {err}"),
        };
        let interner = Interner::new();
        let scene = [DisplayItem::Rect {
            rect: Rect::new(90.0, 40.0, 20.0, 20.0),
            color: Color::rgb(255, 0, 0),
            radius: 0.0,
            border: None,
        }];
        let mut red_span = |dx: f32| {
            let items = translate_items(&scene, dx, 0.0);
            gpu.draw(&[], &items, &interner);
            let (_, _, pixels) = gpu.read_offscreen().unwrap();
            // RGBA8 readback: red pixels on row 50, x = byte offset / 4.
            (0..200)
                .filter(|&x| {
                    let at = (50 * 200 + x) * 4;
                    pixels[at] > 250 && pixels[at + 1] < 6 && pixels[at + 2] < 6
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(red_span(-50.0), (40..60).collect::<Vec<_>>(), "left eye");
        assert_eq!(red_span(50.0), (140..160).collect::<Vec<_>>(), "right eye");
    }

    /// Glyphon evaluation: same string through glyphon vs our
    /// built-in bitmap text path, timed prepare+render on this adapter.
    #[cfg(feature = "glyphon-eval")]
    #[test]
    fn glyphon_renders_sample_text_and_times_against_builtin_path() {
        let mut gpu = match WgpuRenderer::new_offscreen(200, 24) {
            Ok(gpu) => gpu,
            Err(err) if std::env::var_os("IRUI_REQUIRE_GPU").is_none() => {
                eprintln!("Skipping glyphon comparison: {err}");
                return;
            }
            Err(err) => panic!("GPU test requires an adapter: {err}"),
        };
        let device = gpu.device().clone();
        let queue = gpu.queue().clone();
        const TEXT: &str = "Hello, World! 123";

        // Glyphon path.
        let cache = glyphon::Cache::new(&device);
        let mut viewport = glyphon::Viewport::new(&device, &cache);
        let mut atlas =
            glyphon::TextAtlas::new(&device, &queue, &cache, wgpu::TextureFormat::Rgba8UnormSrgb);
        let mut renderer = glyphon::TextRenderer::new(
            &mut atlas,
            &device,
            wgpu::MultisampleState::default(),
            None,
        );
        let mut font_system = glyphon::FontSystem::new();
        let mut swash_cache = glyphon::SwashCache::new();
        let mut buffer = glyphon::Buffer::new(&mut font_system, glyphon::Metrics::new(14.0, 20.0));
        buffer.set_size(Some(200.0), Some(24.0));
        buffer.set_text(
            TEXT,
            &glyphon::Attrs::new(),
            glyphon::Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut font_system, false);
        if buffer.layout_runs().count() == 0 {
            eprintln!("glyphon: no system fonts found; skipping comparison");
            return;
        }
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 200,
                height: 24,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        viewport.update(
            &queue,
            glyphon::Resolution {
                width: 200,
                height: 24,
            },
        );
        let start = std::time::Instant::now();
        renderer
            .prepare(
                &device,
                &queue,
                &mut font_system,
                &mut atlas,
                &viewport,
                [glyphon::TextArea {
                    buffer: &mut buffer,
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
                }],
                &mut swash_cache,
            )
            .expect("glyphon prepare");
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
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
            let renderer_ref = &renderer;
            renderer_ref
                .render(&atlas, &viewport, &mut pass)
                .expect("glyphon render");
        }
        queue.submit(Some(encoder.finish()));
        let glyphon_micros = start.elapsed().as_micros();
        // Warm steady-state prepare (atlas/font caches hot).
        let warm_start = std::time::Instant::now();
        renderer
            .prepare(
                &device,
                &queue,
                &mut font_system,
                &mut atlas,
                &viewport,
                [glyphon::TextArea {
                    buffer: &mut buffer,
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
                }],
                &mut swash_cache,
            )
            .expect("glyphon warm prepare");
        let glyphon_warm_micros = warm_start.elapsed().as_micros();

        // Read the glyphon target back (same copy pattern as read_offscreen).
        let row_pitch = (200u32 * 4).div_ceil(256) * 256;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glyphon-readback"),
            size: (row_pitch * 24) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_pitch),
                    rows_per_image: Some(24),
                },
            },
            wgpu::Extent3d {
                width: 200,
                height: 24,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(enc.finish()));
        let (tx, rx) = std::sync::mpsc::channel();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match rx.try_recv() {
                Ok(Ok(())) => break,
                Ok(Err(e)) => panic!("glyphon readback map failed: {e:?}"),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "glyphon readback timed out"
                    );
                    let _ = device.poll(wgpu::PollType::Poll);
                    std::thread::yield_now();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    panic!("readback channel closed")
                }
            }
        }
        let glyphon_pixels: Vec<u8> = {
            let mapped = buf.slice(..).get_mapped_range().expect("readback mapping");
            let mut out = Vec::with_capacity(200 * 24 * 4);
            for row in mapped.chunks(row_pitch as usize) {
                out.extend_from_slice(&row[..200 * 4]);
            }
            out
        };
        buf.unmap();
        assert!(
            glyphon_pixels
                .chunks(4)
                .any(|px| px[0] > 0 || px[1] > 0 || px[2] > 0),
            "glyphon painted non-clear pixels"
        );

        // Our built-in bitmap path on the same adapter/texture size.
        let mut interner = Interner::new();
        let items = [DisplayItem::Text(TextItem {
            origin: Point::new(0.0, 0.0),
            text: interner.get_or_intern(TEXT),
            size: 14.0,
            color: Color::WHITE,
        })];
        let start = std::time::Instant::now();
        gpu.draw(&[], &items, &interner);
        let ours_micros = start.elapsed().as_micros();
        let ours = gpu.read_offscreen().unwrap().2;
        assert!(
            ours.chunks(4).any(|px| px[0] > 0 || px[1] > 0 || px[2] > 0),
            "builtin path painted non-clear pixels"
        );
        eprintln!(
            "glyphon comparison: glyphon prepare+render={glyphon_micros}us warm_prepare={glyphon_warm_micros}us builtin draw={ours_micros}us (first frame incl. atlas cold start)"
        );
    }
}
