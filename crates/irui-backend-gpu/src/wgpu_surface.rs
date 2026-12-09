use wgpu::{Surface, SurfaceCapabilities, SurfaceConfiguration};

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
    pick: impl FnOnce(&[TextureFormat]) -> Option<TextureFormat>,
) -> Result<(Device, Queue, SurfaceConfiguration, String), GpuError> {
    let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: Some(surface),
        ..Default::default()
    }))
    .map_err(|error| GpuError::RequestAdapter(Box::new(error)))?;
    let caps = surface.get_capabilities(&adapter);
    let fmt = pick(&caps.formats).ok_or(GpuError::NoSurfaceFormat)?;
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
