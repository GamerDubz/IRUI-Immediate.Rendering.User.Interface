//! Real window: winit events -> FrameInput, wgpu presents the batched scene.
//! Run: cargo run --release --features window --example windowed
//! (Esc closes. Not run headlessly in CI; gpu_smoke covers the GPU path.)
#[cfg(feature = "window")]
fn main() {
    use fusion_ui::*;

    struct Model {
        count: i32,
        name: String,
        volume: f64,
    }
    #[derive(Clone)]
    enum Msg {
        Inc,
        Dec,
    }
    struct CounterApp;
    impl Program for CounterApp {
        type Model = Model;
        type Msg = Msg;
        fn update(m: &mut Model, msg: Msg) {
            match msg {
                Msg::Inc => m.count += 1,
                Msg::Dec => m.count -= 1,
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
                        "Fusion windowed (wgpu)",
                        Style::default().font_size(20.0).fg(Color::WHITE),
                    );
                    ui.label(&format!("count: {}", m.count));
                    ui.row(Style::default().gap(8.0), |ui| {
                        ui.button_msg("-", Msg::Dec);
                        ui.button_msg("+", Msg::Inc);
                    });
                    let (changed, v) = ui.slider(m.volume, Style::default().width(240.0));
                    if changed {
                        m.volume = v;
                    }
                    ui.label(&format!("volume: {:.0}%", m.volume * 100.0));
                    ui.text_input(&mut m.name, "type here…", Style::default().width(240.0));
                    ui.label(&format!(
                        "hello {}",
                        if m.name.is_empty() { "?" } else { &m.name }
                    ));
                    ui.label("Esc closes · drag the slider · type in the box");
                },
            );
        }
    }

    run_windowed::<CounterApp>(
        Model {
            count: 0,
            name: String::new(),
            volume: 0.4,
        },
        "Fusion UI — windowed (wgpu)",
        Size::new(520.0, 320.0),
    )
    .expect("windowed run");
}

#[cfg(not(feature = "window"))]
fn main() {
    eprintln!("windowed needs the window feature: cargo run --features window --example windowed");
    std::process::exit(2);
}
