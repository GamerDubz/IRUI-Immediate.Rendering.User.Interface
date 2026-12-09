//! Win32 control -> native queue -> frontend frame -> Program::update.
#![cfg(all(target_os = "windows", feature = "windows"))]

use irui_backend_os::{windows_host::Win32Host, Projector};
use irui_core::{core::Size, tree::Kind};
use irui_frontends::effect::Task;
use irui_frontends::ui::{FrameInput, Program, TestHarness, Ui};
use irui_frontends::widget::Button;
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
    fn update(m: &mut Self::Model, a: Action) -> Task<Self::Msg> {
        m.push(a);
        Task::none()
    }
    fn view(_: &mut Self::Model, ui: &mut Ui<'_, Action>) {
        ui.add(Button::new("Save").on_press(Action::Save));
        ui.add(Button::new("Cancel").on_press(Action::Cancel));
    }
}

#[test]
fn native_click_and_space_trigger_their_own_frontend_actions_once() {
    let mut app = TestHarness::<Form>::new(Vec::new(), Size::new(320.0, 200.0));
    let snap = app.app.arena_snapshot();
    let find = |t| {
        snap.iter()
            .find(|n| n.kind == Kind::Button && n.text == t)
            .unwrap()
            .id
    };
    let (save, cancel) = (find("Save"), find("Cancel"));
    assert_ne!(save, cancel);
    let mut p = Projector::new(Win32Host::new("btn", 320, 200).unwrap(), (320.0, 200.0));
    p.apply_snapshot(&snap);
    let (ch, sh) = (
        p.host().hwnd_of(cancel).unwrap(),
        p.host().hwnd_of(save).unwrap(),
    );
    unsafe {
        let _ = SetFocus(Some(ch));
        assert_eq!(GetFocus(), ch);
        let sp = Some(WPARAM(VK_SPACE.0.into()));
        SendMessageW(ch, WM_KEYDOWN, sp, Some(LPARAM(1)));
        assert_eq!(p.host().next_button_click(), None);
        SendMessageW(ch, WM_KEYUP, sp, Some(LPARAM(0xc000_0001u32 as isize)));
        SendMessageW(sh, BM_CLICK, None, None);
    }
    assert!(app.app.model.is_empty());
    for (id, exp) in [
        (cancel, &[Action::Cancel][..]),
        (save, &[Action::Cancel, Action::Save][..]),
    ] {
        let act = p.host().next_button_click();
        assert_eq!(act, Some(id));
        app.frame(&FrameInput {
            access_click: act,
            ..Default::default()
        });
        assert_eq!(app.app.model, exp);
    }
    assert_eq!(p.host().next_button_click(), None);
    app.frame(&FrameInput::default());
    assert_eq!(app.app.model, [Action::Cancel, Action::Save]);
}
