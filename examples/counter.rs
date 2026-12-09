//! Elm counter on IRUI. Run: cargo run --release --example counter -> target/counter.ppm
use irui::*;

#[derive(Clone)]
enum Msg {
    Inc,
    Dec,
    Reset,
}
struct CounterApp;
impl Program for CounterApp {
    type Model = i32;
    type Msg = Msg;
    fn update(m: &mut i32, msg: Msg) -> Task<Self::Msg> {
        match msg {
            Msg::Inc => *m += 1,
            Msg::Dec => *m -= 1,
            Msg::Reset => *m = 0,
        }
        Task::none()
    }
    fn view(m: &mut i32, ui: &mut Ui<'_, Msg>) {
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
                ui.label(&format!("count: {m}"));
                ui.row(Style::default().gap(8.0), |ui| {
                    ui.add(Button::new("-").on_press(Msg::Dec));
                    ui.add(Button::new("+").on_press(Msg::Inc));
                    ui.add(Button::new("reset").on_press(Msg::Reset));
                });
                ui.label("Ui -> Msg -> update -> view -> diff -> damage");
            },
        );
    }
}

fn click(app: &mut App<CounterApp>, text: &str) {
    let r = app.find_rect(text).expect("button");
    app.frame(&FrameInput {
        mouse: Some(Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0)),
        click_edge: true,
        ..Default::default()
    });
}

fn main() {
    let mut app = App::<CounterApp>::new(0, Size::new(520.0, 300.0));
    app.frame(&FrameInput::default());
    for _ in 0..3 {
        click(&mut app, "+");
        app.frame(&FrameInput::default());
    }
    click(&mut app, "-");
    app.frame(&FrameInput::default());
    let s = app.frame(&FrameInput::default());
    assert!(s.skipped && app.model == 2);
    std::fs::create_dir_all("target").expect("target dir");
    app.write_ppm("target/counter.ppm").expect("write ppm");
    println!(
        "wrote target/counter.ppm stats={:?} gpu_batches={}",
        app.stats, app.gpu.batches_seen
    );
}
