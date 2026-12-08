use irui::{App, Program};
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
};

pub(super) fn write<P: Program>(app: &App<P>, path: &Path, new_only: bool) -> io::Result<()> {
    let is_png = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
    if is_png && !cfg!(feature = "png-output") {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "PNG requires the png-output Cargo feature",
        ));
    }

    // Replays never overwrite existing data, including an aliased input path.
    let mut file = BufWriter::new(if new_only {
        File::create_new(path)?
    } else {
        File::create(path)?
    });
    let renderer = &app.renderer;
    #[cfg(feature = "png-output")]
    if is_png {
        let mut encoder = png::Encoder::new(&mut file, renderer.w, renderer.h);
        encoder.set_color(png::ColorType::Rgb);
        let mut png = encoder.write_header().map_err(io::Error::other)?;
        let mut stream = png.stream_writer().map_err(io::Error::other)?;
        write_rows(&mut stream, &renderer.fb, renderer.w)?;
        stream.finish().map_err(io::Error::other)?;
        png.finish().map_err(io::Error::other)?;
        return file.flush();
    }

    write!(file, "P6\n{} {}\n255\n", renderer.w, renderer.h)?;
    write_rows(&mut file, &renderer.fb, renderer.w)?;
    file.flush()
}

fn write_rows(out: &mut impl Write, pixels: &[u32], width: u32) -> io::Result<()> {
    let mut row = Vec::with_capacity(width as usize * 3);
    for pixels in pixels.chunks_exact(width as usize) {
        row.clear();
        for pixel in pixels {
            row.extend_from_slice(&pixel.to_be_bytes()[1..]);
        }
        out.write_all(&row)?;
    }
    Ok(())
}
