//! Shaped-text CPU draw benchmark. Run: cargo run --locked --release --features shaped-text --example bench_shaped_draw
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
    let mut inr = Interner::new();
    let scenes: Vec<Vec<DisplayItem>> = (0..FRAMES)
        .map(|f| {
            (0..ROWS)
                .map(|r| {
                    let v = if r < changes_per_frame { f } else { 0 };
                    DisplayItem::Text(TextItem {
                        origin: Point::new(12.0, (r * ROW_HEIGHT + 3) as f32),
                        text: inr
                            .get_or_intern(&format!("Expedition {r:02}  |  checkpoint {v:03}")),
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
    let dmg = Damage {
        rects: vec![Rect::new(
            0.0,
            0.0,
            WIDTH as f32,
            (changes_per_frame * ROW_HEIGHT) as f32,
        )],
    };
    let (sys, mut ren) = (
        CosmicTextSystem::new(),
        CpuRenderer::new(WIDTH, HEIGHT, Color::BLACK),
    );
    ren.render_with_sys(&scenes[0], &inr, &full, Some(&sys));
    for s in &scenes[..20] {
        ren.render_with_sys(s, &inr, &dmg, Some(&sys));
    }
    let (mut el, mut px) = (Duration::ZERO, DefaultHasher::new());
    for s in &scenes {
        let t0 = Instant::now();
        ren.render_with_sys(s, &inr, &dmg, Some(&sys));
        el += t0.elapsed();
        ren.fb.hash(&mut px);
    }
    println!(
        "{label}: {:.4} ms/draw ({FRAMES} draws), pixel sequence {:016x}",
        el.as_secs_f64() * 1000.0 / FRAMES as f64,
        px.finish()
    );
}

fn main() {
    measure("one changing label in an 18-row scene", 1);
    measure("18 changing rows", ROWS);
}
