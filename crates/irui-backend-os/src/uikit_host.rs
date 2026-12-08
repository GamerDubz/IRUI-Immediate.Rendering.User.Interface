//! UIKit native host (feature `uikit`, iOS/tvOS targets only): maps arena
//! snapshots onto live UIKit controls — changed properties only (the
//! projector diffs; this host just applies), mirroring
//! [`crate::apple_host::AppKitHost`]'s contract. After a runloop turn,
//! drain button/switch activations for `FrameInput::access_click`, text
//! edits, and slider values to the app model, and mirror
//! [`UIKitHost::focused_node`] into app focus. UIKit coordinates are
//! top-left origin, so no y-flip is needed (unlike AppKit).
//!
//! Differences from the desktop hosts: Checkbox projects to `UISwitch`,
//! text edits drain per keystroke (`editingChanged`) rather than on
//! commit, and there is no menu-bar surface to project menus onto.
//! Runtime behaviour is exercised on iOS/tvOS; everywhere else this
//! module is only type-checked (`cargo check --target aarch64-apple-ios`).

use crate::NativeHost;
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
        fn clicked(&self, sender: &AnyObject) {
            let key = sender as *const AnyObject as usize;
            let mut state = self.ivars().borrow_mut();
            if let Some(&id) = state.buttons.get(&key) {
                if state.pending.len() < MAX_PENDING {
                    state.pending.push_back(id);
                }
            }
        }

        #[unsafe(method(textChanged:))]
        fn text_changed(&self, sender: &UITextField) {
            let key = sender as *const UITextField as *const AnyObject as usize;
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

        #[unsafe(method(sliderMoved:))]
        fn slider_moved(&self, sender: &UISlider) {
            let key = sender as *const UISlider as *const AnyObject as usize;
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

fn key_of(view: &UIView) -> usize {
    view as *const UIView as usize
}

/// Views are stored erased to `UIView`; the snapshot kind says which
/// concrete control is really there, so this cast cannot lie.
fn as_control<T: ClassType + Message>(view: &Retained<UIView>) -> Retained<T> {
    unsafe { Retained::cast_unchecked::<T>(view.clone()) }
}

fn text_of(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn field_text(field: &UITextField) -> String {
    field.text().map(|t| t.to_string()).unwrap_or_default()
}

/// Live UIKit widget tree owned by one top-level window.
/// Create and use on the main thread, like the views it owns.
pub struct UIKitHost {
    #[allow(dead_code)]
    mtm: MainThreadMarker,
    #[allow(dead_code)] // retained for the host's lifetime; never read directly
    window: Retained<UIWindow>,
    #[allow(dead_code)]
    root_controller: Retained<UIViewController>,
    sink: Retained<EventSink>,
    root: Retained<UIView>,
    map: FastMap<NodeId, Retained<UIView>>,
    origins: FastMap<NodeId, (f32, f32)>,
}

impl UIKitHost {
    pub fn new(title: &str, width: u32, height: u32) -> Self {
        let mtm = MainThreadMarker::new().expect("UIKit host must be created on the main thread");
        Self::new_with_mtm(title, width, height, mtm)
    }

    fn new_with_mtm(title: &str, width: u32, height: u32, mtm: MainThreadMarker) -> Self {
        let _ = title; // UIKit windows are titled by their scene, not an API call.
        let sink = EventSink::new_sink();
        let frame = NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(f64::from(width), f64::from(height)),
        );
        // initWithFrame: is behind an objc2-ui-kit feature; msg_send! needs none.
        let window: Retained<UIWindow> =
            unsafe { msg_send![UIWindow::alloc(mtm), initWithFrame: frame] };
        let root_controller = UIViewController::new(mtm);
        let root = UIView::new(mtm);
        root_controller.setView(Some(&root));
        window.setRootViewController(Some(&root_controller));
        window.makeKeyAndVisible();
        Self {
            mtm,
            window,
            root_controller,
            sink,
            root,
            map: FastMap::default(),
            origins: FastMap::default(),
        }
    }

    pub fn view_of(&self, id: NodeId) -> Option<&Retained<UIView>> {
        self.map.get(&id)
    }

    /// Report this host's first-responder control. Call after a native
    /// focus change and pass the result to the app's `set_focus_by_id`.
    pub fn focused_node(&self) -> Option<NodeId> {
        self.map
            .iter()
            .find_map(|(&id, view)| view.isFirstResponder().then_some(id))
    }

    /// Take the oldest pending button/switch activation after a runloop turn.
    pub fn next_button_click(&mut self) -> Option<NodeId> {
        self.state(|s| s.pending.pop_front())
    }

    /// Drain the latest text for one bound UITextField. Changes coalesce
    /// per control until drained, like the desktop hosts.
    pub fn next_text_edit(&mut self) -> Option<(NodeId, String)> {
        let id = self.state(|s| s.changed.pop_front())?;
        let view = as_control::<UITextField>(self.map.get(&id)?);
        Some((id, field_text(&view)))
    }

    /// Drain the latest native value (0..1) for one changed UISlider.
    pub fn next_slider_value(&mut self) -> Option<(NodeId, f64)> {
        let id = self.state(|s| s.slider_changed.pop_front())?;
        let view = as_control::<UISlider>(self.map.get(&id)?);
        let pos = f64::from(view.value()).clamp(0.0, 100.0);
        Some((id, pos / 100.0))
    }

    /// Bind a UITextField to its raw app value, not its snapshot display
    /// text. Call after the first snapshot and again when the app changes
    /// the value. Echoing the current value leaves caret and selection
    /// alone; a different value replaces the contents.
    pub fn set_text_input_value(&mut self, id: NodeId, value: &str) -> Result<(), String> {
        let view = self.map.get(&id).ok_or("unknown node")?;
        let field = as_control::<UITextField>(view);
        let key = key_of(view);
        let same = field_text(&field) == value;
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
        // Programmatic setText sends no editingChanged, so no echo queue.
        field.setText(Some(&text_of(value)));
        self.state(|s| {
            if let Some(edit) = s.edits.get_mut(&key) {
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

    fn register(&self, view: &Retained<UIView>, node: &NodeSnapshot) {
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

    fn frame_for(&self, node: &NodeSnapshot) -> NSRect {
        let (parent_x, parent_y) = node
            .parent
            .and_then(|p| self.origins.get(&p))
            .copied()
            .unwrap_or_default();
        NSRect::new(
            NSPoint::new(
                f64::from(node.rect.x - parent_x),
                f64::from(node.rect.y - parent_y),
            ),
            NSSize::new(
                f64::from(node.rect.w.max(0.0)),
                f64::from(node.rect.h.max(0.0)),
            ),
        )
    }

    fn apply_state(&self, view: &Retained<UIView>, node: &NodeSnapshot) {
        view.setFrame(self.frame_for(node));
        let bound_edit = node.kind == Kind::TextInput
            && self.state(|s| s.edits.get(&key_of(view)).map(|e| e.bound)) == Some(true);
        match node.kind {
            Kind::Label | Kind::Image => {
                as_control::<UILabel>(view).setText(Some(&text_of(&node.text)));
            }
            Kind::Button => {
                as_control::<UIButton>(view)
                    .setTitle_forState(Some(&text_of(&node.text)), UIControlState::Normal);
            }
            Kind::Checkbox => {
                as_control::<UISwitch>(view).setOn(node.checked);
            }
            Kind::TextInput => {
                if !bound_edit {
                    as_control::<UITextField>(view).setText(Some(&text_of(&node.text)));
                }
            }
            Kind::Slider => {
                // Programmatic setValue sends no action, so no echo queue.
                as_control::<UISlider>(view).setValue((node.value.clamp(0.0, 1.0) * 100.0) as f32);
            }
            Kind::Progress => {
                as_control::<UIProgressView>(view).setProgress(node.value.clamp(0.0, 1.0) as f32);
            }
            _ => {}
        }
    }

    fn create_view(&self, node: &NodeSnapshot) -> Retained<UIView> {
        let mtm = self.mtm;
        let sink_obj: &AnyObject = &self.sink;
        // SAFETY: the host owns the sink for as long as controls live;
        // addTarget does not retain its target (weak), hence the host
        // holding the only strong reference in `sink`.
        match node.kind {
            Kind::Container | Kind::Custom => UIView::new(mtm),
            Kind::Label | Kind::Image => UILabel::new(mtm).into_super(),
            Kind::Button => {
                let button = UIButton::buttonWithType(UIButtonType::System, mtm);
                unsafe {
                    button.addTarget_action_forControlEvents(
                        Some(sink_obj),
                        sel!(clicked:),
                        UIControlEvents::TouchUpInside,
                    );
                }
                button.into_super().into_super()
            }
            Kind::Checkbox => {
                let switch = UISwitch::new(mtm);
                unsafe {
                    switch.addTarget_action_forControlEvents(
                        Some(sink_obj),
                        sel!(clicked:),
                        UIControlEvents::ValueChanged,
                    );
                }
                switch.into_super().into_super()
            }
            Kind::TextInput => {
                let field = UITextField::new(mtm);
                unsafe {
                    field.addTarget_action_forControlEvents(
                        Some(sink_obj),
                        sel!(textChanged:),
                        UIControlEvents::EditingChanged,
                    );
                }
                field.into_super().into_super()
            }
            Kind::Slider => {
                let slider = UISlider::new(mtm);
                slider.setMinimumValue(0.0);
                slider.setMaximumValue(100.0);
                unsafe {
                    slider.addTarget_action_forControlEvents(
                        Some(sink_obj),
                        sel!(sliderMoved:),
                        UIControlEvents::ValueChanged,
                    );
                }
                slider.into_super().into_super()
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
        let parent: Retained<UIView> = node
            .parent
            .and_then(|p| self.map.get(&p).cloned())
            .unwrap_or_else(|| self.root.clone());
        view.setFrame(self.frame_for(node));
        parent.addSubview(&view);
        self.register(&view, node);
        self.map.insert(node.id, view.clone());
        self.apply_state(&view, node);
    }

    fn remove(&mut self, id: NodeId) {
        self.origins.remove(&id);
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
    use irui_core::core::{Rect, Style};

    fn test_mtm() -> MainThreadMarker {
        // SAFETY: tests run on harness worker threads; the marker is a
        // ZST token with no data, and test UIKit calls are synchronous.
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
    fn uikit_host_creates_updates_and_removes() {
        let mut host = UIKitHost::new_with_mtm("irui projector test", 320, 200, test_mtm());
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
        let view = as_control::<UILabel>(host.view_of(2).unwrap());
        assert_eq!(view.text().map(|t| t.to_string()).as_deref(), Some("hello"));

        let label2 = snap(
            2,
            Some(1),
            Kind::Label,
            "bye",
            Rect::new(8.0, 8.0, 120.0, 20.0),
        );
        host.upsert(&label2);
        assert_eq!(key_of(host.view_of(2).unwrap()), label_key);
        let view = as_control::<UILabel>(host.view_of(2).unwrap());
        assert_eq!(view.text().map(|t| t.to_string()).as_deref(), Some("bye"));

        host.remove(2);
        assert!(host.view_of(2).is_none());
    }

    #[test]
    fn native_button_and_slider_drain_once() {
        let mut host = UIKitHost::new_with_mtm("actions test", 320, 200, test_mtm());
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
        // Applying the initial slider value must not queue an event.
        assert_eq!(host.next_slider_value(), None);

        let button = host.view_of(1).unwrap().clone();
        unsafe {
            let _: () = msg_send![&*host.sink, clicked: &*button];
        }
        assert_eq!(host.next_button_click(), Some(1));
        assert_eq!(host.next_button_click(), None);

        let slider_view = as_control::<UISlider>(host.view_of(2).unwrap());
        slider_view.setValue(80.0);
        unsafe {
            let _: () = msg_send![&*host.sink, sliderMoved: &*slider_view];
        }
        assert_eq!(host.next_slider_value(), Some((2, 0.8)));
        assert_eq!(host.next_slider_value(), None);
    }
}
