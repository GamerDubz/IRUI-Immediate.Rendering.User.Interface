//! Spring animation driven headlessly. Run: cargo run --release --example animation
use irui::*;

struct AnimApp;
impl Program for AnimApp {
    type Model = Signal<f64>;
    type Msg = ();
    fn update(_: &mut Signal<f64>, _: ()) -> Command<Self::Msg> {
        Command::none()
    }
    fn view(pos: &mut Signal<f64>, ui: &mut Ui<'_, ()>) {
        let y = pos.get();
        ui.column(Style::default().grow(1.0), |ui| {
            ui.spacer(Style::default().height(y as f32));
            ui.label("settled here");
        });
    }
}

fn main() {
    let mut app = App::<AnimApp>::new(Signal::new(0.0), Size::new(300.0, 300.0));
    let mut spring = Spring::critically_damped(0.0, 120.0, 6.0);
    app.frame(&FrameInput::default());
    for i in 0..240 {
        let active = spring.step(1.0 / 60.0);
        app.model.set(spring.x);
        app.frame(&FrameInput::default());
        if i % 40 == 0 || !active {
            println!("t={i:>3} y={:6.1} settled={}", spring.x, !active);
        }
        if !active {
            break;
        }
    }
    assert!(spring.is_settled());
    let r = app.find_rect("settled here").expect("label laid out");
    println!("final label y={} (spring target 120)", r.y);
    assert!(r.y > 100.0);
}
