//! A command palette: type a few letters, pick a command.
//!
//! [`CommandPalette`] filters your command names with
//! [`irui_core::fuzzy`] on every keystroke and shows the best matches.
//! While open it takes the typed text, Backspace, Enter (run the
//! highlighted command) and PageUp/PageDown (move the highlight); a click
//! on a row runs that command.
//!
//! ```
//! use irui_frontends::kit::palette::CommandPalette;
//! use irui_frontends::extend::{Immediate, ImmediateApp, NoMsg};
//! use irui_frontends::ui::{FrameInput, TestHarness, Ui};
//! use irui_core::{core::KeyAction, geom::Size};
//!
//! const COMMANDS: [&str; 3] = ["Open File", "Save", "Toggle Sidebar"];
//! #[derive(Default)]
//! struct App { palette: CommandPalette, ran: Option<&'static str> }
//! impl ImmediateApp for App {
//!     fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
//!         if let Some(i) = self.palette.show(ui, &COMMANDS) {
//!             self.ran = Some(COMMANDS[i]);
//!         }
//!     }
//! }
//! let mut h = TestHarness::<Immediate<App>>::new(App::default(), Size::new(400.0, 300.0));
//! h.app.model.palette.open();
//! h.type_text("tsb");
//! h.press(KeyAction::Enter);
//! assert_eq!(h.app.model.ran, Some("Toggle Sidebar"));
//! ```

use crate::ui::Ui;
use crate::widget::Button;
use irui_core::core::{fnv1a, KeyAction};
use irui_core::fuzzy::{fuzzy_filter, FuzzyMatch};
use irui_core::geom::{Color, Edges, Shadow, Style};

/// State of one palette; keep it in your model.
#[derive(Debug, Clone)]
pub struct CommandPalette {
    open: bool,
    query: String,
    selected: usize,
    max_rows: usize,
    placeholder: String,
    hits: Vec<(usize, FuzzyMatch)>,
    hits_key: Option<u64>,
}

impl Default for CommandPalette {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandPalette {
    /// A closed palette that shows up to 8 matches.
    pub fn new() -> Self {
        Self {
            open: false,
            query: String::new(),
            selected: 0,
            max_rows: 8,
            placeholder: "Type a command".to_owned(),
            hits: Vec::new(),
            hits_key: None,
        }
    }
    /// Show at most `n` matches (at least 1).
    pub fn with_max_rows(mut self, n: usize) -> Self {
        self.max_rows = n.max(1);
        self
    }
    /// Text shown while the query is empty.
    pub fn with_placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }
    /// Open with an empty query.
    pub fn open(&mut self) {
        self.open = true;
        self.set_query("");
    }
    /// Close and forget the query.
    pub fn close(&mut self) {
        self.open = false;
        self.set_query("");
    }
    /// Open if closed, close if open (bind it to your shortcut).
    pub fn toggle(&mut self) {
        if self.open {
            self.close()
        } else {
            self.open()
        }
    }
    /// Whether the palette is showing.
    pub fn is_open(&self) -> bool {
        self.open
    }
    /// The current query.
    pub fn query(&self) -> &str {
        &self.query
    }
    /// Replace the query and reset the highlight to the best match.
    pub fn set_query(&mut self, q: &str) {
        q.clone_into(&mut self.query);
        self.selected = 0;
    }
    /// Index of the highlighted row among the matches.
    pub fn selected(&self) -> usize {
        self.selected
    }
    fn visible_rows(&self) -> usize {
        self.hits.len().min(self.max_rows)
    }
    /// Move the highlight down, wrapping.
    pub fn select_next(&mut self) {
        let n = self.visible_rows();
        if n > 0 {
            self.selected = (self.selected + 1) % n;
        }
    }
    /// Move the highlight up, wrapping.
    pub fn select_prev(&mut self) {
        let n = self.visible_rows();
        if n > 0 {
            self.selected = (self.selected + n - 1) % n;
        }
    }
    /// The current matches as `(item index, match)`, best first. The match
    /// indices let you draw your own highlighted rows.
    pub fn matches(&self) -> &[(usize, FuzzyMatch)] {
        &self.hits
    }

    /// Re-filter `items` if the query or the items changed since last time.
    pub fn refresh<S: AsRef<str>>(&mut self, items: &[S]) {
        let mut key = fnv1a(0xcbf2_9ce4_8422_2325, self.query.as_bytes());
        for s in items {
            key = fnv1a(key ^ 0xff, s.as_ref().as_bytes());
        }
        if self.hits_key != Some(key) {
            self.hits = fuzzy_filter(&self.query, items);
            self.hits_key = Some(key);
        }
        let n = self.hits.len().min(self.max_rows);
        if self.selected >= n {
            self.selected = 0;
        }
    }

    fn accept(&mut self) -> Option<usize> {
        let pick = self.hits.get(self.selected).map(|(i, _)| *i);
        if pick.is_some() {
            self.close();
        }
        pick
    }

    /// Draw the palette here (nothing when closed) and handle this frame's
    /// keys. Returns the index into `items` of the command the user chose;
    /// the palette closes itself when that happens.
    pub fn show<M, S: AsRef<str>>(&mut self, ui: &mut Ui<'_, M>, items: &[S]) -> Option<usize> {
        if !self.open {
            return None;
        }
        let input = ui.input();
        let mut query = self.query.clone();
        if input.backspace {
            query.pop();
        }
        for s in [
            input.paste.as_deref(),
            input.ime_commit.as_deref(),
            Some(input.text.as_str()),
        ]
        .into_iter()
        .flatten()
        {
            query.extend(s.chars().filter(|c| !c.is_control()));
        }
        let key = input.key;
        if query != self.query {
            self.set_query(&query);
        }
        self.refresh(items);
        let mut chosen = None;
        match key {
            Some(KeyAction::Escape) => {
                self.close();
                return None;
            }
            Some(KeyAction::Enter) => chosen = self.accept(),
            Some(KeyAction::PageDown) => self.select_next(),
            Some(KeyAction::PageUp) => self.select_prev(),
            _ => {}
        }
        if chosen.is_some() {
            return chosen;
        }
        let t = *ui.theme();
        let panel = Style::default()
            .bg(t.surface_raised)
            .border(t.border)
            .radius(t.radius_lg)
            .shadow(Shadow::elevated())
            .padding_all(8.0)
            .gap(4.0);
        ui.scope("irui-palette", |ui| {
            ui.column(panel, |ui| {
                let field = Style::default()
                    .bg(t.field)
                    .border(t.border)
                    .padding(Edges::symmetric(8.0, 6.0))
                    .radius(t.radius_sm);
                let (label, fg) = if self.query.is_empty() {
                    (self.placeholder.as_str(), t.text_muted)
                } else {
                    (self.query.as_str(), t.text)
                };
                ui.label_styled(label, field.fg(fg));
                if self.hits.is_empty() {
                    ui.label_styled(
                        "No matching commands",
                        Style::default()
                            .fg(t.text_muted)
                            .padding(Edges::symmetric(8.0, 4.0)),
                    );
                }
                for (row, (i, _)) in self.hits.iter().take(self.max_rows).enumerate() {
                    let row_style = if row == self.selected {
                        Style::default().bg(t.accent).fg(t.on_accent)
                    } else {
                        Style::default().bg(Color::TRANSPARENT).fg(t.text)
                    };
                    ui.key(*i as u64);
                    if ui
                        .add(Button::new(items[*i].as_ref()).style(row_style))
                        .clicked()
                    {
                        chosen = Some(*i);
                    }
                }
            });
        });
        if chosen.is_some() {
            self.close();
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extend::{Immediate, ImmediateApp, NoMsg};
    use crate::ui::{FrameInput, TestHarness};
    use irui_core::geom::Size;

    const CMDS: [&str; 5] = [
        "Open File",
        "Open Folder",
        "Save",
        "Save As",
        "Toggle Sidebar",
    ];

    #[derive(Default)]
    struct V {
        p: CommandPalette,
        ran: Vec<&'static str>,
    }
    impl ImmediateApp for V {
        fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
            if let Some(i) = self.p.show(ui, &CMDS) {
                self.ran.push(CMDS[i]);
            }
        }
    }
    fn harness() -> TestHarness<Immediate<V>> {
        TestHarness::new(V::default(), Size::new(400.0, 400.0))
    }

    #[test]
    fn closed_palette_draws_nothing_and_ignores_keys() {
        let mut h = harness();
        h.type_text("save");
        h.press(KeyAction::Enter);
        assert!(h.texts().is_empty() && h.app.model.ran.is_empty());
    }

    #[test]
    fn typing_filters_and_enter_runs_best_match() {
        let mut h = harness();
        h.app.model.p.open();
        h.frame(&FrameInput::default());
        assert!(h.texts().iter().any(|t| t == "Type a command"));
        assert_eq!(
            h.texts()
                .iter()
                .filter(|t| CMDS.contains(&t.as_str()))
                .count(),
            5
        );
        h.press(KeyAction::Escape);
        assert!(!h.app.model.p.is_open());
        h.app.model.p.open();
        h.frame(&FrameInput::default());
        h.type_text("sa");
        let shown: Vec<String> = h.texts();
        assert!(shown.contains(&"Save".to_owned()) && !shown.contains(&"Open File".to_owned()));
        h.press(KeyAction::PageDown);
        h.press(KeyAction::Enter);
        assert_eq!(h.app.model.ran, ["Save As"]);
        assert!(!h.app.model.p.is_open());
    }

    #[test]
    fn backspace_no_match_and_click() {
        let mut h = harness();
        h.app.model.p.open();
        h.type_text("zzz");
        assert!(h.texts().iter().any(|t| t == "No matching commands"));
        h.press(KeyAction::Enter);
        assert!(h.app.model.ran.is_empty() && h.app.model.p.is_open());
        for _ in 0..3 {
            h.frame(&FrameInput {
                backspace: true,
                ..Default::default()
            });
        }
        assert_eq!(h.app.model.p.query(), "");
        h.frame(&FrameInput::default());
        assert!(h.click_text("Toggle Sidebar"));
        assert_eq!(h.app.model.ran, ["Toggle Sidebar"]);
    }

    #[test]
    fn selection_wraps_within_visible_rows() {
        let mut p = CommandPalette::new().with_max_rows(2);
        p.open();
        p.refresh(&CMDS);
        p.select_prev();
        assert_eq!(p.selected(), 1);
        p.select_next();
        assert_eq!(p.selected(), 0);
        assert_eq!(p.matches().len(), 5);
        p.toggle();
        assert!(!p.is_open());
    }
}
