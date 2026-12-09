//! Dashboard: flex rows/columns, sidebar, cards, slider, checkboxes, text input.
use irui::*;

struct Model {
    volume: f64,
    dark: bool,
    wifi: bool,
    name: String,
    page: i32,
    text_scale: u8,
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
    fn update(m: &mut Model, msg: Msg) -> Task<Self::Msg> {
        match msg {
            Msg::Page(p) => m.page = p,
            Msg::Smaller => m.text_scale = (m.text_scale - 10).max(80),
            Msg::Larger => m.text_scale = (m.text_scale + 10).min(130),
            Msg::ResetText => m.text_scale = 100,
        }
        Task::none()
    }
    fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
        let [bg, surface, fg, muted] = (if m.dark {
            [0x14141c, 0x222230, 0xe6e6eb, 0x9a9aa8]
        } else {
            [0xeef0f4, 0xffffff, 0x181820, 0x565662]
        })
        .map(Color::from_hex);
        let (accent, scale) = (Color::from_hex(0x245eb0), f32::from(m.text_scale) / 100.0);
        let txt = |sz: f32| Style::default().fg(fg).font_size(sz * scale);
        ui.row(Style::default().bg(bg).grow(1.0), |ui| {
            ui.column(
                Style::default()
                    .bg(Color::from_hex(0x1d1d28))
                    .padding_all(14.0)
                    .gap(8.0)
                    .width(150.0),
                |ui| {
                    ui.label_styled(
                        "IRUI",
                        Style::default().fg(Color::WHITE).font_size(17.0 * scale),
                    );
                    for (i, n) in ["Overview", "Settings", "About"].iter().enumerate() {
                        let c = if m.page == i as i32 {
                            accent
                        } else {
                            Color::from_hex(0x2a2a36)
                        };
                        ui.add(
                            Button::new(*n)
                                .style(Style::default().bg(c).font_size(14.0 * scale))
                                .on_press(Msg::Page(i as i32)),
                        );
                    }
                    ui.spacer(Style::default().grow(1.0));
                    ui.label_styled("v0.1.0", Style::default().fg(Color::from_hex(0x8a8a95)));
                },
            );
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
                        txt(20.0),
                    );
                    ui.row(Style::default().gap(12.0), |ui| {
                        for (t, v) in [("CPU", "38%"), ("Memory", "1.2 GB"), ("Uptime", "4d 12h")] {
                            ui.column(
                                Style::default()
                                    .bg(surface)
                                    .padding_all(12.0)
                                    .gap(4.0)
                                    .grow(1.0)
                                    .radius(8.0),
                                |ui| {
                                    ui.label_styled(t, txt(14.0).fg(muted));
                                    ui.label_styled(v, txt(18.0));
                                },
                            );
                        }
                    });
                    let (changed, v) = ui.slider(m.volume, Style::default().width(320.0));
                    if changed {
                        m.volume = v;
                    }
                    ui.label_styled(&format!("volume: {:.0}%", m.volume * 100.0), txt(14.0));
                    ui.row(Style::default().gap(8.0).align(Align::Center), |ui| {
                        ui.label_styled(&format!("Text size: {}%", m.text_scale), txt(14.0));
                        for (l, a) in [
                            ("Smaller", Msg::Smaller),
                            ("Larger", Msg::Larger),
                            ("Reset size", Msg::ResetText),
                        ] {
                            ui.add(
                                Button::new(l)
                                    .style(Style::default().bg(accent).font_size(14.0 * scale))
                                    .on_press(a),
                            );
                        }
                    });
                    let cb = txt(14.0).bg(bg);
                    ui.checkbox_styled(&mut m.dark, "dark mode", cb.clone());
                    ui.checkbox_styled(&mut m.wifi, "wifi", cb);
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
        text_scale: 100,
    }
}

fn main() {
    let size = Size::new(800.0, 600.0);
    if std::env::args().any(|a| a == "--window") {
        #[cfg(feature = "softbuffer")]
        {
            run_windowed_cpu::<Dash>(model(), "IRUI dashboard", size).expect("dashboard window");
            return;
        }
        #[cfg(not(feature = "softbuffer"))]
        {
            eprintln!("--window requires --features softbuffer");
            std::process::exit(2);
        }
    }
    std::fs::create_dir_all("target").expect("target dir");
    let mut app = App::<Dash>::new(model(), size);
    #[cfg(feature = "shaped-text")]
    app.set_text_system(std::rc::Rc::new(CosmicTextSystem::new()));
    let s = app.frame(&FrameInput::default());
    println!(
        "frame 1: nodes={} items={} batches={} damage_area={:.0}",
        s.nodes, s.items, s.batches, s.damage_area
    );
    app.frame(&FrameInput {
        text: "Ada".into(),
        ..Default::default()
    });
    let r = app.find_rect("dark mode").expect("checkbox");
    app.frame(&FrameInput {
        mouse: Some(Point::new(r.x + 4.0, r.y + 4.0)),
        click_edge: true,
        ..Default::default()
    });
    app.frame(&FrameInput {
        text: " ".into(),
        ..Default::default()
    });
    let r = app.find_rect("dark mode").expect("checkbox");
    app.frame(&FrameInput {
        mouse: Some(Point::new(r.x + 4.0, r.y + 4.0)),
        click_edge: true,
        ..Default::default()
    });
    app.frame(&FrameInput::default());
    app.write_ppm("target/dashboard.ppm").expect("write ppm");
}

#[cfg(test)]
mod tests {
    use super::*;
    fn click(app: &mut App<Dash>, name: &str) {
        let r = app.find_rect(name).unwrap();
        app.frame(&FrameInput {
            mouse: Some(Point::new(r.x + r.w * 0.5, r.y + r.h * 0.5)),
            click_edge: true,
            ..Default::default()
        });
        app.frame(&FrameInput::default());
    }
    #[test]
    fn theme_and_text_scale_controls() {
        let mut app = App::<Dash>::new(model(), Size::new(800.0, 600.0));
        app.frame(&FrameInput::default());
        let (init_h, btn_h, px) = (
            app.find_rect("Hello, stranger").unwrap().h,
            app.find_rect("Larger").unwrap().h,
            6 * 800 + 790,
        );
        assert_eq!(app.renderer.fb[px], Color::from_hex(0x14141c).to_argb());
        click(&mut app, "Larger");
        assert!(
            app.model.text_scale == 110
                && app.find_rect("Hello, stranger").unwrap().h > init_h
                && app.find_rect("Larger").unwrap().h > btn_h
        );
        click(&mut app, "Reset size");
        assert_eq!(
            (
                app.model.text_scale,
                app.find_rect("Hello, stranger").unwrap().h
            ),
            (100, init_h)
        );
        click(&mut app, "Smaller");
        assert_eq!(app.model.text_scale, 90);
        click(&mut app, "Reset size");
        click(&mut app, "dark mode");
        assert!(!app.model.dark && app.renderer.fb[px] == Color::from_hex(0xeef0f4).to_argb());
        for _ in 0..3 {
            click(&mut app, "Larger");
        }
        for lbl in ["dark mode", "wifi"] {
            let t = app
                .scene()
                .iter()
                .find_map(|i| match i {
                    DisplayItem::Text(t) if app.interner().resolve(t.text) == lbl => Some(t),
                    _ => None,
                })
                .unwrap();
            assert_eq!((t.color, t.size), (Color::from_hex(0x181820), 14.0 * 1.3));
        }
        click(&mut app, "wifi");
        assert!(!app.model.wifi);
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
