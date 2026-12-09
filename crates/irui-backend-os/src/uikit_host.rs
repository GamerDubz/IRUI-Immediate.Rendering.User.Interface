//! UIKit native host (feature `uikit`, iOS/tvOS targets only): maps arena
//! snapshots onto live UIKit controls — changed properties only (the
//! projector diffs; this host just applies), mirroring
//! the AppKit host's contract. After a runloop turn,
//! drain button/switch activations for `FrameInput::access_click`, text
//! edits, and slider values to the app model, and mirror
//! [`UIKitHost::focused_node`] into app focus. UIKit coordinates are
//! top-left origin, so no y-flip is needed (unlike AppKit).
//!
//! Differences from the desktop hosts: Checkbox projects to `UISwitch`,
//! text edits drain per keystroke (`editingChanged`) rather than on
//! commit, and there is no menu-bar surface to project menus onto.
//! CI type-checks this module for iOS (`cargo check --target aarch64-apple-ios`).

use crate::{relative_rect, ControlEvents, HostError, NativeHost};
use irui_core::core::{FastMap, NodeId};
use irui_core::tree::{Kind, NodeSnapshot};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{
    define_class, msg_send, sel, AnyThread, ClassType, DefinedClass, MainThreadMarker,
    MainThreadOnly, Message,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_ui_kit::{
    UIButton, UIButtonType, UIControlEvents, UIControlState, UILabel, UIProgressView, UISlider,
    UISwitch, UITextField, UIView, UIViewController, UIWindow,
};
use std::cell::RefCell;

define_class!(
    // SAFETY: NSObject has no subclassing requirements; EventSink has no Drop.
    #[unsafe(super(NSObject))]
    #[ivars = RefCell<ControlEvents>]
    #[derive(Debug)]
    struct EventSink;

    impl EventSink {
        #[unsafe(method(clicked:))]
        fn clicked(&self, s: &AnyObject) {
            self.ivars().borrow_mut().click(s as *const AnyObject as usize);
        }
        #[unsafe(method(textChanged:))]
        fn text_changed(&self, s: &UITextField) {
            self.ivars().borrow_mut().text_edited(s as *const UITextField as *const AnyObject as usize);
        }
        #[unsafe(method(sliderMoved:))]
        fn slider_moved(&self, s: &UISlider) {
            self.ivars().borrow_mut().slider_moved(s as *const UISlider as *const AnyObject as usize);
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

fn key_of(view: &UIView) -> usize {
    view as *const UIView as usize
}
fn as_ctrl<T: ClassType + Message>(v: &Retained<UIView>) -> Retained<T> {
    // SAFETY: host only stores views matching their NodeSnapshot::kind.
    unsafe { Retained::cast_unchecked::<T>(v.clone()) }
}
fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}
fn field_text(f: &UITextField) -> String {
    f.text().map(|t| t.to_string()).unwrap_or_default()
}

/// Live UIKit widget tree owned by one top-level window.
pub struct UIKitHost {
    mtm: MainThreadMarker,
    _window: Retained<UIWindow>,
    _root_controller: Retained<UIViewController>,
    sink: Retained<EventSink>,
    root: Retained<UIView>,
    map: FastMap<NodeId, Retained<UIView>>,
    origins: FastMap<NodeId, (f32, f32)>,
}

impl UIKitHost {
    /// Creates a key window with a root view of `width` × `height` (the title is unused on iOS). Call on the main thread.
    pub fn new(_title: &str, width: u32, height: u32) -> Self {
        let mtm = MainThreadMarker::new().expect("UIKit host must be created on the main thread");
        let frame = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(f64::from(width), f64::from(height)),
        );
        // SAFETY: main-thread designated UIWindow initializer taking CGRect.
        let window: Retained<UIWindow> =
            unsafe { msg_send![UIWindow::alloc(mtm), initWithFrame: frame] };
        let (rc, root) = (UIViewController::new(mtm), UIView::new(mtm));
        rc.setView(Some(&root));
        window.setRootViewController(Some(&rc));
        window.makeKeyAndVisible();
        Self {
            mtm,
            _window: window,
            _root_controller: rc,
            sink: EventSink::new_sink(),
            root,
            map: FastMap::default(),
            origins: FastMap::default(),
        }
    }

    /// The native view projected for `id`, if any.
    pub fn view_of(&self, id: NodeId) -> Option<&Retained<UIView>> {
        self.map.get(&id)
    }
    /// Report this host's first-responder control. Call after a native
    /// focus change and pass the result to the app's `set_focus_by_id`.
    pub fn focused_node(&self) -> Option<NodeId> {
        self.map
            .iter()
            .find_map(|(&id, v)| v.isFirstResponder().then_some(id))
    }
    /// Take the oldest pending button/switch activation after a runloop turn.
    pub fn next_button_click(&mut self) -> Option<NodeId> {
        self.state(|s| s.next_click())
    }
    /// Drain the latest text for one bound UITextField. Changes coalesce
    /// per control until drained, like the desktop hosts.
    pub fn next_text_edit(&mut self) -> Option<(NodeId, String)> {
        let id = self.state(|s| s.next_edit())?;
        Some((id, field_text(&as_ctrl::<UITextField>(self.map.get(&id)?))))
    }
    /// Drain the latest native value (0..1) for one changed UISlider.
    pub fn next_slider_value(&mut self) -> Option<(NodeId, f64)> {
        let id = self.state(|s| s.next_slider())?;
        Some((
            id,
            f64::from(as_ctrl::<UISlider>(self.map.get(&id)?).value()).clamp(0.0, 100.0) / 100.0,
        ))
    }

    /// Bind a UITextField to its raw app value, not its snapshot display
    /// text. Call after the first snapshot and again when the app changes
    /// the value. Echoing the current value leaves caret and selection
    /// alone; a different value replaces the contents.
    pub fn set_text_input_value(&mut self, id: NodeId, value: &str) -> Result<(), HostError> {
        let view = self.map.get(&id).ok_or(HostError::UnknownNode(id))?;
        let key = key_of(view);
        if !self.state(|s| s.edits.contains_key(&key)) {
            return Err(HostError::NotTextInput(id));
        }
        let f = as_ctrl::<UITextField>(view);
        if field_text(&f) != value {
            f.setText(Some(&ns(value)));
        }
        self.state(|s| s.bind_edit(key, id));
        Ok(())
    }

    fn state<T>(&self, f: impl FnOnce(&mut ControlEvents) -> T) -> T {
        f(&mut self.sink.ivars().borrow_mut())
    }

    fn frame_for(&self, node: &NodeSnapshot) -> NSRect {
        let r = relative_rect(&self.origins, node);
        NSRect::new(
            NSPoint::new(f64::from(r.x), f64::from(r.y)),
            NSSize::new(f64::from(r.w.max(0.0)), f64::from(r.h.max(0.0))),
        )
    }

    fn apply_state(&self, view: &Retained<UIView>, node: &NodeSnapshot) {
        view.setFrame(self.frame_for(node));
        let bound = node.kind == Kind::TextInput && self.state(|s| s.is_bound_edit(key_of(view)));
        match node.kind {
            Kind::Label | Kind::Image => as_ctrl::<UILabel>(view).setText(Some(&ns(&node.text))),
            Kind::Button => as_ctrl::<UIButton>(view)
                .setTitle_forState(Some(&ns(&node.text)), UIControlState::Normal),
            Kind::Checkbox => as_ctrl::<UISwitch>(view).setOn(node.checked),
            Kind::TextInput if !bound => {
                as_ctrl::<UITextField>(view).setText(Some(&ns(&node.text)))
            }
            Kind::Slider => {
                as_ctrl::<UISlider>(view).setValue((node.value.clamp(0.0, 1.0) * 100.0) as f32)
            }
            Kind::Progress => {
                as_ctrl::<UIProgressView>(view).setProgress(node.value.clamp(0.0, 1.0) as f32)
            }
            _ => {}
        }
    }

    fn create_view(&self, node: &NodeSnapshot) -> Retained<UIView> {
        let (mtm, sink): (MainThreadMarker, &AnyObject) = (self.mtm, &self.sink);
        macro_rules! wire {
            ($c:expr, $sel:ident, $ev:ident) => {{
                let c = $c;
                // SAFETY: host owns `sink` strongly for control lifetime; selector matches EventSink.
                unsafe { c.addTarget_action_forControlEvents(Some(sink), sel!($sel:), UIControlEvents::$ev) };
                c.into_super().into_super()
            }};
        }
        match node.kind {
            Kind::Container | Kind::Custom => UIView::new(mtm),
            Kind::Label | Kind::Image => UILabel::new(mtm).into_super(),
            Kind::Button => wire!(
                UIButton::buttonWithType(UIButtonType::System, mtm),
                clicked,
                TouchUpInside
            ),
            Kind::Checkbox => wire!(UISwitch::new(mtm), clicked, ValueChanged),
            Kind::TextInput => wire!(UITextField::new(mtm), textChanged, EditingChanged),
            Kind::Slider => {
                let s = UISlider::new(mtm);
                s.setMinimumValue(0.0);
                s.setMaximumValue(100.0);
                wire!(s, sliderMoved, ValueChanged)
            }
            Kind::Progress => UIProgressView::new(mtm).into_super(),
        }
    }
}

impl NativeHost for UIKitHost {
    fn upsert(&mut self, node: &NodeSnapshot) {
        self.origins.insert(node.id, (node.rect.x, node.rect.y));
        if let Some(view) = self.map.get(&node.id).cloned() {
            self.apply_state(&view, node);
            return;
        }
        let view = self.create_view(node);
        let parent = node
            .parent
            .and_then(|p| self.map.get(&p).cloned())
            .unwrap_or_else(|| self.root.clone());
        view.setFrame(self.frame_for(node));
        parent.addSubview(&view);
        self.state(|s| s.register(key_of(&view), node.kind, node.id));
        self.map.insert(node.id, view.clone());
        self.apply_state(&view, node);
    }

    fn remove(&mut self, id: NodeId) {
        self.origins.remove(&id);
        if let Some(view) = self.map.remove(&id) {
            self.state(|s| s.remove(key_of(&view), id));
            view.removeFromSuperview();
        }
    }
}
