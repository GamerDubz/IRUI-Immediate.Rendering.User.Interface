//! Commands and subscriptions returned from `Program` run through `App`.

use irui::*;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Model {
    status: String,
    ticks: u32,
    ticking: bool,
    echo: u32,
}

#[derive(Clone, Debug)]
enum Msg {
    Load,
    Loaded(String),
    Fetch,
    Later,
    StartTicks,
    Tick,
    Echo,
}

struct Effects;
impl Program for Effects {
    type Model = Model;
    type Msg = Msg;
    fn update(m: &mut Model, msg: Msg) -> Command<Msg> {
        match msg {
            Msg::Load => {
                m.status = "loading".into();
                Command::spawn_blocking(
                    || {
                        std::thread::sleep(Duration::from_millis(50));
                        "from disk".to_owned()
                    },
                    Msg::Loaded,
                )
            }
            Msg::Loaded(s) => {
                m.status = s;
                Command::none()
            }
            Msg::Fetch => Command::perform(async { 40 + 2 }, |n| Msg::Loaded(format!("got {n}"))),
            Msg::Later => Command::after(Duration::from_millis(20), Msg::Loaded("later".into())),
            Msg::StartTicks => {
                m.ticking = true;
                Command::none()
            }
            Msg::Tick => {
                m.ticks += 1;
                m.ticking = m.ticks < 3;
                Command::none()
            }
            Msg::Echo => {
                m.echo += 1;
                Command::done(Msg::Echo)
            }
        }
    }
    fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
        ui.column(Style::default(), |ui| {
            ui.label(&format!("status: {}", m.status));
            ui.button_msg("load", Msg::Load);
        });
    }
    fn subscription(m: &Model) -> Subscription<Msg> {
        if m.ticking {
            Subscription::every(Duration::from_millis(5), Msg::Tick)
        } else {
            Subscription::none()
        }
    }
}

fn harness() -> TestHarness<Effects> {
    TestHarness::new(Model::default(), Size::new(240.0, 120.0))
}

#[test]
fn idle_app_has_no_deadline() {
    let mut h = harness();
    h.frame(&FrameInput::default());
    assert_eq!(h.app.wake_deadline(), None);
    assert_eq!(
        (h.app.effects_in_flight(), h.app.subscriptions_running()),
        (0, 0)
    );
}

#[test]
fn blocking_job_result_reaches_the_view() {
    let mut h = harness();
    assert!(h.click_text("load"));
    assert_eq!(h.app.model.status, "loading");
    assert_eq!(h.app.effects_in_flight(), 1);
    assert!(h.app.settle(Duration::from_secs(10)));
    assert_eq!(h.app.model.status, "from disk");
    assert!(h.texts().iter().any(|t| t == "status: from disk"));
    assert_eq!(h.app.wake_deadline(), None);
}

#[test]
fn future_resolves_before_next_view() {
    let mut h = harness();
    h.app.dispatch(Msg::Fetch);
    assert!(h.app.wake_deadline().is_some_and(|d| d <= Instant::now()));
    h.frame(&FrameInput::default());
    assert!(h.texts().iter().any(|t| t == "status: got 42"));
}

#[test]
fn timer_waits_for_its_deadline() {
    let mut h = harness();
    let start = Instant::now();
    h.app.dispatch(Msg::Later);
    let due = h.app.wake_deadline().expect("timer deadline");
    assert!(due >= start + Duration::from_millis(20));
    h.frame(&FrameInput::default());
    assert_eq!(h.app.model.status, "");
    assert!(h.app.settle(Duration::from_secs(10)));
    assert!(start.elapsed() >= Duration::from_millis(20));
    assert_eq!(h.app.model.status, "later");
}

#[test]
fn subscription_runs_while_model_asks_for_it() {
    let mut h = harness();
    h.app.dispatch(Msg::StartTicks);
    h.frame(&FrameInput::default());
    assert_eq!(h.app.subscriptions_running(), 1);
    let end = Instant::now() + Duration::from_secs(10);
    while h.app.model.ticks < 3 && Instant::now() < end {
        let wait = h.app.wake_deadline().expect("tick scheduled");
        std::thread::sleep(wait.saturating_duration_since(Instant::now()));
        h.frame(&FrameInput::default());
    }
    assert_eq!(h.app.model.ticks, 3);
    assert_eq!(h.app.subscriptions_running(), 0);
    assert_eq!(h.app.wake_deadline(), None);
}

#[test]
fn self_sending_command_does_not_freeze_a_frame() {
    let mut h = harness();
    h.app.dispatch(Msg::Echo);
    h.frame(&FrameInput::default());
    let after_one = h.app.model.echo;
    assert!(after_one > 1 && after_one < 10_000);
    assert!(h.app.wake_deadline().is_some_and(|d| d <= Instant::now()));
}

#[test]
fn waker_fires_when_background_work_finishes() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::Arc;
    let woke = Arc::new(AtomicUsize::new(0));
    let mut h = harness();
    let w = Arc::clone(&woke);
    h.app.set_waker(move || {
        w.fetch_add(1, SeqCst);
    });
    h.app.dispatch(Msg::Load);
    h.frame(&FrameInput::default());
    let end = Instant::now() + Duration::from_secs(10);
    while woke.load(SeqCst) == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(woke.load(SeqCst) >= 1);
    h.frame(&FrameInput::default());
    assert_eq!(h.app.model.status, "from disk");
}
