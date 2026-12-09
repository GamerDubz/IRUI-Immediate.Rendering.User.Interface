use crate::gpu::buf;
use crate::GpuError;
use std::sync::mpsc::{channel, TryRecvError};
use std::time::{Duration, Instant};

pub(crate) fn map_read<T>(
    dev: &wgpu::Device,
    b: &wgpu::Buffer,
    secs: u64,
    f: impl FnOnce(&[u8]) -> T,
) -> Result<T, GpuError> {
    let (tx, rx) = channel();
    b.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        match rx.try_recv() {
            Ok(Ok(())) => break,
            Ok(Err(e)) => return Err(GpuError::BufferMap(e)),
            Err(TryRecvError::Empty) => {
                if Instant::now() > deadline {
                    return Err(GpuError::ReadbackTimedOut);
                }
                let _ = dev.poll(wgpu::PollType::Poll);
                std::thread::yield_now();
            }
            Err(TryRecvError::Disconnected) => return Err(GpuError::ReadbackCancelled),
        }
    }
    let out = f(&b.slice(..).get_mapped_range().expect("readback mapping"));
    b.unmap();
    Ok(out)
}

pub(crate) fn rgba8(
    dev: &wgpu::Device,
    q: &wgpu::Queue,
    tex: &wgpu::Texture,
    (w, h): (u32, u32),
    buf_label: &str,
    enc_label: &str,
) -> Result<Vec<u8>, GpuError> {
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let pitch = (w * 4).div_ceil(align) * align;
    let rb = buf(
        dev,
        buf_label,
        (pitch * h) as u64,
        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
    );
    let mut enc = dev.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some(enc_label),
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &rb,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pitch),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    q.submit(Some(enc.finish()));
    map_read(dev, &rb, 10, |m| {
        m.chunks(pitch as usize)
            .flat_map(|row| &row[..(w * 4) as usize])
            .copied()
            .collect()
    })
}
