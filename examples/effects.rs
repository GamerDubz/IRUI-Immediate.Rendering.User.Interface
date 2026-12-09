//! Side effects from `update`: load a file on a background thread, run an
//! async task, show a toast that hides itself, and tick a stopwatch while it
//! runs.
//!
//! Headless: `cargo run --example effects` drives the app and prints what
//! happened. In a window: `cargo run --features window --example effects -- --window`.
use irui::*;
use std::time::Duration;

#[derive(Default)]
struct Model {
    file: Option<Result<String, String>>,
    answer: Option<u32>,
    toast: Option<&'static str>,
    toast_timer: Option<AbortHandle>,
    running: bool,
    tenths: u32,
}

#[derive(Clone, Debug)]
enum Msg {
    LoadFile,
    FileLoaded(Result<String, String>),
    Ask,
    Answered(u32),
    HideToast,
    StartStop,
    Tick,
}

struct EffectsDemo;
impl Program for EffectsDemo {
    type Model = Model;
    type Msg = Msg;

    fn update(m: &mut Model, msg: Msg) -> Task<Msg> {
        match msg {
            // Blocking I/O goes to a background thread; the result comes back
            // as a message on the UI thread.
            Msg::LoadFile => Task::spawn_blocking(
                || std::fs::read_to_string("Cargo.toml").map_err(|e| e.to_string()),
                Msg::FileLoaded,
            ),
            Msg::FileLoaded(r) => {
                m.file = Some(r);
                toast(m, "File loaded")
            }
            // Any future works; this one stands in for an API call.
            Msg::Ask => Task::perform(async { 6 * 7 }, Msg::Answered),
            Msg::Answered(n) => {
                m.answer = Some(n);
                toast(m, "Answer received")
            }
            Msg::HideToast => {
                m.toast = None;
                Task::none()
            }
            Msg::StartStop => {
                m.running = !m.running;
                Task::none()
            }
            Msg::Tick => {
                m.tenths += 1;
                Task::none()
            }
        }
    }

    // The stopwatch ticks only while it runs; an idle app schedules nothing.
    fn subscription(m: &Model) -> Subscription<Msg> {
        if m.running {
            Subscription::every(Duration::from_millis(100), Msg::Tick)
        } else {
            Subscription::none()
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
                ui.row(Style::default().gap(8.0), |ui| {
                    ui.add(Button::new("Load Cargo.toml").on_press(Msg::LoadFile));
                    ui.add(Button::new("Ask").on_press(Msg::Ask));
                    ui.add(
                        Button::new(if m.running { "Stop" } else { "Start" })
                            .on_press(Msg::StartStop),
                    );
                });
                let file = match &m.file {
                    None => "file: not loaded".to_owned(),
                    Some(Ok(s)) => format!("file: {} lines", s.lines().count()),
                    Some(Err(e)) => format!("file error: {e}"),
                };
                ui.label(&file);
                ui.label(&match m.answer {
                    Some(n) => format!("answer: {n}"),
                    None => "answer: ?".to_owned(),
                });
                ui.label(&format!("stopwatch: {}.{}s", m.tenths / 10, m.tenths % 10));
                if let Some(t) = m.toast {
                    ui.label(t);
                }
            },
        );
    }
}

/// Show a toast for two seconds, restarting the timer if one is showing.
fn toast(m: &mut Model, text: &'static str) -> Task<Msg> {
    if let Some(old) = m.toast_timer.take() {
        old.abort();
    }
    m.toast = Some(text);
    let (task, handle) = Task::after(Duration::from_secs(2), Msg::HideToast).abortable();
    m.toast_timer = Some(handle);
    task
}

fn main() {
    if std::env::args().any(|a| a == "--window") {
        #[cfg(feature = "window")]
        {
            run_windowed::<EffectsDemo>(
                Model::default(),
                "IRUI — effects",
                Size::new(520.0, 260.0),
            )
            .expect("windowed");
            return;
        }
        #[cfg(not(feature = "window"))]
        {
            eprintln!("--window needs --features window");
            std::process::exit(2);
        }
    }

    let mut h = TestHarness::<EffectsDemo>::new(Model::default(), Size::new(520.0, 260.0));
    h.click_text("Load Cargo.toml");
    h.click_text("Ask");
    h.click_text("Start");
    // Waits for the file, the answer and the toast timer; the stopwatch keeps going.
    assert!(h.app.settle(Duration::from_secs(5)));
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(100));
        h.frame(&FrameInput::default());
    }
    h.click_text("Stop");
    for t in h.texts() {
        println!("{t}");
    }
    println!(
        "in flight: {}, subscriptions: {}, next wake: {:?}",
        h.app.effects_in_flight(),
        h.app.subscriptions_running(),
        h.app
            .wake_deadline()
            .map(|d| d.saturating_duration_since(std::time::Instant::now())),
    );
}
