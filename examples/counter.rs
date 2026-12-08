//! Elm (Iced) counter on IRUI: `button_msg` clicks become `Msg`s drained
//! through `update`; the next frame repaints only the damaged label line.
//! Run: cargo run --release --example counter  ->  target/counter.ppm
use irui::*;

struct Model {
    count: i32,
}
#[derive(Clone)]
enum Msg {
    Inc,
    Dec,
    Reset,
}
struct CounterApp;
impl Program for CounterApp {
    type Model = Model;
    type Msg = Msg;
    fn update(m: &mut Model, msg: Msg) {
        match msg {
            Msg::Inc => m.count += 1,
            Msg::Dec => m.count -= 1,
            Msg::Reset => m.count = 0,
        }
    }
    fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
        ui.column(
            Style::default()
                .bg(Color::from_hex(0x1a1a24))
                .padding_all(20.0)
                .gap(10.0)
                .grow(1.0),
            |ui| {
                ui.label_styled(
                    "IRUI Counter",
                    Style::default().font_size(20.0).fg(Color::WHITE),
                );
                ui.label(&format!("count: {}", m.count));
                ui.row(Style::default().gap(8.0), |ui| {
                    ui.button_msg("-", Msg::Dec);
                    ui.button_msg("+", Msg::Inc);
                    ui.button_msg("reset", Msg::Reset);
                });
                ui.label("Ui -> Msg -> update -> view -> diff -> damage");
            },
        );
    }
}

fn click(app: &mut App<CounterApp>, text: &str, label: &str) {
    let r = app.find_rect(text).expect("button");
    let s = app.frame(&FrameInput {
        mouse: Some(Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0)),
        click_edge: true,
        ..Default::default()
    });
    println!(
        "click {text:<6} ({label}): skipped={} damage_rects={} damage_area={:.0}px items={}",
        s.skipped, s.damage_rects, s.damage_area, s.items
    );
}

fn main() {
    let mut app = App::<CounterApp>::new(Model { count: 0 }, Size::new(520.0, 300.0));
    let s = app.frame(&FrameInput::default());
    println!(
        "frame 1       : skipped={} nodes={} items={} batches={} damage={} rects",
        s.skipped, s.nodes, s.items, s.batches, s.damage_rects
    );

    for _ in 0..3 {
        click(&mut app, "+", "msg applies next frame");
        let s = app.frame(&FrameInput::default());
        println!(
            "  repaint     : skipped={} damage_area={:.0}px texts={:?}",
            s.skipped,
            s.damage_area,
            app.scene_texts()
        );
    }
    click(&mut app, "-", "back down");
    app.frame(&FrameInput::default());
    let s = app.frame(&FrameInput::default());
    println!(
        "idle frame    : skipped={} (nothing changed -> no layout, no paint)",
        s.skipped
    );
    assert!(s.skipped);
    assert_eq!(app.model.count, 2);

    std::fs::create_dir_all("target").expect("counter output directory");
    app.write_ppm("target/counter.ppm").expect("write ppm");
    println!(
        "wrote target/counter.ppm  stats={:?} gpu_batches_seen={}",
        app.stats, app.gpu.batches_seen
    );
    println!(
        "layout cache hits={} misses={} | text cache hits={} misses={} | interned strings={}",
        app.layout_cache().hits,
        app.layout_cache().misses,
        app.text_cache().hits,
        app.text_cache().misses,
        app.interner().len()
    );
}
