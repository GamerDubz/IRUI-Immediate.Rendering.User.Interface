//! Dashboard: flex rows/columns, sidebar, cards, slider drag, checkboxes,
//! text input — one scene, CPU-rasterized (and batchable to wgpu unchanged).
//! Run: cargo run --release --example dashboard  ->  target/dashboard.ppm
//! Interactive: cargo run --features softbuffer --example dashboard -- --window
use fusion_ui::*;

struct Model {
    volume: f64,
    dark: bool,
    wifi: bool,
    name: String,
    page: i32,
    text_scale: u8,
}

const DEFAULT_SCALE: u8 = 100;
const SCALE_STEP: u8 = 10;

struct Palette {
    background: Color,
    surface: Color,
    text: Color,
    muted: Color,
}

impl Palette {
    fn for_dark(dark: bool) -> Self {
        let [background, surface, text, muted] = if dark {
            [0x14141c, 0x222230, 0xe6e6eb, 0x9a9aa8]
        } else {
            [0xeef0f4, 0xffffff, 0x181820, 0x565662]
        }
        .map(Color::from_hex);
        Self {
            background,
            surface,
            text,
            muted,
        }
    }

    fn text(&self, size: f32, scale: f32) -> Style {
        Style::default().fg(self.text).font_size(size * scale)
    }
}
#[derive(Clone)]
enum Msg {
    Page(i32),
    Smaller,
    Larger,
    ResetText,
}
struct Dash;
impl Program for Dash {
    type Model = Model;
    type Msg = Msg;
    fn update(m: &mut Model, msg: Msg) {
        match msg {
            Msg::Page(p) => m.page = p,
            Msg::Smaller => m.text_scale = (m.text_scale - SCALE_STEP).max(80),
            Msg::Larger => m.text_scale = (m.text_scale + SCALE_STEP).min(130),
            Msg::ResetText => m.text_scale = DEFAULT_SCALE,
        }
    }
    fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
        let palette = Palette::for_dark(m.dark);
        let action_color = Color::from_hex(0x245eb0);
        let scale = f32::from(m.text_scale) / f32::from(DEFAULT_SCALE);
        ui.row(Style::default().bg(palette.background).grow(1.0), |ui| {
            // sidebar
            ui.column(
                Style::default()
                    .bg(Color::from_hex(0x1d1d28))
                    .padding_all(14.0)
                    .gap(8.0)
                    .width(150.0),
                |ui| {
                    ui.label_styled(
                        "FUSION",
                        Style::default().fg(Color::WHITE).font_size(17.0 * scale),
                    );
                    for (i, name) in ["Overview", "Settings", "About"].iter().enumerate() {
                        let st = if m.page == i as i32 {
                            Style::default().bg(action_color)
                        } else {
                            Style::default().bg(Color::from_hex(0x2a2a36))
                        };
                        ui.button_msg_styled(name, st.font_size(14.0 * scale), Msg::Page(i as i32));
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
                        palette.text(20.0, scale),
                    );
                    ui.row(Style::default().gap(12.0), |ui| {
                        for (title, value) in
                            [("CPU", "38%"), ("Memory", "1.2 GB"), ("Uptime", "4d 12h")]
                        {
                            ui.column(
                                Style::default()
                                    .bg(palette.surface)
                                    .padding_all(12.0)
                                    .gap(4.0)
                                    .grow(1.0)
                                    .radius(8.0),
                                |ui| {
                                    ui.label_styled(
                                        title,
                                        palette.text(14.0, scale).fg(palette.muted),
                                    );
                                    ui.label_styled(value, palette.text(18.0, scale));
                                },
                            );
                        }
                    });
                    let (changed, v) = ui.slider(m.volume, Style::default().width(320.0));
                    if changed {
                        m.volume = v;
                    }
                    ui.label_styled(
                        &format!("volume: {:.0}%", m.volume * 100.0),
                        palette.text(14.0, scale),
                    );
                    ui.row(Style::default().gap(8.0).align(Align::Center), |ui| {
                        ui.label_styled(
                            &format!("Text size: {}%", m.text_scale),
                            palette.text(14.0, scale),
                        );
                        for (label, action) in [
                            ("Smaller", Msg::Smaller),
                            ("Larger", Msg::Larger),
                            ("Reset size", Msg::ResetText),
                        ] {
                            ui.button_msg_styled(
                                label,
                                Style::default().bg(action_color).font_size(14.0 * scale),
                                action,
                            );
                        }
                    });
                    let checkbox = palette.text(14.0, scale).bg(palette.background);
                    ui.checkbox_styled("dark mode", &mut m.dark, checkbox.clone());
                    ui.checkbox_styled("wifi", &mut m.wifi, checkbox);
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

fn model() -> Model {
    Model {
        volume: 0.4,
        dark: true,
        wifi: true,
        name: String::new(),
        page: 0,
        text_scale: DEFAULT_SCALE,
    }
}

fn main() {
    let size = Size::new(800.0, 600.0);
    if std::env::args().any(|arg| arg == "--window") {
        #[cfg(feature = "softbuffer")]
        {
            run_windowed_cpu::<Dash>(model(), "Fusion dashboard", size).expect("dashboard window");
            return;
        }
        #[cfg(not(feature = "softbuffer"))]
        {
            eprintln!("--window requires --features softbuffer");
            std::process::exit(2);
        }
    }
    std::fs::create_dir_all("target").expect("dashboard output directory");
    let mut app = App::<Dash>::new(model(), size);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn click(app: &mut App<Dash>, name: &str) {
        let rect = app.find_rect(name).expect("laid out dashboard control");
        app.frame(&FrameInput {
            mouse: Some(Point::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)),
            click_edge: true,
            ..FrameInput::default()
        });
        app.frame(&FrameInput::default());
    }

    #[test]
    fn text_controls_resize_the_heading_and_reset_it() {
        let mut app = App::<Dash>::new(model(), Size::new(800.0, 600.0));
        app.frame(&FrameInput::default());
        let initial = app.find_rect("Hello, stranger").unwrap().h;
        let button = app.find_rect("Larger").unwrap().h;
        click(&mut app, "Larger");
        assert_eq!(app.model.text_scale, 110);
        assert!(app.find_rect("Hello, stranger").unwrap().h > initial);
        assert!(app.find_rect("Larger").unwrap().h > button);
        click(&mut app, "Reset size");
        assert_eq!(app.model.text_scale, 100);
        assert_eq!(app.find_rect("Hello, stranger").unwrap().h, initial);
        click(&mut app, "Smaller");
        assert_eq!(app.model.text_scale, 90);
    }

    #[test]
    fn light_theme_scales_both_checkbox_labels() {
        let mut app = App::<Dash>::new(model(), Size::new(800.0, 600.0));
        app.frame(&FrameInput::default());
        click(&mut app, "dark mode");
        for _ in 0..3 {
            click(&mut app, "Larger");
        }
        for label in ["dark mode", "wifi"] {
            let text = app
                .scene()
                .iter()
                .find_map(|item| match item {
                    DisplayItem::Text(t) if app.interner().resolve(t.text) == label => Some(t),
                    _ => None,
                })
                .expect("checkbox label");
            assert_eq!(text.color, Color::from_hex(0x181820));
            assert_eq!(text.size, 14.0 * 1.3);
        }
        click(&mut app, "wifi");
        assert!(!app.model.wifi);
    }

    #[test]
    fn theme_repaints_the_dash_and_text_size_has_limits() {
        let mut app = App::<Dash>::new(model(), Size::new(800.0, 600.0));
        app.frame(&FrameInput::default());
        // Top-right margin is dashboard background, not a widget.
        let pixel = 6 * 800 + 790;
        assert_eq!(app.renderer.fb[pixel], Color::from_hex(0x14141c).to_argb());
        click(&mut app, "dark mode");
        assert!(!app.model.dark);
        assert_eq!(app.renderer.fb[pixel], Color::from_hex(0xeef0f4).to_argb());
        for _ in 0..10 {
            Dash::update(&mut app.model, Msg::Larger);
        }
        assert_eq!(app.model.text_scale, 130);
        for _ in 0..10 {
            Dash::update(&mut app.model, Msg::Smaller);
        }
        assert_eq!(app.model.text_scale, 80);
    }
}
