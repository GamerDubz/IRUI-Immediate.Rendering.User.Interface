//! Shaped-text CPU draw benchmark from PR #6.
//! Run: cargo run --locked --release --features shaped-text --example bench_shaped_draw
//! Compare the pixel sequence hashes using the same toolchain and fonts.
use irui::{
    render::{CpuRenderer, DisplayItem, TextItem},
    tree::Damage,
    Color, CosmicTextSystem, Interner, Point, Rect,
};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    time::{Duration, Instant},
};

const WIDTH: u32 = 480;
const ROWS: usize = 18;
const ROW_HEIGHT: usize = 24;
const HEIGHT: u32 = (ROWS * ROW_HEIGHT) as u32;
const FRAMES: usize = 120;

fn measure(label: &str, changes_per_frame: usize) {
    let mut interner = Interner::new();
    let scenes: Vec<Vec<DisplayItem>> = (0..FRAMES)
        .map(|frame| {
            (0..ROWS)
                .map(|row| {
                    let value = if row < changes_per_frame { frame } else { 0 };
                    DisplayItem::Text(TextItem {
                        origin: Point::new(12.0, (row * ROW_HEIGHT + 3) as f32),
                        text: interner.get_or_intern(&format!(
                            "Expedition {row:02}  |  checkpoint {value:03}"
                        )),
                        size: 16.0,
                        color: Color::WHITE,
                    })
                })
                .collect()
        })
        .collect();
    let full = Damage {
        rects: vec![Rect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32)],
    };
    let damage = Damage {
        rects: vec![Rect::new(
            0.0,
            0.0,
            WIDTH as f32,
            (changes_per_frame * ROW_HEIGHT) as f32,
        )],
    };
    let system = CosmicTextSystem::new();
    let mut renderer = CpuRenderer::new(WIDTH, HEIGHT, Color::BLACK);
    renderer.render_with_sys(&scenes[0], &interner, &full, Some(&system));
    for scene in &scenes[..20] {
        renderer.render_with_sys(scene, &interner, &damage, Some(&system));
    }

    let mut elapsed = Duration::ZERO;
    let mut pixels = DefaultHasher::new();
    for scene in &scenes {
        let start = Instant::now();
        renderer.render_with_sys(scene, &interner, &damage, Some(&system));
        elapsed += start.elapsed();
        renderer.fb.hash(&mut pixels);
    }
    println!(
        "{label}: {:.4} ms/draw ({FRAMES} draws), pixel sequence {:016x}",
        elapsed.as_secs_f64() * 1000.0 / FRAMES as f64,
        pixels.finish(),
    );
}

fn main() {
    measure("one changing label in an 18-row scene", 1);
    measure("18 changing rows", ROWS);
}
