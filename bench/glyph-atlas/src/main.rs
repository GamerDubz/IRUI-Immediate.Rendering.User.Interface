#[path = "../../../crates/irui-backend-gpu/src/glyph_atlas_shelf.rs"]
mod irui;

use etagere::{size2, AtlasAllocator};
use irui::{ATLAS_SIZE, MAX_ENTRIES, MAX_GLYPH_PX, RESERVED_ROWS};
use std::{collections::HashMap, ops::Range};

const STRIDE: usize = ATLAS_SIZE[0] as usize;
type Key = (char, u32);
type Dirty = Option<[u32; 4]>;

#[derive(Clone, Copy)]
enum Slot { Missing, Empty, Placed([u32; 2]), Full }

#[derive(Debug, Default, PartialEq, Eq)]
struct Stats { requests: u64, missing: u64, fallback: u64, repacks: u64, uploads: u64, upload_bytes: u64, peak_entries: usize }

#[derive(Clone, Copy)]
enum Trace { Steady, Scrolling, Oversubscribed, EntryCap }

impl Trace {
    fn frames(self) -> impl Iterator<Item = Vec<Key>> {
        let (frames, rows, step, keys): (_, _, _, usize) = match self {
            Self::Steady => (60, 220, 0, 220),
            Self::Scrolling => (120, 320, 29, 1800),
            Self::Oversubscribed => (48, 720, 137, 2800),
            Self::EntryCap => (2, 5000, 1, 5000),
        };
        (0..frames).map(move |f| (f * step..f * step + rows).map(|i| {
            let i = i % keys;
            if matches!(self, Self::EntryCap) { return (char::from_u32(0x4e00 + i as u32).unwrap(), 14); }
            let (start, span) = [(0x0100, 128), (0x0391, 54), (0x0410, 112), (0x05d0, 27), (0x0620, 96), (0x4e00, 768)][i % 6];
            let (off, scale) = (i / 6 % span, i / 6 / span);
            let ch = char::from_u32((start + off) as u32).unwrap();
            let px = (if matches!(self, Self::Steady) { 14 + 4 * (off % 3) } else { [14, 21, 32, 54, 72][off % 5] } + scale) as u32;
            if i.is_multiple_of(101) { (' ', px) } else { (ch, px) }
        }).collect())
    }
    fn dimensions(self, (ch, px): Key) -> Option<[u32; 2]> {
        if ch == ' ' { return Some([0, 0]); }
        let code = ch as u32;
        if matches!(self, Self::EntryCap) || code.is_multiple_of(43) { return None; }
        Some([if code >= 0x4e00 { px } else { px / 3 + code % (px / 2) }, px - code % (px / 3)])
    }
}

struct Replay { entries: HashMap<Key, Slot>, owners: Vec<u32> }
impl Replay {
    fn rows([x, y]: [u32; 2], [w, h]: [u32; 2]) -> impl Iterator<Item = Range<usize>> {
        (y..y + h).map(move |r| { let s = r as usize * STRIDE + x as usize; s..s + w as usize })
    }
    fn build(&mut self, trace: Trace, frame: &[Key], alloc: &mut impl FnMut(Option<[u32; 2]>) -> Option<[u32; 2]>) -> (Dirty, bool, u64, u64) {
        let (mut dirty, mut pressure, mut missing, mut fallback): (Dirty, _, _, _) = (None, false, 0, 0);
        for &key in frame {
            let (mask, tag) = (trace.dimensions(key), (key.0 as u32) * (MAX_GLYPH_PX + 1) + key.1);
            let slot = if let Some(&s) = self.entries.get(&key) { s }
            else if self.entries.len() >= MAX_ENTRIES { Slot::Full }
            else {
                let s = match mask {
                    None => Slot::Missing,
                    Some([0, 0]) => Slot::Empty,
                    Some([w, h]) if w > MAX_GLYPH_PX || h > MAX_GLYPH_PX => Slot::Missing,
                    Some([w, h]) => match alloc(Some([w, h])) {
                        Some(pos @ [x, y]) => {
                            assert!(y >= RESERVED_ROWS && x + w < ATLAS_SIZE[0] && y + h < ATLAS_SIZE[1]);
                            for row in Self::rows(pos, [w + 1, h + 1]) {
                                assert!(self.owners[row.clone()].iter().all(|&id| id == 0), "padded glyph overlap");
                                self.owners[row].fill(tag);
                            }
                            let [l, t, r, b] = dirty.unwrap_or([x, y, x + w, y + h]);
                            dirty = Some([l.min(x), t.min(y), r.max(x + w), b.max(y + h)]);
                            Slot::Placed(pos)
                        }
                        None => Slot::Full,
                    },
                };
                self.entries.insert(key, s);
                s
            };
            match slot {
                Slot::Missing => missing += 1,
                Slot::Full => { pressure = true; fallback += 1; }
                Slot::Empty => {}
                Slot::Placed(pos) => for row in Self::rows(pos, mask.unwrap()) {
                    assert!(self.owners[row].iter().all(|&id| id == tag), "bad mask ownership");
                },
            }
        }
        (dirty, pressure, missing, fallback)
    }
}

fn replay(trace: Trace, mut alloc: impl FnMut(Option<[u32; 2]>) -> Option<[u32; 2]>) -> Stats {
    let (mut stats, mut atlas) = (Stats::default(), Replay { entries: HashMap::new(), owners: vec![0; STRIDE * ATLAS_SIZE[1] as usize] });
    for frame in trace.frames() {
        let warm = !atlas.entries.is_empty();
        let (mut dirty, pressure, mut missing, mut fallback) = atlas.build(trace, &frame, &mut alloc);
        stats.peak_entries = stats.peak_entries.max(atlas.entries.len());
        if warm && pressure {
            stats.repacks += 1;
            atlas.entries.clear();
            atlas.owners.fill(0);
            alloc(None);
            (dirty, _, missing, fallback) = atlas.build(trace, &frame, &mut alloc);
            stats.peak_entries = stats.peak_entries.max(atlas.entries.len());
        }
        stats.requests += frame.len() as u64;
        stats.missing += missing;
        stats.fallback += fallback;
        if let Some([x, y, r, b]) = dirty {
            stats.uploads += 1;
            stats.upload_bytes += u64::from((r - x) * (b - y));
        }
    }
    stats
}

fn compare(trace: Trace) -> [Stats; 2] {
    let mut shelf = irui::Shelf::default();
    let baseline = replay(trace, |sz| match sz {
        Some([w, h]) => shelf.allocate(w, h),
        None => { shelf = irui::Shelf::default(); None }
    });
    let mut etagere = AtlasAllocator::new(size2(ATLAS_SIZE[0] as i32, (ATLAS_SIZE[1] - RESERVED_ROWS) as i32));
    let candidate = replay(trace, |sz| match sz {
        Some([w, h]) => {
            let p = etagere.allocate(size2(w as i32 + 1, h as i32 + 1))?.rectangle.min;
            Some([p.x as u32, p.y as u32 + RESERVED_ROWS])
        }
        None => { etagere.clear(); None }
    });
    [baseline, candidate]
}

fn main() {
    println!("trace,allocator,requests,missing_glyphs,capacity_fallbacks,repacks,dirty_uploads,dirty_r8_bytes,peak_entries");
    for (name, trace) in [("steady", Trace::Steady), ("scrolling", Trace::Scrolling), ("oversubscribed", Trace::Oversubscribed), ("entry_cap", Trace::EntryCap)] {
        for (a, s) in ["irui", "etagere"].into_iter().zip(compare(trace)) {
            println!("{name},{a},{},{},{},{},{},{},{}", s.requests, s.missing, s.fallback, s.repacks, s.uploads, s.upload_bytes, s.peak_entries);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traces_preserve_invariants() {
        let [b, c] = compare(Trace::Steady);
        assert_eq!((b.requests, b.missing), (c.requests, c.missing));
        for s in [b, c] { assert_eq!((s.fallback, s.repacks, s.uploads), (0, 0, 1)); }
        for (t, frames) in [(Trace::Scrolling, 120), (Trace::Oversubscribed, 48)] {
            let st = compare(t);
            assert!(st[0].repacks > 0);
            for s in st { assert!(s.repacks < frames && s.uploads <= frames && s.peak_entries <= MAX_ENTRIES); }
        }
        let [b, c] = compare(Trace::EntryCap);
        assert!(b == c && b.peak_entries == MAX_ENTRIES && (b.repacks, b.uploads) == (1, 0) && b.fallback > 0);
    }
}
