use super::*;
use shelf::{Shelf, ATLAS_SIZE, MAX_ENTRIES, MAX_GLYPH_PX};
use std::rc::Rc;

#[derive(Clone, Copy)]
enum Slot {
    Placed(AtlasGlyph),
    Missing,
    Full,
}

pub(super) struct DynamicAtlas {
    pub(super) texture: Texture,
    system: Rc<dyn TextSystem>,
    pixels: Vec<u8>,
    entries: FastMap<(char, u32), Slot>,
    shelf: Shelf,
    /// Min x/y, max x/y of the new masks. One copy per dirty frame.
    dirty: Option<[u32; 4]>,
    pressure: bool,
    #[cfg(test)]
    uploads: usize,
}

impl DynamicAtlas {
    pub(super) fn new(dev: &Device, q: &Queue, system: Rc<dyn TextSystem>) -> Self {
        let [w, h] = ATLAS_SIZE;
        let texture = create_mask_texture(dev, ATLAS_SIZE);
        let pixels = bitmap_mask(w, h);
        upload_mask(q, &texture, [0, 0], [ATLAS_W, ATLAS_H], w, &pixels);
        Self {
            texture,
            system,
            pixels,
            entries: FastMap::default(),
            shelf: Shelf::default(),
            dirty: None,
            pressure: false,
            #[cfg(test)]
            uploads: 0,
        }
    }

    fn rasterize(&mut self, ch: char, px: f32) -> Slot {
        let Some(m) = self.system.glyph(ch, px) else {
            return Slot::Missing;
        };
        if m.width > MAX_GLYPH_PX || m.height > MAX_GLYPH_PX || !valid_mask(&m) {
            return Slot::Missing;
        }
        if m.width == 0 || m.height == 0 {
            return Slot::Placed(glyph_placement(ATLAS_SIZE, 0, 0, &m));
        }
        let Some([x, y]) = self.shelf.allocate(m.width, m.height) else {
            return Slot::Full;
        };
        write_mask(&mut self.pixels, ATLAS_SIZE[0], x, y, &m);
        let [a, d, c, e] = self.dirty.unwrap_or([x, y, x + m.width, y + m.height]);
        self.dirty = Some([a.min(x), d.min(y), c.max(x + m.width), e.max(y + m.height)]);
        Slot::Placed(glyph_placement(ATLAS_SIZE, x, y, &m))
    }

    fn glyph(&mut self, ch: char, px: f32) -> Option<AtlasGlyph> {
        if !(px > 0.0 && px <= MAX_GLYPH_PX as f32) {
            return None;
        }
        let key = (ch, px.to_bits());
        let slot = match self.entries.get(&key) {
            Some(&s) => s,
            None if self.entries.len() >= MAX_ENTRIES => Slot::Full,
            None => {
                let s = self.rasterize(ch, px);
                self.entries.insert(key, s);
                s
            }
        };
        match slot {
            Slot::Placed(g) => Some(g),
            Slot::Missing => None,
            Slot::Full => {
                self.pressure = true;
                None
            }
        }
    }

    pub(super) fn build(
        &mut self,
        insts: &mut Vec<InstanceData>,
        items: &[DisplayItem],
        inr: &Interner,
        lin: bool,
    ) {
        let warm = !self.entries.is_empty();
        for attempt in 0..2 {
            self.pressure = false;
            build_instances(insts, items, inr, lin, ATLAS_SIZE, true, |c, px| {
                self.glyph(c, px)
            });
            if !warm || !self.pressure || attempt == 1 {
                break;
            }
            self.entries.clear();
            self.shelf = Shelf::default();
            self.dirty = None;
            insts.clear();
        }
    }

    pub(super) fn upload(&mut self, q: &Queue) {
        if let Some([x, y, r, b]) = self.dirty.take() {
            #[cfg(test)]
            {
                self.uploads += 1;
            }
            upload_mask(
                q,
                &self.texture,
                [x, y],
                [r - x, b - y],
                ATLAS_SIZE[0],
                &self.pixels,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use irui_core::tree::Damage;
    use std::cell::Cell;

    #[derive(Default)]
    struct TestText(Cell<usize>);
    impl TextSystem for TestText {
        fn measure(&self, _: &str, px: f32) -> Size {
            Size::new(px, px)
        }
        fn glyph(&self, ch: char, px: f32) -> Option<GlyphImage> {
            self.0.set(self.0.get() + 1);
            let mk = |w, h, left, top, adv, alpha| GlyphImage {
                width: w,
                height: h,
                left,
                top,
                advance: adv,
                alpha,
            };
            if px == 128.0 {
                return Some(mk(128, 128, 0, 128, 128.0, vec![255; 128 * 128]));
            }
            match ch {
                ' ' => Some(mk(0, 0, 0, 0, 3.25, vec![])),
                'É' | 'λ' | '界' | 'א' | 'ב' => {
                    let (w, h) = (if px > 16.0 { 6 } else { 4 }, if ch == 'λ' { 5 } else { 3 });
                    let alpha = (0..w * h)
                        .map(|i| {
                            if (i + ch as u32).is_multiple_of(3) {
                                255
                            } else {
                                0
                            }
                        })
                        .collect();
                    Some(mk(w, h, -2, 5, w as f32 + 1.5, alpha))
                }
                '!' => Some(mk(1, 129, 0, 0, 1.0, vec![255; 129])),
                _ => None,
            }
        }
    }

    #[test]
    fn unicode_masks_and_pressure() {
        let Some(mut gpu) = test_offscreen(72, 42) else {
            return;
        };
        let clear = Color::rgb(20, 20, 26);
        let sys = Rc::new(TestText::default());
        gpu.set_dynamic_text_system(sys.clone());
        let mut cpu = CpuRenderer::new(72, 42, clear);
        let mut inr = Interner::new();
        let mk = |inr: &mut Interner, s, o, sz| {
            DisplayItem::Text(TextItem {
                origin: o,
                text: inr.get_or_intern(s),
                size: sz,
                color: Color::WHITE,
            })
        };
        let items = [
            mk(&mut inr, "Éλ 界", Point::new(-0.75, 0.5), 14.0),
            mk(&mut inr, "Éλ אב", Point::new(3.75, 13.25), 18.0),
        ];
        let mut dmg = Damage::default();
        dmg.add(Rect::new(0.0, 0.0, 72.0, 42.0));
        cpu.render_with_sys(&items, &inr, &dmg, Some(sys.as_ref()));
        gpu.draw(&[], &items, &inr);
        assert_eq!(gpu.dynamic.as_ref().unwrap().uploads, 1);
        let first = gpu.read_offscreen().unwrap().2;
        let ref_px: Vec<_> = cpu
            .fb
            .iter()
            .flat_map(|&p| {
                let c = Color::from_argb(p);
                [c.r, c.g, c.b, c.a]
            })
            .collect();
        assert!(first.as_chunks::<4>().0.contains(&[255; 4]));
        assert!(first.iter().zip(&ref_px).all(|(&a, &b)| a.abs_diff(b) <= 1));
        let calls = sys.0.get();
        gpu.draw(&[], &items, &inr);
        assert_eq!(
            (sys.0.get(), gpu.dynamic.as_ref().unwrap().uploads),
            (calls, 1)
        );
        gpu.draw(&[], &[], &inr);
        assert!(gpu
            .read_offscreen()
            .unwrap()
            .2
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [clear.r, clear.g, clear.b, 255]));

        let sys2 = Rc::new(TestText::default());
        let mut atlas = DynamicAtlas::new(gpu.device(), gpu.queue(), sys2.clone());
        assert!(atlas.glyph('É', 129.0).is_none() && sys2.0.get() == 0);
        assert!(
            atlas.glyph('!', 14.0).is_none()
                && atlas.glyph('!', 14.0).is_none()
                && sys2.0.get() == 1
        );
        let full = (0x1000..0x1040)
            .map(|i| char::from_u32(i).unwrap())
            .find(|&c| atlas.glyph(c, 128.0).is_none())
            .unwrap();
        assert!(atlas.pressure);
        let mut insts = Vec::new();
        let one = [mk(&mut inr, &full.to_string(), Point::new(0.0, 0.0), 128.0)];
        atlas.build(&mut insts, &one, &inr, false);
        assert_eq!(insts.len(), 1);
        assert_eq!(insts[0].rect[2..], [128.0, 128.0]);
        assert_eq!(atlas.entries.len(), 1);
        for i in 0x2000..0x2000 + MAX_ENTRIES as u32 + 16 {
            assert!(atlas.glyph(char::from_u32(i).unwrap(), 14.0).is_none());
        }
        assert_eq!(atlas.entries.len(), MAX_ENTRIES);
    }

    /// Atlas evaluation: current single-shelf packer vs etagere
    /// skyline allocator on identical deterministic glyph demand.
    #[cfg(feature = "etagere")]
    #[test]
    fn etagere_packs_more_glyphs_than_shelf_on_same_demand() {
        let mut s = 0x1234_5678u32;
        let mut next = || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            s >> 16
        };
        let demand: Vec<_> = (0..4000)
            .map(|_| (4 + next() % 29, 8 + next() % 13))
            .collect();
        let mut shelf = Shelf::default();
        let mut atlas = etagere::AtlasAllocator::new(etagere::size2(1024, 1024));
        let sp = demand
            .iter()
            .filter(|&&(w, h)| shelf.allocate(w, h).is_some())
            .count();
        let ep = demand
            .iter()
            .filter(|&&(w, h)| {
                atlas
                    .allocate(etagere::size2(w as i32 + 1, h as i32 + 1))
                    .is_some()
            })
            .count();
        assert!(ep > sp);
    }
}
