//! Win32 control -> native queue -> frontend frame -> Program::update.
#![cfg(all(target_os = "windows", feature = "windows"))]

use irui_backend_os::{windows_host::Win32Host, Projector};
use irui_core::{core::Size, tree::Kind};
use irui_frontends::ui::{FrameInput, Program, TestHarness, Ui};
use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_SPACE},
        WindowsAndMessaging::{SendMessageW, BM_CLICK, WM_KEYDOWN, WM_KEYUP},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Save,
    Cancel,
}

struct Form;

impl Program for Form {
    type Model = Vec<Action>;
    type Msg = Action;

    fn update(model: &mut Self::Model, action: Action) {
        model.push(action);
    }

    fn view(_: &mut Self::Model, ui: &mut Ui<'_, Action>) {
        ui.button_msg("Save", Action::Save);
        ui.button_msg("Cancel", Action::Cancel);
    }
}

#[test]
fn native_click_and_space_trigger_their_own_frontend_actions_once() {
    let mut app = TestHarness::<Form>::new(Vec::new(), Size::new(320.0, 200.0));
    let snapshot = app.app.arena_snapshot();
    let button_id = |text| {
        snapshot
            .iter()
            .find(|node| node.kind == Kind::Button && node.text == text)
            .expect("frontend button")
            .id
    };
    let (save, cancel) = (button_id("Save"), button_id("Cancel"));
    assert_ne!(save, cancel);

    let host = Win32Host::new("IRUI button bridge test", 320, 200).unwrap();
    let mut projector = Projector::new(host, (320.0, 200.0));
    projector.apply_snapshot(&snapshot);

    // Use the native button's Space handler, then queue a programmatic
    // click. Reverse UI order so a reordered queue cannot pass.
    let cancel_hwnd = projector.host().hwnd_of(cancel).expect("Cancel HWND");
    let save_hwnd = projector.host().hwnd_of(save).expect("Save HWND");
    // Both live HWNDs belong to this test's UI thread. The messages
    // exercise the controls, not the OS keyboard queue or Tab traversal.
    unsafe {
        let _ = SetFocus(Some(cancel_hwnd));
        assert_eq!(GetFocus(), cancel_hwnd);
        let space = Some(WPARAM(VK_SPACE.0.into()));
        SendMessageW(cancel_hwnd, WM_KEYDOWN, space, Some(LPARAM(1)));
        assert_eq!(projector.host().next_button_click(), None);
        // Repeat count 1; previous and transition states set.
        SendMessageW(
            cancel_hwnd,
            WM_KEYUP,
            space,
            Some(LPARAM(0xc000_0001u32 as isize)),
        );
        SendMessageW(save_hwnd, BM_CLICK, None, None);
    }
    assert!(app.app.model.is_empty());

    for (id, expected) in [
        (cancel, &[Action::Cancel][..]),
        (save, &[Action::Cancel, Action::Save][..]),
    ] {
        let activation = projector.host().next_button_click();
        assert_eq!(activation, Some(id));
        app.frame(&FrameInput {
            access_click: activation,
            ..FrameInput::default()
        });
        assert_eq!(app.app.model, expected);
    }

    assert_eq!(projector.host().next_button_click(), None);
    app.frame(&FrameInput::default());
    assert_eq!(app.app.model, [Action::Cancel, Action::Save]);
}
