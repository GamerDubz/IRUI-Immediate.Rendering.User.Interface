//! Optional SVG icons for the IRUI scene (`svg-icons` feature).

use crate::{fnv1a, mix_u64, Color, CustomWidget, DisplayItem, Rect, Size};
use resvg::{tiny_skia, usvg};
use std::{fmt, sync::Arc};

const MAX_SIDE: u32 = 64;
const MAX_SOURCE_BYTES: usize = 64 * 1024;

#[derive(Debug)]
pub enum SvgIconError {
    InvalidSize,
    SourceTooLarge,
    Parse(usvg::Error),
}

impl fmt::Display for SvgIconError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSize => write!(f, "SVG icon dimensions must be 1..={MAX_SIDE} pixels"),
            Self::SourceTooLarge => write!(f, "SVG icon source exceeds 64 KiB"),
            Self::Parse(e) => write!(f, "invalid SVG icon: {e}"),
        }
    }
}

impl std::error::Error for SvgIconError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Parse(e) => Some(e),
            _ => None,
        }
    }
}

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
        let (w, h, s) = (width as f32, height as f32, tree.size());
        let scale = (w / s.width()).min(h / s.height());
        let tf = tiny_skia::Transform::from_scale(scale, scale).post_translate(
            (w - s.width() * scale) / 2.0,
            (h - s.height() * scale) / 2.0,
        );
        resvg::render(&tree, tf, &mut raster.as_mut());

        let mut runs = Vec::new();
        for (y, row) in raster.pixels().chunks_exact(width as usize).enumerate() {
            let mut x = 0;
            for run in row.chunk_by(|a, b| a == b) {
                let c = run[0].demultiply();
                if c.alpha() != 0 {
                    runs.push(Run {
                        x,
                        y: y as u8,
                        len: run.len() as u8,
                        color: Color::rgba(c.red(), c.green(), c.blue(), c.alpha()),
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
    fn measure(&self, _: Size) -> Size {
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
        let (x, y) = (
            rect.x + (rect.w - self.size.w * scale) / 2.0,
            rect.y + (rect.h - self.size.h * scale) / 2.0,
        );
        let px = |col| (x + f32::from(col) * scale).round();
        let py = |row| (y + f32::from(row) * scale).round();
        out.extend(self.runs.iter().filter_map(|r| {
            let ((x0, x1), (y0, y1)) = ((px(r.x), px(r.x + r.len)), (py(r.y), py(r.y + 1)));
            (x0 < x1 && y0 < y1).then_some(DisplayItem::Rect {
                rect: Rect::new(x0, y0, x1 - x0, y1 - y0),
                color: r.color,
                radius: 0.0,
                border: None,
            })
        }));
    }
}
