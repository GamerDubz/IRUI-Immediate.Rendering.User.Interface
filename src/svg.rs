//! Optional SVG icons for the IRUI scene (`svg-icons` feature).
//!
//! Parse a trusted, bundled SVG once per target raster size, retain the icon in
//! your app model, then pass a cheap clone to `Ui::custom` in each view:
//!
//! ```
//! use irui::{svg::SvgIcon, Style, Ui};
//!
//! fn view(icon: &SvgIcon, ui: &mut Ui<'_, ()>) {
//!     ui.custom(Box::new(icon.clone()), Style::default());
//! }
//!
//! let icon = SvgIcon::new(
//!     r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M0 0h8v8z"/></svg>"#,
//!     16, 16,
//! )?;
//! # Ok::<(), irui::svg::SvgIconError>(())
//! ```
//!
//! Icons paint as same-color pixel runs through the normal rectangle scene
//! path, not through a texture upload. This is intended for small decorative
//! assets, not photographs, large illustrations, or animated SVGs.

use crate::{fnv1a, mix_u64, Color, CustomWidget, DisplayItem, Rect, Size};
use resvg::{tiny_skia, usvg};
use std::{fmt, sync::Arc};

const MAX_SIDE: u32 = 64;
const MAX_SOURCE_BYTES: usize = 64 * 1024;

/// Why an SVG icon could not be rasterized.
#[derive(Debug)]
pub enum SvgIconError {
    /// Width or height is outside the supported 1–64 pixel range.
    InvalidSize,
    /// The SVG source is longer than 64 KiB.
    SourceTooLarge,
    /// The input is not a supported SVG document.
    Parse(usvg::Error),
}

impl fmt::Display for SvgIconError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSize => write!(f, "SVG icon dimensions must be 1..={MAX_SIDE} pixels"),
            Self::SourceTooLarge => write!(f, "SVG icon source exceeds 64 KiB"),
            Self::Parse(error) => write!(f, "invalid SVG icon: {error}"),
        }
    }
}

impl std::error::Error for SvgIconError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Parse(error) => Some(error),
            _ => None,
        }
    }
}

/// A decorative SVG raster, shared across clones without reparsing the SVG.
#[derive(Clone)]
pub struct SvgIcon {
    size: Size,
    key: u64,
    runs: Arc<[Run]>,
}

struct Run {
    x: u8,
    y: u8,
    len: u8,
    color: Color,
}

impl SvgIcon {
    /// Rasterize trusted SVG markup into the given pixel dimensions.
    ///
    /// The viewBox preserves its aspect ratio and is centered. Font rendering
    /// is not supported; convert text to paths. Embedded and external image
    /// references are ignored, so this does not load any linked files.
    pub fn new(svg: &str, width: u32, height: u32) -> Result<Self, SvgIconError> {
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
            return Err(SvgIconError::InvalidSize);
        }
        if svg.len() > MAX_SOURCE_BYTES {
            return Err(SvgIconError::SourceTooLarge);
        }
        let mut raster = tiny_skia::Pixmap::new(width, height).ok_or(SvgIconError::InvalidSize)?;
        let options = usvg::Options {
            max_depth: 64,
            ..Default::default()
        };
        let mut resolvers = usvg::Resolvers::default();
        resolvers.image_href.resolve_data = Box::new(|_, _, _, _| None);
        resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
        let tree = usvg::Tree::from_str(svg, &options, &resolvers).map_err(SvgIconError::Parse)?;
        let (w, h) = (width as f32, height as f32);
        let size = tree.size();
        let scale = (w / size.width()).min(h / size.height());
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(
            (w - size.width() * scale) / 2.0,
            (h - size.height() * scale) / 2.0,
        );
        resvg::render(&tree, transform, &mut raster.as_mut());

        let mut runs = Vec::new();
        for (y, row) in raster.pixels().chunks_exact(width as usize).enumerate() {
            let mut x = 0;
            for run in row.chunk_by(|a, b| a == b) {
                let rgba = run[0].demultiply();
                if rgba.alpha() != 0 {
                    runs.push(Run {
                        x,
                        y: y as u8,
                        len: run.len() as u8,
                        color: Color::rgba(rgba.red(), rgba.green(), rgba.blue(), rgba.alpha()),
                    });
                }
                x += run.len() as u8;
            }
        }
        Ok(Self {
            size: Size::new(w, h),
            key: fnv1a(mix_u64(u64::from(width), u64::from(height)), raster.data()),
            runs: runs.into(),
        })
    }
}

impl CustomWidget for SvgIcon {
    fn measure(&self, _available: Size) -> Size {
        self.size
    }

    fn damage_key(&self) -> u64 {
        self.key
    }

    fn paint(&self, rect: Rect, out: &mut Vec<DisplayItem>) {
        let scale = (rect.w / self.size.w).min(rect.h / self.size.h).min(1.0);
        if scale <= 0.0 || !scale.is_finite() {
            return;
        }
        let x = rect.x + (rect.w - self.size.w * scale) / 2.0;
        let y = rect.y + (rect.h - self.size.h * scale) / 2.0;
        // Snap shared edges to the same pixel, so adjacent translucent runs
        // cannot be painted twice by the software backend at fractional offsets.
        let px = |col| (x + f32::from(col) * scale).round();
        let py = |row| (y + f32::from(row) * scale).round();
        out.extend(self.runs.iter().filter_map(|run| {
            let (x0, x1) = (px(run.x), px(run.x + run.len));
            let (y0, y1) = (py(run.y), py(run.y + 1));
            (x0 < x1 && y0 < y1).then_some(DisplayItem::Rect {
                rect: Rect::new(x0, y0, x1 - x0, y1 - y0),
                color: run.color,
                radius: 0.0,
                border: None,
            })
        }));
    }
}
