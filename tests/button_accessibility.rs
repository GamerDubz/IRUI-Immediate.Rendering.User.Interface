use irui::{AccessRole, FrameInput, KeyAction, Program, Size, Style, TestHarness, Ui};

#[derive(Default)]
struct Model {
    draft: String,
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
