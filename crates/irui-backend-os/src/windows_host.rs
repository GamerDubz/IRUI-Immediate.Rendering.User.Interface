//! Win32 native host (feature `windows`, Windows targets only):
//! maps arena snapshots onto live HWND controls — changed
//! properties only (the projector diffs; this host just applies).
//! Button activations can be forwarded to the frontend by node ID.

use crate::NativeHost;
use irui_core::core::{FastMap, NodeId, Rect};
use irui_core::tree::{Kind, NodeSnapshot};
use std::{cell::RefCell, collections::VecDeque};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetAncestor, IsChild, IsDialogMessageW,
    MoveWindow, RegisterClassW, SetWindowTextW, ShowWindow, BN_CLICKED, GA_ROOT, MSG, WINDOW_STYLE,
    WM_COMMAND, WM_KEYDOWN, WNDCLASSW, WS_CHILD, WS_EX_CONTROLPARENT, WS_OVERLAPPEDWINDOW,
    WS_TABSTOP, WS_VISIBLE,
};

const CLASS_NAME: &str = "IRUIProjectorWindow\0";
// BS_AUTOCHECKBOX / ES_AUTOHSCROLL / TBM_SETPOS / PBM_SETPOS / BM_SETCHECK
// as literals: stable Win32 ABI constants, avoids feature-flag hunting.
const BS_AUTOCHECKBOX: u32 = 0x0000_0003;
const ES_AUTOHSCROLL: u32 = 0x0080;
const TBM_SETPOS: u32 = 0x0405;
const PBM_SETPOS: u32 = 0x0402;
const BM_SETCHECK: u32 = 0x00F1;

const VK_TAB: usize = 0x09;
const MAX_PENDING_CLICKS: usize = 64;

#[derive(Default)]
struct Clicks {
    buttons: FastMap<usize, NodeId>,
    pending: VecDeque<NodeId>,
}

// Win32 invokes the parent procedure on its owning UI thread. Keep click
// state outside the host so synchronous Win32 calls cannot alias &mut self.
thread_local! {
    static CLICKS: RefCell<FastMap<usize, Clicks>> = RefCell::default();
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}

fn register_class_once() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let class = wide(CLASS_NAME.trim_end_matches('\0'));
        let wc = WNDCLASSW {
            lpszClassName: PCWSTR(class.as_ptr()),
            lpfnWndProc: Some(def_wndproc),
            ..Default::default()
        };
        // NOTE: `class` buffer must outlive RegisterClassW — it does
        // (registration copies the name into the class atom table).
        RegisterClassW(&wc);
        let icc = windows::Win32::UI::Controls::INITCOMMONCONTROLSEX {
            dwSize: core::mem::size_of::<windows::Win32::UI::Controls::INITCOMMONCONTROLSEX>()
                as u32,
            dwICC: windows::Win32::UI::Controls::ICC_BAR_CLASSES,
        };
        let _ = windows::Win32::UI::Controls::InitCommonControlsEx(&icc);
    });
}

unsafe extern "system" fn def_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    // Menu/accelerator WM_COMMAND messages have no child HWND.
    if msg == WM_COMMAND && (wparam.0 >> 16) as u16 as u32 == BN_CLICKED && lparam.0 != 0 {
        let root = GetAncestor(hwnd, GA_ROOT).0 as usize;
        CLICKS.with(|clicks| {
            if let Some(clicks) = clicks.borrow_mut().get_mut(&root) {
                if let Some(&id) = clicks.buttons.get(&(lparam.0 as usize)) {
                    if clicks.pending.len() < MAX_PENDING_CLICKS {
                        clicks.pending.push_back(id);
                    }
                }
            }
        });
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn kind_class(kind: Kind) -> (&'static str, u32) {
    match kind {
        Kind::Container | Kind::Custom => (CLASS_NAME.trim_end_matches('\0'), 0),
        Kind::Label | Kind::Image => ("STATIC", 0),
        Kind::Button => ("BUTTON", 0),
        Kind::Checkbox => ("BUTTON", BS_AUTOCHECKBOX),
        Kind::TextInput => ("EDIT", ES_AUTOHSCROLL),
        Kind::Slider => ("msctls_trackbar32", 0),
        Kind::Progress => ("msctls_progress32", 0),
    }
}

fn is_text_kind(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Label | Kind::Button | Kind::Checkbox | Kind::TextInput
    )
}

/// Live Win32 widget tree owned by one top-level window.
pub struct Win32Host {
    root: HWND,
    map: FastMap<NodeId, HWND>,
    origins: FastMap<NodeId, (f32, f32)>,
}

impl Win32Host {
    pub fn new(title: &str, width: u32, height: u32) -> Result<Self, String> {
        register_class_once();
        let class = wide("IRUIProjectorWindow");
        let name = wide(title);
        let root = unsafe {
            CreateWindowExW(
                Default::default(),
                PCWSTR(class.as_ptr()),
                PCWSTR(name.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                100,
                100,
                width as i32,
                height as i32,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|e| format!("create root window: {e}"))?;
        unsafe {
            let _ = ShowWindow(root, windows::Win32::UI::WindowsAndMessaging::SW_SHOW);
        }
        CLICKS.with(|clicks| {
            clicks
                .borrow_mut()
                .insert(root.0 as usize, Clicks::default())
        });
        Ok(Self {
            root,
            map: FastMap::default(),
            origins: FastMap::default(),
        })
    }

    pub fn hwnd_of(&self, id: NodeId) -> Option<HWND> {
        self.map.get(&id).copied()
    }

    /// Offer queued messages to the host before TranslateMessage/DispatchMessage.
    /// If this returns true, do not translate or dispatch that message again.
    /// Tab order follows native child creation order.
    pub fn handle_tab(&self, message: &MSG) -> bool {
        if message.message != WM_KEYDOWN || message.wParam.0 != VK_TAB {
            return false;
        }
        // Only a Tab key message targeting this live root or its children
        // reaches dialog processing; unrelated windows keep their own loop.
        unsafe {
            (message.hwnd == self.root || IsChild(self.root, message.hwnd).as_bool())
                && IsDialogMessageW(self.root, message).as_bool()
        }
    }

    /// Take the oldest pending Win32 button-class activation (push button or
    /// checkbox) after dispatching messages. Feed the ID into `access_click`.
    /// The queue keeps the first 64 pending clicks when full.
    pub fn next_button_click(&mut self) -> Option<NodeId> {
        CLICKS.with(|clicks| {
            clicks
                .borrow_mut()
                .get_mut(&(self.root.0 as usize))?
                .pending
                .pop_front()
        })
    }

    fn relative_rect(&self, node: &NodeSnapshot) -> Rect {
        let (x, y) = node
            .parent
            .and_then(|id| self.origins.get(&id))
            .copied()
            .unwrap_or_default();
        Rect::new(node.rect.x - x, node.rect.y - y, node.rect.w, node.rect.h)
    }

    fn apply_state(&self, hwnd: HWND, node: &NodeSnapshot) {
        let r = self.relative_rect(node);
        unsafe {
            let _ = MoveWindow(
                hwnd,
                r.x as i32,
                r.y as i32,
                r.w.max(0.0) as i32,
                r.h.max(0.0) as i32,
                true,
            );
            if is_text_kind(node.kind) {
                let text = wide(&node.text);
                let _ = SetWindowTextW(hwnd, PCWSTR(text.as_ptr()));
            }
            match node.kind {
                Kind::Checkbox => {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                        hwnd,
                        BM_SETCHECK,
                        Some(windows::Win32::Foundation::WPARAM(if node.checked {
                            1
                        } else {
                            0
                        })),
                        Some(windows::Win32::Foundation::LPARAM(0)),
                    );
                }
                Kind::Slider | Kind::Progress => {
                    let pos = (node.value.clamp(0.0, 1.0) * 100.0) as usize;
                    let (message, wparam, lparam) = if node.kind == Kind::Slider {
                        (TBM_SETPOS, 1, pos as isize)
                    } else {
                        (PBM_SETPOS, pos, 0)
                    };
                    let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                        hwnd,
                        message,
                        Some(windows::Win32::Foundation::WPARAM(wparam)),
                        Some(windows::Win32::Foundation::LPARAM(lparam)),
                    );
                }
                _ => {}
            }
        }
    }
}

impl NativeHost for Win32Host {
    fn upsert(&mut self, node: &NodeSnapshot) {
        if let Some(hwnd) = self.map.get(&node.id).copied() {
            self.origins.insert(node.id, (node.rect.x, node.rect.y));
            self.apply_state(hwnd, node);
            return;
        }
        let parent = node
            .parent
            .and_then(|p| self.map.get(&p).copied())
            .unwrap_or(self.root);
        let (class_name, extra_style) = kind_class(node.kind);
        let class = wide(class_name);
        let text = wide(&node.text);
        let mut style = WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | extra_style);
        if matches!(
            node.kind,
            Kind::Button | Kind::Checkbox | Kind::TextInput | Kind::Slider
        ) {
            style |= WS_TABSTOP;
        }
        let ex_style = if matches!(node.kind, Kind::Container | Kind::Custom) {
            WS_EX_CONTROLPARENT
        } else {
            Default::default()
        };
        let r = self.relative_rect(node);
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR(class.as_ptr()),
                PCWSTR(text.as_ptr()),
                style,
                r.x as i32,
                r.y as i32,
                r.w.max(0.0) as i32,
                r.h.max(0.0) as i32,
                Some(parent),
                None,
                None,
                None,
            )
        };
        match hwnd {
            Ok(h) => {
                self.map.insert(node.id, h);
                if matches!(node.kind, Kind::Button | Kind::Checkbox) {
                    CLICKS.with(|clicks| {
                        if let Some(clicks) = clicks.borrow_mut().get_mut(&(self.root.0 as usize)) {
                            clicks.buttons.insert(h.0 as usize, node.id);
                        }
                    });
                }
                self.origins.insert(node.id, (node.rect.x, node.rect.y));
                self.apply_state(h, node);
            }
            Err(e) => eprintln!("irui-backend-os: create {:?} failed: {e}", node.kind),
        }
    }

    fn remove(&mut self, id: NodeId) {
        self.origins.remove(&id);
        if let Some(hwnd) = self.map.remove(&id) {
            CLICKS.with(|clicks| {
                if let Some(clicks) = clicks.borrow_mut().get_mut(&(self.root.0 as usize)) {
                    clicks.buttons.remove(&(hwnd.0 as usize));
                    clicks.pending.retain(|&pending| pending != id);
                }
            });
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for Win32Host {
    fn drop(&mut self) {
        CLICKS.with(|clicks| clicks.borrow_mut().remove(&(self.root.0 as usize)));
        unsafe {
            let _ = DestroyWindow(self.root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use irui_core::core::Style;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;

    fn snap(id: u64, parent: Option<u64>, kind: Kind, text: &str, rect: Rect) -> NodeSnapshot {
        NodeSnapshot {
            id,
            parent,
            sibling_index: 0,
            kind,
            text: text.to_owned(),
            rect,
            style: Style::default(),
            value: 0.0,
            checked: false,
        }
    }

    fn window_text(hwnd: HWND) -> String {
        let mut buf = vec![0u16; 128];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
        if n <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..n as usize])
    }

    #[test]
    fn native_checkbox_updates_frontend_once_per_click() {
        use crate::Projector;
        use irui_core::core::Size;
        use irui_frontends::ui::{FrameInput, Program, TestHarness, Ui};
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, BM_CLICK, BM_GETCHECK};

        struct Form;
        impl Program for Form {
            type Model = bool;
            type Msg = ();
            fn update(_: &mut bool, _: ()) {}
            fn view(checked: &mut bool, ui: &mut Ui<'_, ()>) {
                ui.checkbox("Remember", checked);
            }
        }

        let mut app = TestHarness::<Form>::new(false, Size::new(320.0, 200.0));
        let tree = app.app.arena_snapshot();
        let id = tree
            .iter()
            .find(|node| node.kind == Kind::Checkbox)
            .unwrap()
            .id;
        let mut projector = Projector::new(
            Win32Host::new("checkbox test", 320, 200).unwrap(),
            (320.0, 200.0),
        );
        projector.apply_snapshot(&tree);
        let hwnd = projector.host().hwnd_of(id).unwrap();
        let native_checked = || unsafe { SendMessageW(hwnd, BM_GETCHECK, None, None).0 != 0 };
        assert!(!native_checked());

        for checked in [true, false] {
            unsafe { SendMessageW(hwnd, BM_CLICK, None, None) };
            assert_eq!(native_checked(), checked);
            assert_ne!(app.app.model, checked);
            let activation = projector.host().next_button_click();
            assert_eq!(activation, Some(id));
            app.frame(&FrameInput {
                access_click: activation,
                ..FrameInput::default()
            });
            projector.apply_snapshot(&app.app.arena_snapshot());
            assert_eq!(app.app.model, checked);
            assert_eq!(native_checked(), checked);
            assert_eq!(projector.host().next_button_click(), None);
            app.frame(&FrameInput::default());
            assert_eq!(app.app.model, checked);
        }
    }

    #[test]
    fn nested_progress_uses_relative_coordinates_and_requested_value() {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SendMessageW};

        const PBM_GETPOS: u32 = 0x0408;
        let mut host = Win32Host::new("progress test", 320, 200).unwrap();
        host.upsert(&snap(
            1,
            None,
            Kind::Container,
            "",
            Rect::new(16.0, 16.0, 200.0, 100.0),
        ));
        let mut progress = snap(
            2,
            Some(1),
            Kind::Progress,
            "",
            Rect::new(24.0, 24.0, 100.0, 20.0),
        );
        for (x, value, expected) in [(24.0, 0.75, 75), (28.0, 0.5, 50)] {
            progress.rect.x = x;
            progress.value = value;
            host.upsert(&progress);
            let mut parent_rect = RECT::default();
            let mut control_rect = RECT::default();
            let control = host.hwnd_of(2).unwrap();
            unsafe {
                GetWindowRect(host.hwnd_of(1).unwrap(), &mut parent_rect).unwrap();
                GetWindowRect(control, &mut control_rect).unwrap();
                assert_eq!(SendMessageW(control, PBM_GETPOS, None, None).0, expected);
            }
            assert_eq!(control_rect.left - parent_rect.left, x as i32 - 16);
            assert_eq!(control_rect.top - parent_rect.top, 8);
        }
    }

    #[test]
    fn tab_traverses_nested_controls_and_skips_disabled_windows() {
        use windows::Win32::{
            Foundation::WPARAM,
            UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus},
        };

        let mut host = Win32Host::new("Tab test", 320, 200).unwrap();
        let rect = Rect::new(8.0, 8.0, 100.0, 20.0);
        host.upsert(&snap(1, None, Kind::Button, "First", rect));
        host.upsert(&snap(
            2,
            None,
            Kind::Container,
            "",
            Rect::new(8.0, 40.0, 240.0, 100.0),
        ));
        host.upsert(&snap(3, Some(2), Kind::Label, "Label", rect));
        host.upsert(&snap(4, Some(2), Kind::Button, "Disabled", rect));
        host.upsert(&snap(5, Some(2), Kind::TextInput, "Nested", rect));
        let first = host.hwnd_of(1).unwrap();
        let nested = host.hwnd_of(5).unwrap();
        // Disable the actual HWND; the current snapshot has no disabled field.
        unsafe {
            let _ = EnableWindow(host.hwnd_of(4).unwrap(), false);
            let _ = SetFocus(Some(first));
            assert_eq!(GetFocus(), first);
        }
        let mut tab = MSG {
            hwnd: first,
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_TAB),
            ..Default::default()
        };
        assert!(host.handle_tab(&tab));
        assert_eq!(unsafe { GetFocus() }, nested);
        tab.hwnd = nested;
        assert!(host.handle_tab(&tab));
        assert_eq!(unsafe { GetFocus() }, first);
        tab.wParam = WPARAM(0x20); // Space remains on normal dispatch.
        assert!(!host.handle_tab(&tab));
        tab.wParam = WPARAM(VK_TAB);
        tab.hwnd = HWND::default();
        assert!(!host.handle_tab(&tab));
    }

    #[test]
    fn nested_native_button_queues_a_click_for_its_own_host() {
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, BM_CLICK};

        let mut host = Win32Host::new("button test", 320, 200).unwrap();
        let mut other = Win32Host::new("other window", 320, 200).unwrap();
        let rect = Rect::new(8.0, 8.0, 100.0, 20.0);
        host.upsert(&snap(
            1,
            None,
            Kind::Container,
            "",
            Rect::new(0.0, 0.0, 200.0, 100.0),
        ));
        host.upsert(&snap(2, Some(1), Kind::Button, "Click", rect));
        let button = host.hwnd_of(2).unwrap();

        for _ in 0..MAX_PENDING_CLICKS + 3 {
            // BM_CLICK exercises the control's native WM_COMMAND notification.
            unsafe { SendMessageW(button, BM_CLICK, None, None) };
        }
        assert_eq!(other.next_button_click(), None);
        for _ in 0..MAX_PENDING_CLICKS {
            assert_eq!(host.next_button_click(), Some(2));
        }
        assert_eq!(host.next_button_click(), None);

        unsafe { SendMessageW(button, BM_CLICK, None, None) };
        host.remove(2);
        assert_eq!(host.next_button_click(), None);
    }

    #[test]
    fn win32_host_creates_updates_and_removes() {
        let mut host = Win32Host::new("irui projector test", 320, 200).expect("root window");
        let root = snap(
            1,
            None,
            Kind::Container,
            "",
            Rect::new(0.0, 0.0, 300.0, 150.0),
        );
        let label = snap(
            2,
            Some(1),
            Kind::Label,
            "hello",
            Rect::new(8.0, 8.0, 100.0, 20.0),
        );
        host.upsert(&root);
        host.upsert(&label);
        let h1 = host.hwnd_of(2).expect("label hwnd");
        assert_eq!(window_text(h1), "hello");

        // Update reuses the same HWND (changed properties only path).
        let label2 = snap(
            2,
            Some(1),
            Kind::Label,
            "bye",
            Rect::new(8.0, 8.0, 120.0, 20.0),
        );
        host.upsert(&label2);
        assert_eq!(host.hwnd_of(2), Some(h1));
        assert_eq!(window_text(h1), "bye");

        host.remove(2);
        assert_eq!(host.hwnd_of(2), None);
    }
}
