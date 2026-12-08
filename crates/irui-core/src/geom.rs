//! Pure geometry, colour and style types (no_std-ready: core-only dependencies).
//! Extracted from core.rs as the first step of the irui-core split (ADR 0005).

// ---------------------------------------------------------------- geometry

/// `floor` without libm (not in core on this toolchain): exact for
/// pixel-space magnitudes (`as i32` saturates beyond ±2.1e9, far past
/// any layout coordinate).
pub(crate) fn floorf(x: f32) -> f32 {
    let t = x as i32 as f32;
    if t > x {
        t - 1.0
    } else {
        t
    }
}
pub(crate) fn ceilf(x: f32) -> f32 {
    let f = floorf(x);
    if f == x {
        x
    } else {
        f + 1.0
    }
}
/// Round half away from zero, matching `f32::round`.
pub(crate) fn roundf(x: f32) -> f32 {
    if x >= 0.0 {
        floorf(x + 0.5)
    } else {
        ceilf(x - 0.5)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
impl Point {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}
impl Size {
    pub const ZERO: Self = Self { w: 0.0, h: 0.0 };
    pub fn new(w: f32, h: f32) -> Self {
        Self { w, h }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub const EMPTY: Self = Self {
        x: 0.0,
        y: 0.0,
        w: 0.0,
        h: 0.0,
    };
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn from_origin_size(o: Point, s: Size) -> Self {
        Self {
            x: o.x,
            y: o.y,
            w: s.w,
            h: s.h,
        }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
    pub fn union(&self, o: Rect) -> Rect {
        if self.is_empty() {
            return o;
        }
        if o.is_empty() {
            return *self;
        }
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        Self {
            x,
            y,
            w: self.right().max(o.right()) - x,
            h: self.bottom().max(o.bottom()) - y,
        }
    }
    pub fn intersect(&self, o: Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        if r <= x || b <= y {
            Rect::EMPTY
        } else {
            Rect {
                x,
                y,
                w: r - x,
                h: b - y,
            }
        }
    }
    pub fn inflate(&self, d: f32) -> Rect {
        Rect {
            x: self.x - d,
            y: self.y - d,
            w: self.w + 2.0 * d,
            h: self.h + 2.0 * d,
        }
    }
    pub fn area(&self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}
impl Edges {
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };
    pub fn all(v: f32) -> Self {
        Self {
            top: v,
            right: v,
            bottom: v,
            left: v,
        }
    }
    pub fn symmetric(h: f32, v: f32) -> Self {
        Self {
            top: v,
            bottom: v,
            left: h,
            right: h,
        }
    }
    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }
    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

// ---------------------------------------------------------------- colour

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}
/// OKLCH chroma below which a colour counts as grey: sRGB greys measure under
/// 4e-7 (rounding), the least saturated non-grey (254, 255, 255) about 1e-3.
#[cfg(feature = "std")]
const ACHROMATIC_CHROMA: f32 = 1e-4;

impl Color {
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    pub const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    pub fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xff) as u8,
            g: ((hex >> 8) & 0xff) as u8,
            b: (hex & 0xff) as u8,
            a: 255,
        }
    }
    pub fn with_alpha(&self, a: u8) -> Self {
        Self { a, ..*self }
    }
    pub fn lerp(&self, o: Color, t: f32) -> Color {
        let c = |a: u8, b: u8| roundf(a as f32 + (b as f32 - a as f32) * t).clamp(0.0, 255.0) as u8;
        Color {
            r: c(self.r, o.r),
            g: c(self.g, o.g),
            b: c(self.b, o.b),
            a: c(self.a, o.a),
        }
    }
    /// Convert to OKLab (perceptual colour space, as used by Cushy's palette).
    // Constants transcribed from the OKLab reference matrices; grouping and
    // precision lints would mangle them without changing f32 results.
    #[cfg(feature = "std")]
    #[allow(clippy::inconsistent_digit_grouping, clippy::excessive_precision)]
    pub fn to_oklab(&self) -> [f32; 3] {
        let lin = |v: u8| {
            let s = v as f32 / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        let (r, g, b) = (lin(self.r), lin(self.g), lin(self.b));
        let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
        let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
        let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;
        let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
        [
            0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.977_998_4951 * l - 2.428_592_2050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
        ]
    }
    #[cfg(feature = "std")]
    #[allow(clippy::inconsistent_digit_grouping, clippy::excessive_precision)]
    pub fn from_oklab(lab: [f32; 3], a: u8) -> Color {
        let (l, a_, b_) = (lab[0], lab[1], lab[2]);
        let l_ = l + 0.3963377774 * a_ + 0.2158037573 * b_;
        let m_ = l - 0.1055613458 * a_ - 0.0638541728 * b_;
        let s_ = l - 0.0894841775 * a_ - 1.291_485_5480 * b_;
        let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
        let r = 4.076_741_6621 * l3 - 3.307_711_5913 * m3 + 0.2309699292 * s3;
        let g = -1.268_438_0046 * l3 + 2.609_757_4011 * m3 - 0.3413193965 * s3;
        let b = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.707_614_7010 * s3;
        let srgb = |v: f32| {
            let v = v.clamp(0.0, 1.0);
            let s = if v <= 0.0031308 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            (s * 255.0).round().clamp(0.0, 255.0) as u8
        };
        Color {
            r: srgb(r),
            g: srgb(g),
            b: srgb(b),
            a,
        }
    }
    /// Perceptually-uniform interpolation via OKLCH (avoids muddy midpoints
    /// of naive RGB lerp). std-only: powf/cbrt/atan2/cos/sin are libm.
    #[cfg(feature = "std")]
    pub fn lerp_oklch(&self, o: Color, t: f32) -> Color {
        let to_lch = |c: Color| {
            let [l, a, b] = c.to_oklab();
            (l, (a * a + b * b).sqrt(), b.atan2(a))
        };
        let (l1, c1, mut h1) = to_lch(*self);
        let (l2, c2, mut h2) = to_lch(o);
        // A grey has no hue (`atan2` of rounding noise), so it takes the other end's
        // hue, as CSS Color 4 does for powerless hues; otherwise white→blue passes green.
        if c1 < ACHROMATIC_CHROMA {
            h1 = h2;
        } else if c2 < ACHROMATIC_CHROMA {
            h2 = h1;
        }
        let mut dh = h2 - h1;
        while dh > core::f32::consts::PI {
            dh -= 2.0 * core::f32::consts::PI;
        }
        while dh < -core::f32::consts::PI {
            dh += 2.0 * core::f32::consts::PI;
        }
        let (l, c, h) = (l1 + (l2 - l1) * t, c1 + (c2 - c1) * t, h1 + dh * t);
        let alpha = (self.a as f32 + (o.a as f32 - self.a as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8;
        Color::from_oklab([l, c * h.cos(), c * h.sin()], alpha)
    }
    /// OKLCH channels `[L, C, H]`: lightness 0..1, chroma ≥ 0, hue in CSS
    /// degrees normalized to 0..360. Achromatic colours report hue 0
    /// (CSS "powerless hue" serialized), like [`lerp_oklch`](Self::lerp_oklch)
    /// treats them internally. std-only (libm via OKLab).
    #[cfg(feature = "std")]
    pub fn to_oklch(&self) -> [f32; 3] {
        let [l, a, b] = self.to_oklab();
        let c = (a * a + b * b).sqrt();
        let h = if c < ACHROMATIC_CHROMA {
            0.0
        } else {
            b.atan2(a).to_degrees().rem_euclid(360.0)
        };
        [l, c, h]
    }
    /// Build from OKLCH `[L, C, H]` (hue degrees, any sign or magnitude —
    /// wraps). Negative chroma clamps to 0; out-of-gamut channels clamp
    /// through the sRGB conversion. Inverse of [`to_oklch`](Self::to_oklch).
    #[cfg(feature = "std")]
    pub fn from_oklch(lch: [f32; 3], alpha: u8) -> Color {
        let (l, c, h) = (lch[0], lch[1].max(0.0), lch[2].to_radians());
        Color::from_oklab([l, c * h.cos(), c * h.sin()], alpha)
    }
    /// Parse a CSS `oklch()` token: `oklch(L C H)` or with alpha
    /// `oklch(L C H / A)`. L accepts 0..1 or percent, C a plain number or
    /// percent (100% = 0.4, per CSS Color 4), H degrees with optional
    /// `deg` suffix, A 0..1 or percent. Returns `None` on any mismatch.
    #[cfg(feature = "std")]
    pub fn parse_oklch(token: &str) -> Option<Color> {
        let inner = token.trim().strip_prefix("oklch(")?.strip_suffix(')')?;
        let (channels, alpha) = match inner.split_once('/') {
            Some((channels, alpha)) => (channels, Some(alpha.trim())),
            None => (inner, None),
        };
        fn percent(raw: &str, scale: f32) -> Option<f32> {
            let raw = raw.trim();
            match raw.strip_suffix('%') {
                Some(p) => p.parse::<f32>().ok().map(|v| v / 100.0 * scale),
                None => raw.parse().ok(),
            }
        }
        let mut parts = channels.split_whitespace();
        let lightness = percent(parts.next()?, 1.0)?;
        let chroma = percent(parts.next()?, 0.4)?;
        let hue_token = parts.next()?;
        let hue: f32 = hue_token
            .trim()
            .strip_suffix("deg")
            .unwrap_or_else(|| hue_token.trim())
            .parse()
            .ok()?;
        if parts.next().is_some() || ![lightness, chroma, hue].into_iter().all(f32::is_finite) {
            return None;
        }
        let alpha = match alpha {
            None => 255,
            Some(raw) => {
                let raw = raw.trim();
                let (digits, scale) = match raw.strip_suffix('%') {
                    Some(p) => (p, 0.01),
                    None => (raw, 1.0),
                };
                let v: f32 = digits.parse().ok()?;
                if !v.is_finite() {
                    return None;
                }
                ((v * scale).clamp(0.0, 1.0) * 255.0).round() as u8
            }
        };
        Some(Color::from_oklch([lightness, chroma, hue], alpha))
    }

    /// Packed 0xAARRGGBB as stored in the CPU framebuffer.
    pub fn to_argb(&self) -> u32 {
        ((self.a as u32) << 24) | ((self.r as u32) << 16) | ((self.g as u32) << 8) | self.b as u32
    }
    pub fn from_argb(v: u32) -> Self {
        Self {
            a: (v >> 24) as u8,
            r: (v >> 16) as u8,
            g: (v >> 8) as u8,
            b: v as u8,
        }
    }
}

// ---------------------------------------------------------------- style

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Row,
    Column,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub bg: Option<Color>,
    pub fg: Color,
    pub border: Option<Color>,
    pub padding: Edges,
    pub margin: Edges,
    pub gap: f32,
    pub direction: Direction,
    pub align: Align,
    pub justify: Justify,
    pub grow: f32,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub font_size: f32,
    pub radius: f32,
    /// Equal-track grid column count (Taffy-style grid, simplified): when
    /// set on a container, children flow row-major into `cols` equal tracks.
    pub grid_cols: Option<usize>,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            bg: None,
            fg: Color::from_hex(0xe6e6eb),
            border: None,
            padding: Edges::ZERO,
            margin: Edges::ZERO,
            gap: 0.0,
            direction: Direction::Column,
            align: Align::Stretch,
            justify: Justify::Start,
            grow: 0.0,
            width: None,
            height: None,
            font_size: 14.0,
            radius: 0.0,
            grid_cols: None,
        }
    }
}
impl Style {
    pub fn bg(mut self, c: Color) -> Self {
        self.bg = Some(c);
        self
    }
    pub fn fg(mut self, c: Color) -> Self {
        self.fg = c;
        self
    }
    pub fn padding(mut self, p: Edges) -> Self {
        self.padding = p;
        self
    }
    pub fn padding_all(mut self, v: f32) -> Self {
        self.padding = Edges::all(v);
        self
    }
    pub fn margin(mut self, m: Edges) -> Self {
        self.margin = m;
        self
    }
    pub fn gap(mut self, v: f32) -> Self {
        self.gap = v;
        self
    }
    pub fn direction(mut self, d: Direction) -> Self {
        self.direction = d;
        self
    }
    pub fn row(mut self) -> Self {
        self.direction = Direction::Row;
        self
    }
    pub fn align(mut self, a: Align) -> Self {
        self.align = a;
        self
    }
    pub fn justify(mut self, j: Justify) -> Self {
        self.justify = j;
        self
    }
    pub fn grow(mut self, v: f32) -> Self {
        self.grow = v;
        self
    }
    pub fn size(mut self, w: f32, h: f32) -> Self {
        self.width = Some(w);
        self.height = Some(h);
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.height = Some(h);
        self
    }
    pub fn font_size(mut self, s: f32) -> Self {
        self.font_size = s;
        self
    }
    pub fn radius(mut self, r: f32) -> Self {
        self.radius = r;
        self
    }
    pub fn border(mut self, c: Color) -> Self {
        self.border = Some(c);
        self
    }
    /// Equal-track grid with `n` columns (children flow row-major).
    pub fn grid_cols(mut self, n: usize) -> Self {
        self.grid_cols = Some(n.max(1));
        self
    }

    /// Fast structural hash; part of the per-node diff key.
    #[inline]
    pub fn hash(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        #[inline(always)]
        fn mix(h: &mut u64, v: u64) {
            *h ^= v;
            *h = h.wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        #[inline(always)]
        fn pack_f32(a: f32, b: f32) -> u64 {
            ((a.to_bits() as u64) << 32) | (b.to_bits() as u64)
        }
        let col = |c: Option<Color>| c.map_or(0u64, |c| (c.to_argb() as u64) | (1u64 << 32));
        mix(&mut h, col(self.bg));
        mix(&mut h, col(self.border));
        mix(
            &mut h,
            ((self.fg.to_argb() as u64) << 32)
                | (self.direction as u64)
                | ((self.align as u64) << 2)
                | ((self.justify as u64) << 4),
        );
        mix(&mut h, pack_f32(self.padding.top, self.padding.right));
        mix(&mut h, pack_f32(self.padding.bottom, self.padding.left));
        mix(&mut h, pack_f32(self.margin.top, self.margin.right));
        mix(&mut h, pack_f32(self.margin.bottom, self.margin.left));
        mix(&mut h, pack_f32(self.gap, self.grow));
        mix(&mut h, pack_f32(self.font_size, self.radius));
        mix(&mut h, self.width.map_or(0, |v| v.to_bits() as u64 + 1));
        mix(&mut h, self.height.map_or(0, |v| v.to_bits() as u64 + 1));
        if let Some(n) = self.grid_cols {
            mix(&mut h, n as u64 + 1);
        }
        h
    }
}

// ---------------------------------------------------------------- hashing / ids

#[inline]
pub fn fnv1a(seed: u64, bytes: &[u8]) -> u64 {
    let mut h = seed;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
#[inline(always)]
pub fn mix_u64(mut h: u64, v: u64) -> u64 {
    h ^= v.wrapping_add(0x9e37_79b9_7f4a_7c15);
    h = h.wrapping_mul(0x0000_0100_0000_01b3);
    h ^= h >> 29;
    h
}

/// Stable node identity within a frame's structure (path + kind + text).
pub type NodeId = u64;

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;

    #[test]
    fn oklch_lerp_from_grey_keeps_the_other_colours_hue() {
        let white = Color::rgba(255, 255, 255, 255);
        let blue = Color::rgba(0, 0, 255, 255);
        let mid = white.lerp_oklch(blue, 0.5);
        // Halfway from white to blue is a light blue, not the green the noise hue gave
        assert!(
            mid.b > mid.g && mid.b > mid.r,
            "white→blue midpoint {mid:?}"
        );
        let mid = blue.lerp_oklch(white, 0.5);
        assert!(
            mid.b > mid.g && mid.b > mid.r,
            "blue→white midpoint {mid:?}"
        );
        let red = Color::rgba(255, 0, 0, 255);
        let mid = Color::rgba(128, 128, 128, 255).lerp_oklch(red, 0.5);
        assert!(
            mid.r > mid.g && mid.g.abs_diff(mid.b) < 24,
            "grey→red midpoint {mid:?}"
        );
    }

    #[test]
    fn oklch_roundtrip_preserves_colour_within_one_step() {
        for expected in [
            Color::rgb(255, 0, 0),
            Color::rgb(0, 0, 255),
            Color::rgb(30, 200, 120),
            Color::rgb(128, 128, 128),
            Color::from_hex(0x2e8bff),
        ] {
            let got = Color::from_oklch(expected.to_oklch(), expected.a);
            for (a, b) in [
                (got.r, expected.r),
                (got.g, expected.g),
                (got.b, expected.b),
            ] {
                assert!(a.abs_diff(b) <= 1, "{expected:?} round-tripped to {got:?}");
            }
            assert_eq!(got.a, expected.a);
        }
    }

    #[test]
    fn oklch_grey_reports_powerless_hue_zero() {
        let [l, c, h] = Color::rgb(128, 128, 128).to_oklch();
        assert!(c < 1e-4, "grey chroma {c}");
        assert_eq!(h, 0.0);
        assert!(l > 0.59 && l < 0.61, "mid grey lightness {l}");
    }

    #[test]
    fn parse_oklch_matches_css_reference_primaries() {
        let red = Color::parse_oklch("oklch(62.8% 0.2577 29.23)").unwrap();
        assert!(red.r > 250 && red.g < 6 && red.b < 6, "red anchor {red:?}");
        let blue = Color::parse_oklch("oklch(45.2% 0.313 264.05)").unwrap();
        assert!(
            blue.b > 250 && blue.r < 6 && blue.g < 6,
            "blue anchor {blue:?}"
        );
        let faded = Color::parse_oklch("oklch(70% 0.15 240deg / 50%)").unwrap();
        assert_eq!(faded.a, 128);
        // Hue wraps in both directions.
        assert_eq!(
            Color::from_oklch([0.7, 0.15, 370.0], 255),
            Color::from_oklch([0.7, 0.15, 10.0], 255)
        );
        assert_eq!(
            Color::from_oklch([0.7, 0.15, -10.0], 255),
            Color::from_oklch([0.7, 0.15, 350.0], 255)
        );
    }

    #[test]
    fn parse_oklch_rejects_garbage() {
        assert_eq!(Color::parse_oklch("oklch(foo)"), None);
        assert_eq!(Color::parse_oklch("#ff0000"), None);
        assert_eq!(Color::parse_oklch("oklch(0.7 0.15)"), None);
        assert_eq!(Color::parse_oklch("oklch(0.7 0.15 240 9)"), None);
        assert_eq!(Color::parse_oklch("rgb(255 0 0)"), None);
        assert_eq!(Color::parse_oklch("oklch(NaN 0.15 240)"), None);
        assert_eq!(Color::parse_oklch("oklch(0.7 inf 240)"), None);
        assert_eq!(Color::parse_oklch("oklch(0.7 0.15 NaN)"), None);
        assert_eq!(Color::parse_oklch("oklch(0.7 0.15 240 / inf)"), None);
    }

    #[test]
    fn oklch_lerp_rounds_alpha_like_lerp() {
        let red = Color::rgba(255, 0, 0, 255);
        let clear = red.with_alpha(0);
        assert_eq!(clear.lerp_oklch(red, 0.5).a, clear.lerp(red, 0.5).a);
        assert_eq!(clear.lerp_oklch(red, 1.0), red);
    }
}
