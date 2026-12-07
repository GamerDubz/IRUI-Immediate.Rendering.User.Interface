//! Adapter seams so applications written for other Rust UI toolkits — and
//! future ones — run on IRUI without forking the core.
//!
//! Three shapes are supported natively because they are the shapes every
//! Rust GUI framework converges to:
//!
//! | Source shape | Adapter |
//! |--------------|---------|
//! | Elm (Iced): `update(model, msg)` + `view(model, ui)` | `Program` (core, `ui.rs`) |
//! | Immediate (egui/CPUI): `fn ui(&mut self, ui)` returning widget responses | `ImmediateApp` + `Immediate<T>` below |
//! | Declarative view tree (Xilem): `fn view(state) -> tree`, events handled separately | `ViewProgram` + `ViewProgramApp<T>` below |
//!
//! Floem's reactive model maps onto the core types directly: its signals are
//! IRUI `Signal<T>`s, its custom views are `CustomWidget`s hosted via
//! `Ui::custom`, and its event handlers are widget-response checks in the view.
//!
//! New backends plug into the remaining seams: text shaping via `TextSystem`,
//! rendering via `GpuDevice`, windowing via `run_windowed` (or any loop that
//! produces `FrameInput` and calls `App::frame_with`).

use crate::ui::{Program, Ui};

/// Convert a custom widget's accessibility description to an AccessKit node
/// (feature `accesskit`). The winit runner can build its platform tree from
/// `App::accessibility()` + this mapping.
#[cfg(feature = "accesskit")]
pub fn to_accesskit_node(info: &irui_core::tree::AccessInfo) -> accesskit::Node {
    use irui_core::tree::AccessRole;
    let mut node = accesskit::Node::default();
    node.set_role(match info.role {
        AccessRole::Button => accesskit::Role::Button,
        AccessRole::Slider => accesskit::Role::Slider,
        AccessRole::ProgressBar => accesskit::Role::ProgressIndicator,
        AccessRole::TextInput => accesskit::Role::TextInput,
        AccessRole::Text => accesskit::Role::Label,
        AccessRole::Generic => accesskit::Role::GenericContainer,
    });
    node.set_label(info.label.clone());
    node
}

#[cfg(feature = "accesskit")]
fn live_accesskit_node(info: &irui_core::tree::AccessNode) -> accesskit::Node {
    let mut node = to_accesskit_node(&irui_core::tree::AccessInfo {
        role: info.role,
        label: info.label.clone(),
    });
    node.set_bounds(accesskit::Rect {
        x0: info.rect.x as f64,
        y0: info.rect.y as f64,
        x1: info.rect.right() as f64,
        y1: info.rect.bottom() as f64,
    });
    if info.disabled {
        node.set_disabled();
    } else {
        if info.role == irui_core::tree::AccessRole::Button {
            node.add_action(accesskit::Action::Click);
        }
        if info.focusable {
            node.add_action(accesskit::Action::Focus);
        }
    }
    node
}

/// Build a complete AccessKit `TreeUpdate` from an app's live accessibility
/// tree (feature `accesskit`): synthetic window root (id 0) + converted
/// nodes with parent/child links + focus. This is the exact value platform
/// adapters (`accesskit_winit`, tao, baseview) consume per frame.
#[cfg(feature = "accesskit")]
pub fn build_accesskit_tree_update<P: Program>(app: &crate::ui::App<P>) -> accesskit::TreeUpdate {
    let nodes = app.accessibility_tree();
    let root_id = accesskit::NodeId(0);
    let mut pairs: Vec<(accesskit::NodeId, accesskit::Node)> = Vec::with_capacity(nodes.len() + 1);
    let mut node_by_id: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    let mut focused = root_id;
    for n in &nodes {
        let node = live_accesskit_node(n);
        if n.focused {
            focused = accesskit::NodeId(n.id);
        }
        node_by_id.insert(n.id, pairs.len());
        pairs.push((accesskit::NodeId(n.id), node));
    }
    // Wire children onto parents (root synthetic window parents the rest).
    let mut children: std::collections::HashMap<Option<u64>, Vec<accesskit::NodeId>> =
        std::collections::HashMap::new();
    for n in &nodes {
        children
            .entry(n.parent)
            .or_default()
            .push(accesskit::NodeId(n.id));
    }
    for n in &nodes {
        if let Some(&i) = node_by_id.get(&n.id) {
            if let Some(kids) = children.get(&Some(n.id)) {
                pairs[i].1.set_children(kids.clone());
            }
        }
    }
    let mut root_node = accesskit::Node::default();
    root_node.set_role(accesskit::Role::Window);
    root_node.set_label("IRUI".to_owned());
    root_node.set_bounds(accesskit::Rect {
        x0: 0.0,
        y0: 0.0,
        x1: app.viewport.w as f64,
        y1: app.viewport.h as f64,
    });
    if let Some(kids) = children.get(&None) {
        root_node.set_children(kids.clone());
    }
    pairs.insert(0, (root_id, root_node));
    accesskit::TreeUpdate {
        nodes: pairs,
        tree: Some(accesskit::TreeInfo {
            root: root_id,
            toolkit_name: Some("irui".to_owned()),
            toolkit_version: Some(crate::VERSION.to_owned()),
        }),
        focus: focused,
        tree_id: accesskit::TreeId::ROOT,
    }
}

/// Build an AccessKit node list (+ focused id) from an app's live
/// accessibility tree (feature `accesskit`). Platform adapters consume
/// this Vec; a full `accesskit::Tree` can be built from it by the runner.
#[cfg(feature = "accesskit")]
pub fn build_accesskit_tree<P: Program>(
    app: &crate::ui::App<P>,
) -> (
    Vec<(accesskit::NodeId, accesskit::Node)>,
    Option<accesskit::NodeId>,
) {
    let nodes = app.accessibility_tree();
    let mut focused = None;
    let pairs = nodes
        .iter()
        .map(|n| {
            let node = live_accesskit_node(n);
            if n.focused {
                focused = Some(accesskit::NodeId(n.id));
            }
            (accesskit::NodeId(n.id), node)
        })
        .collect();
    (pairs, focused)
}

/// Message type for apps that never queue messages (pure immediate mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoMsg {}

/// egui/CPUI-style application: one `ui(&mut self, ui)` method, widget
/// responses handled inline. CPUI's `App::ui(&mut self, ui: &mut Ui)` and
/// egui's per-frame closure both reduce to this shape.
pub trait ImmediateApp {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>);
}

/// Wrap an `ImmediateApp` as a IRUI `Program` (state = the app itself).
pub struct Immediate<T>(pub T);

impl<T: ImmediateApp> Program for Immediate<T> {
    type Model = T;
    type Msg = NoMsg;
    fn update(_m: &mut T, _msg: NoMsg) {}
    fn view(m: &mut T, ui: &mut Ui<'_, NoMsg>) {
        T::ui(m, ui);
    }
}

/// Xilem-style declarative application: the view is a pure function of state
/// returning a widget tree description; events arrive as messages handled by
/// `event`. IRUI's retained diff plays the role of Xilem's view-tree
/// reconciliation (unchanged subtrees keep their layout via the hash cache).
pub trait ViewProgram {
    type State;
    type Msg: Clone;
    fn view(state: &Self::State, ui: &mut Ui<'_, Self::Msg>);
    fn event(state: &mut Self::State, msg: Self::Msg);
}

/// Wrap a `ViewProgram` as a IRUI `Program` (state = the app state).
pub struct ViewProgramApp<T: ViewProgram>(pub std::marker::PhantomData<T>);

impl<T: ViewProgram> Program for ViewProgramApp<T> {
    type Model = T::State;
    type Msg = T::Msg;
    fn update(m: &mut T::State, msg: T::Msg) {
        T::event(m, msg);
    }
    fn view(m: &mut T::State, ui: &mut Ui<'_, T::Msg>) {
        T::view(m, ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{App, FrameInput};
    use irui_core::core::*;

    struct Counter {
        n: i32,
    }
    impl ImmediateApp for Counter {
        fn ui(&mut self, ui: &mut Ui<'_, NoMsg>) {
            ui.label(&format!("n={}", self.n));
            if ui.button("+") {
                self.n += 1;
            }
        }
    }

    #[test]
    fn immediate_app_runs_without_messages() {
        let mut app = App::<Immediate<Counter>>::new(Counter { n: 41 }, Size::new(200.0, 120.0));
        app.frame(&FrameInput::default());
        let r = app.find_rect("+").unwrap();
        app.frame(&FrameInput {
            mouse: Some(Point::new(r.x + 2.0, r.y + 2.0)),
            click_edge: true,
            ..Default::default()
        });
        assert_eq!(app.model.n, 42);
        app.frame(&FrameInput::default());
        assert!(app.scene_texts().iter().any(|t| t == "n=42"));
    }

    struct XCounter;
    #[derive(Clone)]
    enum XMsg {
        Inc,
    }
    struct XState {
        n: i32,
        label: Signal<String>,
    }
    impl ViewProgram for XCounter {
        type State = XState;
        type Msg = XMsg;
        fn view(s: &XState, ui: &mut Ui<'_, XMsg>) {
            // Reactive read (Floem/Slint style): the signal is a dependency.
            let label = s.label.get();
            ui.column(Style::default().gap(4.0), |ui| {
                ui.label(&label);
                ui.button_msg("inc", XMsg::Inc);
            });
        }
        fn event(s: &mut XState, _m: XMsg) {
            s.n += 1;
            s.label.set(format!("n={}", s.n));
        }
    }

    #[test]
    fn view_program_declarative_and_reactive() {
        let s = XState {
            n: 0,
            label: Signal::new("n=0".to_owned()),
        };
        let mut app = App::<ViewProgramApp<XCounter>>::new(s, Size::new(200.0, 120.0));
        app.frame(&FrameInput::default());
        assert!(
            app.scene_texts().iter().any(|t| t == "n=0"),
            "texts={:?} stats={:?}",
            app.scene_texts(),
            app.stats
        );
        let r = app.find_rect("inc").unwrap();
        app.frame(&FrameInput {
            mouse: Some(Point::new(r.x + 2.0, r.y + 2.0)),
            click_edge: true,
            ..Default::default()
        });
        app.frame(&FrameInput::default());
        assert_eq!(app.model.n, 1);
        assert!(
            app.scene_texts().iter().any(|t| t == "n=1"),
            "{:?}",
            app.scene_texts()
        );
    }
}
