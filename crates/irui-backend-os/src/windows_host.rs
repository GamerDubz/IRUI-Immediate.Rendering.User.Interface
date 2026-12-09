//! Win32 native host (feature `windows`, Windows targets only):
//! maps arena snapshots onto live HWND controls — changed
//! properties only (the projector diffs; this host just applies).
//! Offer Tab messages to [`Win32Host::handle_tab`] before normal dispatch.
//! After dispatch, hosts can drain button and checkbox activations for
//! `FrameInput::access_click`, send text edits, slider values, and menu
//! commands to their app model, and mirror [`Win32Host::focused_node`]
//! into app focus.

use crate::NativeHost;
use irui_core::core::{FastMap, NodeId, Rect};
use irui_core::tree::{Kind, NodeSnapshot};
use std::{cell::RefCell, collections::VecDeque};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, SetLastError, HWND, WIN32_ERROR};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateMenu, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, GetAncestor, GetMenu, GetWindowTextLengthW, GetWindowTextW, IsChild,
    IsDialogMessageW, MoveWindow, RegisterClassW, SetMenu, SetWindowTextW, ShowWindow, BN_CLICKED,
    EN_CHANGE, GA_ROOT, HMENU, MF_POPUP, MF_STRING, MSG, WINDOW_STYLE, WM_COMMAND, WM_KEYDOWN,
    WNDCLASSW, WS_CHILD, WS_EX_CONTROLPARENT, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};

const CLASS_NAME: &str = "IRUIProjectorWindow\0";
// BS_AUTOCHECKBOX / ES_AUTOHSCROLL / TBM_* / PBM_SETPOS / BM_SETCHECK /
// WM_HSCROLL as literals: stable Win32 ABI constants, avoids feature-flag hunting.
const BS_AUTOCHECKBOX: u32 = 0x0000_0003;
const ES_AUTOHSCROLL: u32 = 0x0080;
const TBM_GETPOS: u32 = 0x0400;
const TBM_SETRANGE: u32 = 0x0401;
const TBM_SETPOS: u32 = 0x0405;
const PBM_SETPOS: u32 = 0x0402;
const BM_SETCHECK: u32 = 0x00F1;
const WM_HSCROLL: u32 = 0x0114;

const VK_TAB: usize = 0x09;
const MAX_PENDING_CLICKS: usize = 64;
const MAX_MENU_COMMANDS: usize = 64;

#[derive(Default)]
struct Input {
    buttons: FastMap<usize, NodeId>,
    pending: VecDeque<NodeId>,
    edits: FastMap<usize, Edit>,
    changed: VecDeque<HWND>,
    sliders: FastMap<usize, NodeId>,
    slider_changed: VecDeque<HWND>,
    menu: Option<Box<MenuCommands>>,
}

struct MenuCommands {
    ids: Vec<u16>,
    pending: VecDeque<u16>,
}

// An attached submenu belongs to its parent menu; an installed bar belongs
// to its window. This guard owns the handle until Win32 accepts ownership.
struct UnattachedMenu(HMENU);

impl Drop for UnattachedMenu {
    fn drop(&mut self) {
        // SAFETY: the guard owns a menu handle created by CreateMenu/CreatePopupMenu that Win32 has not
        // taken ownership of, so it is destroyed exactly once here.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

struct Edit {
    id: NodeId,
    bound: bool,
}

// Win32 invokes the parent procedure on its owning UI thread. Keep input
// state outside the host so synchronous Win32 calls cannot alias &mut self.
thread_local! {
    static INPUT: RefCell<FastMap<usize, Input>> = RefCell::default();
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}

fn read_edit(hwnd: HWND) -> Option<String> {
    // SAFETY: `hwnd` is a window handle; these calls only read its text into `buffer`, which is sized
    // to `len + 1` UTF-16 units and outlives GetWindowTextW.
    unsafe {
        SetLastError(WIN32_ERROR(0));
        let len = GetWindowTextLengthW(hwnd);
        if len == 0 && GetLastError() != WIN32_ERROR(0) {
            return None;
        }
        let mut buffer = vec![0; len as usize + 1];
        SetLastError(WIN32_ERROR(0));
        let read = GetWindowTextW(hwnd, &mut buffer);
        if read == 0 && GetLastError() != WIN32_ERROR(0) {
            return None;
        }
        // If Win32 notified between a UTF-16 surrogate pair and the
        // application drained immediately, don't publish a replacement char.
        String::from_utf16(&buffer[..read as usize]).ok()
    }
}

fn register_class_once() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: runs once per process. `class` is NUL-terminated and outlives RegisterClassW, which
    // copies the name; `wc` and `icc` are fully initialized locals.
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
    let code = (wparam.0 >> 16) as u16 as u32;
    if msg == WM_COMMAND && code == 0 && lparam.0 == 0 {
        // A menu command has no child HWND, and is sent to the root.
        // Accelerators instead carry a notification code of 1.
        let id = wparam.0 as u16;
        INPUT.with(|input| {
            if let Some(menu) = input
                .borrow_mut()
                .get_mut(&(hwnd.0 as usize))
                .and_then(|input| input.menu.as_mut())
            {
                if menu.pending.len() < MAX_MENU_COMMANDS && menu.ids.contains(&id) {
                    menu.pending.push_back(id);
                }
            }
        });
    } else if msg == WM_COMMAND && matches!(code, BN_CLICKED | EN_CHANGE) && lparam.0 != 0 {
        let root = GetAncestor(hwnd, GA_ROOT).0 as usize;
        let child = HWND(lparam.0 as _);
        INPUT.with(|input| {
            if let Some(input) = input.borrow_mut().get_mut(&root) {
                if code == BN_CLICKED {
                    if let Some(&id) = input.buttons.get(&(child.0 as usize)) {
                        if input.pending.len() < MAX_PENDING_CLICKS {
                            input.pending.push_back(id);
                        }
                    }
                } else if input
                    .edits
                    .get(&(child.0 as usize))
                    .is_some_and(|edit| edit.bound)
                    && !input.changed.contains(&child)
                {
                    // Keep one notification per live control; read the final
                    // text after dispatch, not during a synchronous callback.
                    input.changed.push_back(child);
                }
            }
        });
    } else if msg == WM_HSCROLL && lparam.0 != 0 {
        // Trackbar notifications carry the child HWND in lParam; programmatic
        // TBM_SETPOS sends none, so applying state never echoes back here.
        let root = GetAncestor(hwnd, GA_ROOT).0 as usize;
        let child = HWND(lparam.0 as _);
        INPUT.with(|input| {
            if let Some(input) = input.borrow_mut().get_mut(&root) {
                if input.sliders.contains_key(&(child.0 as usize))
                    && !input.slider_changed.contains(&child)
                {
                    input.slider_changed.push_back(child);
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
///
/// Snapshot rectangles use the owning window's Win32 coordinate space. In a
/// per-monitor-DPI-aware app, submit client-pixel rectangles at the current DPI;
/// this projector does not choose an awareness mode or handle DPI changes.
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
        // SAFETY: `class` and `name` are NUL-terminated UTF-16 buffers that outlive the call, and the
        // class was registered by register_class_once above.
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
        // SAFETY: `root` was just created successfully and is owned by this host.
        unsafe {
            let _ = ShowWindow(root, windows::Win32::UI::WindowsAndMessaging::SW_SHOW);
        }
        INPUT.with(|clicks| {
            clicks
                .borrow_mut()
                .insert(root.0 as usize, Input::default())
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

    /// Report this host's focused projected control on the owning UI thread.
    /// Call after a native focus change and pass the result to the app's
    /// `set_focus_by_id`. No focus, foreign windows, and unmapped HWNDs return `None`.
    pub fn focused_node(&self) -> Option<NodeId> {
        // SAFETY: GetFocus has no preconditions.
        let hwnd = unsafe { GetFocus() };
        // SAFETY: IsChild accepts any handle and reports false for foreign or destroyed windows.
        let is_ours = !hwnd.is_invalid() && unsafe { IsChild(self.root, hwnd) }.as_bool();
        if !is_ours {
            return None;
        }
        self.map
            .iter()
            .find_map(|(&id, &child)| (child == hwnd).then_some(id))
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
        // SAFETY: `message` is a valid MSG borrowed for the call, and `root` stays alive for the host's
        // lifetime.
        unsafe {
            (message.hwnd == self.root || IsChild(self.root, message.hwnd).as_bool())
                && IsDialogMessageW(self.root, message).as_bool()
        }
    }

    /// Take the oldest pending Win32 button-class activation (push button or
    /// checkbox) after dispatching messages. Feed the ID into `access_click`.
    /// The queue keeps the first 64 pending clicks when full.
    pub fn next_button_click(&mut self) -> Option<NodeId> {
        self.with_input(|input| input.pending.pop_front())
    }

    /// Install one native menu group. The labels must be nonempty and NUL-free,
    /// and the 1–64 command IDs must be distinct and nonzero. Call before laying
    /// out controls: the menu changes the client area. Replacement is not supported.
    pub fn install_menu(&mut self, title: &str, commands: &[(u16, &str)]) -> Result<(), String> {
        if self.with_input(|input| Some(input.menu.is_none())) != Some(true)
            // SAFETY: `root` stays alive for the host's lifetime; GetMenu only reads its menu handle.
            || !unsafe { GetMenu(self.root) }.is_invalid()
        {
            return Err("a menu is already installed or the host is unavailable".into());
        }
        let valid_label = |label: &str| !label.is_empty() && !label.contains('\0');
        if !valid_label(title) || commands.is_empty() || commands.len() > MAX_MENU_COMMANDS {
            return Err("expected a menu title and 1–64 commands".into());
        }
        for (i, &(id, label)) in commands.iter().enumerate() {
            if id == 0 || !valid_label(label) || commands[..i].iter().any(|&(prior, _)| prior == id)
            {
                return Err("menu commands require distinct nonzero IDs and valid labels".into());
            }
        }

        // SAFETY: CreateMenu takes no arguments; the guard owns the handle until Win32 does.
        let bar = UnattachedMenu(unsafe { CreateMenu() }.map_err(|e| e.to_string())?);
        // SAFETY: as above, for the popup menu.
        let popup = UnattachedMenu(unsafe { CreatePopupMenu() }.map_err(|e| e.to_string())?);
        for &(id, label) in commands {
            let label = wide(label);
            // SAFETY: `popup` is a live menu owned by its guard and `label` is a NUL-terminated buffer
            // that outlives the call.
            unsafe { AppendMenuW(popup.0, MF_STRING, usize::from(id), PCWSTR(label.as_ptr())) }
                .map_err(|e| e.to_string())?;
        }
        let title = wide(title);
        let submenu = popup.0;
        // SAFETY: `bar` and `submenu` are live menus and `title` is NUL-terminated. On success the bar
        // owns the submenu, so its guard is forgotten below.
        unsafe { AppendMenuW(bar.0, MF_POPUP, submenu.0 as usize, PCWSTR(title.as_ptr())) }
            .map_err(|e| e.to_string())?;
        core::mem::forget(popup);
        // SAFETY: `root` and `bar` are live; on success the window owns the bar, so its guard is
        // forgotten below.
        unsafe { SetMenu(self.root, Some(bar.0)) }.map_err(|e| e.to_string())?;
        core::mem::forget(bar);
        self.with_input(|input| {
            input.menu = Some(Box::new(MenuCommands {
                ids: commands.iter().map(|&(id, _)| id).collect(),
                pending: VecDeque::new(),
            }));
            Some(())
        });
        Ok(())
    }

    /// Take the oldest menu command after message dispatch. Only this host's
    /// registered native menu IDs are returned. The queue keeps the first 64
    /// pending commands when full; accelerators and child controls are separate.
    pub fn next_menu_command(&mut self) -> Option<u16> {
        self.with_input(|input| input.menu.as_mut()?.pending.pop_front())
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
            .with_input(|input| {
                let edit = input.edits.get_mut(&key)?;
                // Temporarily unbind during synchronous WM_SETTEXT.
                let was_bound = core::mem::replace(&mut edit.bound, same);
                if same {
                    input.changed.retain(|&child| child != hwnd);
                }
                Some(was_bound)
            })
            .ok_or("node is not a text input")?;
        if same {
            return Ok(());
        }
        let text = wide(value);
        // SAFETY: `hwnd` is a projected child of this host and `text` is NUL-terminated and outlives
        // the call.
        let result = unsafe { SetWindowTextW(hwnd, PCWSTR(text.as_ptr())) };
        self.with_input(|input| {
            input.edits.get_mut(&key)?.bound = result.is_ok() || was_bound;
            if result.is_ok() {
                input.changed.retain(|&child| child != hwnd);
            }
            Some(())
        });
        result.map_err(|error| error.to_string())
    }

    /// Drain the latest native value for one changed bound EDIT control.
    /// Forward the value to the app model by node ID before syncing it back.
    /// Changes coalesce per control until drained after Win32 dispatch.
    /// Drain after each message if ordering relative to button clicks matters.
    /// Win32 owns the caret and selection; this is not an IME event stream.
    pub fn next_text_edit(&mut self) -> Option<(NodeId, String)> {
        loop {
            let (hwnd, id) = self.with_input(|input| {
                let hwnd = input.changed.pop_front()?;
                Some((hwnd, input.edits.get(&(hwnd.0 as usize))?.id))
            })?;
            if let Some(text) = read_edit(hwnd) {
                return Some((id, text));
            }
        }
    }

    /// Drain the latest native value (0..1) for one changed trackbar.
    /// Forward the value to the app model by node ID before syncing it back.
    /// Changes coalesce per control until drained after Win32 dispatch,
    /// like [`Win32Host::next_text_edit`].
    pub fn next_slider_value(&mut self) -> Option<(NodeId, f64)> {
        let (hwnd, id) = self.with_input(|input| {
            let hwnd = input.slider_changed.pop_front()?;
            Some((hwnd, *input.sliders.get(&(hwnd.0 as usize))?))
        })?;
        // SAFETY: `hwnd` came from this host's slider queue; TBM_GETPOS takes no pointer arguments.
        let pos = unsafe {
            windows::Win32::UI::WindowsAndMessaging::SendMessageW(hwnd, TBM_GETPOS, None, None).0
        };
        Some((id, pos.clamp(0, 100) as f64 / 100.0))
    }

    fn with_input<T>(&self, f: impl FnOnce(&mut Input) -> Option<T>) -> Option<T> {
        INPUT.with(|input| f(input.borrow_mut().get_mut(&(self.root.0 as usize))?))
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
        // SAFETY: `hwnd` is a projected child of this host. The text buffers are NUL-terminated and
        // outlive each call, and the messages sent pass only integer parameters.
        unsafe {
            let _ = MoveWindow(
                hwnd,
                r.x as i32,
                r.y as i32,
                r.w.max(0.0) as i32,
                r.h.max(0.0) as i32,
                true,
            );
            let bound_edit = node.kind == Kind::TextInput
                && self
                    .with_input(|input| input.edits.get(&(hwnd.0 as usize)).map(|edit| edit.bound))
                    == Some(true);
            if is_text_kind(node.kind) && !bound_edit {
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
                Kind::Slider => {
                    // Pin the range the drain divides by; TBM_SETRANGE sends
                    // no WM_HSCROLL, so this cannot echo into the queue.
                    let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                        hwnd,
                        TBM_SETRANGE,
                        Some(windows::Win32::Foundation::WPARAM(1)),
                        Some(windows::Win32::Foundation::LPARAM((100 << 16) as isize)),
                    );
                    let pos = (node.value.clamp(0.0, 1.0) * 100.0) as usize;
                    let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                        hwnd,
                        TBM_SETPOS,
                        Some(windows::Win32::Foundation::WPARAM(1)),
                        Some(windows::Win32::Foundation::LPARAM(pos as isize)),
                    );
                }
                Kind::Progress => {
                    let pos = (node.value.clamp(0.0, 1.0) * 100.0) as usize;
                    let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                        hwnd,
                        PBM_SETPOS,
                        Some(windows::Win32::Foundation::WPARAM(pos)),
                        Some(windows::Win32::Foundation::LPARAM(0)),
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
        // SAFETY: `class` and `text` are NUL-terminated buffers that outlive the call, and `parent` is
        // the live root or a projected container of this host.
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
                self.with_input(|input| {
                    match node.kind {
                        Kind::Button | Kind::Checkbox => {
                            input.buttons.insert(h.0 as usize, node.id);
                        }
                        Kind::TextInput => {
                            input.edits.insert(
                                h.0 as usize,
                                Edit {
                                    id: node.id,
                                    bound: false,
                                },
                            );
                        }
                        Kind::Slider => {
                            input.sliders.insert(h.0 as usize, node.id);
                        }
                        _ => {}
                    }
                    Some(())
                });
                self.origins.insert(node.id, (node.rect.x, node.rect.y));
                self.apply_state(h, node);
            }
            Err(e) => eprintln!("irui-backend-os: create {:?} failed: {e}", node.kind),
        }
    }

    fn remove(&mut self, id: NodeId) {
        self.origins.remove(&id);
        if let Some(hwnd) = self.map.remove(&id) {
            self.with_input(|input| {
                input.buttons.remove(&(hwnd.0 as usize));
                input.pending.retain(|&pending| pending != id);
                input.edits.remove(&(hwnd.0 as usize));
                input.changed.retain(|&child| child != hwnd);
                input.sliders.remove(&(hwnd.0 as usize));
                input.slider_changed.retain(|&child| child != hwnd);
                Some(())
            });
            // SAFETY: `hwnd` was owned by this host's map and is removed from it and the input queues
            // before it is destroyed.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for Win32Host {
    fn drop(&mut self) {
        INPUT.with(|clicks| clicks.borrow_mut().remove(&(self.root.0 as usize)));
        // SAFETY: the host owns `root`, and its input state was removed above, so no later message
        // reaches stale state.
        unsafe {
            let _ = DestroyWindow(self.root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use irui_core::core::Style;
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
    fn native_edit_updates_frontend_without_replay_or_caret_reset() {
        use crate::Projector;
        use irui_core::core::Size;
        use irui_frontends::ui::{FrameInput, Program, TestHarness, Ui};
        use windows::Win32::{
            Foundation::{LPARAM, WPARAM},
            UI::{
                Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETSEL},
                Input::KeyboardAndMouse::SetFocus,
                WindowsAndMessaging::{SendMessageW, WM_CHAR},
            },
        };

        struct Form;
        impl Program for Form {
            type Model = String;
            type Msg = String;
            fn update(model: &mut String, value: String) {
                *model = value;
            }
            fn view(model: &mut String, ui: &mut Ui<'_, String>) {
                ui.text_input(model, "Placeholder", Style::default());
            }
        }

        let mut app = TestHarness::<Form>::new(String::new(), Size::new(320.0, 200.0));
        let tree = app.app.arena_snapshot();
        let mut field = tree
            .iter()
            .find(|node| node.kind == Kind::TextInput)
            .unwrap()
            .clone();
        let id = field.id;
        let mut projector = Projector::new(
            Win32Host::new("edit test", 320, 200).unwrap(),
            (320.0, 200.0),
        );
        projector.apply_snapshot(&tree);
        let hwnd = projector.host().hwnd_of(id).unwrap();
        assert_eq!(window_text(hwnd), "Placeholder");

        projector.host().set_text_input_value(id, "").unwrap();
        assert_eq!(window_text(hwnd), "");
        assert_eq!(projector.host().next_text_edit(), None);
        projector.host().set_text_input_value(id, "AB").unwrap();
        assert!(projector
            .host()
            .set_text_input_value(id, "bad\0value")
            .is_err());
        assert_eq!(projector.host().next_text_edit(), None);
        app.app.set_focus_by_id(None);
        let selection = || unsafe { SendMessageW(hwnd, EM_GETSEL, None, None).0 };
        unsafe {
            let _ = SetFocus(Some(hwnd));
            SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(1)), Some(LPARAM(2)));
        }
        assert_eq!(selection(), 0x0002_0001);
        let focused = projector.host().focused_node();
        assert_eq!(focused, Some(id));
        app.app.set_focus_by_id(focused);
        assert!(app
            .app
            .accessibility_tree()
            .iter()
            .any(|node| node.id == id && node.focused));
        // Size-only snapshot changes must not reset native selection or
        // replace raw app text with the empty-field display placeholder.
        field.rect.w += 8.0;
        let updated: Vec<_> = tree
            .into_iter()
            .map(|n| if n.id == id { field.clone() } else { n })
            .collect();
        projector.apply_snapshot(&updated);
        projector.host().set_text_input_value(id, "AB").unwrap();
        assert_eq!(window_text(hwnd), "AB");
        assert_eq!(selection(), 0x0002_0001);
        assert_eq!(projector.host().next_text_edit(), None);

        let utf16 = wide("é🙂");
        unsafe {
            SendMessageW(
                hwnd,
                EM_REPLACESEL,
                Some(WPARAM(1)),
                Some(LPARAM(utf16.as_ptr() as isize)),
            );
            SendMessageW(hwnd, WM_CHAR, Some(WPARAM(b'!' as usize)), Some(LPARAM(1)));
        }
        assert_eq!(selection(), 0x0005_0005);
        let (changed, value) = projector.host().next_text_edit().unwrap();
        assert_eq!(changed, id);
        assert_eq!(value, "Aé🙂!");
        assert_eq!(projector.host().next_text_edit(), None);

        app.app.dispatch(value);
        app.frame(&FrameInput::default());
        assert_eq!(app.app.model, "Aé🙂!");
        projector.apply_snapshot(&app.app.arena_snapshot());
        projector
            .host()
            .set_text_input_value(id, &app.app.model)
            .unwrap();
        assert_eq!(selection(), 0x0005_0005);
        assert_eq!(projector.host().next_text_edit(), None);

        // A pending native edit must be purged when its HWND is removed.
        unsafe {
            SendMessageW(hwnd, WM_CHAR, Some(WPARAM(b'?' as usize)), Some(LPARAM(1)));
        }
        projector.apply_snapshot(&[]);
        assert_eq!(projector.host().next_text_edit(), None);
    }

    #[test]
    fn native_slider_updates_frontend_model_without_replay() {
        use crate::Projector;
        use irui_core::core::Size;
        use irui_frontends::ui::{FrameInput, Program, TestHarness, Ui};
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

        const TB_THUMBTRACK: usize = 5;

        struct Volume;
        impl Program for Volume {
            type Model = f64;
            type Msg = f64;
            fn update(model: &mut f64, value: f64) {
                *model = value;
            }
            fn view(model: &mut f64, ui: &mut Ui<'_, f64>) {
                let (changed, value) =
                    ui.slider(*model, Style::default().width(200.0).height(20.0));
                if changed {
                    *model = value;
                }
            }
        }

        let mut app = TestHarness::<Volume>::new(0.25, Size::new(320.0, 200.0));
        let tree = app.app.arena_snapshot();
        let id = tree
            .iter()
            .find(|node| node.kind == Kind::Slider)
            .unwrap()
            .id;
        let mut projector = Projector::new(
            Win32Host::new("slider bridge test", 320, 200).unwrap(),
            (320.0, 200.0),
        );
        projector.apply_snapshot(&tree);
        let hwnd = projector.host().hwnd_of(id).unwrap();
        let native_pos = || unsafe { SendMessageW(hwnd, TBM_GETPOS, None, None).0 };
        assert_eq!(native_pos(), 25);
        assert_eq!(projector.host().next_slider_value(), None);

        unsafe {
            SendMessageW(hwnd, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(80)));
            SendMessageW(
                projector.host().root,
                WM_HSCROLL,
                Some(WPARAM(TB_THUMBTRACK)),
                Some(LPARAM(hwnd.0 as isize)),
            );
        }
        let (changed, value) = projector.host().next_slider_value().unwrap();
        assert_eq!(changed, id);
        assert_eq!(value, 0.8);
        assert_eq!(projector.host().next_slider_value(), None);

        app.app.dispatch(value);
        app.frame(&FrameInput::default());
        assert_eq!(app.app.model, 0.8);
        projector.apply_snapshot(&app.app.arena_snapshot());
        assert_eq!(native_pos(), 80);
        // Syncing the value back must not echo into the queue or replay.
        assert_eq!(projector.host().next_slider_value(), None);
        app.frame(&FrameInput::default());
        projector.apply_snapshot(&app.app.arena_snapshot());
        assert_eq!(app.app.model, 0.8);
        assert_eq!(native_pos(), 80);
        assert_eq!(projector.host().next_slider_value(), None);
    }

    #[test]
    fn native_menu_routes_only_registered_root_commands() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetMenuItemCount, GetMenuItemID, GetSubMenu, SendMessageW,
        };

        let mut host = Win32Host::new("menu test", 320, 200).unwrap();
        let mut other = Win32Host::new("other menu test", 320, 200).unwrap();
        let items = [(7, "Open"), (9, "Exit")];
        assert!(host
            .install_menu("File", &[(7, "One"), (7, "Two")])
            .is_err());
        assert!(host.install_menu("File", &[(0, "Invalid")]).is_err());
        assert!(host.install_menu("File", &[(7, "bad\0label")]).is_err());
        assert!(unsafe { GetMenu(host.root) }.is_invalid());
        host.install_menu("&File", &items).unwrap();
        other.install_menu("&Other", &[(42, "Different")]).unwrap();
        assert!(host.install_menu("Replacement", &items).is_err());
        let bar = unsafe { GetMenu(host.root) };
        let submenu = unsafe { GetSubMenu(bar, 0) };
        assert_eq!(unsafe { GetMenuItemCount(Some(bar)) }, 1);
        assert_eq!(unsafe { GetMenuItemCount(Some(submenu)) }, 2);
        assert_eq!(unsafe { GetMenuItemID(submenu, 0) }, 7);
        assert_eq!(unsafe { GetMenuItemID(submenu, 1) }, 9);

        let rect = Rect::new(8.0, 8.0, 100.0, 24.0);
        host.upsert(&snap(1, None, Kind::Container, "", rect));
        host.upsert(&snap(2, Some(1), Kind::Button, "Open", rect));
        host.upsert(&snap(3, Some(1), Kind::TextInput, "", rect));
        host.set_text_input_value(3, "").unwrap();
        let container = host.hwnd_of(1).unwrap();
        let button = host.hwnd_of(2).unwrap();
        let edit = host.hwnd_of(3).unwrap();

        let send = |hwnd, id: u16, code: u32, child: HWND| unsafe {
            SendMessageW(
                hwnd,
                WM_COMMAND,
                Some(WPARAM((code as usize) << 16 | usize::from(id))),
                Some(LPARAM(child.0 as isize)),
            );
        };
        send(host.root, 7, 1, HWND::default()); // accelerator
        send(host.root, 42, 0, HWND::default()); // another host's item
        send(other.root, 7, 0, HWND::default());
        send(container, 7, 0, HWND::default()); // not the root
        send(host.root, 7, BN_CLICKED, button); // child notification
        send(host.root, 9, EN_CHANGE, edit);
        assert_eq!(host.next_menu_command(), None);
        assert_eq!(other.next_menu_command(), None);
        assert_eq!(host.next_button_click(), Some(2));
        assert_eq!(host.next_text_edit(), Some((3, String::new())));

        send(host.root, 9, 0, HWND::default());
        for _ in 0..MAX_MENU_COMMANDS {
            send(host.root, 7, 0, HWND::default());
        }
        assert_eq!(host.next_menu_command(), Some(9));
        for _ in 1..MAX_MENU_COMMANDS {
            assert_eq!(host.next_menu_command(), Some(7));
        }
        assert_eq!(host.next_menu_command(), None);
        assert_eq!(other.next_menu_command(), None);
        assert_eq!(host.next_button_click(), None);
        assert_eq!(host.next_text_edit(), None);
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
    fn reprojecting_scaled_client_rects_preserves_native_edit_and_focus() {
        use crate::Projector;
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
        use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

        let snapshot = |scale: f32| {
            [
                snap(
                    1,
                    None,
                    Kind::Container,
                    "",
                    Rect::new(16.0 * scale, 12.0 * scale, 160.0 * scale, 80.0 * scale),
                ),
                snap(
                    2,
                    Some(1),
                    Kind::TextInput,
                    "Placeholder",
                    Rect::new(36.0 * scale, 28.0 * scale, 96.0 * scale, 24.0 * scale),
                ),
            ]
        };
        let host = Win32Host::new("IRUI reprojection test", 360, 240).unwrap();
        let mut projector = Projector::new(host, (360.0, 240.0));
        projector.apply_snapshot(&snapshot(1.0));
        let parent = projector.host().hwnd_of(1).unwrap();
        let edit = projector.host().hwnd_of(2).unwrap();
        projector.host().set_text_input_value(2, "Keep me").unwrap();
        let _ = unsafe { SetFocus(Some(edit)) };

        // Simulate the embedding app submitting 100%, 150%, then 100%
        // client-pixel geometry; this does not send WM_DPICHANGED.
        for (scale, expected) in [
            (1.0, [20, 16, 96, 24]),
            (1.5, [30, 24, 144, 36]),
            (1.0, [20, 16, 96, 24]),
        ] {
            projector.apply_snapshot(&snapshot(scale));
            assert_eq!(projector.host().hwnd_of(1), Some(parent));
            assert_eq!(projector.host().hwnd_of(2), Some(edit));
            assert_eq!(projector.host().focused_node(), Some(2));
            assert_eq!(window_text(edit), "Keep me");
            assert_eq!(projector.host().next_text_edit(), None);

            let (mut parent_rect, mut edit_rect) = (RECT::default(), RECT::default());
            unsafe {
                GetWindowRect(parent, &mut parent_rect).unwrap();
                GetWindowRect(edit, &mut edit_rect).unwrap();
            }
            assert_eq!(
                [
                    edit_rect.left - parent_rect.left,
                    edit_rect.top - parent_rect.top,
                    edit_rect.right - edit_rect.left,
                    edit_rect.bottom - edit_rect.top,
                ],
                expected
            );
        }
    }

    #[test]
    fn native_slider_queues_latest_value_for_its_own_host() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

        const TB_THUMBTRACK: usize = 5;
        const TB_ENDSCROLL: usize = 8;

        let mut host = Win32Host::new("slider test", 320, 200).unwrap();
        let mut other = Win32Host::new("other slider test", 320, 200).unwrap();
        host.upsert(&snap(
            1,
            None,
            Kind::Container,
            "",
            Rect::new(16.0, 16.0, 200.0, 100.0),
        ));
        let mut slider = snap(
            2,
            Some(1),
            Kind::Slider,
            "",
            Rect::new(24.0, 24.0, 100.0, 20.0),
        );
        slider.value = 0.75;
        host.upsert(&slider);
        let trackbar = host.hwnd_of(2).unwrap();
        let pos = |host: &Win32Host| unsafe {
            SendMessageW(host.hwnd_of(2).unwrap(), TBM_GETPOS, None, None).0
        };
        assert_eq!(pos(&host), 75);

        // A thumb move notifies the root with WM_HSCROLL; repeated moves
        // coalesce into one pending entry carrying the latest position.
        unsafe {
            for target in [25, 40] {
                SendMessageW(trackbar, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(target)));
                SendMessageW(
                    host.root,
                    WM_HSCROLL,
                    Some(WPARAM(TB_THUMBTRACK)),
                    Some(LPARAM(trackbar.0 as isize)),
                );
            }
        }
        assert_eq!(other.next_slider_value(), None);
        assert_eq!(host.next_slider_value(), Some((2, 0.4)));
        assert_eq!(host.next_slider_value(), None);

        // The same notification sent to another host's root is not ours.
        unsafe {
            SendMessageW(trackbar, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(90)));
            SendMessageW(
                other.root,
                WM_HSCROLL,
                Some(WPARAM(TB_ENDSCROLL)),
                Some(LPARAM(trackbar.0 as isize)),
            );
        }
        assert_eq!(other.next_slider_value(), None);
        assert_eq!(host.next_slider_value(), None);
        unsafe {
            SendMessageW(
                host.root,
                WM_HSCROLL,
                Some(WPARAM(TB_ENDSCROLL)),
                Some(LPARAM(trackbar.0 as isize)),
            );
        }
        assert_eq!(host.next_slider_value(), Some((2, 0.9)));

        // A pending value is purged when its trackbar is removed.
        unsafe {
            SendMessageW(trackbar, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(10)));
            SendMessageW(
                host.root,
                WM_HSCROLL,
                Some(WPARAM(TB_THUMBTRACK)),
                Some(LPARAM(trackbar.0 as isize)),
            );
        }
        host.remove(2);
        assert_eq!(host.next_slider_value(), None);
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
        assert_eq!(host.focused_node(), Some(5));
        tab.hwnd = nested;
        assert!(host.handle_tab(&tab));
        assert_eq!(unsafe { GetFocus() }, first);
        assert_eq!(host.focused_node(), Some(1));
        // A native child outside the projected map must not become app focus.
        assert_eq!(host.map.remove(&1), Some(first));
        assert_eq!(host.focused_node(), None);
        host.map.insert(1, first);
        tab.wParam = WPARAM(0x20); // Space remains on normal dispatch.
        assert!(!host.handle_tab(&tab));
        tab.wParam = WPARAM(VK_TAB);
        tab.hwnd = HWND::default();
        assert!(!host.handle_tab(&tab));

        let mut other = Win32Host::new("Other Tab test", 320, 200).unwrap();
        other.upsert(&snap(1, None, Kind::Button, "Other", rect));
        unsafe {
            let _ = SetFocus(other.hwnd_of(1));
            assert_eq!(other.focused_node(), Some(1));
            assert_eq!(host.focused_node(), None);

            let _ = SetFocus(Some(host.root));
            assert_eq!(GetFocus(), host.root);
            assert_eq!(host.focused_node(), None);

            let _ = SetFocus(None);
            assert!(GetFocus().is_invalid());
            assert_eq!(host.focused_node(), None);
        }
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
