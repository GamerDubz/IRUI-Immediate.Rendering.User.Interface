use irui::{AccessRole, FrameInput, KeyAction, Program, Size, Style, TestHarness, Ui};

#[derive(Default)]
struct Model {
    draft: String,
    second: String,
    level: f64,
    enabled: bool,
    saves: usize,
    cancels: usize,
}

enum Form {}

impl Program for Form {
    type Model = Model;
    type Msg = ();

    fn update(_: &mut Model, _: ()) {}

    fn view(model: &mut Model, ui: &mut Ui<'_, ()>) {
        ui.text_input(&mut model.draft, "Name", Style::default());
        if ui.button_enabled("Save", model.enabled) {
            model.saves += 1;
        }
        if ui.button_enabled("Cancel", true) {
            model.cancels += 1;
        }
        ui.text_input(&mut model.second, "Other", Style::default());
        let (_, level) = ui.slider(model.level, Style::default().width(120.0).height(20.0));
        model.level = level;
    }
}

#[test]
fn disabled_button_keeps_its_role_and_id_but_blocks_all_activation() {
    let mut h = TestHarness::<Form>::new(Model::default(), Size::new(300.0, 160.0));
    let save = h.find_access(AccessRole::Button, "Save").unwrap();
    assert!(save.disabled && !save.focusable && !save.focused);
    assert!(h.click_text("Save"));
    assert!(!h.click_access(save.id));
    // Reject a direct/stale native action even without the tree's disabled guard.
    h.frame(&FrameInput {
        access_click: Some(save.id),
        ..FrameInput::default()
    });
    h.app.set_focus_by_id(Some(save.id));
    h.press(KeyAction::Enter);
    h.press(KeyAction::Space);
    assert_eq!(h.app.model.saves, 0);
    assert_eq!(h.app.model.cancels, 0);

    h.press(KeyAction::Tab);
    assert!(h.find_access(AccessRole::Button, "Cancel").unwrap().focused);
    h.press(KeyAction::BackTab);
    assert!(
        h.find_access(AccessRole::TextInput, "Name")
            .unwrap()
            .focused
    );

    h.app.model.enabled = true;
    h.frame(&FrameInput::default());
    let enabled = h.find_access(AccessRole::Button, "Save").unwrap();
    assert_eq!(enabled.id, save.id);
    assert!(!enabled.disabled && enabled.focusable);
    h.press(KeyAction::Tab);
    assert!(h.find_access(AccessRole::Button, "Save").unwrap().focused);
    h.press(KeyAction::Enter);
    h.press(KeyAction::Space);
    assert!(h.click_access(save.id));
    assert!(h.click_text("Save"));
    assert_eq!(h.app.model.saves, 4);
    assert_eq!(h.app.model.cancels, 0);

    // The view can disable a focused button in the same frame as a key event.
    h.app.model.enabled = false;
    h.press(KeyAction::Enter);
    assert_eq!(h.app.model.saves, 4);
    assert!(!h.find_access(AccessRole::Button, "Save").unwrap().focused);
}

#[test]
fn clicking_a_newly_disabled_button_keeps_focus_in_the_previous_field() {
    let mut h = TestHarness::<Form>::new(
        Model {
            enabled: true,
            ..Model::default()
        },
        Size::new(300.0, 240.0),
    );
    assert!(h.click_role(AccessRole::TextInput, "Other"));
    let focused = h.focused_access().unwrap().id;

    h.app.model.enabled = false;
    assert!(h.click_text("Save"));
    assert_eq!(h.focused_access().unwrap().id, focused);
    assert_eq!(h.app.model.saves, 0);

    h.type_text("second field");
    assert_eq!(h.app.model.second, "second field");
    assert!(h.app.model.draft.is_empty());
}

#[test]
fn role_clicks_keep_pointer_behavior_for_existing_controls() {
    let mut h = TestHarness::<Form>::new(Model::default(), Size::new(300.0, 240.0));
    assert!(h.click_role(AccessRole::TextInput, "Other"));
    h.type_text("only in the second field");
    assert_eq!(h.app.model.second, "only in the second field");
    assert!(h.app.model.draft.is_empty());
    assert!(h.click_role(AccessRole::Slider, ""));
    assert_eq!(h.app.model.level, 0.5);
}

#[cfg(feature = "accesskit")]
#[test]
fn platform_tree_reports_button_state_in_both_conversion_paths() {
    use accesskit::{Action, NodeId, Role};

    let mut h = TestHarness::<Form>::new(Model::default(), Size::new(300.0, 160.0));
    let save = NodeId(h.find_access(AccessRole::Button, "Save").unwrap().id);
    for enabled in [false, true] {
        h.app.model.enabled = enabled;
        h.frame(&FrameInput::default());
        let tree_update = irui::build_accesskit_tree_update(&h.app);
        let (node_list, _) = irui::build_accesskit_tree(&h.app);
        for nodes in [tree_update.nodes, node_list] {
            let (_, node) = nodes.iter().find(|(id, _)| *id == save).unwrap();
            assert_eq!(node.role(), Role::Button);
            assert_eq!(node.label(), Some("Save"));
            assert_eq!(node.is_disabled(), !enabled);
            assert_eq!(node.supports_action(Action::Click), enabled);
            assert_eq!(node.supports_action(Action::Focus), enabled);
        }
    }
}
