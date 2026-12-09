//! Golden snapshots of a small app built from the kit widgets. These files
//! live in tests/snapshots and are compared on every CI OS, which checks
//! that the CPU renderer and default layout are deterministic everywhere.
//! Regenerate after an intended visual change with:
//!     IRUI_UPDATE_SNAPSHOTS=1 cargo test --test snapshots

use irui::kit::{show_toasts, tree_view, CommandPalette, Toasts, TreeEvent, TreeState};
use irui::snapshot::SnapshotExt;
#[cfg(not(any(feature = "taffy-layout", feature = "kasuari-layout")))]
use irui::snapshot::Tolerance;
use irui::*;

const COMMANDS: [&str; 4] = ["New File", "Open File", "Save", "Toggle Tree"];

fn node(id: u64) -> (&'static str, &'static [u64]) {
    match id {
        1 => ("src", &[2, 3]),
        2 => ("main.rs", &[]),
        3 => ("ui", &[4]),
        4 => ("panel.rs", &[]),
        _ => ("Cargo.toml", &[]),
    }
}

struct Explorer {
    tree: TreeState,
    toasts: Toasts,
    palette: CommandPalette,
    history: History<Vec<String>>,
    opened: Vec<String>,
}

impl ImmediateApp for Explorer {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
        ui.column(Style::default().padding_all(8.0).gap(8.0).grow(1.0), |ui| {
            ui.row(Style::default().gap(6.0), |ui| {
                if ui.button("Undo") {
                    self.history.undo(&mut self.opened);
                }
                if ui.button("Commands") {
                    self.palette.toggle();
                }
            });
            if let Some(i) = self.palette.show(ui, &COMMANDS) {
                self.toasts.info(format!("Ran {}", COMMANDS[i]));
            }
            let rows = self.tree.rows(&[1, 5], |id| node(id).1.iter().copied());
            if let Some(TreeEvent::Selected(id)) =
                tree_view(ui, &mut self.tree, &rows, |id| node(id).0.to_owned())
            {
                let name = node(id).0.to_owned();
                self.history
                    .edit(&mut self.opened, |o| o.push(name.clone()));
                self.toasts.success(format!("Opened {name}"));
            }
            ui.label(&format!("open: {}", self.opened.join(", ")));
            show_toasts(ui, &mut self.toasts);
        });
    }
}

fn explorer() -> TestHarness<Immediate<Explorer>> {
    let model = Explorer {
        tree: TreeState::new(),
        toasts: Toasts::new(),
        palette: CommandPalette::new(),
        history: History::new(50),
        opened: Vec::new(),
    };
    let mut h = TestHarness::<Immediate<Explorer>>::new(model, Size::new(320.0, 360.0));
    h.app.model.tree.set_expanded(1, true);
    h.frame(&FrameInput::default());
    assert!(h.click_text("main.rs"));
    h
}

// The accessibility tree does not depend on the layout solver.
#[test]
fn explorer_a11y_snapshot() {
    explorer().assert_a11y_snapshot("explorer_a11y");
}

#[test]
fn explorer_undo_round_trip_matches_initial_snapshot() {
    let mut h = explorer();
    assert!(h.click_text("Undo"));
    assert!(h.app.model.opened.is_empty());
    let open_line = h
        .texts()
        .into_iter()
        .find(|t| t.starts_with("open:"))
        .unwrap();
    assert_eq!(open_line, "open: ");
}

#[test]
fn palette_snapshot() {
    let mut h = explorer();
    assert!(h.click_text("Commands"));
    h.type_text("fi");
    h.assert_a11y_snapshot("palette_filtered_a11y");
    h.press(KeyAction::Enter);
    assert!(h.texts().iter().any(|t| t == "Ran New File"));
}

// Layout, pixels and the visible (unculled) texts depend on the layout
// solver; these files record the default flex solver.
#[cfg(not(any(feature = "taffy-layout", feature = "kasuari-layout")))]
#[test]
fn explorer_layout_text_and_pixel_snapshots() {
    let h = explorer();
    h.assert_text_snapshot("explorer_texts");
    h.assert_layout_snapshot("explorer_layout");
    h.assert_pixel_snapshot("explorer", Tolerance::default());
}
