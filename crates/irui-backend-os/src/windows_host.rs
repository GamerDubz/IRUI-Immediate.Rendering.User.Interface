//! Win32 native host (feature `windows`, Windows targets only):
//! maps arena snapshots onto live HWND controls — changed
//! properties only (the projector diffs; this host just applies).
//! Render-only in this slice: native events are not yet fed back
//! as `FrameInput` (later P3.2 slice).

use crate::NativeHost;
use irui_core::core::{FastMap, NodeId, Rect};
use irui_core::tree::{Kind, NodeSnapshot};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, MoveWindow, RegisterClassW, SetWindowTextW,
    ShowWindow, WNDCLASSW, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const CLASS_NAME: &str = "IRUIProjectorWindow\0";
// BS_AUTOCHECKBOX / ES_AUTOHSCROLL / TBM_SETPOS / PBM_SETPOS / BM_SETCHECK
// as literals: stable Win32 ABI constants, avoids feature-flag hunting.
const BS_AUTOCHECKBOX: u32 = 0x0000_0003;
const ES_AUTOHSCROLL: u32 = 0x0080;
const TBM_SETPOS: u32 = 0x0405;
const PBM_SETPOS: u32 = 0x0402;
const BM_SETCHECK: u32 = 0x00F1;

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
        Ok(Self {
            root,
            map: FastMap::default(),
            origins: FastMap::default(),
        })
    }

    pub fn hwnd_of(&self, id: NodeId) -> Option<HWND> {
        self.map.get(&id).copied()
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
        let style = windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
            WS_CHILD.0 | WS_VISIBLE.0 | extra_style,
        );
        let r = self.relative_rect(node);
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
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
                self.origins.insert(node.id, (node.rect.x, node.rect.y));
                self.apply_state(h, node);
            }
            Err(e) => eprintln!("irui-backend-os: create {:?} failed: {e}", node.kind),
        }
    }

    fn remove(&mut self, id: NodeId) {
        self.origins.remove(&id);
        if let Some(hwnd) = self.map.remove(&id) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for Win32Host {
    fn drop(&mut self) {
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
