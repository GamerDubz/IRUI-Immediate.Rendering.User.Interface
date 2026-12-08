#[path = "../../../crates/irui-backend-gpu/src/glyph_atlas_shelf.rs"]
mod irui;

use etagere::{size2, AtlasAllocator};
use irui::{ATLAS_SIZE, MAX_ENTRIES, MAX_GLYPH_PX, RESERVED_ROWS};
use std::{collections::HashMap, ops::Range};

const STRIDE: usize = ATLAS_SIZE[0] as usize;
type Key = (char, u32);

#[derive(Clone, Copy)]
enum Slot {
    Missing,
    Empty,
    Placed([u32; 2]),
    Full,
}

struct Replay {
    entries: HashMap<Key, Slot>,
    // One owner ID per texel to detect overlapping padded rectangles. This
    // is instrumentation, not extra memory available to an allocator.
    owners: Vec<u32>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Stats {
    requests: u64,
    missing: u64,
    fallback: u64,
    repacks: u64,
    uploads: u64,
    upload_bytes: u64,
    peak_entries: usize,
}

#[derive(Clone, Copy)]
enum Trace {
    Steady,
    Scrolling,
    Oversubscribed,
    EntryCap,
}

impl Trace {
    fn frames(self) -> impl Iterator<Item = Vec<Key>> {
        let (frames, rows, step, keys): (_, _, _, usize) = match self {
            Self::Steady => (60, 220, 0, 220),
            Self::Scrolling => (120, 320, 29, 1800),
            Self::Oversubscribed => (48, 720, 137, 2800),
            Self::EntryCap => (2, 5000, 1, 5000),
        };
        (0..frames).map(move |frame| {
            (frame * step..frame * step + rows)
                .map(|i| {
                    let i = i % keys;
                    if matches!(self, Self::EntryCap) {
                        return (char::from_u32(0x4e00 + i as u32).unwrap(), 14);
                    }
                    // Nonoverlapping scalar ranges for Latin, Greek, Cyrillic,
                    // Hebrew, Arabic and CJK. Vary the size on repeated scalars.
                    let (start, span) = [
                        (0x0100, 128),
                        (0x0391, 54),
                        (0x0410, 112),
                        (0x05d0, 27),
                        (0x0620, 96),
                        (0x4e00, 768),
                    ][i % 6];
                    let (offset, scale) = (i / 6 % span, i / 6 / span);
                    let ch = char::from_u32((start + offset) as u32).unwrap();
                    let px = match self {
                        Self::Steady => 14 + 4 * (offset % 3),
                        _ => [14, 21, 32, 54, 72][offset % 5],
                    } as u32
                        + scale as u32;
                    if i.is_multiple_of(101) {
                        (' ', px)
                    } else {
                        (ch, px)
                    }
                })
                .collect()
        })
    }

    fn dimensions(self, (ch, px): Key) -> Option<[u32; 2]> {
        if ch == ' ' {
            return Some([0, 0]);
        }
        let code = ch as u32;
        if matches!(self, Self::EntryCap) {
            return None; // unsupported glyphs exercise the entry cap, not the texel cap
        }
        if code.is_multiple_of(43) {
            return None;
        }
        let width = if code >= 0x4e00 {
            px
        } else {
            (px / 3) + code % (px / 2)
        };
        let height = px - code % (px / 3);
        Some([width, height])
    }
}

type Dirty = Option<[u32; 4]>;

impl Replay {
    fn rect_rows([x, y]: [u32; 2], [w, h]: [u32; 2]) -> impl Iterator<Item = Range<usize>> {
        (y..y + h).map(move |row| {
            let start = row as usize * STRIDE + x as usize;
            start..start + w as usize
        })
    }

    fn build(
        &mut self,
        trace: Trace,
        frame: &[Key],
        allocate: &mut impl FnMut(Option<[u32; 2]>) -> Option<[u32; 2]>,
    ) -> (Dirty, bool, u64, u64) {
        let mut dirty: Dirty = None;
        let (mut pressure, mut missing, mut fallback) = (false, 0, 0);
        for &key in frame {
            let mask = trace.dimensions(key);
            let tag = (key.0 as u32) * (MAX_GLYPH_PX + 1) + key.1;
            let slot = if let Some(&slot) = self.entries.get(&key) {
                slot
            } else if self.entries.len() >= MAX_ENTRIES {
                Slot::Full
            } else {
                let slot = match mask {
                    None => Slot::Missing,
                    Some([0, 0]) => Slot::Empty,
                    Some([w, h]) if w > MAX_GLYPH_PX || h > MAX_GLYPH_PX => Slot::Missing,
                    Some([w, h]) => match allocate(Some([w, h])) {
                        Some(pos @ [x, y]) => {
                            assert!(
                                y >= RESERVED_ROWS
                                    && x + w < ATLAS_SIZE[0]
                                    && y + h < ATLAS_SIZE[1]
                            );
                            for row in Self::rect_rows(pos, [w + 1, h + 1]) {
                                let cells = &mut self.owners[row];
                                assert!(cells.iter().all(|&id| id == 0), "padded glyph overlap");
                                cells.fill(tag);
                            }
                            let [left, top, right, bottom] = dirty.unwrap_or([x, y, x + w, y + h]);
                            dirty = Some([
                                left.min(x),
                                top.min(y),
                                right.max(x + w),
                                bottom.max(y + h),
                            ]);
                            Slot::Placed(pos)
                        }
                        None => Slot::Full,
                    },
                };
                self.entries.insert(key, slot);
                slot
            };
            match slot {
                Slot::Missing => missing += 1,
                Slot::Full => {
                    pressure = true;
                    fallback += 1;
                }
                Slot::Empty => {}
                Slot::Placed(pos) => {
                    for row in Self::rect_rows(pos, mask.unwrap()) {
                        assert!(
                            self.owners[row].iter().all(|&id| id == tag),
                            "bad mask ownership"
                        );
                    }
                }
            }
        }
        (dirty, pressure, missing, fallback)
    }
}

fn replay(trace: Trace, mut allocate: impl FnMut(Option<[u32; 2]>) -> Option<[u32; 2]>) -> Stats {
    let mut stats = Stats::default();
    let mut atlas = Replay {
        entries: HashMap::new(),
        owners: vec![0; STRIDE * ATLAS_SIZE[1] as usize],
    };
    for frame in trace.frames() {
        let warm = !atlas.entries.is_empty();
        let (mut dirty, pressure, mut missing, mut fallback) =
            atlas.build(trace, &frame, &mut allocate);
        stats.peak_entries = stats.peak_entries.max(atlas.entries.len());
        if warm && pressure {
            stats.repacks += 1;
            atlas.entries.clear();
            atlas.owners.fill(0);
            allocate(None);
            (dirty, _, missing, fallback) = atlas.build(trace, &frame, &mut allocate);
            stats.peak_entries = stats.peak_entries.max(atlas.entries.len());
        }
        stats.requests += frame.len() as u64;
        stats.missing += missing;
        stats.fallback += fallback;
        if let Some([x, y, right, bottom]) = dirty {
            stats.uploads += 1;
            stats.upload_bytes += u64::from((right - x) * (bottom - y));
        }
    }
    stats
}

fn compare(trace: Trace) -> [Stats; 2] {
    let mut shelf = irui::Shelf::default();
    let baseline = replay(trace, |size| {
        if let Some([w, h]) = size {
            shelf.allocate(w, h)
        } else {
            shelf = irui::Shelf::default();
            None
        }
    });
    let mut etagere = AtlasAllocator::new(size2(
        ATLAS_SIZE[0] as i32,
        (ATLAS_SIZE[1] - RESERVED_ROWS) as i32,
    ));
    let candidate = replay(trace, |size| {
        if let Some([w, h]) = size {
            let pos = etagere
                .allocate(size2(w as i32 + 1, h as i32 + 1))?
                .rectangle
                .min;
            Some([pos.x as u32, pos.y as u32 + RESERVED_ROWS])
        } else {
            etagere.clear();
            None
        }
    });
    [baseline, candidate]
}

fn main() {
    println!("trace,allocator,requests,missing_glyphs,capacity_fallbacks,repacks,dirty_uploads,dirty_r8_bytes,peak_entries");
    for (name, trace) in [
        ("steady", Trace::Steady),
        ("scrolling", Trace::Scrolling),
        ("oversubscribed", Trace::Oversubscribed),
        ("entry_cap", Trace::EntryCap),
    ] {
        for (allocator, stats) in ["irui", "etagere"].into_iter().zip(compare(trace)) {
            println!(
                "{name},{allocator},{},{},{},{},{},{},{}",
                stats.requests,
                stats.missing,
                stats.fallback,
                stats.repacks,
                stats.uploads,
                stats.upload_bytes,
                stats.peak_entries
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_trace_keeps_the_same_glyphs_without_repacks() {
        let [baseline, candidate] = compare(Trace::Steady);
        assert_eq!(baseline.requests, candidate.requests);
        assert_eq!(baseline.missing, candidate.missing);
        for stats in [baseline, candidate] {
            assert_eq!((stats.fallback, stats.repacks, stats.uploads), (0, 0, 1));
        }
    }

    #[test]
    fn footprints_preserve_capacity_and_frame_policy_under_pressure() {
        for (trace, frames) in [(Trace::Scrolling, 120), (Trace::Oversubscribed, 48)] {
            let stats = compare(trace);
            assert!(stats[0].repacks > 0, "expected baseline pressure");
            for stats in stats {
                assert!(stats.repacks < frames, "no repack on the cold first frame");
                assert!(stats.uploads <= frames, "one upload per frame");
                assert!(stats.peak_entries <= MAX_ENTRIES);
            }
        }
    }

    #[test]
    fn negative_cache_counts_against_the_entry_limit() {
        let [baseline, candidate] = compare(Trace::EntryCap);
        assert_eq!(baseline, candidate);
        assert_eq!(baseline.peak_entries, MAX_ENTRIES);
        assert_eq!((baseline.repacks, baseline.uploads), (1, 0));
        assert!(baseline.fallback > 0);
    }
}
