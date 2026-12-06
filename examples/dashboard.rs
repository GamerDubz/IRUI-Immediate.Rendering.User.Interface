//! Dashboard: flex rows/columns, sidebar, cards, slider drag, checkboxes,
//! text input — one scene, CPU-rasterized (and batchable to wgpu unchanged).
//! Run: cargo run --release --example dashboard  ->  target/dashboard.ppm
use fusion_ui::*;

struct Model {
    volume: f64,
    dark: bool,
    wifi: bool,
    name: String,
    page: i32,
}
#[derive(Clone)]
enum Msg {
    Page(i32),
}
struct Dash;
impl Program for Dash {
    type Model = Model;
    type Msg = Msg;
    fn update(m: &mut Model, msg: Msg) {
        match msg {
            Msg::Page(p) => m.page = p,
        }
    }
    fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
        let bg = if m.dark {
            Color::from_hex(0x14141c)
        } else {
            Color::from_hex(0xeef0f4)
        };
        let fg = if m.dark {
            Color::from_hex(0xe6e6eb)
        } else {
            Color::from_hex(0x181820)
        };
        ui.row(Style::default().bg(bg).fg(fg).grow(1.0), |ui| {
            // sidebar
            ui.column(
                Style::default()
                    .bg(Color::from_hex(0x1d1d28))
                    .padding_all(14.0)
                    .gap(8.0)
                    .width(150.0),
                |ui| {
                    ui.label_styled("FUSION", Style::default().fg(Color::WHITE).font_size(17.0));
                    for (i, name) in ["Overview", "Settings", "About"].iter().enumerate() {
                        let st = if m.page == i as i32 {
                            Style::default().bg(Color::from_hex(0x2e8bff))
                        } else {
                            Style::default().bg(Color::from_hex(0x2a2a36))
                        };
                        ui.button_msg_styled(name, st, Msg::Page(i as i32));
                    }
                    ui.spacer(Style::default().grow(1.0));
                    ui.label_styled("v0.1.0", Style::default().fg(Color::from_hex(0x8a8a95)));
                },
            );
            // main column
            ui.column(
                Style::default().padding_all(18.0).gap(12.0).grow(1.0),
                |ui| {
                    ui.label_styled(
                        &format!(
                            "Hello, {}",
                            if m.name.is_empty() {
                                "stranger"
                            } else {
                                &m.name
                            }
                        ),
                        Style::default().font_size(20.0),
                    );
                    ui.row(Style::default().gap(12.0), |ui| {
                        for (title, value) in
                            [("CPU", "38%"), ("Memory", "1.2 GB"), ("Uptime", "4d 12h")]
                        {
                            ui.column(
                                Style::default()
                                    .bg(Color::from_hex(0x222230))
                                    .padding_all(12.0)
                                    .gap(4.0)
                                    .grow(1.0)
                                    .radius(8.0),
                                |ui| {
                                    ui.label_styled(
                                        title,
                                        Style::default().fg(Color::from_hex(0x9a9aa8)),
                                    );
                                    ui.label_styled(value, Style::default().font_size(18.0));
                                },
                            );
                        }
                    });
                    let (changed, v) = ui.slider(m.volume, Style::default().width(320.0));
                    if changed {
                        m.volume = v;
                    }
                    ui.label(&format!("volume: {:.0}%", m.volume * 100.0));
                    ui.checkbox("dark mode", &mut m.dark);
                    ui.checkbox("wifi", &mut m.wifi);
                    ui.text_input(
                        &mut m.name,
                        "type your name…",
                        Style::default().width(240.0),
                    );
                    ui.image("assets/logo.png", Style::default().size(72.0, 48.0));
                },
            );
        });
    }
}

fn main() {
    let mut app = App::<Dash>::new(
        Model {
            volume: 0.4,
            dark: true,
            wifi: true,
            name: String::new(),
            page: 0,
        },
        Size::new(800.0, 600.0),
    );
    #[cfg(feature = "shaped-text")]
    app.set_text_system(std::rc::Rc::new(CosmicTextSystem::new()));
    let s = app.frame(&FrameInput::default());
    println!(
        "frame 1: nodes={} items={} batches={} damage_area={:.0} (viewport {:.0})",
        s.nodes,
        s.items,
        s.batches,
        s.damage_area,
        800.0 * 600.0
    );

    // Type a name in one frame, then toggle dark mode: damage stays local.
    app.frame(&FrameInput {
        text: "Ada".to_owned(),
        ..Default::default()
    });
    let r = app.find_rect("dark mode").expect("checkbox");
    app.frame(&FrameInput {
        mouse: Some(Point::new(r.x + 4.0, r.y + 4.0)),
        click_edge: true,
        ..Default::default()
    });
    let s = app.frame(&FrameInput {
        text: " ".to_owned(),
        ..Default::default()
    });
    println!(
        "after typing+theme toggle: damage_area={:.0}px ({:.1}% of screen; a theme flip legitimately repaints all) volume={:.2} dark={} name={:?}",
        s.damage_area,
        100.0 * s.damage_area / 480_000.0,
        app.model.volume,
        app.model.dark,
        app.model.name
    );

    app.write_ppm("target/dashboard.ppm").expect("write ppm");
    println!("wrote target/dashboard.ppm stats={:?}", app.stats);

    // toggle back so the screenshot shows the dark dashboard
    let r = app.find_rect("dark mode").expect("checkbox");
    app.frame(&FrameInput {
        mouse: Some(Point::new(r.x + 4.0, r.y + 4.0)),
        click_edge: true,
        ..Default::default()
    });
    app.frame(&FrameInput::default());
    app.write_ppm("target/dashboard.ppm").expect("write ppm");
    println!("final screenshot (dark) rewritten; stats={:?}", app.stats);
}
