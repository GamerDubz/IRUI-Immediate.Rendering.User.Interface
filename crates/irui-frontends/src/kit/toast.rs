//! Toast notifications that cost nothing while they wait.
//!
//! [`Toasts`] is a queue you keep in your model. Push a message, draw the
//! queue with [`show_toasts`], and pass [`Toasts::next_deadline`] to
//! [`wake_at`](super::wake_at) so the app wakes when the next toast expires. Between pushes and expiries the app stays
//! asleep: a toast on screen for four seconds costs one frame to show it and
//! one to remove it, not 240.
//!
//! ```
//! use irui_frontends::kit::toast::{show_toasts, Toasts};
//! use irui_frontends::ui::{App, FrameInput, Program, Ui};
//! use irui_core::geom::Size;
//!
//! struct Demo;
//! impl Program for Demo {
//!     type Model = Toasts;
//!     type Msg = ();
//!     fn update(_: &mut Toasts, _: ()) -> irui_frontends::effect::Task<()> { irui_frontends::effect::Task::none() }
//!     fn view(t: &mut Toasts, ui: &mut Ui<'_, ()>) {
//!         show_toasts(ui, t);
//!     }
//!     // Ask the runner to wake the app when the next toast expires.
//!     fn after_frame(app: &mut App<Self>, _: &FrameInput) {
//!         let next = app.model.next_deadline();
//!         irui_frontends::kit::wake_at(app, next);
//!     }
//! }
//!
//! let mut app = App::<Demo>::new(Toasts::new(), Size::new(320.0, 200.0));
//! app.model.success("Saved");
//! app.frame(&FrameInput::default());
//! assert!(app.find_rect("Saved").is_some());
//! assert!(app.wake_deadline().is_some());
//! ```

use crate::ui::Ui;
use crate::widget::Button;
use irui_core::geom::{Align, Color, Edges, Shadow, Style};
use std::time::{Duration, Instant};

/// How a toast is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToastLevel {
    /// Neutral information.
    Info,
    /// Something finished well.
    Success,
    /// Worth a look, nothing broke.
    Warning,
    /// Something failed.
    Error,
}

impl ToastLevel {
    /// The accent colour of this level.
    pub fn color(self) -> Color {
        Color::from_hex(match self {
            ToastLevel::Info => 0x2e8bff,
            ToastLevel::Success => 0x2fbf71,
            ToastLevel::Warning => 0xf0a020,
            ToastLevel::Error => 0xe5484d,
        })
    }
}

/// One notification.
#[derive(Debug, Clone, PartialEq)]
pub struct Toast {
    /// Stable id, for [`Toasts::dismiss`].
    pub id: u64,
    /// The message.
    pub text: String,
    /// Colour and meaning.
    pub level: ToastLevel,
    /// When it disappears on its own; `None` stays until dismissed.
    pub expires: Option<Instant>,
}

/// A queue of toasts, newest last.
#[derive(Debug, Clone)]
pub struct Toasts {
    items: Vec<Toast>,
    next_id: u64,
    max: usize,
    ttl: Duration,
}

impl Default for Toasts {
    fn default() -> Self {
        Self::new()
    }
}

impl Toasts {
    /// An empty queue: toasts last 4 s and at most 5 show at once (the
    /// oldest goes when a sixth arrives).
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
            max: 5,
            ttl: Duration::from_secs(4),
        }
    }
    /// Set how long new toasts stay.
    pub fn with_duration(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }
    /// Set how many toasts show at once (at least 1).
    pub fn with_max(mut self, max: usize) -> Self {
        self.max = max.max(1);
        self
    }

    /// Show `text` at `level` for the default duration. Returns its id.
    pub fn push(&mut self, level: ToastLevel, text: impl Into<String>) -> u64 {
        let ttl = self.ttl;
        self.push_for(level, text, Some(ttl))
    }
    /// Show `text` for `ttl`, or until dismissed when `ttl` is `None`.
    pub fn push_for(
        &mut self,
        level: ToastLevel,
        text: impl Into<String>,
        ttl: Option<Duration>,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        if self.items.len() == self.max {
            self.items.remove(0);
        }
        self.items.push(Toast {
            id,
            text: text.into(),
            level,
            expires: ttl.map(|d| Instant::now() + d),
        });
        id
    }
    /// [`push`](Self::push) at [`ToastLevel::Info`].
    pub fn info(&mut self, text: impl Into<String>) -> u64 {
        self.push(ToastLevel::Info, text)
    }
    /// [`push`](Self::push) at [`ToastLevel::Success`].
    pub fn success(&mut self, text: impl Into<String>) -> u64 {
        self.push(ToastLevel::Success, text)
    }
    /// [`push`](Self::push) at [`ToastLevel::Warning`].
    pub fn warning(&mut self, text: impl Into<String>) -> u64 {
        self.push(ToastLevel::Warning, text)
    }
    /// [`push`](Self::push) at [`ToastLevel::Error`]; errors stay until
    /// dismissed, since a user who looked away should still see them.
    pub fn error(&mut self, text: impl Into<String>) -> u64 {
        self.push_for(ToastLevel::Error, text, None)
    }

    fn retain_changed(&mut self, keep: impl FnMut(&Toast) -> bool) -> bool {
        let n = self.items.len();
        self.items.retain(keep);
        self.items.len() != n
    }

    /// Remove the toast `id`. Returns whether it was there.
    pub fn dismiss(&mut self, id: u64) -> bool {
        self.retain_changed(|t| t.id != id)
    }
    /// Remove every toast.
    pub fn clear(&mut self) {
        self.items.clear();
    }
    /// Drop toasts that expired by `now`. Returns whether any went.
    pub fn prune(&mut self, now: Instant) -> bool {
        self.retain_changed(|t| t.expires.is_none_or(|e| e > now))
    }
    /// When the next toast expires.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.items.iter().filter_map(|t| t.expires).min()
    }
    /// The toasts, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &Toast> {
        self.items.iter()
    }
    /// How many toasts are showing.
    pub fn len(&self) -> usize {
        self.items.len()
    }
    /// Whether no toast is showing.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Draw `toasts` as a column of cards here, after dropping expired ones.
/// Each card has an `x` button that dismisses it. Put the call last in a
/// column to stack toasts at the bottom of the window.
pub fn show_toasts<M>(ui: &mut Ui<'_, M>, toasts: &mut Toasts) {
    show_toasts_at(ui, toasts, Instant::now());
}

/// [`show_toasts`] with an explicit clock, for tests.
pub fn show_toasts_at<M>(ui: &mut Ui<'_, M>, toasts: &mut Toasts, now: Instant) {
    toasts.prune(now);
    if toasts.is_empty() {
        return;
    }
    let mut dismissed = None;
    let theme = *ui.theme();
    let close = Style::default()
        .bg(theme.surface)
        .fg(theme.text)
        .border(theme.border)
        .padding(Edges::symmetric(6.0, 2.0))
        .size(24.0, 24.0);
    ui.scope("irui-toasts", |ui| {
        ui.column(Style::default().gap(6.0).align(Align::End), |ui| {
            for t in &toasts.items {
                let accent = match t.level {
                    ToastLevel::Info => theme.accent,
                    ToastLevel::Success => theme.success,
                    ToastLevel::Warning => theme.warning,
                    ToastLevel::Error => theme.danger,
                };
                ui.key(t.id);
                ui.row(
                    Style::default()
                        .bg(theme.surface_raised)
                        .border(accent)
                        .radius(theme.radius_md)
                        .shadow(Shadow::soft())
                        .padding(Edges::symmetric(10.0, 6.0))
                        .gap(10.0)
                        .align(Align::Center),
                    |ui| {
                        ui.spacer(Style::default().size(4.0, 16.0).radius(2.0).bg(accent));
                        ui.label_styled(&t.text, Style::default().fg(theme.text));
                        if ui.add(Button::new("x").style(close.clone())).clicked() {
                            dismissed = Some(t.id);
                        }
                    },
                );
            }
        });
    });
    if let Some(id) = dismissed {
        toasts.dismiss(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extend::{Immediate, ImmediateApp, NoMsg};
    use crate::ui::TestHarness;
    use irui_core::geom::Size;

    #[test]
    fn queue_caps_expires_and_dismisses() {
        let mut t = Toasts::new()
            .with_max(2)
            .with_duration(Duration::from_secs(1));
        let a = t.info("a");
        let b = t.warning("b");
        let c = t.error("c");
        assert_eq!(
            t.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
            ["b", "c"]
        );
        assert!(!t.dismiss(a));
        let later = Instant::now() + Duration::from_secs(2);
        assert!(t.next_deadline().is_some());
        assert!(t.prune(later));
        assert_eq!(t.len(), 1, "errors are sticky");
        assert_eq!(t.next_deadline(), None);
        assert!(t.dismiss(c) && t.is_empty() && !t.dismiss(b));
    }

    struct View(Toasts);
    impl ImmediateApp for View {
        fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
            ui.label("body");
            show_toasts(ui, &mut self.0);
        }
    }

    #[test]
    fn renders_and_close_button_dismisses() {
        let mut t = Toasts::new();
        t.success("Saved");
        t.error("Disk full");
        let mut h = TestHarness::<Immediate<View>>::new(View(t), Size::new(400.0, 300.0));
        // Node lookup, not scene texts: with shaped fonts a label may wrap.
        assert!(h.app.find_rect("Saved").is_some() && h.app.find_rect("Disk full").is_some());
        assert!(h.click_text("x"));
        h.frame(&Default::default());
        assert_eq!(h.app.model.0.len(), 1);
        let left = h.app.model.0.iter().next().unwrap().text.clone();
        let gone = if left == "Saved" {
            "Disk full"
        } else {
            "Saved"
        };
        assert!(h.app.find_rect(&left).is_some() && h.app.find_rect(gone).is_none());
    }

    #[test]
    fn wake_targets_next_expiry_only() {
        let mut t = Toasts::new().with_duration(Duration::from_secs(60));
        let mut h =
            TestHarness::<Immediate<View>>::new(View(Toasts::new()), Size::new(200.0, 100.0));
        crate::kit::wake_at(&mut h.app, t.next_deadline());
        assert_eq!(h.app.wake_deadline(), None, "no timed toast, no wake");
        t.info("x");
        crate::kit::wake_at(&mut h.app, t.next_deadline());
        let w = h.app.wake_deadline().expect("wake set");
        assert!(w <= t.next_deadline().unwrap() + Duration::from_millis(50));
        // An earlier wake the app already asked for is kept.
        h.app.wake_in(Duration::from_millis(5));
        let early = h.app.wake_deadline().unwrap();
        crate::kit::wake_at(&mut h.app, t.next_deadline());
        assert_eq!(h.app.wake_deadline(), Some(early));
    }
}
