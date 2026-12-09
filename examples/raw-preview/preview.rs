//! Headless FlashRaw preview: use the embedded camera image unless explicitly
//! asked to develop the sensor data. The preview keeps its stored orientation.
use flashraw::{
    Backend, CorruptionPolicy, DecodeOptions, FlashRaw, Limits, OutputFormat, PreviewEncoding,
};
use irui_core::{core::Color, render::CpuRenderer};
use std::{
    error::Error,
    fs::File,
    io::{BufWriter, Read, Write},
    path::Path,
    time::Instant,
};

const MAX_FILE: u64 = 128 * 1024 * 1024;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;

fn main() -> Result<(), Box<dyn Error>> {
    let started = Instant::now();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let (input, output, full) = match &args[..] {
        [input, output] => (input, output, false),
        [input, output, flag] if flag == "--full" => (input, output, true),
        _ => return Err("usage: irui-raw-preview INPUT OUTPUT.ppm [--full]".into()),
    };
    if !std::fs::metadata(input)?.is_file() {
        return Err("input must be a regular RAW file".into());
    }
    let file = File::open(input)?;
    let info = file.metadata()?;
    if !info.is_file() || info.len() > MAX_FILE {
        return Err("expected a regular RAW file no larger than 128 MiB".into());
    }
    let mut bytes = Vec::with_capacity(info.len() as usize);
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err("RAW file exceeds 128 MiB".into());
    }

    let limits = Limits::default()
        .with_max_dimension(8192)
        .with_max_samples(MAX_PIXELS * 3)
        .with_max_output_pixels(MAX_PIXELS)
        .with_max_memory(512 * 1024 * 1024);
    let raw = FlashRaw::open_with(bytes, limits)?;
    let (mode, renderer) = if full {
        let mut options = DecodeOptions::new(OutputFormat::Rgba8);
        options.backend = Backend::Cpu;
        options.threads = Some(1);
        options.limits = limits;
        options.corruption_policy = CorruptionPolicy::Strict;
        let frame = raw.decode(options)?;
        let rgba = frame.as_u8().ok_or("expected RGBA8 output")?;
        ("full RAW", render(frame.width, frame.height, rgba)?)
    } else {
        let preview = raw
            .previews()
            .iter()
            .filter(|p| matches!(p.encoding, PreviewEncoding::Jpeg | PreviewEncoding::Rgb8))
            .min_by_key(|p| (p.kind, p.length))
            .ok_or("no supported embedded preview; use --full to decode the sensor")?;
        if preview.encoding == PreviewEncoding::Rgb8
            && preview.length != 3 * pixel_count(preview.width, preview.height)? as u64
        {
            return Err("invalid embedded RGB preview length".into());
        }
        let image = raw.decode_preview_rgb(preview)?;
        let count = pixel_count(image.width, image.height)?;
        if image.rgb.len() != count * 3 {
            return Err("invalid preview RGB data length".into());
        }
        let rgba: Vec<_> = image
            .rgb
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect();
        (
            "embedded preview",
            render(image.width, image.height, &rgba)?,
        )
    };
    eprintln!(
        "{mode}: {}x{}, pixels ready in {:.2} ms",
        renderer.w,
        renderer.h,
        started.elapsed().as_secs_f64() * 1000.0
    );
    write_ppm(&renderer, Path::new(output))?;
    Ok(())
}

fn pixel_count(width: u32, height: u32) -> Result<usize, Box<dyn Error>> {
    let count = u64::from(width) * u64::from(height);
    if count == 0 || count > MAX_PIXELS {
        return Err("output must contain 1 to 16,777,216 pixels".into());
    }
    Ok(count as usize)
}

fn render(width: u32, height: u32, rgba: &[u8]) -> Result<CpuRenderer, Box<dyn Error>> {
    if rgba.len() != pixel_count(width, height)? * 4 {
        return Err("invalid RGBA8 data length".into());
    }
    let mut renderer = CpuRenderer::new(width, height, Color::BLACK);
    if !renderer.blit_rgba8(0, 0, width, height, rgba) {
        return Err("IRUI rejected the raster image".into());
    }
    Ok(renderer)
}

fn write_ppm(renderer: &CpuRenderer, path: &Path) -> std::io::Result<()> {
    let directory = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    {
        let mut f = BufWriter::new(temporary.as_file_mut());
        write!(f, "P6\n{} {}\n255\n", renderer.w, renderer.h)?;
        for &argb in &renderer.fb {
            f.write_all(&argb.to_be_bytes()[1..])?;
        }
        f.flush()?;
    }
    temporary.as_file().sync_all()?;
    temporary.into_temp_path().persist_noclobber(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_dimensions_and_length_before_allocating() {
        assert!(render(0, 1, &[]).is_err());
        assert!(render(u32::MAX, u32::MAX, &[]).is_err());
        assert!(render(1, 1, &[255, 0, 0]).is_err());
    }

    #[test]
    fn publishes_the_complete_image_without_overwriting_an_existing_file() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("preview.ppm");
        let first = render(1, 1, &[255, 0, 0, 255]).unwrap();
        write_ppm(&first, &path).unwrap();
        let second = render(1, 1, &[0, 0, 255, 255]).unwrap();
        assert_eq!(
            write_ppm(&second, &path).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"P6\n1 1\n255\n\xff\0\0");
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 1);
    }

    #[test]
    fn paints_rgba_in_channel_order() {
        let img = render(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        assert_eq!(img.fb, [0xffff_0000, 0xff00_00ff]);
    }
}
