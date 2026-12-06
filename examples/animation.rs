//! Spring animation driven headlessly: a critically-damped spring moves a
//! spacer; in a windowed app the same loop is `App::wake_in(16ms)` per frame.
//! Run: cargo run --release --example animation
use fusion_ui::*;

struct Model {
    pos: Signal<f64>,
}
#[derive(Clone)]
#[allow(dead_code)]
enum Msg {
    None,
}
struct AnimApp;
impl Program for AnimApp {
    type Model = Model;
    type Msg = Msg;
    fn update(_m: &mut Model, _msg: Msg) {}
    fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
        let y = m.pos.get();
        ui.column(Style::default().grow(1.0), |ui| {
            ui.spacer(Style::default().height(y as f32));
            ui.label("settled here");
        });
    }
}

fn main() {
    let mut app = App::<AnimApp>::new(
        Model {
            pos: Signal::new(0.0),
        },
        Size::new(300.0, 300.0),
    );
    let mut spring = Spring::critically_damped(0.0, 120.0, 6.0);
    app.frame(&FrameInput::default());
    for i in 0..240 {
        let active = spring.step(1.0 / 60.0);
        app.model.pos.set(spring.x);
        app.frame(&FrameInput::default());
        if i % 40 == 0 || !active {
            println!("t={:>3} y={:6.1} settled={}", i, spring.x, !active);
        }
        if !active {
            break;
        }
    }
    assert!(spring.is_settled(), "spring settled at {}", spring.x);
    let r = app.find_rect("settled here").expect("label laid out");
    println!("final label y={} (spring target 120)", r.y);
    assert!(r.y > 100.0);
}
