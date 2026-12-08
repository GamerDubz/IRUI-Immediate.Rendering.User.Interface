//! AppKit native host (feature `appkit`, macOS targets only):
//! maps arena snapshots onto live AppKit controls — changed properties
//! only (the projector diffs; this host just applies), mirroring
//! [`crate::windows_host::Win32Host`]'s contract. After a runloop turn,
//! drain button and checkbox activations for `FrameInput::access_click`,
//! committed text edits, and slider values to the app model, and mirror
//! [`AppKitHost::focused_node`] into app focus.
//!
//! shortcut: text edits drain on commit (Enter or focus loss), not per
//! keystroke like Win32 `EN_CHANGE`; switch the event sink to
//! `NSTextFieldDelegate` when per-keystroke delivery is needed.
//! Runtime behaviour is exercised on macOS; everywhere else this module
//! is only type-checked (`cargo check --target x86_64-apple-darwin`).

use crate::NativeHost;
use irui_core::core::{FastMap, NodeId, Rect};
use irui_core::tree::{Kind, NodeSnapshot};
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{
    define_class, msg_send, sel, AnyThread, ClassType, DefinedClass, MainThreadMarker,
    MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSButtonType, NSControlStateValueOff, NSControlStateValueOn,
    NSMenu, NSMenuItem, NSProgressIndicator, NSResponder, NSSlider, NSTextField, NSView, NSWindow,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::cell::RefCell;
use std::collections::VecDeque;

const MAX_PENDING: usize = 64;

#[derive(Debug, Default)]
struct EventState {
    buttons: FastMap<usize, NodeId>,
    pending: VecDeque<NodeId>,
    edits: FastMap<usize, Edit>,
    changed: VecDeque<NodeId>,
    sliders: FastMap<usize, NodeId>,
    slider_changed: VecDeque<NodeId>,
    menu_ids: Vec<u16>,
    menu_pending: VecDeque<u16>,
}

#[derive(Debug)]
struct Edit {
    id: NodeId,
    bound: bool,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; EventSink has no Drop.
    #[unsafe(super(NSObject))]
    #[ivars = RefCell<EventState>]
    #[derive(Debug)]
    struct EventSink;

    impl EventSink {
        #[unsafe(method(clicked:))]
        fn clicked(&self, sender: &NSObject) {
            let key = sender as *const NSObject as usize;
            let mut state = self.ivars().borrow_mut();
            if let Some(&id) = state.buttons.get(&key) {
                if state.pending.len() < MAX_PENDING {
                    state.pending.push_back(id);
                }
            }
        }

        #[unsafe(method(textCommitted:))]
        fn text_committed(&self, sender: &NSTextField) {
            let key = sender as *const NSTextField as *const NSObject as usize;
            let mut state = self.ivars().borrow_mut();
            let bind = state
                .edits
                .get(&key)
                .filter(|edit| edit.bound)
                .map(|edit| edit.id);
            if let Some(id) = bind {
                if !state.changed.contains(&id) {
                    state.changed.push_back(id);
                }
            }
        }

        #[unsafe(method(menuClicked:))]
        fn menu_clicked(&self, sender: &NSMenuItem) {
            let tag = sender.tag();
            if tag <= 0 {
                return;
            }
            let mut state = self.ivars().borrow_mut();
            if state.menu_ids.contains(&(tag as u16)) && state.menu_pending.len() < MAX_PENDING {
                state.menu_pending.push_back(tag as u16);
            }
        }

        #[unsafe(method(sliderMoved:))]
        fn slider_moved(&self, sender: &NSSlider) {
            let key = sender as *const NSSlider as *const NSObject as usize;
            let mut state = self.ivars().borrow_mut();
            if let Some(&id) = state.sliders.get(&key) {
                if !state.slider_changed.contains(&id) {
                    state.slider_changed.push_back(id);
                }
            }
        }
    }
);

impl EventSink {
    fn new_sink() -> Retained<Self> {
        let this = Self::alloc().set_ivars(RefCell::new(EventState::default()));
        unsafe { msg_send![super(this), init] }
    }
}

fn key_of(view: &NSView) -> usize {
    view as *const NSView as usize
}

/// Views are stored erased to `NSView`; the snapshot kind says which
/// concrete control is really there, so this cast cannot lie.
fn as_control<T: ClassType + Message>(view: &Retained<NSView>) -> Retained<T> {
    unsafe { Retained::cast_unchecked::<T>(view.clone()) }
}

fn text_of(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

/// Live AppKit widget tree owned by one top-level window.
/// Create and use on the main thread, like the views it owns.
pub struct AppKitHost {
    mtm: MainThreadMarker,
    window: Retained<NSWindow>,
    sink: Retained<EventSink>,
    menu_bar: Option<Retained<NSMenu>>,
    height: f64,
    map: FastMap<NodeId, Retained<NSView>>,
    rects: FastMap<NodeId, Rect>,
}

impl AppKitHost {
    pub fn new(title: &str, width: u32, height: u32) -> Self {
        let mtm = MainThreadMarker::new().expect("AppKit host must be created on the main thread");
        Self::new_with_mtm(title, width, height, mtm)
    }

    fn new_with_mtm(title: &str, width: u32, height: u32, mtm: MainThreadMarker) -> Self {
        let _ = objc2_app_kit::NSApplication::sharedApplication(mtm);
        let sink = EventSink::new_sink();
        let rect = NSRect::new(
            NSPoint::new(100.0, 100.0),
            NSSize::new(width as f64, height as f64),
        );
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable;
        let window: Retained<NSWindow> = unsafe {
            msg_send![NSWindow::alloc(mtm), initWithContentRect: rect, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
        };
        window.setTitle(&text_of(title));
        window.makeKeyAndOrderFront(None);
        Self {
            mtm,
            window,
            sink,
            menu_bar: None,
            height: height as f64,
            map: FastMap::default(),
            rects: FastMap::default(),
        }
    }

    pub fn view_of(&self, id: NodeId) -> Option<&Retained<NSView>> {
        self.map.get(&id)
    }

    /// Report this host's first-responder control. Call after a native
    /// focus change and pass the result to the app's `set_focus_by_id`.
    pub fn focused_node(&self) -> Option<NodeId> {
        let responder = self.window.firstResponder()?;
        let key = responder.as_ref() as *const NSResponder as usize;
        self.map
            .iter()
            .find_map(|(&id, view)| (key_of(view) == key).then_some(id))
    }

    /// Take the oldest pending button-class activation after a runloop turn.
    pub fn next_button_click(&mut self) -> Option<NodeId> {
        self.state(|s| s.pending.pop_front())
    }

    /// Drain the latest committed text for one bound NSTextField. Changes
    /// coalesce per control until drained, like the Win32 host.
    pub fn next_text_edit(&mut self) -> Option<(NodeId, String)> {
        let id = self.state(|s| s.changed.pop_front())?;
        let view = as_control::<NSTextField>(self.map.get(&id)?);
        Some((id, view.stringValue().to_string()))
    }

    /// Drain the latest native value (0..1) for one changed NSSlider.
    pub fn next_slider_value(&mut self) -> Option<(NodeId, f64)> {
        let id = self.state(|s| s.slider_changed.pop_front())?;
        let view = as_control::<NSSlider>(self.map.get(&id)?);
        let pos = view.doubleValue().clamp(0.0, 100.0);
        Some((id, pos / 100.0))
    }

    /// Install one menu, mirroring the Win32 host: labels must be nonempty
    /// and NUL-free, and the 1–64 command IDs distinct and nonzero.
    /// Replacement is not supported. Commands arrive as menu item tags.
    pub fn install_menu(&mut self, title: &str, commands: &[(u16, &str)]) -> Result<(), String> {
        if self.menu_bar.is_some() {
            return Err("a menu is already installed".into());
        }
        let valid_label = |label: &str| !label.is_empty() && !label.contains('\0');
        if !valid_label(title) || commands.is_empty() || commands.len() > MAX_PENDING {
            return Err("expected a menu title and 1–64 commands".into());
        }
        for (i, &(id, label)) in commands.iter().enumerate() {
            if id == 0 || !valid_label(label) || commands[..i].iter().any(|&(prior, _)| prior == id)
            {
                return Err("menu commands require distinct nonzero IDs and valid labels".into());
            }
        }

        let app = objc2_app_kit::NSApplication::sharedApplication(self.mtm);
        // initWithTitle:/initWithTitle:action:keyEquivalent: are behind
        // objc2-app-kit features; msg_send! dispatch needs no feature.
        let bar = match app.mainMenu() {
            Some(menu) => menu,
            None => {
                let menu: Retained<NSMenu> =
                    unsafe { msg_send![NSMenu::alloc(self.mtm), initWithTitle: &*text_of("")] };
                app.setMainMenu(Some(&menu));
                menu
            }
        };
        let submenu: Retained<NSMenu> =
            unsafe { msg_send![NSMenu::alloc(self.mtm), initWithTitle: &*text_of(title)] };
        let sink_obj: &NSObject = &self.sink;
        for &(id, label) in commands {
            let item: Retained<NSMenuItem> = unsafe {
                msg_send![NSMenuItem::alloc(self.mtm), initWithTitle: &*text_of(label), action: sel!(menuClicked:), keyEquivalent: &*text_of("")]
            };
            item.setTag(id as isize);
            // SAFETY: the host owns the sink for as long as the menu lives.
            unsafe {
                item.setTarget(Some(sink_obj));
                item.setAction(Some(sel!(menuClicked:)));
            }
            submenu.addItem(&item);
        }
        let top: Retained<NSMenuItem> = unsafe {
            msg_send![NSMenuItem::alloc(self.mtm), initWithTitle: &*text_of(title), action: std::ptr::null::<NSObject>(), keyEquivalent: &*text_of("")]
        };
        top.setSubmenu(Some(&submenu));
        bar.addItem(&top);
        self.state(|s| {
            s.menu_ids = commands.iter().map(|&(id, _)| id).collect();
            Some(())
        });
        self.menu_bar = Some(bar);
        Ok(())
    }

    /// Take the oldest menu command after a runloop turn. Only this host's
    /// registered menu IDs are returned.
    pub fn next_menu_command(&mut self) -> Option<u16> {
        self.state(|s| s.menu_pending.pop_front())
    }

    /// Bind an NSTextField to its raw app value, not its snapshot display
    /// text. Call after the first snapshot and again when the app changes
    /// the value. Echoing the current value leaves caret and selection
    /// alone; a different value replaces the contents.
    pub fn set_text_input_value(&mut self, id: NodeId, value: &str) -> Result<(), String> {
        let view = self.map.get(&id).ok_or("unknown node")?;
        let field = as_control::<NSTextField>(view);
        let key = key_of(view);
        let same = field.stringValue().to_string() == value;
        let was_bound = self.state(|s| {
            let edit = s.edits.get_mut(&key)?;
            let was = core::mem::replace(&mut edit.bound, same);
            if same {
                s.changed.retain(|&changed| changed != id);
            }
            Some(was)
        });
        let was_bound = was_bound.ok_or("node is not a text input")?;
        if same {
            return Ok(());
        }
        field.setStringValue(&text_of(value));
        self.state(|s| {
            if let Some(edit) = s.edits.get_mut(&key) {
                // was_bound is superseded: a successful set binds again.
                let _ = was_bound;
                edit.bound = true;
                s.changed.retain(|&changed| changed != id);
            }
            Some(())
        });
        Ok(())
    }

    fn state<T>(&self, f: impl FnOnce(&mut EventState) -> Option<T>) -> Option<T> {
        f(&mut self.sink.ivars().borrow_mut())
    }

    fn register(&self, view: &Retained<NSView>, node: &NodeSnapshot) {
        let key = key_of(view);
        self.state(|s| {
            match node.kind {
                Kind::Button | Kind::Checkbox => {
                    s.buttons.insert(key, node.id);
                }
                Kind::TextInput => {
                    s.edits.insert(
                        key,
                        Edit {
                            id: node.id,
                            bound: false,
                        },
                    );
                }
                Kind::Slider => {
                    s.sliders.insert(key, node.id);
                }
                _ => {}
            }
            Some(())
        });
    }

    /// Frame in the superview's coordinate space: snapshot rects are
    /// top-left-origin absolute; mirror the Win32 parent-relative layout
    /// and flip y into AppKit's bottom-left origin.
    fn frame_for(&self, node: &NodeSnapshot) -> NSRect {
        let (parent_x, parent_y, parent_h) = match node.parent.and_then(|p| self.rects.get(&p)) {
            Some(parent) => (parent.x, parent.y, parent.h as f64),
            None => (0.0, 0.0, self.height),
        };
        let rel_x = node.rect.x - parent_x;
        let rel_y = node.rect.y - parent_y;
        let h = node.rect.h.max(0.0) as f64;
        let y = (parent_h - rel_y as f64 - h).max(0.0);
        NSRect::new(
            NSPoint::new(rel_x as f64, y),
            NSSize::new(node.rect.w.max(0.0) as f64, h),
        )
    }

    fn apply_state(&self, view: &Retained<NSView>, node: &NodeSnapshot) {
        view.setFrame(self.frame_for(node));
        let bound_edit = node.kind == Kind::TextInput
            && self.state(|s| s.edits.get(&key_of(view)).map(|e| e.bound)) == Some(true);
        match node.kind {
            Kind::Label | Kind::Image => {
                as_control::<NSTextField>(view).setStringValue(&text_of(&node.text));
            }
            Kind::Button => {
                as_control::<NSButton>(view).setTitle(&text_of(&node.text));
            }
            Kind::Checkbox => {
                let button = as_control::<NSButton>(view);
                button.setTitle(&text_of(&node.text));
                button.setState(if node.checked {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
            }
            Kind::TextInput => {
                if !bound_edit {
                    as_control::<NSTextField>(view).setStringValue(&text_of(&node.text));
                }
            }
            Kind::Slider => {
                as_control::<NSSlider>(view).setDoubleValue(node.value.clamp(0.0, 1.0) * 100.0);
            }
            Kind::Progress => {
                let bar = as_control::<NSProgressIndicator>(view);
                bar.setMinValue(0.0);
                bar.setMaxValue(100.0);
                bar.setIndeterminate(false);
                bar.setDoubleValue(node.value.clamp(0.0, 1.0) * 100.0);
            }
            _ => {}
        }
    }

    fn create_view(&self, node: &NodeSnapshot) -> Retained<NSView> {
        let mtm = self.mtm;
        let sink_obj: &NSObject = &self.sink;
        match node.kind {
            Kind::Container | Kind::Custom => NSView::new(mtm),
            Kind::Label | Kind::Image => {
                let field = NSTextField::new(mtm);
                field.setEditable(false);
                field.setBordered(false);
                field.setDrawsBackground(false);
                field.into_super().into_super()
            }
            Kind::Button | Kind::Checkbox => {
                let button = NSButton::new(mtm);
                if node.kind == Kind::Checkbox {
                    button.setButtonType(NSButtonType::Switch);
                }
                // SAFETY: the host owns the sink for as long as controls live.
                unsafe {
                    button.setTarget(Some(sink_obj));
                    button.setAction(Some(sel!(clicked:)));
                }
                button.into_super().into_super()
            }
            Kind::TextInput => {
                let field = NSTextField::new(mtm);
                field.setEditable(true);
                // SAFETY: the host owns the sink for as long as controls live.
                unsafe {
                    field.setTarget(Some(sink_obj));
                    field.setAction(Some(sel!(textCommitted:)));
                }
                field.into_super().into_super()
            }
            Kind::Slider => {
                let slider = NSSlider::new(mtm);
                slider.setMinValue(0.0);
                slider.setMaxValue(100.0);
                // SAFETY: the host owns the sink for as long as controls live.
                unsafe {
                    slider.setTarget(Some(sink_obj));
                    slider.setAction(Some(sel!(sliderMoved:)));
                }
                slider.into_super().into_super()
            }
            Kind::Progress => {
                let bar = NSProgressIndicator::new(mtm);
                bar.setIndeterminate(false);
                bar.setMinValue(0.0);
                bar.setMaxValue(100.0);
                bar.into_super()
            }
        }
    }
}

impl NativeHost for AppKitHost {
    fn upsert(&mut self, node: &NodeSnapshot) {
        self.rects.insert(node.id, node.rect);
        if let Some(view) = self.map.get(&node.id).cloned() {
            self.apply_state(&view, node);
            return;
        }
        let view = self.create_view(node);
        let parent: Retained<NSView> = node
            .parent
            .and_then(|p| self.map.get(&p).cloned())
            .or_else(|| self.window.contentView())
            .expect("content view");
        view.setFrame(self.frame_for(node));
        parent.addSubview(&view);
        self.register(&view, node);
        self.map.insert(node.id, view.clone());
        self.apply_state(&view, node);
    }

    fn remove(&mut self, id: NodeId) {
        self.rects.remove(&id);
        if let Some(view) = self.map.remove(&id) {
            let key = key_of(&view);
            self.state(|s| {
                s.buttons.remove(&key);
                s.pending.retain(|&pending| pending != id);
                s.edits.remove(&key);
                s.changed.retain(|&changed| changed != id);
                s.sliders.remove(&key);
                s.slider_changed.retain(|&changed| changed != id);
                Some(())
            });
            view.removeFromSuperview();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use irui_core::core::Style;

    fn test_mtm() -> MainThreadMarker {
        // SAFETY: tests run on harness worker threads; the marker is a
        // ZST token with no data, and test AppKit calls are synchronous.
        unsafe { core::mem::transmute(()) }
    }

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

    #[test]
    fn appkit_host_creates_updates_and_removes() {
        let mut host = AppKitHost::new_with_mtm("irui projector test", 320, 200, test_mtm());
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
        let label_key = key_of(host.view_of(2).unwrap());
        let view = as_control::<NSTextField>(host.view_of(2).unwrap());
        assert_eq!(view.stringValue().to_string(), "hello");

        // Update reuses the same view.
        let label2 = snap(
            2,
            Some(1),
            Kind::Label,
            "bye",
            Rect::new(8.0, 8.0, 120.0, 20.0),
        );
        host.upsert(&label2);
        assert_eq!(key_of(host.view_of(2).unwrap()), label_key);
        let view = as_control::<NSTextField>(host.view_of(2).unwrap());
        assert_eq!(view.stringValue().to_string(), "bye");

        host.remove(2);
        assert!(host.view_of(2).is_none());
    }

    #[test]
    fn native_menu_routes_only_registered_commands() {
        let mut host = AppKitHost::new_with_mtm("menu test", 320, 200, test_mtm());
        assert!(host
            .install_menu("File", &[(7, "One"), (7, "Two")])
            .is_err());
        assert!(host.install_menu("File", &[(0, "Invalid")]).is_err());
        assert!(host.install_menu("File", &[(7, "bad\0label")]).is_err());
        host.install_menu("File", &[(7, "Open"), (9, "Exit")])
            .unwrap();
        assert!(host.install_menu("Replacement", &[(1, "X")]).is_err());

        // An unregistered tag is dropped; a registered one drains once.
        let foreign: Retained<NSMenuItem> = unsafe {
            msg_send![NSMenuItem::alloc(host.mtm), initWithTitle: &*text_of("Foreign"), action: std::ptr::null::<NSObject>(), keyEquivalent: &*text_of("")]
        };
        foreign.setTag(42);
        unsafe {
            let _: () = msg_send![&*host.sink, menuClicked: &*foreign];
        }
        assert_eq!(host.next_menu_command(), None);

        let mine: Retained<NSMenuItem> = unsafe {
            msg_send![NSMenuItem::alloc(host.mtm), initWithTitle: &*text_of("Mine"), action: std::ptr::null::<NSObject>(), keyEquivalent: &*text_of("")]
        };
        mine.setTag(9);
        unsafe {
            let _: () = msg_send![&*host.sink, menuClicked: &*mine];
        }
        assert_eq!(host.next_menu_command(), Some(9));
        assert_eq!(host.next_menu_command(), None);
    }

    #[test]
    fn native_button_and_slider_drain_once() {
        let mut host = AppKitHost::new_with_mtm("actions test", 320, 200, test_mtm());
        host.upsert(&snap(
            1,
            None,
            Kind::Button,
            "Click",
            Rect::new(8.0, 8.0, 100.0, 20.0),
        ));
        let mut slider = snap(2, None, Kind::Slider, "", Rect::new(8.0, 40.0, 100.0, 20.0));
        slider.value = 0.5;
        host.upsert(&slider);

        let button = host.view_of(1).unwrap().clone();
        unsafe {
            let _: () = msg_send![&*button, performClick: &*host.sink];
        }
        assert_eq!(host.next_button_click(), Some(1));
        assert_eq!(host.next_button_click(), None);

        let slider_view = as_control::<NSSlider>(host.view_of(2).unwrap());
        slider_view.setDoubleValue(80.0);
        unsafe {
            let _: () = msg_send![&*host.sink, sliderMoved: &*slider_view];
        }
        assert_eq!(host.next_slider_value(), Some((2, 0.8)));
        assert_eq!(host.next_slider_value(), None);
    }
}
