//! # irui-backend-web — IRUI Layer 4, web target (first slice)
//!
//! The binary arena-patch protocol (ROADMAP P2.3): a remote shell
//! (DOM, canvas, or a test double) receives `Patch`es instead of the
//! retained tree and replays them onto its own node map. Producer
//! side is `App::arena_snapshot()` (front-ends) over core-owned
//! `NodeSnapshot`s; this crate diffs snapshots, encodes patches to a
//! versioned binary wire format, and applies them. The consumer side
//! ([`liveview::LiveView`]) decodes patches and projects the tree to
//! HTML; real transport (WebSocket/event handling) belongs to the
//! embedding app. The `no_std` build stays pure (`irui-core` with
//! default features off).
//!
//! Wire format v2 (all integers little-endian, IEEE floats in little-endian order):
//! ```text
//! magic "IRUI" | version u8 = 2 | flags u8 (bit0: viewport present, bit1: sequence present)
//! [sequence: u64 LE]
//! [viewport: w f32, h f32]
//! damage:  uvarint count, then count × (x, y, w, h) f32
//! removes: uvarint count, then count × u64 id
//! upserts: uvarint count, then per node:
//!   id u64 | parent u64 (u64::MAX = none) | sibling index uvarint | kind u8 (stable map below)
//!   text: uvarint byte len + utf8 bytes
//!   rect: 4 × f32 | value f64 | checked u8
//!   style: direction u8 | align u8 | justify u8
//!          font_size f32 | gap f32 | grow f32 | radius f32
//!          padding 4×f32 (t,r,b,l) | margin 4×f32
//!          width: tag u8 + f32? | height: tag u8 + f32?
//!          fg: 4×u8 | bg: tag + 4×u8 | border: tag + 4×u8
//!          grid_cols: tag u8 + uvarint?
//! ```
//! Kind map: 0 Container, 1 Label, 2 Button, 3 TextInput, 4 Checkbox,
//! 5 Slider, 6 Progress, 7 Image, 8 Custom. Unknown bytes are a
//! decode error, never a guess.

#![no_std]

extern crate alloc;

pub mod liveview;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use irui_core::core::{Align, Color, Direction, Edges, Justify, Rect, Style};
use irui_core::tree::{Kind, NodeSnapshot};

/// One frame's worth of arena changes plus repaint damage.
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    /// Monotonic sequence number for gap/replay detection (wire v2);
    /// `None` on unsequenced (v1) patches.
    pub seq: Option<u64>,
    pub viewport: Option<(f32, f32)>,
    pub damage: Vec<Rect>,
    pub removes: Vec<u64>,
    pub upserts: Vec<NodeSnapshot>,
}

impl Patch {
    pub fn is_empty(&self) -> bool {
        self.removes.is_empty() && self.upserts.is_empty()
    }

    /// Attach a sequence number (see `liveview::LiveView` gap detection).
    pub fn with_seq(mut self, seq: u64) -> Self {
        self.seq = Some(seq);
        self
    }
}

/// Diff two snapshots (DFS order from `App::arena_snapshot`).
/// Damage is the uncoalesced old∪new rects of touched nodes;
/// consumers clip/coalesce as their surface requires.
pub fn diff(old: &[NodeSnapshot], new: &[NodeSnapshot], viewport: (f32, f32)) -> Patch {
    let old_by_id: BTreeMap<u64, &NodeSnapshot> = old.iter().map(|n| (n.id, n)).collect();
    let new_ids: BTreeSet<u64> = new.iter().map(|n| n.id).collect();
    let mut damage = Vec::new();
    let mut upserts = Vec::new();
    for n in new {
        match old_by_id.get(&n.id) {
            Some(o) if *o == n => {}
            Some(o) => {
                if !o.rect.is_empty() {
                    damage.push(o.rect);
                }
                if !n.rect.is_empty() {
                    damage.push(n.rect);
                }
                upserts.push(n.clone());
            }
            None => {
                if !n.rect.is_empty() {
                    damage.push(n.rect);
                }
                upserts.push(n.clone());
            }
        }
    }
    let mut removes = Vec::new();
    for o in old {
        if !new_ids.contains(&o.id) {
            if !o.rect.is_empty() {
                damage.push(o.rect);
            }
            removes.push(o.id);
        }
    }
    Patch {
        seq: None,
        viewport: Some(viewport),
        damage,
        removes,
        upserts,
    }
}

/// Apply a patch onto a consumer-side node map.
pub fn apply(state: &mut BTreeMap<u64, NodeSnapshot>, patch: &Patch) {
    for id in &patch.removes {
        state.remove(id);
    }
    for n in &patch.upserts {
        state.insert(n.id, n.clone());
    }
}

/// Snapshot list → node map (the state a consumer starts from).
pub fn to_state(snapshot: &[NodeSnapshot]) -> BTreeMap<u64, NodeSnapshot> {
    snapshot.iter().map(|n| (n.id, n.clone())).collect()
}

// ---------------------------------------------------------------- wire format

/// Wire version emitted by [`encode`]. Version 1 (no sequence field)
/// still decodes, yielding `seq: None`.
pub const WIRE_VERSION: u8 = 2;
const MAGIC: &[u8; 4] = b"IRUI";
const FLAG_VIEWPORT: u8 = 1 << 0;
const FLAG_SEQUENCE: u8 = 1 << 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    BadMagic,
    UnsupportedVersion(u8),
    Truncated,
    InvalidUtf8,
    InvalidData(&'static str),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::BadMagic => write!(f, "bad patch magic"),
            DecodeError::UnsupportedVersion(v) => write!(f, "unsupported patch version {v}"),
            DecodeError::Truncated => write!(f, "patch truncated"),
            DecodeError::InvalidUtf8 => write!(f, "patch text is not utf8"),
            DecodeError::InvalidData(what) => write!(f, "invalid patch data: {what}"),
        }
    }
}

impl Patch {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.push(WIRE_VERSION);
        out.push(
            (if self.viewport.is_some() {
                FLAG_VIEWPORT
            } else {
                0
            }) | (if self.seq.is_some() { FLAG_SEQUENCE } else { 0 }),
        );
        if let Some(seq) = self.seq {
            out.extend_from_slice(&seq.to_le_bytes());
        }
        if let Some((w, h)) = self.viewport {
            put_f32(&mut out, w);
            put_f32(&mut out, h);
        }
        put_uvarint(&mut out, self.damage.len() as u64);
        for r in &self.damage {
            put_rect(&mut out, r);
        }
        put_uvarint(&mut out, self.removes.len() as u64);
        for id in &self.removes {
            out.extend_from_slice(&id.to_le_bytes());
        }
        put_uvarint(&mut out, self.upserts.len() as u64);
        for n in &self.upserts {
            put_node(&mut out, n);
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let mut c = Cursor { bytes, pos: 0 };
        if c.bytes(4)? != MAGIC.as_slice() {
            return Err(DecodeError::BadMagic);
        }
        let version = c.byte()?;
        if version != 1 && version != WIRE_VERSION {
            return Err(DecodeError::UnsupportedVersion(version));
        }
        let flags = c.byte()?;
        let allowed_flags = if version == 1 {
            FLAG_VIEWPORT
        } else {
            FLAG_VIEWPORT | FLAG_SEQUENCE
        };
        if flags & !allowed_flags != 0 {
            return Err(DecodeError::InvalidData("unknown patch header flags"));
        }
        let seq = if flags & FLAG_SEQUENCE != 0 {
            Some(c.u64()?)
        } else {
            None
        };
        let viewport = if flags & FLAG_VIEWPORT != 0 {
            Some((c.f32()?, c.f32()?))
        } else {
            None
        };
        let mut damage = Vec::new();
        for _ in 0..c.uvarint()? {
            damage.push(c.rect()?);
        }
        let mut removes = Vec::new();
        for _ in 0..c.uvarint()? {
            removes.push(c.u64()?);
        }
        let mut upserts = Vec::new();
        for _ in 0..c.uvarint()? {
            upserts.push(c.node()?);
        }
        if c.pos != bytes.len() {
            return Err(DecodeError::InvalidData("trailing bytes"));
        }
        Ok(Self {
            seq,
            viewport,
            damage,
            removes,
            upserts,
        })
    }
}

fn kind_to_wire(kind: Kind) -> u8 {
    match kind {
        Kind::Container => 0,
        Kind::Label => 1,
        Kind::Button => 2,
        Kind::TextInput => 3,
        Kind::Checkbox => 4,
        Kind::Slider => 5,
        Kind::Progress => 6,
        Kind::Image => 7,
        Kind::Custom => 8,
    }
}

fn kind_from_wire(b: u8) -> Result<Kind, DecodeError> {
    Ok(match b {
        0 => Kind::Container,
        1 => Kind::Label,
        2 => Kind::Button,
        3 => Kind::TextInput,
        4 => Kind::Checkbox,
        5 => Kind::Slider,
        6 => Kind::Progress,
        7 => Kind::Image,
        8 => Kind::Custom,
        _ => return Err(DecodeError::InvalidData("unknown kind")),
    })
}

pub(crate) fn put_uvarint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn put_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_rect(out: &mut Vec<u8>, r: &Rect) {
    put_f32(out, r.x);
    put_f32(out, r.y);
    put_f32(out, r.w);
    put_f32(out, r.h);
}

fn put_opt_f32(out: &mut Vec<u8>, v: Option<f32>) {
    match v {
        Some(x) => {
            out.push(1);
            put_f32(out, x);
        }
        None => out.push(0),
    }
}

fn put_opt_color(out: &mut Vec<u8>, v: Option<Color>) {
    match v {
        Some(c) => {
            out.push(1);
            out.extend_from_slice(&[c.r, c.g, c.b, c.a]);
        }
        None => out.push(0),
    }
}

fn put_edges(out: &mut Vec<u8>, e: &Edges) {
    put_f32(out, e.top);
    put_f32(out, e.right);
    put_f32(out, e.bottom);
    put_f32(out, e.left);
}

fn put_style(out: &mut Vec<u8>, s: &Style) {
    out.push(match s.direction {
        Direction::Row => 0,
        Direction::Column => 1,
    });
    out.push(match s.align {
        Align::Start => 0,
        Align::Center => 1,
        Align::End => 2,
        Align::Stretch => 3,
    });
    out.push(match s.justify {
        Justify::Start => 0,
        Justify::Center => 1,
        Justify::End => 2,
        Justify::SpaceBetween => 3,
    });
    put_f32(out, s.font_size);
    put_f32(out, s.gap);
    put_f32(out, s.grow);
    put_f32(out, s.radius);
    put_edges(out, &s.padding);
    put_edges(out, &s.margin);
    put_opt_f32(out, s.width);
    put_opt_f32(out, s.height);
    out.extend_from_slice(&[s.fg.r, s.fg.g, s.fg.b, s.fg.a]);
    put_opt_color(out, s.bg);
    put_opt_color(out, s.border);
    match s.grid_cols {
        Some(cols) => {
            out.push(1);
            put_uvarint(out, cols as u64);
        }
        None => out.push(0),
    }
}

fn put_node(out: &mut Vec<u8>, n: &NodeSnapshot) {
    out.extend_from_slice(&n.id.to_le_bytes());
    out.extend_from_slice(&n.parent.unwrap_or(u64::MAX).to_le_bytes());
    put_uvarint(out, n.sibling_index as u64);
    out.push(kind_to_wire(n.kind));
    put_uvarint(out, n.text.len() as u64);
    out.extend_from_slice(n.text.as_bytes());
    put_rect(out, &n.rect);
    out.extend_from_slice(&n.value.to_le_bytes());
    out.push(if n.checked { 1 } else { 0 });
    put_style(out, &n.style);
}

pub(crate) struct Cursor<'a> {
    bytes: &'a [u8],
    pub(crate) pos: usize,
}

impl Cursor<'_> {
    pub(crate) fn byte(&mut self) -> Result<u8, DecodeError> {
        let b = *self.bytes.get(self.pos).ok_or(DecodeError::Truncated)?;
        self.pos += 1;
        Ok(b)
    }
    pub(crate) fn bytes(&mut self, n: usize) -> Result<&[u8], DecodeError> {
        let end = self.pos.checked_add(n).ok_or(DecodeError::Truncated)?;
        let s = self
            .bytes
            .get(self.pos..end)
            .ok_or(DecodeError::Truncated)?;
        self.pos = end;
        Ok(s)
    }
    pub(crate) fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, DecodeError> {
        Ok(f32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    pub(crate) fn uvarint(&mut self) -> Result<u64, DecodeError> {
        let mut v: u64 = 0;
        let mut shift = 0u32;
        loop {
            let b = self.byte()?;
            if shift == 63 && b > 1 {
                return Err(DecodeError::InvalidData("varint overflow"));
            }
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
            shift += 7;
            if shift >= 64 {
                return Err(DecodeError::InvalidData("varint overflow"));
            }
        }
    }
    fn rect(&mut self) -> Result<Rect, DecodeError> {
        Ok(Rect::new(
            self.f32()?,
            self.f32()?,
            self.f32()?,
            self.f32()?,
        ))
    }
    fn opt_f32(&mut self) -> Result<Option<f32>, DecodeError> {
        match self.byte()? {
            0 => Ok(None),
            1 => Ok(Some(self.f32()?)),
            _ => Err(DecodeError::InvalidData("bad option tag")),
        }
    }
    fn opt_color(&mut self) -> Result<Option<Color>, DecodeError> {
        match self.byte()? {
            0 => Ok(None),
            1 => {
                let b = self.bytes(4)?;
                Ok(Some(Color {
                    r: b[0],
                    g: b[1],
                    b: b[2],
                    a: b[3],
                }))
            }
            _ => Err(DecodeError::InvalidData("bad option tag")),
        }
    }
    fn edges(&mut self) -> Result<Edges, DecodeError> {
        Ok(Edges {
            top: self.f32()?,
            right: self.f32()?,
            bottom: self.f32()?,
            left: self.f32()?,
        })
    }
    fn style(&mut self) -> Result<Style, DecodeError> {
        let direction = match self.byte()? {
            0 => Direction::Row,
            1 => Direction::Column,
            _ => return Err(DecodeError::InvalidData("bad direction")),
        };
        let align = match self.byte()? {
            0 => Align::Start,
            1 => Align::Center,
            2 => Align::End,
            3 => Align::Stretch,
            _ => return Err(DecodeError::InvalidData("bad align")),
        };
        let justify = match self.byte()? {
            0 => Justify::Start,
            1 => Justify::Center,
            2 => Justify::End,
            3 => Justify::SpaceBetween,
            _ => return Err(DecodeError::InvalidData("bad justify")),
        };
        Ok(Style {
            font_size: self.f32()?,
            gap: self.f32()?,
            grow: self.f32()?,
            radius: self.f32()?,
            padding: self.edges()?,
            margin: self.edges()?,
            width: self.opt_f32()?,
            height: self.opt_f32()?,
            fg: {
                let b = self.bytes(4)?;
                Color {
                    r: b[0],
                    g: b[1],
                    b: b[2],
                    a: b[3],
                }
            },
            bg: self.opt_color()?,
            border: self.opt_color()?,
            grid_cols: match self.byte()? {
                0 => None,
                1 => Some(
                    usize::try_from(self.uvarint()?)
                        .map_err(|_| DecodeError::InvalidData("grid column count out of range"))?,
                ),
                _ => return Err(DecodeError::InvalidData("bad option tag")),
            },
            direction,
            align,
            justify,
        })
    }
    fn node(&mut self) -> Result<NodeSnapshot, DecodeError> {
        let id = self.u64()?;
        let parent_raw = self.u64()?;
        let parent = if parent_raw == u64::MAX {
            None
        } else {
            Some(parent_raw)
        };
        let sibling_index = usize::try_from(self.uvarint()?)
            .map_err(|_| DecodeError::InvalidData("sibling index out of range"))?;
        let kind = kind_from_wire(self.byte()?)?;
        let len = usize::try_from(self.uvarint()?).map_err(|_| DecodeError::Truncated)?;
        let text_bytes = self.bytes(len)?.to_vec();
        let text = String::from_utf8(text_bytes).map_err(|_| DecodeError::InvalidUtf8)?;
        let rect = self.rect()?;
        let value = f64::from_bits(self.u64()?);
        let checked = match self.byte()? {
            0 => false,
            1 => true,
            _ => return Err(DecodeError::InvalidData("bad checked tag")),
        };
        let style = self.style()?;
        Ok(NodeSnapshot {
            id,
            parent,
            sibling_index,
            kind,
            text,
            rect,
            style,
            value,
            checked,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::borrow::ToOwned;
    use alloc::boxed::Box;

    fn snap(id: u64, parent: Option<u64>, kind: Kind, text: &str, rect: Rect) -> NodeSnapshot {
        NodeSnapshot {
            id,
            parent,
            sibling_index: 0,
            kind,
            text: text.to_owned(),
            rect,
            style: Style::default(),
            value: 0.0,
            checked: false,
        }
    }

    fn sample() -> (Vec<NodeSnapshot>, Vec<NodeSnapshot>) {
        let mut styled = snap(
            3,
            Some(1),
            Kind::Label,
            "hello",
            Rect::new(8.0, 8.0, 50.0, 16.0),
        );
        styled.value = 0.1;
        styled.sibling_index = 1;
        styled.style = Style::default().width(120.0).gap(4.0).padding_all(6.0);
        styled.style.bg = Some(Color::rgb(10, 20, 30));
        styled.style.grid_cols = Some(2);
        let old = alloc::vec![
            snap(
                1,
                None,
                Kind::Container,
                "",
                Rect::new(0.0, 0.0, 300.0, 100.0)
            ),
            snap(
                2,
                Some(1),
                Kind::Button,
                "old",
                Rect::new(8.0, 8.0, 60.0, 24.0)
            ),
            snap(
                9,
                Some(1),
                Kind::Label,
                "gone",
                Rect::new(8.0, 40.0, 60.0, 16.0)
            ),
        ];
        let new = alloc::vec![
            old[0].clone(),
            snap(
                2,
                Some(1),
                Kind::Button,
                "new",
                Rect::new(8.0, 8.0, 60.0, 24.0)
            ),
            styled,
        ];
        (old, new)
    }

    #[test]
    fn apply_reaches_new_state() {
        let (old, new) = sample();
        let mut state = to_state(&old);
        let p = diff(&old, &new, (300.0, 100.0));
        assert_eq!(p.removes, alloc::vec![9]);
        assert_eq!(p.upserts.len(), 2, "changed button + new styled label");
        apply(&mut state, &p);
        assert_eq!(state, to_state(&new));
    }

    #[test]
    fn keyed_reorder_survives_patch_replay_without_geometry_changes() {
        let (_, old) = sample();
        let mut new = old.clone();
        new[1].sibling_index = 1;
        new[2].sibling_index = 0;
        new.swap(1, 2);
        let mut state = to_state(&old);
        let wire = diff(&old, &new, (300.0, 100.0)).encode();
        apply(&mut state, &Patch::decode(&wire).unwrap());
        let mut children: Vec<_> = state.values().filter(|n| n.parent == Some(1)).collect();
        children.sort_by_key(|n| n.sibling_index);
        assert_eq!(
            children.into_iter().map(|n| n.id).collect::<Vec<_>>(),
            alloc::vec![3, 2]
        );
    }

    #[test]
    fn empty_to_full_and_back() {
        let (old, _) = sample();
        let mut state = to_state(&[]);
        apply(&mut state, &diff(&[], &old, (300.0, 100.0)));
        assert_eq!(state, to_state(&old));
        let mut state2 = to_state(&old);
        apply(&mut state2, &diff(&old, &[], (300.0, 100.0)));
        assert!(state2.is_empty());
    }

    #[test]
    fn wire_round_trip_is_exact() {
        let (old, new) = sample();
        let p = diff(&old, &new, (300.0, 100.0));
        let bytes = p.encode();
        let back = Patch::decode(&bytes).expect("decode own encoding");
        assert_eq!(back, p);
        // Style fidelity: optionals survive (bg, width, grid_cols).
        let styled = back
            .upserts
            .iter()
            .find(|n| n.id == 3)
            .expect("styled node");
        assert_eq!(styled.style.bg, Some(Color::rgb(10, 20, 30)));
        assert_eq!(styled.style.width, Some(120.0));
        assert_eq!(styled.style.grid_cols, Some(2));
        assert_eq!(styled.style.padding.top, 6.0);
        let _ = Box::new(());
    }

    #[test]
    fn wire_v2_sequence_round_trips_and_v1_still_decodes() {
        let (old, new) = sample();
        let p = diff(&old, &new, (300.0, 100.0)).with_seq(42);
        let back = Patch::decode(&p.encode()).expect("decode own encoding");
        assert_eq!(back, p);
        assert_eq!(back.seq, Some(42));

        // Hand-built v1 frame (no sequence field): empty patch.
        let mut v1 = alloc::vec![];
        v1.extend_from_slice(b"IRUI");
        v1.push(1); // version 1
        v1.push(0); // flags: no viewport, no sequence concept
        v1.extend_from_slice(&[0, 0, 0]); // damage/removes/upserts counts
        let decoded = Patch::decode(&v1).expect("v1 decodes");
        assert_eq!(decoded.seq, None);
        assert!(decoded.is_empty());
    }

    #[test]
    fn decode_rejects_garbage() {
        assert!(Patch::decode(b"nope").is_err());
        assert!(Patch::decode(b"IRUI\x63\x00").is_err(), "future version");
        let (old, new) = sample();
        let mut bytes = diff(&old, &new, (300.0, 100.0)).encode();
        bytes.truncate(bytes.len() - 3);
        assert!(Patch::decode(&bytes).is_err(), "truncated patch");
    }

    #[test]
    fn patch_versions_reject_undefined_header_flags() {
        assert!(matches!(
            Patch::decode(b"IRUI\x01\x02\0\0\0"),
            Err(DecodeError::InvalidData(_))
        ));
        assert!(matches!(
            Patch::decode(b"IRUI\x02\x04\0\0\0"),
            Err(DecodeError::InvalidData(_))
        ));
    }
}
