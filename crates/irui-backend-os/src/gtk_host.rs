//! GTK4 native host (feature `gtk`, Linux targets only): maps arena
//! snapshots onto live GTK widgets — changed properties only (the
//! projector diffs; this host just applies), mirroring
//! the Win32 host's contract. After a main-loop turn,
//! drain button and checkbox activations for `FrameInput::access_click`,
//! text edits, and slider values to the app model, and mirror
//! [`GtkHost::focused_node`] into app focus.
//!
//! shortcut: this binds a hand-written FFI subset of libgtk-4 instead of
//! gtk4-rs, so it type-checks anywhere (`cargo check --target
//! x86_64-unknown-linux-gnu`) without system GTK headers; swap in gtk4-rs
//! bindings when a Linux host can verify them. Runtime behaviour is
//! exercised on Linux; everywhere else this module is only type-checked.
//! Menus use the model-based `GtkPopoverMenuBar` + `GSimpleActionGroup`
//! (the `GtkMenuBar` widget family was removed from current libgtk-4).

use crate::NativeHost;
use irui_core::core::{FastMap, NodeId, Rect};
use irui_core::tree::{Kind, NodeSnapshot};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_double, c_int, c_ulong, c_void};

#[repr(C)]
pub struct GtkWidget {
    _opaque: [u8; 0],
}

type Widget = *mut GtkWidget;

const GTK_ORIENTATION_HORIZONTAL: c_int = 0;
const GTK_ORIENTATION_VERTICAL: c_int = 1;
const MAX_PENDING_CLICKS: usize = 64;

#[allow(non_camel_case_types)]
mod ffi {
    use super::{c_char, c_double, c_int, c_ulong, c_void, GtkWidget};
    type Widget = *mut GtkWidget;

    #[link(name = "gtk-4")]
    unsafe extern "C" {
        pub fn gtk_init();
        pub fn gtk_window_new() -> Widget;
        pub fn gtk_window_set_title(window: Widget, title: *const c_char);
        pub fn gtk_window_set_default_size(window: Widget, width: c_int, height: c_int);
        pub fn gtk_window_set_hide_on_close(window: Widget, setting: c_int);
        pub fn gtk_window_set_child(window: Widget, child: Widget);
        pub fn gtk_window_get_focus(window: Widget) -> Widget;
        pub fn gtk_window_present(window: Widget);
        pub fn gtk_window_destroy(window: Widget);
        #[cfg(test)]
        pub fn gtk_window_close(window: Widget);
        pub fn gtk_fixed_new() -> Widget;
        pub fn gtk_fixed_put(fixed: Widget, widget: Widget, x: c_double, y: c_double);
        pub fn gtk_fixed_move(fixed: Widget, widget: Widget, x: c_double, y: c_double);
        pub fn gtk_fixed_remove(fixed: Widget, widget: Widget);
        pub fn gtk_label_new(text: *const c_char) -> Widget;
        pub fn gtk_label_set_text(label: Widget, text: *const c_char);
        pub fn gtk_button_new_with_label(text: *const c_char) -> Widget;
        pub fn gtk_button_set_label(button: Widget, text: *const c_char);
        pub fn gtk_check_button_new_with_label(text: *const c_char) -> Widget;
        pub fn gtk_check_button_set_label(button: Widget, text: *const c_char);
        pub fn gtk_check_button_set_active(button: Widget, active: c_int);
        pub fn gtk_entry_new() -> Widget;
        // GtkEntry text accessors moved to the GtkEditable interface.
        pub fn gtk_editable_set_text(editable: Widget, text: *const c_char);
        pub fn gtk_editable_get_text(editable: Widget) -> *const c_char;
        pub fn gtk_scale_new(orientation: c_int, adjustment: *mut c_void) -> Widget;
        pub fn gtk_scale_set_draw_value(scale: Widget, draw_value: c_int);
        pub fn gtk_adjustment_new(
            value: c_double,
            lower: c_double,
            upper: c_double,
            step_increment: c_double,
            page_increment: c_double,
            page_size: c_double,
        ) -> *mut c_void;
        pub fn gtk_range_set_value(range: Widget, value: c_double);
        pub fn gtk_range_get_value(range: Widget) -> c_double;
        pub fn gtk_progress_bar_new() -> Widget;
        pub fn gtk_progress_bar_set_fraction(bar: Widget, fraction: c_double);
        pub fn gtk_progress_bar_set_show_text(bar: Widget, show_text: c_int);
        pub fn gtk_widget_set_size_request(widget: Widget, width: c_int, height: c_int);
        pub fn gtk_widget_set_vexpand(widget: Widget, expand: c_int);
        #[cfg(test)]
        pub fn gtk_widget_grab_focus(widget: Widget) -> c_int;
        #[cfg(test)]
        pub fn gtk_editable_insert_text(
            editable: Widget,
            text: *const c_char,
            length: c_int,
            position: *mut c_int,
        );
        #[cfg(test)]
        pub fn gtk_editable_select_region(editable: Widget, start: c_int, end: c_int);
        #[cfg(test)]
        pub fn gtk_editable_get_selection_bounds(
            editable: Widget,
            start: *mut c_int,
            end: *mut c_int,
        ) -> c_int;
        #[cfg(test)]
        pub fn gtk_widget_activate_action_variant(
            widget: Widget,
            name: *const c_char,
            arguments: *mut c_void,
        ) -> c_int;
        pub fn gtk_box_new(orientation: c_int, spacing: c_int) -> Widget;
        pub fn gtk_box_append(bx: Widget, child: Widget);
        pub fn gtk_box_prepend(bx: Widget, child: Widget);
        pub fn gtk_popover_menu_bar_new_from_model(model: *mut c_void) -> Widget;
        pub fn gtk_widget_insert_action_group(
            widget: Widget,
            prefix: *const c_char,
            group: *mut c_void,
        );
        pub fn gtk_widget_get_parent(widget: Widget) -> Widget;
        pub fn gtk_widget_get_root(widget: Widget) -> Widget;
    }

    #[link(name = "gobject-2.0")]
    unsafe extern "C" {
        pub fn g_object_ref_sink(object: *mut c_void) -> *mut c_void;
        pub fn g_object_unref(object: *mut c_void);
        pub fn g_signal_connect_data(
            instance: *mut c_void,
            signal: *const c_char,
            handler: *mut c_void,
            data: *mut c_void,
            destroy_data: *const c_void,
            connect_flags: c_int,
        ) -> c_ulong;
        #[cfg(test)]
        pub fn g_signal_emit_by_name(instance: *mut c_void, signal: *const c_char, ...);
    }

    #[link(name = "gio-2.0")]
    unsafe extern "C" {
        pub fn g_menu_new() -> *mut c_void;
        pub fn g_menu_append(
            menu: *mut c_void,
            label: *const c_char,
            detailed_action: *const c_char,
        );
        pub fn g_menu_append_submenu(menu: *mut c_void, label: *const c_char, submenu: *mut c_void);
        pub fn g_simple_action_new(
            name: *const c_char,
            parameter_type: *const c_void,
        ) -> *mut c_void;
        pub fn g_simple_action_group_new() -> *mut c_void;
        // GSimpleActionGroup is a GActionMap; add_action lives there.
        pub fn g_action_map_add_action(map: *mut c_void, action: *mut c_void);
    }
}

#[derive(Default)]
struct Input {
    buttons: FastMap<usize, NodeId>,
    pending: VecDeque<NodeId>,
    edits: FastMap<usize, Edit>,
    changed: VecDeque<Widget>,
    sliders: FastMap<usize, NodeId>,
    slider_changed: VecDeque<Widget>,
    menu_actions: FastMap<usize, u16>,
    menu_pending: VecDeque<u16>,
    menu_installed: bool,
}

struct Edit {
    id: NodeId,
    bound: bool,
}

// GTK invokes signal handlers on its owning main thread. Keep input state
// outside the host so a synchronous callback cannot alias &mut self.
thread_local! {
    static INPUT: RefCell<FastMap<usize, Input>> = RefCell::default();
    static SUPPRESS: Cell<u32> = const { Cell::new(0) };
}

/// Setting entry text or range values from the host emits the same signals
/// a user drag would; hold this guard around those calls so they never
/// echo back into the drain queues.
struct SuppressGuard;

impl SuppressGuard {
    fn new() -> Self {
        SUPPRESS.with(|s| s.set(s.get() + 1));
        Self
    }
}

impl Drop for SuppressGuard {
    fn drop(&mut self) {
        SUPPRESS.with(|s| s.set(s.get() - 1));
    }
}

fn suppressed() -> bool {
    SUPPRESS.with(|s| s.get() > 0)
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

fn widget_key(widget: Widget) -> usize {
    widget as usize
}

fn with_input<T>(widget: Widget, f: impl FnOnce(&mut Input) -> Option<T>) -> Option<T> {
    // SAFETY: `widget` is a live GtkWidget delivered by a GTK signal or owned by a host.
    let root = unsafe { ffi::gtk_widget_get_root(widget) };
    if root.is_null() {
        return None;
    }
    INPUT.with(|input| f(input.borrow_mut().get_mut(&(root as usize))?))
}

unsafe extern "C" fn on_clicked(widget: Widget, _data: *mut c_void) {
    if suppressed() {
        return;
    }
    with_input(widget, |input| {
        if let Some(&id) = input.buttons.get(&widget_key(widget)) {
            if input.pending.len() < MAX_PENDING_CLICKS {
                input.pending.push_back(id);
            }
        }
        Some(())
    });
}

unsafe extern "C" fn on_entry_changed(widget: Widget, _data: *mut c_void) {
    if suppressed() {
        return;
    }
    with_input(widget, |input| {
        if input
            .edits
            .get(&widget_key(widget))
            .is_some_and(|edit| edit.bound)
            && !input.changed.contains(&widget)
        {
            // Keep one notification per live control, like the Win32 host.
            input.changed.push_back(widget);
        }
        Some(())
    });
}

unsafe extern "C" fn on_value_changed(widget: Widget, _data: *mut c_void) {
    if suppressed() {
        return;
    }
    with_input(widget, |input| {
        if input.sliders.contains_key(&widget_key(widget))
            && !input.slider_changed.contains(&widget)
        {
            input.slider_changed.push_back(widget);
        }
        Some(())
    });
}

// GAction "activate" has no widget back-reference: find the owning
// host input by scanning registered action pointers.
unsafe extern "C" fn on_action_activate(
    action: *mut c_void,
    _param: *mut c_void,
    _data: *mut c_void,
) {
    INPUT.with(|input| {
        let mut inputs = input.borrow_mut();
        for host_input in inputs.values_mut() {
            if let Some(&command) = host_input.menu_actions.get(&(action as usize)) {
                if host_input.menu_pending.len() < MAX_PENDING_CLICKS {
                    host_input.menu_pending.push_back(command);
                }
                return;
            }
        }
    });
}

fn connect(widget: Widget, signal: &str, handler: *mut c_void) {
    let signal = cstr(signal);
    // SAFETY: `widget` is a live GObject, `signal` is NUL-terminated and outlives the call, and
    // `handler` is an `extern "C"` function whose signature matches the signal.
    unsafe {
        ffi::g_signal_connect_data(
            widget as *mut c_void,
            signal.as_ptr(),
            handler,
            std::ptr::null_mut(),
            std::ptr::null(),
            0,
        );
    }
}

fn read_entry_text(entry: Widget) -> Option<String> {
    // SAFETY: `entry` is a live GtkEditable owned by this host.
    let ptr = unsafe { ffi::gtk_editable_get_text(entry) };
    if ptr.is_null() {
        return None;
    }
    Some(
        // SAFETY: GTK returned a non-null, NUL-terminated string that stays valid until the entry text
        // changes; it is copied before any further GTK call.
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// Live GTK widget tree owned by one top-level window.
/// Create and use on the GTK main thread, like the widgets it owns.
pub struct GtkHost {
    window: Widget,
    root_fixed: Widget,
    menu_box: Widget,
    map: FastMap<NodeId, Widget>,
    origins: FastMap<NodeId, (f32, f32)>,
}

impl GtkHost {
    pub fn new(title: &str, width: u32, height: u32) -> Self {
        static GTK_THREAD: std::sync::OnceLock<std::thread::ThreadId> = std::sync::OnceLock::new();
        let thread = std::thread::current().id();
        let owner = GTK_THREAD.get_or_init(|| {
            // SAFETY: runs once, on the thread that becomes the GTK owning thread.
            unsafe { ffi::gtk_init() };
            thread
        });
        assert_eq!(thread, *owner, "GTK hosts must use the GTK owning thread");
        // SAFETY: on the GTK owning thread, checked above.
        let window = unsafe { ffi::gtk_window_new() };
        assert!(!window.is_null(), "gtk_window_new returned null");
        // SAFETY: `window` is a live, non-null GtkWindow and the title buffer outlives the call.
        unsafe {
            ffi::gtk_window_set_title(window, cstr(title).as_ptr());
            ffi::gtk_window_set_default_size(window, width as c_int, height as c_int);
            // Keep the host's borrowed window and canvas alive until Drop.
            ffi::gtk_window_set_hide_on_close(window, 1);
        }
        // SAFETY: on the GTK owning thread.
        let root_fixed = unsafe { ffi::gtk_fixed_new() };
        // Vertical box so a menu bar can prepend above the fixed canvas.
        // SAFETY: on the GTK owning thread.
        let menu_box = unsafe { ffi::gtk_box_new(GTK_ORIENTATION_VERTICAL, 0) };
        // SAFETY: all three widgets were just created on this thread and are live.
        unsafe {
            ffi::gtk_widget_set_vexpand(root_fixed, 1);
            ffi::gtk_box_append(menu_box, root_fixed);
            ffi::gtk_window_set_child(window, menu_box);
        }
        INPUT.with(|input| input.borrow_mut().insert(window as usize, Input::default()));
        // SAFETY: `window` is live and owned by this host.
        unsafe { ffi::gtk_window_present(window) };
        Self {
            window,
            root_fixed,
            menu_box,
            map: FastMap::default(),
            origins: FastMap::default(),
        }
    }

    pub fn widget_of(&self, id: NodeId) -> Option<Widget> {
        self.map.get(&id).copied()
    }

    /// Report this host's focused projected widget. Call after a native
    /// focus change and pass the result to the app's `set_focus_by_id`.
    pub fn focused_node(&self) -> Option<NodeId> {
        // SAFETY: `window` is live and owned by this host.
        let mut focused = unsafe { ffi::gtk_window_get_focus(self.window) };
        while !focused.is_null() {
            if let Some((&id, _)) = self.map.iter().find(|&(_, &widget)| widget == focused) {
                return Some(id);
            }
            // GtkEntry delegates focus to its internal GtkText child.
            // SAFETY: `focused` is a non-null widget in this window's hierarchy.
            focused = unsafe { ffi::gtk_widget_get_parent(focused) };
        }
        None
    }

    /// Install one menu, mirroring the Win32 host: labels must be nonempty
    /// and NUL-free, and the 1–64 command IDs distinct and nonzero.
    /// Replacement is not supported.
    pub fn install_menu(&mut self, title: &str, commands: &[(u16, &str)]) -> Result<(), String> {
        if self.with_root_input(|input| Some(input.menu_installed)) == Some(true) {
            return Err("a menu is already installed".into());
        }
        let valid_label = |label: &str| !label.is_empty() && !label.contains('\0');
        if !valid_label(title) || commands.is_empty() || commands.len() > MAX_PENDING_CLICKS {
            return Err("expected a menu title and 1–64 commands".into());
        }
        for (i, &(id, label)) in commands.iter().enumerate() {
            if id == 0 || !valid_label(label) || commands[..i].iter().any(|&(prior, _)| prior == id)
            {
                return Err("menu commands require distinct nonzero IDs and valid labels".into());
            }
        }

        // Model-based menu (GtkPopoverMenuBar + GSimpleActions): the
        // GtkMenuBar widget family was removed from current libgtk-4.
        // SAFETY: GLib constructors with no arguments, called on the GTK owning thread.
        let group = unsafe { ffi::g_simple_action_group_new() };
        // SAFETY: GLib constructor with no arguments, called on the GTK owning thread.
        let submenu = unsafe { ffi::g_menu_new() };
        for &(id, label) in commands {
            let action_name = cstr(&format!("cmd{id}"));
            let action =
                // SAFETY: `action_name` is NUL-terminated and outlives the call; a null parameter type
                // means the action takes no parameter.
                unsafe { ffi::g_simple_action_new(action_name.as_ptr(), std::ptr::null()) };
            connect(
                action as Widget,
                "activate",
                on_action_activate as *mut c_void,
            );
            self.with_root_input(|input| {
                input.menu_actions.insert(action as usize, id);
                Some(())
            });
            // SAFETY: `group`, `action` and `submenu` are live; the group takes its own reference to
            // `action` before ours is released, and both strings outlive the append.
            unsafe {
                ffi::g_action_map_add_action(group, action);
                ffi::g_object_unref(action);
                let detailed = cstr(&format!("app.cmd{id}"));
                ffi::g_menu_append(submenu, cstr(label).as_ptr(), detailed.as_ptr());
            }
        }
        // SAFETY: GLib constructor with no arguments, called on the GTK owning thread.
        let bar_model = unsafe { ffi::g_menu_new() };
        // SAFETY: each object is live when used and each of our references is released only after its
        // new owner has taken one. The string buffers outlive the calls.
        unsafe {
            ffi::g_menu_append_submenu(bar_model, cstr(title).as_ptr(), submenu);
            ffi::g_object_unref(submenu);
            ffi::gtk_widget_insert_action_group(self.window, cstr("app").as_ptr(), group);
            ffi::g_object_unref(group);
            let bar = ffi::gtk_popover_menu_bar_new_from_model(bar_model);
            ffi::g_object_unref(bar_model);
            ffi::gtk_box_prepend(self.menu_box, bar);
        }
        self.with_root_input(|input| {
            input.menu_installed = true;
            Some(())
        });
        Ok(())
    }

    /// Take the oldest menu command after a main-loop turn. Only this
    /// host's registered menu item IDs are returned.
    pub fn next_menu_command(&mut self) -> Option<u16> {
        self.with_root_input(|input| input.menu_pending.pop_front())
    }

    /// Take the oldest pending button-class activation (push button or
    /// check button) after a main-loop turn. Feed the ID into `access_click`.
    pub fn next_button_click(&mut self) -> Option<NodeId> {
        self.with_root_input(|input| input.pending.pop_front())
    }

    /// Drain the latest native value (0..1) for one changed GtkScale.
    /// Changes coalesce per control until drained after a main-loop turn.
    pub fn next_slider_value(&mut self) -> Option<(NodeId, f64)> {
        let widget = self.with_root_input(|input| input.slider_changed.pop_front())?;
        let id = self.with_root_input(|input| input.sliders.get(&widget_key(widget)).copied())?;
        // SAFETY: `widget` came from this host's slider queue and is still owned by the host.
        let pos = unsafe { ffi::gtk_range_get_value(widget) };
        Some((id, (pos.clamp(0.0, 100.0)) / 100.0))
    }

    /// Bind a GtkEntry to its raw app value, not its snapshot display text.
    /// Call after the first snapshot and again when the app changes the
    /// value. Echoing the current value leaves the entry untouched; a
    /// different value replaces the contents and any pending edit.
    pub fn set_text_input_value(&mut self, id: NodeId, value: &str) -> Result<(), String> {
        let entry = self.widget_of(id).ok_or("unknown node")?;
        let key = widget_key(entry);
        if self.with_root_input(|input| Some(input.edits.contains_key(&key))) != Some(true) {
            return Err("node is not a text input".into());
        }
        let native_text = CString::new(value).map_err(|_| "text input value contains NUL")?;
        if read_entry_text(entry).as_deref() != Some(value) {
            let _guard = SuppressGuard::new();
            // SAFETY: `entry` is a live GtkEditable owned by this host and `native_text` is NUL-
            // terminated.
            unsafe { ffi::gtk_editable_set_text(entry, native_text.as_ptr()) };
        }
        self.with_root_input(|input| {
            if let Some(edit) = input.edits.get_mut(&key) {
                edit.bound = true;
                input.changed.retain(|&child| child != entry);
            }
            Some(())
        });
        Ok(())
    }

    /// Drain the latest text for one changed bound GtkEntry. Forward the
    /// value to the app model by node ID before syncing it back. Changes
    /// coalesce per control until drained after a main-loop turn.
    pub fn next_text_edit(&mut self) -> Option<(NodeId, String)> {
        loop {
            let entry = self.with_root_input(|input| input.changed.pop_front())?;
            let id =
                self.with_root_input(|input| input.edits.get(&widget_key(entry)).map(|e| e.id))?;
            if let Some(text) = read_entry_text(entry) {
                return Some((id, text));
            }
        }
    }

    fn with_root_input<T>(&self, f: impl FnOnce(&mut Input) -> Option<T>) -> Option<T> {
        INPUT.with(|input| f(input.borrow_mut().get_mut(&(self.window as usize))?))
    }

    fn relative_rect(&self, node: &NodeSnapshot) -> Rect {
        let (x, y) = node
            .parent
            .and_then(|id| self.origins.get(&id))
            .copied()
            .unwrap_or_default();
        Rect::new(node.rect.x - x, node.rect.y - y, node.rect.w, node.rect.h)
    }

    fn parent_widget(&self, node: &NodeSnapshot) -> Widget {
        node.parent
            .and_then(|p| self.map.get(&p).copied())
            .unwrap_or(self.root_fixed)
    }

    fn apply_state(&self, widget: Widget, node: &NodeSnapshot) {
        let r = self.relative_rect(node);
        // SAFETY: `widget` and its parent are live widgets owned by this host.
        unsafe {
            ffi::gtk_widget_set_size_request(widget, r.w.max(0.0) as c_int, r.h.max(0.0) as c_int);
            ffi::gtk_fixed_move(
                self.parent_widget(node),
                widget,
                r.x as c_double,
                r.y as c_double,
            );
        }
        let bound_entry = node.kind == Kind::TextInput
            && self.with_root_input(|input| {
                input.edits.get(&widget_key(widget)).map(|edit| edit.bound)
            }) == Some(true);
        match node.kind {
            // SAFETY: `widget` is a live GtkLabel; the text buffer outlives the call.
            Kind::Label | Kind::Image => unsafe {
                ffi::gtk_label_set_text(widget, cstr(&node.text).as_ptr())
            },
            // SAFETY: `widget` is a live GtkButton; the text buffer outlives the call.
            Kind::Button => unsafe { ffi::gtk_button_set_label(widget, cstr(&node.text).as_ptr()) },
            Kind::Checkbox => {
                let _guard = SuppressGuard::new();
                // SAFETY: `widget` is a live GtkCheckButton; the text buffer outlives the call.
                unsafe {
                    ffi::gtk_check_button_set_label(widget, cstr(&node.text).as_ptr());
                    ffi::gtk_check_button_set_active(widget, node.checked as c_int);
                }
            }
            Kind::TextInput => {
                if !bound_entry {
                    let _guard = SuppressGuard::new();
                    // SAFETY: `widget` is a live GtkEditable; the text buffer outlives the call.
                    unsafe { ffi::gtk_editable_set_text(widget, cstr(&node.text).as_ptr()) };
                }
            }
            Kind::Slider => {
                let _guard = SuppressGuard::new();
                // SAFETY: `widget` is a live GtkRange.
                unsafe { ffi::gtk_range_set_value(widget, node.value.clamp(0.0, 1.0) * 100.0) };
            }
            // SAFETY: `widget` is a live GtkProgressBar.
            Kind::Progress => unsafe {
                ffi::gtk_progress_bar_set_fraction(widget, node.value.clamp(0.0, 1.0))
            },
            _ => {}
        }
    }

    fn create_widget(&self, node: &NodeSnapshot) -> Widget {
        let text = cstr(&node.text);
        let widget = match node.kind {
            // SAFETY: GTK constructor with no arguments on the owning thread.
            Kind::Container | Kind::Custom => unsafe { ffi::gtk_fixed_new() },
            // SAFETY: `text` is NUL-terminated and outlives the call.
            Kind::Label | Kind::Image => unsafe { ffi::gtk_label_new(text.as_ptr()) },
            Kind::Button => {
                // SAFETY: `text` is NUL-terminated and outlives the call.
                let button = unsafe { ffi::gtk_button_new_with_label(text.as_ptr()) };
                connect(button, "clicked", on_clicked as *mut c_void);
                button
            }
            Kind::Checkbox => {
                // SAFETY: `text` is NUL-terminated and outlives the call.
                let check = unsafe { ffi::gtk_check_button_new_with_label(text.as_ptr()) };
                connect(check, "toggled", on_clicked as *mut c_void);
                check
            }
            Kind::TextInput => {
                // SAFETY: GTK constructor with no arguments on the owning thread.
                let entry = unsafe { ffi::gtk_entry_new() };
                connect(entry, "changed", on_entry_changed as *mut c_void);
                entry
            }
            Kind::Slider => {
                let adjustment =
                    // SAFETY: plain numeric arguments on the GTK owning thread.
                    unsafe { ffi::gtk_adjustment_new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0) };
                // SAFETY: `adjustment` was just created; the scale takes ownership of its floating
                // reference.
                let scale = unsafe { ffi::gtk_scale_new(GTK_ORIENTATION_HORIZONTAL, adjustment) };
                // SAFETY: `scale` was just created and is live.
                unsafe { ffi::gtk_scale_set_draw_value(scale, 0) };
                connect(scale, "value-changed", on_value_changed as *mut c_void);
                scale
            }
            Kind::Progress => {
                // SAFETY: GTK constructor with no arguments on the owning thread.
                let bar = unsafe { ffi::gtk_progress_bar_new() };
                // SAFETY: `bar` was just created and is live.
                unsafe { ffi::gtk_progress_bar_set_show_text(bar, 0) };
                bar
            }
        };
        assert!(!widget.is_null(), "gtk widget creation returned null");
        widget
    }
}

impl NativeHost for GtkHost {
    fn upsert(&mut self, node: &NodeSnapshot) {
        if let Some(widget) = self.map.get(&node.id).copied() {
            self.origins.insert(node.id, (node.rect.x, node.rect.y));
            self.apply_state(widget, node);
            return;
        }
        let widget = self.create_widget(node);
        let r = self.relative_rect(node);
        // SAFETY: `widget` was just created and its parent is live. The host takes its own reference so
        // the widget survives its parent being removed first.
        unsafe {
            // The parent can be removed before its descendants in a snapshot diff.
            ffi::g_object_ref_sink(widget.cast());
            ffi::gtk_widget_set_size_request(widget, r.w.max(0.0) as c_int, r.h.max(0.0) as c_int);
            ffi::gtk_fixed_put(
                self.parent_widget(node),
                widget,
                r.x as c_double,
                r.y as c_double,
            );
        }
        self.with_root_input(|input| {
            match node.kind {
                Kind::Button | Kind::Checkbox => {
                    input.buttons.insert(widget_key(widget), node.id);
                }
                Kind::TextInput => {
                    input.edits.insert(
                        widget_key(widget),
                        Edit {
                            id: node.id,
                            bound: false,
                        },
                    );
                }
                Kind::Slider => {
                    input.sliders.insert(widget_key(widget), node.id);
                }
                _ => {}
            }
            Some(())
        });
        self.map.insert(node.id, widget);
        self.origins.insert(node.id, (node.rect.x, node.rect.y));
        self.apply_state(widget, node);
    }

    fn remove(&mut self, id: NodeId) {
        self.origins.remove(&id);
        if let Some(widget) = self.map.remove(&id) {
            let key = widget_key(widget);
            self.with_root_input(|input| {
                input.buttons.remove(&key);
                input.pending.retain(|&pending| pending != id);
                input.edits.remove(&key);
                input.changed.retain(|&child| child != widget);
                input.sliders.remove(&key);
                input.slider_changed.retain(|&child| child != widget);
                Some(())
            });
            // SAFETY: `widget` was owned by this host, which drops its reference only after detaching
            // it from a live parent.
            unsafe {
                let parent = ffi::gtk_widget_get_parent(widget);
                if !parent.is_null() {
                    ffi::gtk_fixed_remove(parent, widget);
                }
                ffi::g_object_unref(widget.cast());
            }
        }
    }
}

impl Drop for GtkHost {
    fn drop(&mut self) {
        INPUT.with(|input| {
            input.borrow_mut().remove(&(self.window as usize));
        });
        // SAFETY: the host owns `window` and one reference to each projected widget, released here
        // exactly once.
        unsafe {
            ffi::gtk_window_destroy(self.window);
            for widget in self.map.values() {
                ffi::g_object_unref(widget.cast());
            }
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

    fn emit(widget: Widget, signal: &str) {
        let signal = cstr(signal);
        unsafe {
            ffi::g_signal_emit_by_name(widget as *mut c_void, signal.as_ptr());
        }
    }

    #[test]
    fn gtk_native_runtime() {
        gtk_host_creates_updates_and_removes();
        native_menu_installs_once_and_validates();
        native_button_and_slider_drain_once();
        native_checkbox_delivery_suppresses_snapshot_echo();
    }

    fn gtk_host_creates_updates_and_removes() {
        let mut host = GtkHost::new("irui projector test", 320, 200);
        let root = snap(
            1,
            None,
            Kind::Container,
            "",
            Rect::new(0.0, 0.0, 300.0, 150.0),
        );
        let entry = snap(
            2,
            Some(1),
            Kind::TextInput,
            "",
            Rect::new(8.0, 8.0, 100.0, 20.0),
        );
        host.upsert(&root);
        host.upsert(&entry);
        let widget = host.widget_of(2).unwrap();
        assert!(host.set_text_input_value(1, "not an entry").is_err());
        assert_ne!(unsafe { ffi::gtk_widget_grab_focus(widget) }, 0);
        assert_eq!(host.focused_node(), Some(2));
        host.set_text_input_value(2, "hello").unwrap();
        assert!(host.set_text_input_value(2, "invalid\0value").is_err());
        assert_eq!(read_entry_text(widget).as_deref(), Some("hello"));
        assert_eq!(host.next_text_edit(), None);

        let mut position = 5;
        unsafe {
            ffi::gtk_editable_insert_text(widget, c" é".as_ptr(), -1, &mut position);
            ffi::gtk_editable_insert_text(widget, c"日".as_ptr(), -1, &mut position);
        }
        assert_eq!(host.next_text_edit(), Some((2, "hello é日".into())));
        assert_eq!(host.next_text_edit(), None);
        unsafe { ffi::gtk_editable_select_region(widget, 6, 8) };
        host.set_text_input_value(2, "hello é日").unwrap();
        let (mut start, mut end) = (0, 0);
        assert_ne!(
            unsafe { ffi::gtk_editable_get_selection_bounds(widget, &mut start, &mut end) },
            0
        );
        assert_eq!((start, end), (6, 8));

        // Update reuses the same widget and does not clobber bound text.
        host.upsert(&snap(
            2,
            Some(1),
            Kind::TextInput,
            "placeholder",
            Rect::new(8.0, 8.0, 120.0, 20.0),
        ));
        assert_eq!(host.widget_of(2), Some(widget));
        assert_eq!(read_entry_text(widget).as_deref(), Some("hello é日"));

        unsafe { ffi::gtk_window_close(host.window) };
        assert_eq!(read_entry_text(widget).as_deref(), Some("hello é日"));
        host.remove(1);
        host.remove(2);
        assert_eq!(host.widget_of(2), None);
    }

    fn native_menu_installs_once_and_validates() {
        let mut host = GtkHost::new("menu test", 320, 200);
        assert!(host
            .install_menu("File", &[(7, "One"), (7, "Two")])
            .is_err());
        assert!(host.install_menu("File", &[(0, "Invalid")]).is_err());
        assert!(host.install_menu("File", &[(7, "bad\0label")]).is_err());
        assert_eq!(host.next_menu_command(), None);
        host.install_menu("File", &[(7, "Open"), (9, "Exit")])
            .unwrap();
        assert!(host.install_menu("Replacement", &[(1, "X")]).is_err());
        assert_ne!(
            unsafe {
                ffi::gtk_widget_activate_action_variant(
                    host.window,
                    c"app.cmd9".as_ptr(),
                    std::ptr::null_mut(),
                )
            },
            0
        );
        assert_eq!(host.next_menu_command(), Some(9));
        assert_eq!(host.next_menu_command(), None);
    }

    fn native_button_and_slider_drain_once() {
        let mut host = GtkHost::new("actions test", 320, 200);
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

        let button = host.widget_of(1).unwrap();
        emit(button, "clicked");
        assert_eq!(host.next_button_click(), Some(1));
        assert_eq!(host.next_button_click(), None);

        let scale = host.widget_of(2).unwrap();
        unsafe { ffi::gtk_range_set_value(scale, 80.0) };
        emit(scale, "value-changed");
        assert_eq!(host.next_slider_value(), Some((2, 0.8)));
        assert_eq!(host.next_slider_value(), None);
    }

    fn native_checkbox_delivery_suppresses_snapshot_echo() {
        let mut host = GtkHost::new("checkbox test", 320, 200);
        let mut checkbox = snap(
            1,
            None,
            Kind::Checkbox,
            "Check",
            Rect::new(8.0, 8.0, 100.0, 20.0),
        );
        host.upsert(&checkbox);
        checkbox.checked = true;
        host.upsert(&checkbox);
        assert_eq!(host.next_button_click(), None);

        let widget = host.widget_of(1).unwrap();
        unsafe { ffi::gtk_check_button_set_active(widget, 0) };
        assert_eq!(host.next_button_click(), Some(1));
        assert_eq!(host.next_button_click(), None);
    }
}
