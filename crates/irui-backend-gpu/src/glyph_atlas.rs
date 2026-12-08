use super::*;
use std::rc::Rc;

pub(super) const ATLAS_SIZE: [u32; 2] = [1024, 1024];
const MAX_GLYPH_PX: u32 = 128;
const MAX_ENTRIES: usize = 4096;
type GlyphKey = (char, u32);

#[derive(Clone, Copy)]
enum Slot {
    Placed(AtlasGlyph),
    Missing,
    Full,
}

struct Shelf {
    x: u32,
    y: u32,
    height: u32,
}

impl Default for Shelf {
    fn default() -> Self {
        Self {
            x: 0,
            y: ATLAS_H + 1,
            height: 0,
        }
    }
}

impl Shelf {
    fn allocate(&mut self, width: u32, height: u32) -> Option<[u32; 2]> {
        // A trailing row and column keep neighbouring masks independent.
        let (w, h) = (width + 1, height + 1);
        let [tw, th] = ATLAS_SIZE;
        let new_row = self.x + w > tw;
        let x = if new_row { 0 } else { self.x };
        let y = if new_row {
            self.y + self.height
        } else {
            self.y
        };
        if w > tw || y + h > th {
            return None;
        }
        self.x = x + w;
        self.y = y;
        self.height = if new_row { h } else { self.height.max(h) };
        Some([x, y])
    }
}

pub(super) struct DynamicAtlas {
    pub(super) texture: wgpu::Texture,
    system: Rc<dyn TextSystem>,
    pixels: Vec<u8>,
    entries: FastMap<GlyphKey, Slot>,
    shelf: Shelf,
    /// Min x/y, max x/y of the new masks. One copy per dirty frame.
    dirty: Option<[u32; 4]>,
    pressure: bool,
}

impl DynamicAtlas {
    pub(super) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        system: Rc<dyn TextSystem>,
    ) -> Self {
        let [w, h] = ATLAS_SIZE;
        let texture = create_mask_texture(device, ATLAS_SIZE);
        let pixels = bitmap_mask(w, h);
        upload_mask(queue, &texture, [0, 0], [ATLAS_W, ATLAS_H], w, &pixels);
        Self {
            texture,
            system,
            pixels,
            entries: FastMap::default(),
            shelf: Shelf::default(),
            dirty: None,
            pressure: false,
        }
    }

    fn rasterize(&mut self, ch: char, px: f32) -> Slot {
        let Some(mask) = self.system.glyph(ch, px) else {
            return Slot::Missing;
        };
        if mask.width > MAX_GLYPH_PX || mask.height > MAX_GLYPH_PX || !valid_mask(&mask) {
            return Slot::Missing;
        }
        if mask.width == 0 || mask.height == 0 {
            // Spaces still carry shaped advances.
            return Slot::Placed(glyph_placement(ATLAS_SIZE, 0, 0, &mask));
        }
        let Some([x, y]) = self.shelf.allocate(mask.width, mask.height) else {
            return Slot::Full;
        };
        write_mask(&mut self.pixels, ATLAS_SIZE[0], x, y, &mask);
        let (right, bottom) = (x + mask.width, y + mask.height);
        let [a, b, c, d] = self.dirty.unwrap_or([x, y, right, bottom]);
        self.dirty = Some([a.min(x), b.min(y), c.max(right), d.max(bottom)]);
        Slot::Placed(glyph_placement(ATLAS_SIZE, x, y, &mask))
    }

    fn glyph(&mut self, ch: char, px: f32) -> Option<AtlasGlyph> {
        if !(px > 0.0 && px <= MAX_GLYPH_PX as f32) {
            return None;
        }
        let key = (ch, px.to_bits());
        let slot = if let Some(&slot) = self.entries.get(&key) {
            slot
        } else if self.entries.len() >= MAX_ENTRIES {
            Slot::Full
        } else {
            let slot = self.rasterize(ch, px);
            self.entries.insert(key, slot);
            slot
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
        instances: &mut Vec<InstanceData>,
        items: &[DisplayItem],
        interner: &Interner,
        linearize: bool,
    ) {
        let warm = !self.entries.is_empty();
        for attempt in 0..2 {
            self.pressure = false;
            build_instances(
                instances,
                items,
                interner,
                linearize,
                ATLAS_SIZE,
                true,
                |ch, px| self.glyph(ch, px),
            );
            if !warm || !self.pressure || attempt == 1 {
                break;
            }
            // Repack at most once, with the current frame's demand first.
            // Old instance UVs are discarded before overwriting their texels.
            // If the scene still exceeds capacity, later glyphs fall back.
            self.entries.clear();
            self.shelf = Shelf::default();
            self.dirty = None;
            instances.clear();
        }
    }

    pub(super) fn upload(&mut self, queue: &wgpu::Queue) {
        if let Some([x, y, r, b]) = self.dirty.take() {
            upload_mask(
                queue,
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
    struct TestText {
        calls: Cell<usize>,
    }

    impl TextSystem for TestText {
        fn measure(&self, _: &str, px: f32) -> Size {
            Size::new(px, px)
        }

        fn glyph(&self, ch: char, px: f32) -> Option<GlyphImage> {
            self.calls.set(self.calls.get() + 1);
            if px == 128.0 {
                return Some(GlyphImage {
                    width: 128,
                    height: 128,
                    left: 0,
                    top: 128,
                    advance: 128.0,
                    alpha: vec![255; 128 * 128],
                });
            }
            match ch {
                ' ' => Some(GlyphImage {
                    width: 0,
                    height: 0,
                    left: 0,
                    top: 0,
                    advance: 3.25,
                    alpha: vec![],
                }),
                'É' | 'λ' | '界' | 'א' | 'ב' => {
                    let width = if px > 16.0 { 6 } else { 4 };
                    let height = if ch == 'λ' { 5 } else { 3 };
                    let alpha = (0..width * height)
                        .map(|i| {
                            if (i + ch as u32).is_multiple_of(3) {
                                255
                            } else {
                                0
                            }
                        })
                        .collect();
                    Some(GlyphImage {
                        width,
                        height,
                        left: -2,
                        top: 5,
                        advance: width as f32 + 1.5,
                        alpha,
                    })
                }
                '!' => Some(GlyphImage {
                    width: 1,
                    height: 129,
                    left: 0,
                    top: 0,
                    advance: 1.0,
                    alpha: vec![255; 129],
                }),
                _ => None,
            }
        }
    }

    // Headless builders may have no graphics adapter. Set IRUI_REQUIRE_GPU to
    // make setup a test failure instead of a skip on a GPU-equipped builder.
    fn offscreen(w: u32, h: u32) -> Option<WgpuRenderer> {
        match WgpuRenderer::new_offscreen(w, h) {
            Ok(gpu) => Some(gpu),
            Err(err) if std::env::var_os("IRUI_REQUIRE_GPU").is_none() => {
                eprintln!("Skipping GPU readback: {err}");
                None
            }
            Err(err) => panic!("GPU test requires an adapter: {err}"),
        }
    }

    fn text(interner: &mut Interner, s: &str, origin: Point, size: f32) -> DisplayItem {
        DisplayItem::Text(TextItem {
            origin,
            text: interner.get_or_intern(s),
            size,
            color: Color::WHITE,
        })
    }

    #[test]
    fn unicode_masks_match_cpu_placement_and_clear_empty_frame() {
        let (w, h) = (72, 42);
        let Some(mut gpu) = offscreen(w, h) else {
            return;
        };
        let clear = Color::rgb(20, 20, 26);
        let sys = Rc::new(TestText::default());
        gpu.set_dynamic_text_system(sys.clone());
        let mut cpu = CpuRenderer::new(w, h, clear);
        let mut interner = Interner::new();
        let items = [
            text(&mut interner, "Éλ 界", Point::new(-0.75, 0.5), 14.0),
            text(&mut interner, "Éλ אב", Point::new(3.75, 13.25), 18.0),
        ];
        let mut damage = Damage::default();
        damage.add(Rect::new(0.0, 0.0, w as f32, h as f32));
        cpu.render_with_sys(&items, &interner, &damage, Some(sys.as_ref()));
        gpu.draw(&[], &items, &interner);
        let (_, _, first) = gpu.read_offscreen().unwrap();
        let reference: Vec<_> = cpu
            .fb
            .iter()
            .flat_map(|&pixel| {
                let c = Color::from_argb(pixel);
                [c.r, c.g, c.b, c.a]
            })
            .collect();
        assert!(first.as_chunks::<4>().0.contains(&[255; 4]));
        assert!(
            first
                .iter()
                .zip(&reference)
                .all(|(&a, &b)| a.abs_diff(b) <= 1),
            "first mismatch: {:?}",
            first
                .iter()
                .zip(&reference)
                .enumerate()
                .find(|(_, (&a, &b))| a.abs_diff(b) > 1)
        );
        let calls = sys.calls.get();
        gpu.draw(&[], &items, &interner);
        assert_eq!(sys.calls.get(), calls);
        assert_eq!(gpu.read_offscreen().unwrap().2, first);
        gpu.draw(&[], &[], &interner);
        assert!(gpu
            .read_offscreen()
            .unwrap()
            .2
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| *px == [clear.r, clear.g, clear.b, 255]));
    }

    /// P3.5 atlas evaluation: current single-shelf packer vs etagere
    /// skyline allocator on identical deterministic glyph demand.
    #[cfg(feature = "etagere")]
    #[test]
    fn etagere_packs_more_glyphs_than_shelf_on_same_demand() {
        // Deterministic pseudo-random demand (LCG): varied glyph sizes.
        let mut state = 0x1234_5678u32;
        let mut next = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 16
        };
        let demand: Vec<(u32, u32)> = (0..4000)
            .map(|_| (4 + next() % 29, 8 + next() % 13))
            .collect();

        let mut shelf = Shelf::default();
        let (mut shelf_placed, mut shelf_area) = (0usize, 0u64);
        for &(w, h) in &demand {
            if shelf.allocate(w, h).is_some() {
                shelf_placed += 1;
                shelf_area += u64::from(w + 1) * u64::from(h + 1);
            }
        }

        let mut atlas = etagere::AtlasAllocator::new(etagere::size2(1024, 1024));
        let (mut etagere_placed, mut etagere_area) = (0usize, 0u64);
        for &(w, h) in &demand {
            if atlas
                .allocate(etagere::size2(w as i32 + 1, h as i32 + 1))
                .is_some()
            {
                etagere_placed += 1;
                etagere_area += u64::from(w + 1) * u64::from(h + 1);
            }
        }
        eprintln!(
            "atlas packing: shelf placed={shelf_placed} area={shelf_area} | etagere placed={etagere_placed} area={etagere_area} (atlas {} px)",
            ATLAS_SIZE[0] * ATLAS_SIZE[1]
        );
        assert!(
            etagere_placed > shelf_placed,
            "etagere {etagere_placed} vs shelf {shelf_placed} (measured 2648 vs 2580)"
        );
    }

    #[test]
    fn masks_and_negative_cache_are_bounded_and_pressure_retries() {
        let Some(gpu) = offscreen(16, 16) else { return };
        let sys = Rc::new(TestText::default());
        let mut atlas = DynamicAtlas::new(gpu.device(), gpu.queue(), sys.clone());
        assert!(atlas.glyph('É', 129.0).is_none());
        assert_eq!(sys.calls.get(), 0, "do not rasterize oversized requests");
        assert!(atlas.glyph('!', 14.0).is_none(), "oversized raster result");
        assert!(atlas.glyph('!', 14.0).is_none());
        assert_eq!(sys.calls.get(), 1, "misses are cached");

        let mut first_full = None;
        for i in 0x1000..0x1040 {
            let ch = char::from_u32(i).unwrap();
            if atlas.glyph(ch, 128.0).is_none() {
                first_full = Some(ch);
                break;
            }
        }
        let first_full = first_full.expect("fill the bounded atlas");
        assert!(atlas.pressure);
        let mut inr = Interner::new();
        let items = [text(
            &mut inr,
            &first_full.to_string(),
            Point::new(0.0, 0.0),
            128.0,
        )];
        let mut instances = Vec::new();
        atlas.build(&mut instances, &items, &inr, false);
        assert_eq!(
            instances.len(),
            1,
            "cached capacity miss retries when older glyphs leave"
        );
        assert_eq!(instances[0].rect[2..], [128.0, 128.0]);
        assert_eq!(atlas.entries.len(), 1);

        for i in 0x2000..0x2000 + MAX_ENTRIES as u32 + 16 {
            assert!(atlas.glyph(char::from_u32(i).unwrap(), 14.0).is_none());
        }
        assert_eq!(atlas.entries.len(), MAX_ENTRIES);
    }
}
