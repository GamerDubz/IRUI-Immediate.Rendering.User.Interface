//! A tree view: file explorers, outlines, scene graphs, inspectors.
//!
//! Your data stays where it is. [`TreeState`] only remembers which ids are
//! expanded and which one is selected; [`TreeState::rows`] walks your data
//! through a `children` callback and returns the visible rows, and
//! [`tree_view`] draws them with `+`/`-` disclosure buttons.
//!
//! Keys (while [`TreeState::set_focused`] is on, which a click in the tree
//! also turns on): Right expands or steps into the first child, Left
//! collapses or steps to the parent, Home/End jump to the first/last row,
//! PageUp/PageDown move one row, Enter/Space toggle the selected row.
//!
//! ```
//! use irui_frontends::kit::tree_view::{tree_view, TreeState};
//! use irui_frontends::extend::{Immediate, ImmediateApp, NoMsg};
//! use irui_frontends::ui::{TestHarness, Ui};
//! use irui_core::geom::Size;
//!
//! // id -> (name, children)
//! fn node(id: u64) -> (&'static str, &'static [u64]) {
//!     match id {
//!         1 => ("src", &[2, 3]),
//!         2 => ("main.rs", &[]),
//!         3 => ("lib.rs", &[]),
//!         _ => ("README.md", &[]),
//!     }
//! }
//! #[derive(Default)]
//! struct Files { tree: TreeState }
//! impl ImmediateApp for Files {
//!     fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
//!         let rows = self.tree.rows(&[1, 4], |id| node(id).1.iter().copied());
//!         tree_view(ui, &mut self.tree, &rows, |id| node(id).0.to_owned());
//!     }
//! }
//! let mut h = TestHarness::<Immediate<Files>>::new(Files::default(), Size::new(300.0, 200.0));
//! assert!(!h.texts().iter().any(|t| t == "main.rs"));
//! h.click_text("+");
//! h.frame(&Default::default());
//! assert!(h.texts().iter().any(|t| t == "main.rs"));
//! ```
//!
//! For trees with many thousands of visible rows, feed
//! [`TreeState::rows`] to [`Ui::virtual_scroll`] and draw each row yourself.

use crate::ui::Ui;
use crate::widget::Button;
use irui_core::core::KeyAction;
use irui_core::geom::{Align, Color, Edges, Style};
use std::collections::HashSet;

/// One visible row of a tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeRow {
    /// Your node id.
    pub id: u64,
    /// The parent's id; `None` for a root.
    pub parent: Option<u64>,
    /// Nesting depth, 0 for roots.
    pub depth: usize,
    /// Whether the node has children (and so a disclosure button).
    pub has_children: bool,
    /// Whether its children are showing.
    pub expanded: bool,
}

/// What the user did to the tree this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeEvent {
    /// The selection moved to this id.
    Selected(u64),
    /// This id was expanded (`true`) or collapsed (`false`).
    Toggled(u64, bool),
}

/// Which nodes are expanded and selected.
#[derive(Debug, Clone, Default)]
pub struct TreeState {
    expanded: HashSet<u64>,
    selected: Option<u64>,
    focused: bool,
}

impl TreeState {
    /// Everything collapsed, nothing selected.
    pub fn new() -> Self {
        Self::default()
    }
    /// Whether `id` is expanded.
    pub fn is_expanded(&self, id: u64) -> bool {
        self.expanded.contains(&id)
    }
    /// Expand or collapse `id`.
    pub fn set_expanded(&mut self, id: u64, open: bool) {
        if open {
            self.expanded.insert(id);
        } else {
            self.expanded.remove(&id);
        }
    }
    /// Flip `id`; returns whether it is now expanded.
    pub fn toggle(&mut self, id: u64) -> bool {
        let open = !self.is_expanded(id);
        self.set_expanded(id, open);
        open
    }
    /// Expand every id in `ids` (for example the ancestors of a search hit).
    pub fn expand_all(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.expanded.extend(ids);
    }
    /// Collapse everything.
    pub fn collapse_all(&mut self) {
        self.expanded.clear();
    }
    /// The selected id.
    pub fn selected(&self) -> Option<u64> {
        self.selected
    }
    /// Select `id` (or nothing).
    pub fn select(&mut self, id: Option<u64>) {
        self.selected = id;
    }
    /// Whether the tree takes arrow keys.
    pub fn is_focused(&self) -> bool {
        self.focused
    }
    /// Let the tree take keys (or stop). A click on a row turns it on.
    pub fn set_focused(&mut self, on: bool) {
        self.focused = on;
    }

    /// The visible rows, depth first, descending only into expanded nodes.
    /// `children(id)` lists a node's children in display order; it is called
    /// once per visible row, plus once per expanded row.
    pub fn rows<I: IntoIterator<Item = u64>>(
        &self,
        roots: &[u64],
        children: impl Fn(u64) -> I,
    ) -> Vec<TreeRow> {
        let mut out = Vec::new();
        let mut stack: Vec<(u64, Option<u64>, usize)> =
            roots.iter().rev().map(|&id| (id, None, 0)).collect();
        // `seen` guards against cycles in user data.
        let mut seen = HashSet::new();
        while let Some((id, parent, depth)) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let has_children = children(id).into_iter().next().is_some();
            let expanded = has_children && self.is_expanded(id);
            out.push(TreeRow {
                id,
                parent,
                depth,
                has_children,
                expanded,
            });
            if expanded {
                let kids: Vec<u64> = children(id).into_iter().collect();
                stack.extend(kids.into_iter().rev().map(|k| (k, Some(id), depth + 1)));
            }
        }
        out
    }

    fn pos(&self, rows: &[TreeRow]) -> Option<usize> {
        self.selected
            .and_then(|s| rows.iter().position(|r| r.id == s))
    }

    /// Apply a navigation key to `rows` (from [`rows`](Self::rows)).
    /// Returns what changed, if anything.
    pub fn handle_key(&mut self, key: KeyAction, rows: &[TreeRow]) -> Option<TreeEvent> {
        if rows.is_empty() {
            return None;
        }
        let pos = self.pos(rows);
        let select = |s: &mut Self, i: usize| {
            let id = rows[i].id;
            (s.selected != Some(id)).then(|| {
                s.selected = Some(id);
                TreeEvent::Selected(id)
            })
        };
        let Some(p) = pos else {
            return select(self, 0);
        };
        let row = rows[p];
        match key {
            KeyAction::Home => select(self, 0),
            KeyAction::End => select(self, rows.len() - 1),
            KeyAction::PageDown => select(self, (p + 1).min(rows.len() - 1)),
            KeyAction::PageUp => select(self, p.saturating_sub(1)),
            KeyAction::Right if row.has_children && !row.expanded => {
                self.set_expanded(row.id, true);
                Some(TreeEvent::Toggled(row.id, true))
            }
            KeyAction::Right if row.expanded => select(self, (p + 1).min(rows.len() - 1)),
            KeyAction::Left if row.expanded => {
                self.set_expanded(row.id, false);
                Some(TreeEvent::Toggled(row.id, false))
            }
            KeyAction::Left => row
                .parent
                .and_then(|par| rows.iter().position(|r| r.id == par))
                .and_then(|i| select(self, i)),
            KeyAction::Enter | KeyAction::Space if row.has_children => {
                let open = self.toggle(row.id);
                Some(TreeEvent::Toggled(row.id, open))
            }
            _ => None,
        }
    }
}

/// Draw `rows` (from [`TreeState::rows`]) and handle clicks and keys.
/// `label(id)` gives each row's text. Returns this frame's event; rows built
/// from the state before an event show the change on the next frame, which
/// the app schedules itself after input.
pub fn tree_view<M>(
    ui: &mut Ui<'_, M>,
    state: &mut TreeState,
    rows: &[TreeRow],
    label: impl Fn(u64) -> String,
) -> Option<TreeEvent> {
    let mut event = None;
    if state.focused {
        if let Some(k) = ui.input().key {
            event = state.handle_key(k, rows);
        }
    }
    let t = *ui.theme();
    let toggle = Style::default()
        .bg(t.surface_raised)
        .fg(t.text)
        .border(t.border)
        .padding(Edges::symmetric(5.0, 0.0))
        .width(20.0);
    ui.scope("irui-tree", |ui| {
        ui.column(Style::default().gap(2.0), |ui| {
            for r in rows {
                ui.key(r.id);
                ui.row(Style::default().gap(4.0).align(Align::Center), |ui| {
                    if r.depth > 0 {
                        ui.spacer(Style::default().width(r.depth as f32 * 16.0));
                    }
                    if r.has_children {
                        if ui
                            .add(
                                Button::new(if r.expanded { "-" } else { "+" })
                                    .style(toggle.clone()),
                            )
                            .clicked()
                        {
                            let open = state.toggle(r.id);
                            state.focused = true;
                            event = Some(TreeEvent::Toggled(r.id, open));
                        }
                    } else {
                        ui.spacer(Style::default().width(20.0));
                    }
                    let selected = state.selected == Some(r.id);
                    let style = if selected {
                        Style::default()
                            .bg(t.accent)
                            .fg(t.on_accent)
                            .padding(Edges::symmetric(6.0, 2.0))
                    } else {
                        Style::default()
                            .bg(Color::TRANSPARENT)
                            .fg(t.text)
                            .padding(Edges::symmetric(6.0, 2.0))
                    };
                    if ui.add(Button::new(label(r.id)).style(style)).clicked() {
                        state.focused = true;
                        if !selected {
                            state.selected = Some(r.id);
                            event = Some(TreeEvent::Selected(r.id));
                        }
                    }
                });
            }
        });
    });
    event
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extend::{Immediate, ImmediateApp, NoMsg};
    use crate::ui::TestHarness;
    use irui_core::geom::Size;

    // 1 ─┬─ 2 ─── 4
    //    └─ 3
    // 5
    fn kids(id: u64) -> Vec<u64> {
        match id {
            1 => vec![2, 3],
            2 => vec![4],
            9 => vec![9], // self-cycle
            _ => vec![],
        }
    }

    #[test]
    fn rows_follow_expansion() {
        let mut s = TreeState::new();
        let ids = |s: &TreeState| {
            s.rows(&[1, 5], kids)
                .iter()
                .map(|r| r.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&s), [1, 5]);
        s.set_expanded(1, true);
        assert_eq!(ids(&s), [1, 2, 3, 5]);
        s.expand_all([2]);
        let rows = s.rows(&[1, 5], kids);
        assert_eq!(
            rows.iter().map(|r| (r.id, r.depth)).collect::<Vec<_>>(),
            [(1, 0), (2, 1), (4, 2), (3, 1), (5, 0)]
        );
        assert_eq!(rows[2].parent, Some(2));
        assert!(rows[0].has_children && !rows[4].has_children);
        // Expanding a leaf does nothing; cycles terminate.
        s.set_expanded(5, true);
        assert!(!s.rows(&[5], kids)[0].expanded);
        s.set_expanded(9, true);
        assert_eq!(s.rows(&[9], kids).len(), 1);
        s.collapse_all();
        assert_eq!(ids(&s), [1, 5]);
    }

    #[test]
    fn keyboard_navigation() {
        let mut s = TreeState::new();
        let rows = |s: &TreeState| s.rows(&[1, 5], kids);
        assert_eq!(
            s.handle_key(KeyAction::End, &rows(&s)),
            Some(TreeEvent::Selected(1))
        );
        assert_eq!(
            s.handle_key(KeyAction::Right, &rows(&s)),
            Some(TreeEvent::Toggled(1, true))
        );
        assert_eq!(
            s.handle_key(KeyAction::Right, &rows(&s)),
            Some(TreeEvent::Selected(2))
        );
        assert_eq!(
            s.handle_key(KeyAction::Enter, &rows(&s)),
            Some(TreeEvent::Toggled(2, true))
        );
        assert_eq!(
            s.handle_key(KeyAction::PageDown, &rows(&s)),
            Some(TreeEvent::Selected(4))
        );
        assert_eq!(
            s.handle_key(KeyAction::Left, &rows(&s)),
            Some(TreeEvent::Selected(2))
        );
        assert_eq!(
            s.handle_key(KeyAction::Left, &rows(&s)),
            Some(TreeEvent::Toggled(2, false))
        );
        assert_eq!(
            s.handle_key(KeyAction::PageUp, &rows(&s)),
            Some(TreeEvent::Selected(1))
        );
        assert_eq!(s.handle_key(KeyAction::PageUp, &rows(&s)), None);
        assert_eq!(
            s.handle_key(KeyAction::End, &rows(&s)),
            Some(TreeEvent::Selected(5))
        );
        assert_eq!(s.handle_key(KeyAction::Space, &rows(&s)), None, "leaf");
        assert_eq!(s.handle_key(KeyAction::Home, &[]), None);
    }

    #[derive(Default)]
    struct V {
        s: TreeState,
        events: Vec<TreeEvent>,
    }
    impl ImmediateApp for V {
        fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
            let rows = self.s.rows(&[1, 5], kids);
            if let Some(e) = tree_view(ui, &mut self.s, &rows, |id| format!("node {id}")) {
                self.events.push(e);
            }
        }
    }

    #[test]
    fn clicks_toggle_select_and_focus() {
        let mut h = TestHarness::<Immediate<V>>::new(V::default(), Size::new(300.0, 300.0));
        assert_eq!(
            h.texts().iter().filter(|t| t.starts_with("node")).count(),
            2
        );
        assert!(h.click_text("+"));
        h.frame(&Default::default());
        assert!(h.texts().iter().any(|t| t == "node 3"));
        assert!(h.click_text("node 3"));
        assert_eq!(h.app.model.s.selected(), Some(3));
        assert!(h.app.model.s.is_focused());
        h.press(KeyAction::Left);
        assert_eq!(h.app.model.s.selected(), Some(1));
        assert_eq!(
            h.app.model.events,
            [
                TreeEvent::Toggled(1, true),
                TreeEvent::Selected(3),
                TreeEvent::Selected(1)
            ]
        );
        // Each row is an accessible button.
        let buttons = h.find_all_access(irui_core::tree::AccessRole::Button);
        assert!(buttons.iter().any(|b| b.label == "node 2"));
    }
}
