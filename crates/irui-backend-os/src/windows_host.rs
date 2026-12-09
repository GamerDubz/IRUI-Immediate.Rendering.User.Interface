//! Win32 native host (feature `windows`, Windows targets only):
//! maps arena snapshots onto live HWND controls — changed
//! properties only (the projector diffs; this host just applies).
//! Offer Tab messages to [`Win32Host::handle_tab`] before normal dispatch.
//! After dispatch, hosts can drain button and checkbox activations for
//! `FrameInput::access_click`, send text edits, slider values, and menu
//! commands to their app model, and mirror [`Win32Host::focused_node`]
//! into app focus.

use crate::{relative_rect, validate_menu, ControlEvents, NativeHost};
use irui_core::core::{FastMap, NodeId};
use irui_core::tree::{Kind, NodeSnapshot};
use std::cell::RefCell;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, SetLastError, HWND, LPARAM, WIN32_ERROR, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateMenu, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, GetAncestor, GetMenu, GetWindowTextLengthW, GetWindowTextW, IsChild,
    IsDialogMessageW, MoveWindow, RegisterClassW, SendMessageW, SetMenu, SetWindowTextW,
    ShowWindow, BN_CLICKED, EN_CHANGE, GA_ROOT, HMENU, MF_POPUP, MF_STRING, MSG, SW_SHOW,
    WINDOW_STYLE, WM_COMMAND, WM_KEYDOWN, WNDCLASSW, WS_CHILD, WS_EX_CONTROLPARENT,
    WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};

const CLASS_NAME: &str = "IRUIProjectorWindow";
const BS_AUTOCHECKBOX: u32 = 0x0000_0003;
const ES_AUTOHSCROLL: u32 = 0x0080;
const TBM_GETPOS: u32 = 0x0400;
const TBM_SETRANGE: u32 = 0x0401;
const TBM_SETPOS: u32 = 0x0405;
const PBM_SETPOS: u32 = 0x0402;
const BM_SETCHECK: u32 = 0x00F1;
const WM_HSCROLL: u32 = 0x0114;
const VK_TAB: usize = 0x09;

struct UnattachedMenu(HMENU);
impl Drop for UnattachedMenu {
    fn drop(&mut self) {
        // SAFETY: owns an unattached HMENU created by CreateMenu/CreatePopupMenu.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

thread_local! {
    static INPUT: RefCell<FastMap<usize, ControlEvents>> = RefCell::default();
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}

unsafe fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    SendMessageW(h, msg, Some(WPARAM(w)), Some(LPARAM(l))).0
}

fn read_edit(hwnd: HWND) -> Option<String> {
    // SAFETY: `hwnd` is a live window handle; `buf` is sized to `len + 1` UTF-16 units.
    unsafe {
        SetLastError(WIN32_ERROR(0));
        let len = GetWindowTextLengthW(hwnd);
        if len == 0 && GetLastError() != WIN32_ERROR(0) {
            return None;
        }
        let mut buf = vec![0; len as usize + 1];
        SetLastError(WIN32_ERROR(0));
        let read = GetWindowTextW(hwnd, &mut buf);
        if read == 0 && GetLastError() != WIN32_ERROR(0) {
            return None;
        }
        String::from_utf16(&buf[..read as usize]).ok()
    }
}

fn register_class_once() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: runs once; `class` is NUL-terminated and outlives RegisterClassW.
    ONCE.call_once(|| unsafe {
        let class = wide(CLASS_NAME);
        RegisterClassW(&WNDCLASSW {
            lpszClassName: PCWSTR(class.as_ptr()),
            lpfnWndProc: Some(def_wndproc),
            ..Default::default()
        });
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
    wparam: WPARAM,
    lparam: LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    let code = (wparam.0 >> 16) as u16 as u32;
    let route = |root: usize, f: &dyn Fn(&mut ControlEvents)| {
        INPUT.with(|m| {
            if let Some(i) = m.borrow_mut().get_mut(&root) {
                f(i);
            }
        });
    };
    if msg == WM_COMMAND && code == 0 && lparam.0 == 0 {
        route(hwnd.0 as usize, &|i| i.push_menu_id(wparam.0 as u16));
    } else if msg == WM_COMMAND && matches!(code, BN_CLICKED | EN_CHANGE) && lparam.0 != 0 {
        let child = lparam.0 as usize;
        route(GetAncestor(hwnd, GA_ROOT).0 as usize, &|i| {
            if code == BN_CLICKED {
                i.click(child)
            } else {
                i.text_edited(child)
            }
        });
    } else if msg == WM_HSCROLL && lparam.0 != 0 {
        route(GetAncestor(hwnd, GA_ROOT).0 as usize, &|i| {
            i.slider_moved(lparam.0 as usize)
        });
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn kind_class(kind: Kind) -> (&'static str, u32) {
    match kind {
        Kind::Container | Kind::Custom => (CLASS_NAME, 0),
        Kind::Label | Kind::Image => ("STATIC", 0),
        Kind::Button => ("BUTTON", 0),
        Kind::Checkbox => ("BUTTON", BS_AUTOCHECKBOX),
        Kind::TextInput => ("EDIT", ES_AUTOHSCROLL),
        Kind::Slider => ("msctls_trackbar32", 0),
        Kind::Progress => ("msctls_progress32", 0),
    }
}

/// Live Win32 widget tree owned by one top-level window.
pub struct Win32Host {
    root: HWND,
    map: FastMap<NodeId, HWND>,
    origins: FastMap<NodeId, (f32, f32)>,
}

impl Win32Host {
    /// Creates and shows a top-level window of `width` × `height` to host native controls.
    pub fn new(title: &str, width: u32, height: u32) -> Result<Self, String> {
        register_class_once();
        let (class, name) = (wide(CLASS_NAME), wide(title));
        // SAFETY: NUL-terminated UTF-16 buffers outlive CreateWindowExW; class registered above.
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
        // SAFETY: `root` was just created and is owned by this host.
        unsafe {
            let _ = ShowWindow(root, SW_SHOW);
        }
        INPUT.with(|m| {
            m.borrow_mut()
                .insert(root.0 as usize, ControlEvents::default())
        });
        Ok(Self {
            root,
            map: FastMap::default(),
            origins: FastMap::default(),
        })
    }

    /// The native control projected for `id`, if any.
    pub fn hwnd_of(&self, id: NodeId) -> Option<HWND> {
        self.map.get(&id).copied()
    }
    /// Take the oldest pending Win32 button-class activation (push button or
    /// checkbox) after dispatching messages. Feed the ID into `access_click`.
    /// The queue keeps the first 64 pending clicks when full.
    pub fn next_button_click(&mut self) -> Option<NodeId> {
        self.with_input(|i| i.next_click())
    }
    /// Take the oldest menu command after message dispatch. Only this host's
    /// registered native menu IDs are returned. The queue keeps the first 64
    /// pending commands when full; accelerators and child controls are separate.
    pub fn next_menu_command(&mut self) -> Option<u16> {
        self.with_input(|i| i.next_menu())
    }

    /// Report this host's focused projected control on the owning UI thread.
    /// Call after a native focus change and pass the result to the app's
    /// `set_focus_by_id`. No focus, foreign windows, and unmapped HWNDs return `None`.
    pub fn focused_node(&self) -> Option<NodeId> {
        // SAFETY: GetFocus queries the calling thread's focused window.
        let h = unsafe { GetFocus() };
        if h.is_invalid()
            // SAFETY: The host owns root and h is the window handle returned by GetFocus.
            || !unsafe { IsChild(self.root, h) }.as_bool()
        {
            return None;
        }
        self.map.iter().find_map(|(&id, &w)| (w == h).then_some(id))
    }

    /// Offer queued messages to the host before TranslateMessage/DispatchMessage.
    /// If this returns true, do not translate or dispatch that message again.
    /// Tab order follows native child creation order.
    pub fn handle_tab(&self, message: &MSG) -> bool {
        if message.message != WM_KEYDOWN || message.wParam.0 != VK_TAB {
            return false;
        }
        // SAFETY: `message` is valid and `self.root` stays alive for the host's lifetime.
        unsafe {
            (message.hwnd == self.root || IsChild(self.root, message.hwnd).as_bool())
                && IsDialogMessageW(self.root, message).as_bool()
        }
    }

    /// Install one native menu group. The labels must be nonempty and NUL-free,
    /// and the 1–64 command IDs must be distinct and nonzero. Call before laying
    /// out controls: the menu changes the client area. Replacement is not supported.
    pub fn install_menu(&mut self, title: &str, commands: &[(u16, &str)]) -> Result<(), String> {
        if self.with_input(|i| Some(!i.menu_installed)) != Some(true)
            // SAFETY: The host owns root and GetMenu only reads its menu handle.
            || !unsafe { GetMenu(self.root) }.is_invalid()
        {
            return Err("a menu is already installed or the host is unavailable".into());
        }
        validate_menu(title, commands)?;
        // SAFETY: UnattachedMenu owns handles until Win32 takes ownership via AppendMenuW/SetMenu.
        let bar = UnattachedMenu(unsafe { CreateMenu() }.map_err(|e| e.to_string())?);
        // SAFETY: CreatePopupMenu takes no arguments and the guard owns the new handle.
        let popup = UnattachedMenu(unsafe { CreatePopupMenu() }.map_err(|e| e.to_string())?);
        for &(id, label) in commands {
            let w = wide(label);
            // SAFETY: The guard owns popup and w is NUL-terminated for the duration of the call.
            unsafe { AppendMenuW(popup.0, MF_STRING, usize::from(id), PCWSTR(w.as_ptr())) }
                .map_err(|e| e.to_string())?;
        }
        let wt = wide(title);
        // SAFETY: Both menus are live and wt is NUL-terminated. On success, bar owns popup.
        unsafe { AppendMenuW(bar.0, MF_POPUP, popup.0 .0 as usize, PCWSTR(wt.as_ptr())) }
            .map_err(|e| e.to_string())?;
        core::mem::forget(popup);
        // SAFETY: root is owned by the host and bar is live. On success, root owns bar.
        unsafe { SetMenu(self.root, Some(bar.0)) }.map_err(|e| e.to_string())?;
        core::mem::forget(bar);
        self.with_input(|i| {
            i.menu_installed = true;
            i.menu_ids = commands.iter().map(|&(id, _)| id).collect();
            Some(())
        });
        Ok(())
    }

    /// Bind an EDIT control to its raw app value, not its snapshot display
    /// text (which may contain a placeholder or preview). Call after the first
    /// snapshot and again when the app changes the value. Echoing the current
    /// value leaves the native caret and selection alone; a different value
    /// replaces the contents and any pending edit for this control.
    pub fn set_text_input_value(&mut self, id: NodeId, value: &str) -> Result<(), String> {
        let hwnd = self.hwnd_of(id).ok_or("unknown node")?;
        if value.contains('\0') {
            return Err("native EDIT values cannot contain NUL".into());
        }
        let key = hwnd.0 as usize;
        let same = read_edit(hwnd).as_deref() == Some(value);
        let was_bound = self
            .with_input(|i| {
                let was = core::mem::replace(&mut i.edits.get_mut(&key)?.bound, same);
                if same {
                    i.bind_edit(key, id);
                }
                Some(was)
            })
            .ok_or("node is not a text input")?;
        if same {
            return Ok(());
        }
        let text = wide(value);
        // SAFETY: `hwnd` is a projected child of this host and `text` is NUL-terminated.
        let res = unsafe { SetWindowTextW(hwnd, PCWSTR(text.as_ptr())) };
        self.with_input(|i| {
            if res.is_ok() {
                i.bind_edit(key, id);
            } else if let Some(e) = i.edits.get_mut(&key) {
                e.bound = was_bound;
            }
            Some(())
        });
        res.map_err(|e| e.to_string())
    }

    /// Drain the latest native value for one changed bound EDIT control.
    /// Forward the value to the app model by node ID before syncing it back.
    /// Changes coalesce per control until drained after Win32 dispatch.
    /// Drain after each message if ordering relative to button clicks matters.
    /// Win32 owns the caret and selection; this is not an IME event stream.
    pub fn next_text_edit(&mut self) -> Option<(NodeId, String)> {
        loop {
            let id = self.with_input(|i| i.next_edit())?;
            if let Some(t) = self.hwnd_of(id).and_then(read_edit) {
                return Some((id, t));
            }
        }
    }

    /// Drain the latest native value (0..1) for one changed trackbar.
    /// Forward the value to the app model by node ID before syncing it back.
    /// Changes coalesce per control until drained after Win32 dispatch,
    /// like [`Win32Host::next_text_edit`].
    pub fn next_slider_value(&mut self) -> Option<(NodeId, f64)> {
        let id = self.with_input(|i| i.next_slider())?;
        let hwnd = self.hwnd_of(id)?;
        // SAFETY: `hwnd` is owned by this host; TBM_GETPOS takes no pointers.
        Some((
            id,
            unsafe { send(hwnd, TBM_GETPOS, 0, 0) }.clamp(0, 100) as f64 / 100.0,
        ))
    }

    fn with_input<T>(&self, f: impl FnOnce(&mut ControlEvents) -> Option<T>) -> Option<T> {
        INPUT.with(|m| f(m.borrow_mut().get_mut(&(self.root.0 as usize))?))
    }

    fn apply_state(&self, hwnd: HWND, node: &NodeSnapshot) {
        let r = relative_rect(&self.origins, node);
        let bound = node.kind == Kind::TextInput
            && self.with_input(|i| Some(i.is_bound_edit(hwnd.0 as usize))) == Some(true);
        // SAFETY: `hwnd` is a projected child; UTF-16 buffers outlive calls; messages pass integers.
        unsafe {
            let _ = MoveWindow(
                hwnd,
                r.x as i32,
                r.y as i32,
                r.w.max(0.0) as i32,
                r.h.max(0.0) as i32,
                true,
            );
            if matches!(
                node.kind,
                Kind::Label | Kind::Button | Kind::Checkbox | Kind::TextInput
            ) && !bound
            {
                let text = wide(&node.text);
                let _ = SetWindowTextW(hwnd, PCWSTR(text.as_ptr()));
            }
            match node.kind {
                Kind::Checkbox => {
                    send(hwnd, BM_SETCHECK, node.checked as usize, 0);
                }
                Kind::Slider => {
                    send(hwnd, TBM_SETRANGE, 1, (100 << 16) as isize);
                    send(
                        hwnd,
                        TBM_SETPOS,
                        1,
                        (node.value.clamp(0.0, 1.0) * 100.0) as isize,
                    );
                }
                Kind::Progress => {
                    send(
                        hwnd,
                        PBM_SETPOS,
                        (node.value.clamp(0.0, 1.0) * 100.0) as usize,
                        0,
                    );
                }
                _ => {}
            }
        }
    }
}

impl NativeHost for Win32Host {
    fn upsert(&mut self, node: &NodeSnapshot) {
        self.origins.insert(node.id, (node.rect.x, node.rect.y));
        if let Some(hwnd) = self.map.get(&node.id).copied() {
            self.apply_state(hwnd, node);
            return;
        }
        let parent = node
            .parent
            .and_then(|p| self.map.get(&p).copied())
            .unwrap_or(self.root);
        let (class_name, extra) = kind_class(node.kind);
        let (class, text) = (wide(class_name), wide(&node.text));
        let mut style = WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | extra);
        if matches!(
            node.kind,
            Kind::Button | Kind::Checkbox | Kind::TextInput | Kind::Slider
        ) {
            style |= WS_TABSTOP;
        }
        let ex = if matches!(node.kind, Kind::Container | Kind::Custom) {
            WS_EX_CONTROLPARENT
        } else {
            Default::default()
        };
        let r = relative_rect(&self.origins, node);
        // SAFETY: NUL-terminated UTF-16 buffers outlive CreateWindowExW; `parent` is live.
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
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
                self.with_input(|i| {
                    i.register(h.0 as usize, node.kind, node.id);
                    Some(())
                });
                self.apply_state(h, node);
            }
            Err(e) => eprintln!("irui-backend-os: create {:?} failed: {e}", node.kind),
        }
    }

    fn remove(&mut self, id: NodeId) {
        self.origins.remove(&id);
        if let Some(hwnd) = self.map.remove(&id) {
            self.with_input(|i| {
                i.remove(hwnd.0 as usize, id);
                Some(())
            });
            // SAFETY: `hwnd` was removed from host map and queues before destruction.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for Win32Host {
    fn drop(&mut self) {
        INPUT.with(|m| m.borrow_mut().remove(&(self.root.0 as usize)));
        // SAFETY: host owns `root` and removed its input state above.
        unsafe {
            let _ = DestroyWindow(self.root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{test_snap as s, Projector, MAX_PENDING};
    use irui_core::core::{Size, Style};
    use irui_frontends::effect::Command;
    use irui_frontends::ui::{FrameInput, Program, TestHarness, Ui};
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETSEL};
    use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuItemCount, GetMenuItemID, GetSubMenu, GetWindowRect, BM_CLICK, BM_GETCHECK, WM_CHAR,
    };

    #[test]
    fn native_checkbox_edit_and_slider_bridge() {
        struct BoolForm;
        impl Program for BoolForm {
            type Model = bool;
            type Msg = ();
            fn update(_: &mut bool, _: ()) -> Command<Self::Msg> {
                Command::none()
            }
            fn view(c: &mut bool, ui: &mut Ui<'_, ()>) {
                ui.checkbox("Remember", c);
            }
        }
        let mut app = TestHarness::<BoolForm>::new(false, Size::new(320.0, 200.0));
        let tree = app.app.arena_snapshot();
        let id = tree.iter().find(|n| n.kind == Kind::Checkbox).unwrap().id;
        let mut p = Projector::new(Win32Host::new("cb", 320, 200).unwrap(), (320.0, 200.0));
        p.apply_snapshot(&tree);
        let hwnd = p.host().hwnd_of(id).unwrap();
        let checked = || unsafe { send(hwnd, BM_GETCHECK, 0, 0) != 0 };
        assert!(!checked());
        for want in [true, false] {
            unsafe { send(hwnd, BM_CLICK, 0, 0) };
            let act = p.host().next_button_click();
            assert_eq!(act, Some(id));
            app.frame(&FrameInput {
                access_click: act,
                ..Default::default()
            });
            p.apply_snapshot(&app.app.arena_snapshot());
            assert_eq!(
                (app.app.model, checked(), p.host().next_button_click()),
                (want, want, None)
            );
        }

        struct StrForm;
        impl Program for StrForm {
            type Model = String;
            type Msg = String;
            fn update(m: &mut String, v: String) -> Command<Self::Msg> {
                *m = v;
                Command::none()
            }
            fn view(m: &mut String, ui: &mut Ui<'_, String>) {
                ui.text_input(m, "Placeholder", Style::default());
            }
        }
        let mut eapp = TestHarness::<StrForm>::new(String::new(), Size::new(320.0, 200.0));
        let etree = eapp.app.arena_snapshot();
        let mut field = etree
            .iter()
            .find(|n| n.kind == Kind::TextInput)
            .unwrap()
            .clone();
        let eid = field.id;
        let mut ep = Projector::new(Win32Host::new("ed", 320, 200).unwrap(), (320.0, 200.0));
        ep.apply_snapshot(&etree);
        let ehwnd = ep.host().hwnd_of(eid).unwrap();
        assert_eq!(read_edit(ehwnd).unwrap_or_default(), "Placeholder");
        ep.host().set_text_input_value(eid, "AB").unwrap();
        assert!(ep.host().set_text_input_value(eid, "a\0b").is_err());
        let sel = || unsafe { send(ehwnd, EM_GETSEL, 0, 0) };
        unsafe {
            let _ = SetFocus(Some(ehwnd));
            send(ehwnd, EM_SETSEL, 1, 2);
        }
        assert_eq!((sel(), ep.host().focused_node()), (0x0002_0001, Some(eid)));
        field.rect.w += 8.0;
        let upd: Vec<_> = etree
            .into_iter()
            .map(|n| if n.id == eid { field.clone() } else { n })
            .collect();
        ep.apply_snapshot(&upd);
        ep.host().set_text_input_value(eid, "AB").unwrap();
        assert_eq!(
            (
                read_edit(ehwnd).unwrap_or_default(),
                sel(),
                ep.host().next_text_edit()
            ),
            ("AB".into(), 0x0002_0001, None)
        );
        let u16s = wide("é🙂");
        unsafe {
            send(ehwnd, EM_REPLACESEL, 1, u16s.as_ptr() as isize);
            send(ehwnd, WM_CHAR, b'!' as usize, 1);
        }
        let (cid, val) = ep.host().next_text_edit().unwrap();
        assert_eq!(
            (cid, val.as_str(), ep.host().next_text_edit()),
            (eid, "Aé🙂!", None)
        );
        eapp.app.dispatch(val);
        eapp.frame(&FrameInput::default());
        ep.apply_snapshot(&eapp.app.arena_snapshot());
        ep.host()
            .set_text_input_value(eid, &eapp.app.model)
            .unwrap();
        assert_eq!((sel(), ep.host().next_text_edit()), (0x0005_0005, None));
        unsafe { send(ehwnd, WM_CHAR, b'?' as usize, 1) };
        ep.apply_snapshot(&[]);
        assert_eq!(ep.host().next_text_edit(), None);

        struct Vol;
        impl Program for Vol {
            type Model = f64;
            type Msg = f64;
            fn update(m: &mut f64, v: f64) -> Command<Self::Msg> {
                *m = v;
                Command::none()
            }
            fn view(m: &mut f64, ui: &mut Ui<'_, f64>) {
                let (ch, v) = ui.slider(*m, Style::default().width(200.0).height(20.0));
                if ch {
                    *m = v;
                }
            }
        }
        let mut sapp = TestHarness::<Vol>::new(0.25, Size::new(320.0, 200.0));
        let stree = sapp.app.arena_snapshot();
        let sid = stree.iter().find(|n| n.kind == Kind::Slider).unwrap().id;
        let mut sp = Projector::new(Win32Host::new("sl", 320, 200).unwrap(), (320.0, 200.0));
        sp.apply_snapshot(&stree);
        let shwnd = sp.host().hwnd_of(sid).unwrap();
        assert_eq!(unsafe { send(shwnd, TBM_GETPOS, 0, 0) }, 25);
        unsafe {
            send(shwnd, TBM_SETPOS, 1, 80);
            send(sp.host().root, WM_HSCROLL, 5, shwnd.0 as isize);
        }
        let (scid, sval) = sp.host().next_slider_value().unwrap();
        assert_eq!(
            (scid, sval, sp.host().next_slider_value()),
            (sid, 0.8, None)
        );
        sapp.app.dispatch(sval);
        sapp.frame(&FrameInput::default());
        sp.apply_snapshot(&sapp.app.arena_snapshot());
        assert_eq!(
            (
                unsafe { send(shwnd, TBM_GETPOS, 0, 0) },
                sp.host().next_slider_value()
            ),
            (80, None)
        );
    }

    #[test]
    fn menu_tab_progress_and_scaling() {
        let mut host = Win32Host::new("menu", 320, 200).unwrap();
        let mut other = Win32Host::new("other", 320, 200).unwrap();
        assert!(host.install_menu("F", &[(7, "A"), (7, "B")]).is_err());
        host.install_menu("&File", &[(7, "Open"), (9, "Exit")])
            .unwrap();
        other.install_menu("&O", &[(42, "D")]).unwrap();
        assert!(host.install_menu("Dup", &[(1, "X")]).is_err());
        let bar = unsafe { GetMenu(host.root) };
        let sub = unsafe { GetSubMenu(bar, 0) };
        assert_eq!(
            unsafe {
                (
                    GetMenuItemCount(Some(bar)),
                    GetMenuItemCount(Some(sub)),
                    GetMenuItemID(sub, 0),
                    GetMenuItemID(sub, 1),
                )
            },
            (1, 2, 7, 9)
        );
        let cmd = |h, id: u16, code: u32| unsafe {
            send(h, WM_COMMAND, ((code as usize) << 16) | usize::from(id), 0)
        };
        cmd(host.root, 7, 1);
        cmd(host.root, 42, 0);
        cmd(other.root, 7, 0);
        assert_eq!(
            (host.next_menu_command(), other.next_menu_command()),
            (None, None)
        );
        cmd(host.root, 9, 0);
        for _ in 0..MAX_PENDING {
            cmd(host.root, 7, 0);
        }
        assert_eq!(host.next_menu_command(), Some(9));
        for _ in 1..MAX_PENDING {
            assert_eq!(host.next_menu_command(), Some(7));
        }
        assert_eq!(host.next_menu_command(), None);

        let r = [8.0, 8.0, 100.0, 20.0];
        host.upsert(&s(1, None, Kind::Button, "First", r));
        host.upsert(&s(2, None, Kind::Container, "", [8.0, 40.0, 240.0, 100.0]));
        host.upsert(&s(3, Some(2), Kind::Button, "Dis", r));
        host.upsert(&s(4, Some(2), Kind::TextInput, "Nested", r));
        let (b1, e4) = (host.hwnd_of(1).unwrap(), host.hwnd_of(4).unwrap());
        unsafe {
            let _ = EnableWindow(host.hwnd_of(3).unwrap(), false);
            let _ = SetFocus(Some(b1));
        }
        let mut tab = MSG {
            hwnd: b1,
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_TAB),
            ..Default::default()
        };
        assert!(host.handle_tab(&tab) && host.focused_node() == Some(4));
        tab.hwnd = e4;
        assert!(host.handle_tab(&tab) && host.focused_node() == Some(1));

        let mut p = Projector::new(Win32Host::new("scale", 360, 240).unwrap(), (360.0, 240.0));
        for (sc, exp) in [(1.0, [20, 16, 96, 24]), (1.5, [30, 24, 144, 36])] {
            let mut nodes = [
                s(
                    1,
                    None,
                    Kind::Container,
                    "",
                    [16.0 * sc, 12.0 * sc, 160.0 * sc, 80.0 * sc],
                ),
                s(
                    2,
                    Some(1),
                    Kind::Progress,
                    "",
                    [36.0 * sc, 28.0 * sc, 96.0 * sc, 24.0 * sc],
                ),
            ];
            nodes[1].value = 0.75;
            p.apply_snapshot(&nodes);
            let (mut pr, mut cr) = (RECT::default(), RECT::default());
            unsafe {
                GetWindowRect(p.host().hwnd_of(1).unwrap(), &mut pr).unwrap();
                GetWindowRect(p.host().hwnd_of(2).unwrap(), &mut cr).unwrap();
            }
            assert_eq!(
                [
                    cr.left - pr.left,
                    cr.top - pr.top,
                    cr.right - cr.left,
                    cr.bottom - cr.top
                ],
                exp
            );
        }
    }
}
