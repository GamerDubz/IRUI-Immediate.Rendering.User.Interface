//! AppKit native host (feature `appkit`, macOS targets only):
//! maps arena snapshots onto live AppKit controls — changed properties
//! only (the projector diffs; this host just applies), mirroring
//! the Win32 host's contract. After a runloop turn,
//! drain button and checkbox activations for `FrameInput::access_click`,
//! committed text edits, and slider values to the app model, and mirror
//! [`AppKitHost::focused_node`] into app focus.
//!
//! shortcut: text edits drain on commit (Enter or focus loss), not per
//! keystroke like Win32 `EN_CHANGE`; switch the event sink to
//! `NSTextFieldDelegate` when per-keystroke delivery is needed.
//! Runtime behaviour is exercised on macOS; everywhere else this module
//! is only type-checked (`cargo check --target x86_64-apple-darwin`).

use crate::{validate_menu, ControlEvents, HostError, NativeHost};
use irui_core::core::{FastMap, NodeId, Rect};
use irui_core::tree::{Kind, NodeSnapshot};
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{
    define_class, msg_send, sel, AnyThread, ClassType, DefinedClass, MainThreadMarker,
    MainThreadOnly, Message,
};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSButton, NSButtonType, NSControlStateValueOff,
    NSControlStateValueOn, NSMenu, NSMenuItem, NSProgressIndicator, NSResponder, NSSlider,
    NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::cell::RefCell;

define_class!(
    // SAFETY: NSObject has no subclassing requirements; EventSink has no Drop.
    #[unsafe(super(NSObject))]
    #[ivars = RefCell<ControlEvents>]
    #[derive(Debug)]
    struct EventSink;

    impl EventSink {
        #[unsafe(method(clicked:))]
        fn clicked(&self, sender: &NSObject) {
            self.ivars().borrow_mut().click(sender as *const NSObject as usize);
        }
        #[unsafe(method(textCommitted:))]
        fn text_committed(&self, sender: &NSTextField) {
            self.ivars().borrow_mut().text_edited(sender as *const NSTextField as *const NSObject as usize);
        }
        #[unsafe(method(menuClicked:))]
        fn menu_clicked(&self, sender: &NSMenuItem) {
            if sender.tag() > 0 {
                self.ivars().borrow_mut().push_menu_id(sender.tag() as u16);
            }
        }
        #[unsafe(method(sliderMoved:))]
        fn slider_moved(&self, sender: &NSSlider) {
            self.ivars().borrow_mut().slider_moved(sender as *const NSSlider as *const NSObject as usize);
        }
    }
);

impl EventSink {
    fn new_sink() -> Retained<Self> {
        let this = Self::alloc().set_ivars(RefCell::new(ControlEvents::default()));
        // SAFETY: `this` has initialized ivars; `init` is NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

fn key_of(view: &NSView) -> usize {
    view as *const NSView as usize
}
fn as_ctrl<T: ClassType + Message>(v: &Retained<NSView>) -> Retained<T> {
    // SAFETY: host only stores views matching their NodeSnapshot::kind.
    unsafe { Retained::cast_unchecked::<T>(v.clone()) }
}
fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

/// Live AppKit widget tree owned by one top-level window.
pub struct AppKitHost {
    mtm: MainThreadMarker,
    window: Retained<NSWindow>,
    sink: Retained<EventSink>,
    menu: Option<(Retained<NSMenu>, Retained<NSMenuItem>)>,
    height: f64,
    map: FastMap<NodeId, Retained<NSView>>,
    rects: FastMap<NodeId, Rect>,
}

impl AppKitHost {
    /// Creates and shows an `NSWindow` of `width` × `height`. Call on the main thread.
    pub fn new(title: &str, width: u32, height: u32) -> Self {
        let mtm = MainThreadMarker::new().expect("AppKit host must be created on the main thread");
        let _ = NSApplication::sharedApplication(mtm);
        let rect = NSRect::new(
            NSPoint::new(100.0, 100.0),
            NSSize::new(width as f64, height as f64),
        );
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable;
        // SAFETY: main-thread designated NSWindow initializer with matching argument types.
        let window: Retained<NSWindow> = unsafe {
            msg_send![NSWindow::alloc(mtm), initWithContentRect: rect, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
        };
        // SAFETY: `Retained` owns the window lifetime, so disable release-on-close.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&ns(title));
        window.makeKeyAndOrderFront(None);
        Self {
            mtm,
            window,
            sink: EventSink::new_sink(),
            menu: None,
            height: height as f64,
            map: FastMap::default(),
            rects: FastMap::default(),
        }
    }

    /// The native view projected for `id`, if any.
    pub fn view_of(&self, id: NodeId) -> Option<&Retained<NSView>> {
        self.map.get(&id)
    }
    /// Take the oldest pending button-class activation after a runloop turn.
    pub fn next_button_click(&mut self) -> Option<NodeId> {
        self.state(|s| s.next_click())
    }
    /// Take the oldest menu command after a runloop turn. Only this host's
    /// registered menu IDs are returned.
    pub fn next_menu_command(&mut self) -> Option<u16> {
        self.state(|s| s.next_menu())
    }

    /// Report this host's first-responder control. Call after a native
    /// focus change and pass the result to the app's `set_focus_by_id`.
    pub fn focused_node(&self) -> Option<NodeId> {
        let resp = self.window.firstResponder()?;
        let key = resp.as_ref() as *const NSResponder as usize;
        self.map
            .iter()
            .find_map(|(&id, v)| (key_of(v) == key).then_some(id))
            .or_else(|| {
                self.state(|s| {
                    s.edits.values().find_map(|e| {
                        let field = as_ctrl::<NSTextField>(self.map.get(&e.id)?);
                        let editor = field.currentEditor()?;
                        let editor: &NSResponder = &editor;
                        std::ptr::eq(editor, &*resp).then_some(e.id)
                    })
                })
            })
    }

    /// Drain the latest committed text for one bound NSTextField. Changes
    /// coalesce per control until drained, like the Win32 host.
    pub fn next_text_edit(&mut self) -> Option<(NodeId, String)> {
        let id = self.state(|s| s.next_edit())?;
        Some((
            id,
            as_ctrl::<NSTextField>(self.map.get(&id)?)
                .stringValue()
                .to_string(),
        ))
    }
    /// Drain the latest native value (0..1) for one changed NSSlider.
    pub fn next_slider_value(&mut self) -> Option<(NodeId, f64)> {
        let id = self.state(|s| s.next_slider())?;
        Some((
            id,
            as_ctrl::<NSSlider>(self.map.get(&id)?)
                .doubleValue()
                .clamp(0.0, 100.0)
                / 100.0,
        ))
    }

    /// Install one menu, mirroring the Win32 host: labels must be nonempty
    /// and NUL-free, and the 1–64 command IDs distinct and nonzero.
    /// Replacement is not supported. Commands arrive as menu item tags.
    pub fn install_menu(&mut self, title: &str, commands: &[(u16, &str)]) -> Result<(), HostError> {
        if self.menu.is_some() {
            return Err(HostError::MenuAlreadyInstalled);
        }
        validate_menu(title, commands)?;
        let app = NSApplication::sharedApplication(self.mtm);
        let mk_menu = |t: &str| -> Retained<NSMenu> {
            // SAFETY: main-thread NSMenu allocation with valid NSString title.
            unsafe { msg_send![NSMenu::alloc(self.mtm), initWithTitle: &*ns(t)] }
        };
        let bar = app.mainMenu().unwrap_or_else(|| {
            let m = mk_menu("");
            app.setMainMenu(Some(&m));
            m
        });
        let sub = mk_menu(title);
        let sink: &NSObject = &self.sink;
        for &(id, label) in commands {
            // SAFETY: main-thread allocation; selector implemented by EventSink owned by host.
            let it = unsafe {
                let it = NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(self.mtm),
                    &ns(label),
                    Some(sel!(menuClicked:)),
                    &ns(""),
                );
                it.setTag(id as isize);
                it.setTarget(Some(sink));
                it
            };
            sub.addItem(&it);
        }
        // SAFETY: main-thread allocation with valid title and no action.
        let top = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm),
                &ns(title),
                None,
                &ns(""),
            )
        };
        top.setSubmenu(Some(&sub));
        bar.addItem(&top);
        self.state(|s| s.menu_ids = commands.iter().map(|&(id, _)| id).collect());
        self.menu = Some((bar, top));
        Ok(())
    }

    /// Bind an NSTextField to its raw app value, not its snapshot display
    /// text. Call after the first snapshot and again when the app changes
    /// the value. Echoing the current value leaves caret and selection
    /// alone; a different value replaces the contents.
    pub fn set_text_input_value(&mut self, id: NodeId, value: &str) -> Result<(), HostError> {
        let view = self.map.get(&id).ok_or(HostError::UnknownNode(id))?;
        let key = key_of(view);
        self.state(|s| {
            s.edits.get_mut(&key)?.bound = false;
            Some(())
        })
        .ok_or(HostError::NotTextInput(id))?;
        let field = as_ctrl::<NSTextField>(view);
        if field.stringValue().to_string() != value {
            field.setStringValue(&ns(value));
        }
        self.state(|s| s.bind_edit(key, id));
        Ok(())
    }

    fn state<T>(&self, f: impl FnOnce(&mut ControlEvents) -> T) -> T {
        f(&mut self.sink.ivars().borrow_mut())
    }

    /// Frame in the superview's coordinate space: snapshot rects are
    /// top-left-origin absolute; mirror the Win32 parent-relative layout
    /// and flip y into AppKit's bottom-left origin.
    fn frame_for(&self, node: &NodeSnapshot) -> NSRect {
        let (px, py, ph) = node
            .parent
            .and_then(|p| self.rects.get(&p))
            .map_or((0.0, 0.0, self.height), |p| (p.x, p.y, p.h as f64));
        let h = node.rect.h.max(0.0) as f64;
        NSRect::new(
            NSPoint::new(
                (node.rect.x - px) as f64,
                (ph - (node.rect.y - py) as f64 - h).max(0.0),
            ),
            NSSize::new(node.rect.w.max(0.0) as f64, h),
        )
    }

    fn apply_state(&self, view: &Retained<NSView>, node: &NodeSnapshot) {
        view.setFrame(self.frame_for(node));
        let bound = node.kind == Kind::TextInput && self.state(|s| s.is_bound_edit(key_of(view)));
        match node.kind {
            Kind::Label | Kind::Image => {
                as_ctrl::<NSTextField>(view).setStringValue(&ns(&node.text))
            }
            Kind::Button => as_ctrl::<NSButton>(view).setTitle(&ns(&node.text)),
            Kind::Checkbox => {
                let b = as_ctrl::<NSButton>(view);
                b.setTitle(&ns(&node.text));
                b.setState(if node.checked {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
            }
            Kind::TextInput if !bound => {
                as_ctrl::<NSTextField>(view).setStringValue(&ns(&node.text))
            }
            Kind::Slider => {
                as_ctrl::<NSSlider>(view).setDoubleValue(node.value.clamp(0.0, 1.0) * 100.0)
            }
            Kind::Progress => {
                let p = as_ctrl::<NSProgressIndicator>(view);
                p.setMinValue(0.0);
                p.setMaxValue(100.0);
                p.setIndeterminate(false);
                p.setDoubleValue(node.value.clamp(0.0, 1.0) * 100.0);
            }
            _ => {}
        }
    }

    fn create_view(&self, node: &NodeSnapshot) -> Retained<NSView> {
        let (mtm, sink): (MainThreadMarker, &NSObject) = (self.mtm, &self.sink);
        match node.kind {
            Kind::Container | Kind::Custom => NSView::new(mtm),
            Kind::Label | Kind::Image => {
                let f = NSTextField::new(mtm);
                f.setEditable(false);
                f.setBordered(false);
                f.setDrawsBackground(false);
                f.into_super().into_super()
            }
            Kind::Button | Kind::Checkbox => {
                let b = NSButton::new(mtm);
                if node.kind == Kind::Checkbox {
                    b.setButtonType(NSButtonType::Switch);
                }
                // SAFETY: host owns `sink` for as long as controls live.
                unsafe {
                    b.setTarget(Some(sink));
                    b.setAction(Some(sel!(clicked:)));
                }
                b.into_super().into_super()
            }
            Kind::TextInput => {
                let f = NSTextField::new(mtm);
                f.setEditable(true);
                if let Some(c) = f.cell() {
                    c.setSendsActionOnEndEditing(true);
                }
                // SAFETY: host owns `sink` for as long as controls live.
                unsafe {
                    f.setTarget(Some(sink));
                    f.setAction(Some(sel!(textCommitted:)));
                }
                f.into_super().into_super()
            }
            Kind::Slider => {
                let s = NSSlider::new(mtm);
                s.setMinValue(0.0);
                s.setMaxValue(100.0);
                // SAFETY: host owns `sink` for as long as controls live.
                unsafe {
                    s.setTarget(Some(sink));
                    s.setAction(Some(sel!(sliderMoved:)));
                }
                s.into_super().into_super()
            }
            Kind::Progress => {
                let p = NSProgressIndicator::new(mtm);
                p.setIndeterminate(false);
                p.setMinValue(0.0);
                p.setMaxValue(100.0);
                p.into_super()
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
        let parent = node
            .parent
            .and_then(|p| self.map.get(&p).cloned())
            .or_else(|| self.window.contentView())
            .expect("content view");
        view.setFrame(self.frame_for(node));
        parent.addSubview(&view);
        self.state(|s| s.register(key_of(&view), node.kind, node.id));
        self.map.insert(node.id, view.clone());
        self.apply_state(&view, node);
    }

    fn remove(&mut self, id: NodeId) {
        self.rects.remove(&id);
        if let Some(view) = self.map.remove(&id) {
            self.state(|s| s.remove(key_of(&view), id));
            view.removeFromSuperview();
        }
    }
}

impl Drop for AppKitHost {
    fn drop(&mut self) {
        if let Some((bar, item)) = &self.menu {
            if bar.indexOfItem(item) >= 0 {
                bar.removeItem(item);
            }
        }
        self.window.close();
    }
}
