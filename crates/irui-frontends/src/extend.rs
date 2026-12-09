//! Adapter seams for immediate-mode, declarative view-program, and AccessKit integration.

use crate::ui::{Program, Ui};

#[cfg(feature = "accesskit")]
pub fn to_accesskit_node(info: &irui_core::tree::AccessInfo) -> accesskit::Node {
    use irui_core::tree::AccessRole as R;
    let mut node = accesskit::Node::default();
    node.set_role(match info.role {
        R::Button => accesskit::Role::Button,
        R::Slider => accesskit::Role::Slider,
        R::ProgressBar => accesskit::Role::ProgressIndicator,
        R::TextInput => accesskit::Role::TextInput,
        R::Text => accesskit::Role::Label,
        R::Generic => accesskit::Role::GenericContainer,
    });
    node.set_label(info.label.clone());
    node
}

#[cfg(feature = "accesskit")]
fn live_accesskit_node(n: &irui_core::tree::AccessNode) -> accesskit::Node {
    let mut node = to_accesskit_node(&irui_core::tree::AccessInfo {
        role: n.role,
        label: n.label.clone(),
    });
    node.set_bounds(accesskit::Rect {
        x0: n.rect.x as f64,
        y0: n.rect.y as f64,
        x1: n.rect.right() as f64,
        y1: n.rect.bottom() as f64,
    });
    if n.disabled {
        node.set_disabled();
    } else {
        if n.role == irui_core::tree::AccessRole::Button {
            node.add_action(accesskit::Action::Click);
        }
        if n.focusable {
            node.add_action(accesskit::Action::Focus);
        }
    }
    node
}

#[cfg(feature = "accesskit")]
pub fn build_accesskit_tree_update<P: Program>(app: &crate::ui::App<P>) -> accesskit::TreeUpdate {
    let (nodes, root_id) = (app.accessibility_tree(), accesskit::NodeId(0));
    let (mut pairs, mut by_id) = (
        Vec::with_capacity(nodes.len() + 1),
        std::collections::HashMap::new(),
    );
    let mut kids: std::collections::HashMap<Option<u64>, Vec<accesskit::NodeId>> =
        std::collections::HashMap::new();
    let mut focus = root_id;
    for n in &nodes {
        let id = accesskit::NodeId(n.id);
        if n.focused {
            focus = id;
        }
        by_id.insert(n.id, pairs.len());
        pairs.push((id, live_accesskit_node(n)));
        kids.entry(n.parent).or_default().push(id);
    }
    for n in &nodes {
        if let (Some(&i), Some(ch)) = (by_id.get(&n.id), kids.get(&Some(n.id))) {
            pairs[i].1.set_children(ch.clone());
        }
    }
    let mut root = accesskit::Node::default();
    root.set_role(accesskit::Role::Window);
    root.set_label("IRUI".to_owned());
    root.set_bounds(accesskit::Rect {
        x0: 0.0,
        y0: 0.0,
        x1: app.viewport.w as f64,
        y1: app.viewport.h as f64,
    });
    // Node bounds are logical pixels; screen readers expect physical ones.
    let scale = app.scale_factor() as f64;
    if scale != 1.0 {
        root.set_transform(accesskit::Affine::scale(scale));
    }
    if let Some(ch) = kids.get(&None) {
        root.set_children(ch.clone());
    }
    pairs.insert(0, (root_id, root));
    accesskit::TreeUpdate {
        nodes: pairs,
        focus,
        tree_id: accesskit::TreeId::ROOT,
        tree: Some(accesskit::TreeInfo {
            root: root_id,
            toolkit_name: Some("irui".into()),
            toolkit_version: Some(crate::VERSION.into()),
        }),
    }
}

#[cfg(feature = "accesskit")]
pub fn build_accesskit_tree<P: Program>(
    app: &crate::ui::App<P>,
) -> (
    Vec<(accesskit::NodeId, accesskit::Node)>,
    Option<accesskit::NodeId>,
) {
    let mut focus = None;
    let pairs = app
        .accessibility_tree()
        .iter()
        .map(|n| {
            let id = accesskit::NodeId(n.id);
            if n.focused {
                focus = Some(id);
            }
            (id, live_accesskit_node(n))
        })
        .collect();
    (pairs, focus)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoMsg {}

pub trait ImmediateApp {
    fn ui(&mut self, ui: &mut Ui<'_, NoMsg>);
}
pub struct Immediate<T>(pub T);
impl<T: ImmediateApp> Program for Immediate<T> {
    type Model = T;
    type Msg = NoMsg;
    fn update(_: &mut T, _: NoMsg) {}
    fn view(m: &mut T, ui: &mut Ui<'_, NoMsg>) {
        T::ui(m, ui);
    }
}

pub trait ViewProgram {
    type State;
    type Msg: Clone;
    fn view(state: &Self::State, ui: &mut Ui<'_, Self::Msg>);
    fn event(state: &mut Self::State, msg: Self::Msg);
}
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
    use crate::ui::TestHarness;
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
    fn immediate_and_view_program_adapters() {
        let mut h =
            TestHarness::<Immediate<Counter>>::new(Counter { n: 41 }, Size::new(200.0, 120.0));
        assert!(h.click_text("+") && h.app.model.n == 42 && h.texts().iter().any(|t| t == "n=42"));

        struct XC;
        #[derive(Clone)]
        enum XM {
            Inc,
        }
        struct XS {
            n: i32,
            label: Signal<String>,
        }
        impl ViewProgram for XC {
            type State = XS;
            type Msg = XM;
            fn view(s: &XS, ui: &mut Ui<'_, XM>) {
                let l = s.label.get();
                ui.column(Style::default().gap(4.0), |ui| {
                    ui.label(&l);
                    ui.button_msg("inc", XM::Inc);
                });
            }
            fn event(s: &mut XS, _: XM) {
                s.n += 1;
                s.label.set(format!("n={}", s.n));
            }
        }
        let mut xh = TestHarness::<ViewProgramApp<XC>>::new(
            XS {
                n: 0,
                label: Signal::new("n=0".into()),
            },
            Size::new(200.0, 120.0),
        );
        assert!(xh.texts().iter().any(|t| t == "n=0"));
        assert!(
            xh.click_text("inc") && xh.app.model.n == 1 && xh.texts().iter().any(|t| t == "n=1")
        );
    }
}
