//! Shared input translation and winit event loop for native winit hosts.

use crate::ui::{App, FrameInput, Program};
use irui_core::core::{KeyAction, NodeId, Point, Size};
use irui_core::text_edit::{EditCommand, KeyMods};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

#[derive(Debug, PartialEq, Eq)]
pub enum InputResponse {
    NoRedraw,
    Redraw,
    Exit,
}

#[derive(Default)]
pub struct WinitInput {
    frame: FrameInput,
    modifiers: ModifiersState,
}

impl WinitInput {
    pub fn on_event(
        &mut self,
        event: WindowEvent,
        read_clipboard: impl FnOnce() -> Option<String>,
    ) -> InputResponse {
        let f = &mut self.frame;
        match event {
            WindowEvent::CursorLeft { .. } => {
                f.mouse = None;
                return InputResponse::NoRedraw;
            }
            WindowEvent::MouseWheel { delta, .. } if f.mouse.is_some() => {
                f.scroll_y += match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 28.0,
                    MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                f.mouse = Some(Point::new(position.x as f32, position.y as f32))
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                f.mouse_down = state == ElementState::Pressed;
                f.click_edge |= f.mouse_down;
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                return InputResponse::NoRedraw;
            }
            WindowEvent::Ime(Ime::Commit(s)) => {
                f.ime_commit = Some(s);
                f.ime_composition = None;
            }
            WindowEvent::Ime(Ime::Preedit(s, cursor)) => {
                f.ime_cursor = cursor.map(|(start, _)| start);
                f.ime_composition = (!s.is_empty()).then_some(s)
            }
            WindowEvent::Ime(Ime::Disabled) => {
                (f.ime_composition, f.ime_cursor) = (None, None);
            }
            WindowEvent::Ime(_) => {}
            WindowEvent::KeyboardInput { event: key, .. } if key.state == ElementState::Pressed => {
                if key.logical_key == Key::Named(NamedKey::Escape) {
                    return InputResponse::Exit;
                }
                self.press(
                    key.physical_key,
                    &key.logical_key,
                    key.repeat,
                    key.text.as_deref(),
                    read_clipboard,
                );
            }
            _ => return InputResponse::NoRedraw,
        }
        InputResponse::Redraw
    }

    /// Shortcut modifier: Cmd on macOS, Ctrl elsewhere. Ctrl+Alt is AltGr
    /// on Windows layouts, which types characters, so it is not a shortcut.
    fn command_held(&self) -> bool {
        let m = self.modifiers;
        if cfg!(target_os = "macos") {
            m.super_key()
        } else {
            m.control_key() && !m.alt_key()
        }
    }

    fn press(
        &mut self,
        key: PhysicalKey,
        logical: &Key,
        repeat: bool,
        text: Option<&str>,
        read_cb: impl FnOnce() -> Option<String>,
    ) {
        let m = self.modifiers;
        self.frame.mods = KeyMods {
            shift: m.shift_key(),
            word: if cfg!(target_os = "macos") {
                m.alt_key()
            } else {
                m.control_key()
            },
        };
        self.frame.backspace |= key == PhysicalKey::Code(KeyCode::Backspace);
        self.frame.key = match key {
            PhysicalKey::Code(KeyCode::Tab) => Some(if self.modifiers.shift_key() {
                KeyAction::BackTab
            } else {
                KeyAction::Tab
            }),
            PhysicalKey::Code(KeyCode::ArrowLeft) => Some(KeyAction::Left),
            PhysicalKey::Code(KeyCode::ArrowRight) => Some(KeyAction::Right),
            PhysicalKey::Code(KeyCode::ArrowUp) => Some(KeyAction::Up),
            PhysicalKey::Code(KeyCode::ArrowDown) => Some(KeyAction::Down),
            PhysicalKey::Code(KeyCode::Home) => Some(KeyAction::Home),
            PhysicalKey::Code(KeyCode::End) => Some(KeyAction::End),
            PhysicalKey::Code(KeyCode::PageUp) => Some(KeyAction::PageUp),
            PhysicalKey::Code(KeyCode::PageDown) => Some(KeyAction::PageDown),
            PhysicalKey::Code(KeyCode::Delete) => Some(KeyAction::Delete),
            PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) if !repeat => {
                Some(KeyAction::Enter)
            }
            PhysicalKey::Code(KeyCode::Space) if !repeat => Some(KeyAction::Space),
            _ => None,
        };
        if self.command_held() {
            // Letters by their logical key, so AZERTY's Ctrl+Z is undo.
            let letter = match logical {
                Key::Character(c) => c.to_lowercase(),
                _ => String::new(),
            };
            let shift = m.shift_key();
            self.frame.command = match letter.as_str() {
                "a" => Some(EditCommand::SelectAll),
                "c" => Some(EditCommand::Copy),
                "x" => Some(EditCommand::Cut),
                "z" if shift => Some(EditCommand::Redo),
                "z" => Some(EditCommand::Undo),
                "y" => Some(EditCommand::Redo),
                _ => self.frame.command,
            };
            if letter == "v" {
                if let Some(t) = read_cb() {
                    self.frame.paste = Some(t);
                }
            }
            return; // shortcut chords never type text
        }
        if let Some(t) = text {
            self.frame
                .text
                .extend(t.chars().filter(|&c| c == '\n' || !c.is_control()));
        }
    }

    pub fn take_frame(
        &mut self,
        pointer: Option<FrameInput>,
        access_click: Option<NodeId>,
    ) -> FrameInput {
        let f = &mut self.frame;
        let mut out = FrameInput {
            mouse: f.mouse,
            click_edge: std::mem::take(&mut f.click_edge),
            mouse_down: f.mouse_down,
            scroll_y: std::mem::take(&mut f.scroll_y),
            text: std::mem::take(&mut f.text),
            backspace: std::mem::take(&mut f.backspace),
            paste: f.paste.take(),
            ime_composition: f.ime_composition.clone(),
            ime_cursor: f.ime_cursor,
            ime_commit: f.ime_commit.take(),
            key: f.key.take(),
            mods: f.mods,
            command: f.command.take(),
            access_click,
        };
        if let Some(p) = pointer {
            if out.scroll_y == 0.0 {
                out.mouse = p.mouse.or(out.mouse);
            }
            out.click_edge |= p.click_edge;
            out.mouse_down = p.mouse_down;
        }
        out
    }
}

/// Backend hooks for the shared winit event loop (`run_winit_loop`).
pub trait WinitBackend<P: Program, E: 'static> {
    fn wake_event() -> E;
    fn hide_until_ready(&self) -> bool {
        false
    }
    fn on_init(
        &mut self,
        el: &winit::event_loop::ActiveEventLoop,
        proxy: &winit::event_loop::EventLoopProxy<E>,
        window: &Arc<winit::window::Window>,
        app: &mut App<P>,
        smoke: bool,
    ) -> Result<(), String>;
    fn on_user_event(&mut self, event: E, app: Option<&mut App<P>>) -> bool;
    fn on_window_event(&mut self, _w: &winit::window::Window, _ev: &WindowEvent) {}
    fn on_resize(&mut self, _size: Size) {}
    fn on_redraw(&mut self, app: &mut App<P>, input: &mut WinitInput);
    fn wake_deadline(&self, app: Option<Instant>) -> Option<Instant> {
        app
    }
    fn paste(&self) -> Option<String> {
        None
    }
    /// Write text a field copied or cut (Ctrl/Cmd+C, X) to the OS clipboard.
    fn copy(&self, _text: &str) {}
}

/// Define `RunnerEvent` and `RunnerExtras` for winit runners (AccessKit, ui-events, clipboard).
#[macro_export]
macro_rules! define_winit_runner_extras {
    () => {
        /// Events the runner posts to its own winit event loop.
        #[derive(Debug)]
        pub enum RunnerEvent {
            /// A signal changed or a timer fired: redraw.
            Wake,
            /// An event from the AccessKit platform adapter.
            #[cfg(feature = "accesskit-winit")]
            A11y(accesskit_winit::Event),
        }

        #[cfg(feature = "accesskit-winit")]
        impl From<accesskit_winit::Event> for RunnerEvent {
            fn from(ev: accesskit_winit::Event) -> Self {
                Self::A11y(ev)
            }
        }

        #[derive(Default)]
        struct RunnerExtras {
            #[cfg(feature = "accesskit-winit")]
            adapter: Option<accesskit_winit::Adapter>,
            #[cfg(feature = "accesskit-winit")]
            pending_click: Option<irui_core::core::NodeId>,
            #[cfg(feature = "ui-events-winit")]
            reducer: ui_events_winit::WindowEventReducer,
            #[cfg(feature = "ui-events-winit")]
            ui_input: $crate::input::UiEventsInput,
        }

        impl RunnerExtras {
            #[cfg(feature = "accesskit-winit")]
            fn install_a11y<P: $crate::ui::Program>(
                &mut self,
                el: &winit::event_loop::ActiveEventLoop,
                window: &winit::window::Window,
                proxy: &winit::event_loop::EventLoopProxy<RunnerEvent>,
                app: &$crate::ui::App<P>,
                tag: &str,
            ) {
                let mut ad =
                    accesskit_winit::Adapter::with_event_loop_proxy(el, window, proxy.clone());
                let u = $crate::extend::build_accesskit_tree_update(app);
                ad.update_if_active(move || u);
                self.adapter = Some(ad);
                println!("irui {tag}: accesskit adapter installed");
            }
            fn on_user_event<P: $crate::ui::Program>(
                &mut self,
                ev: RunnerEvent,
                _app: Option<&mut $crate::ui::App<P>>,
            ) -> bool {
                match ev {
                    RunnerEvent::Wake => true,
                    #[cfg(feature = "accesskit-winit")]
                    RunnerEvent::A11y(e) => match e.window_event {
                        accesskit_winit::WindowEvent::InitialTreeRequested => {
                            if let (Some(a), Some(ad)) = (_app, &mut self.adapter) {
                                let u = $crate::extend::build_accesskit_tree_update(a);
                                ad.update_if_active(move || u);
                            }
                            false
                        }
                        accesskit_winit::WindowEvent::ActionRequested(req) => match req.action {
                            accesskit::Action::Click => {
                                self.pending_click = Some(req.target_node.0);
                                true
                            }
                            accesskit::Action::Focus => {
                                if let Some(a) = _app {
                                    a.set_focus_by_id(Some(req.target_node.0));
                                }
                                true
                            }
                            _ => false,
                        },
                        accesskit_winit::WindowEvent::AccessibilityDeactivated => false,
                    },
                }
            }
            fn on_window_event(
                &mut self,
                _w: &winit::window::Window,
                _ev: &winit::event::WindowEvent,
            ) {
                #[cfg(feature = "accesskit-winit")]
                if let Some(ad) = &mut self.adapter {
                    ad.process_event(_w, _ev);
                }
                #[cfg(feature = "ui-events-winit")]
                if let Some(ui_events_winit::WindowEventTranslation::Pointer(p)) =
                    self.reducer.reduce(_w.scale_factor(), _ev)
                {
                    self.ui_input.on_pointer_event(&p);
                }
            }
            fn take_frame(
                &mut self,
                input: &mut $crate::winit_input::WinitInput,
            ) -> $crate::ui::FrameInput {
                #[cfg(feature = "ui-events-winit")]
                let ptr = Some(self.ui_input.take());
                #[cfg(not(feature = "ui-events-winit"))]
                let ptr = None;
                #[cfg(feature = "accesskit-winit")]
                let click = self.pending_click.take();
                #[cfg(not(feature = "accesskit-winit"))]
                let click = None;
                input.take_frame(ptr, click)
            }
            fn after_frame<P: $crate::ui::Program>(&mut self, _app: &$crate::ui::App<P>) {
                #[cfg(feature = "accesskit-winit")]
                if let Some(ad) = &mut self.adapter {
                    let u = $crate::extend::build_accesskit_tree_update(_app);
                    ad.update_if_active(move || u);
                }
            }
            fn paste() -> Option<String> {
                #[cfg(feature = "clipboard")]
                return arboard::Clipboard::new().ok()?.get_text().ok();
                #[cfg(not(feature = "clipboard"))]
                None
            }
            fn copy(_text: &str) {
                #[cfg(feature = "clipboard")]
                if let Ok(mut cb) = arboard::Clipboard::new() {
                    let _ = cb.set_text(_text);
                }
            }
        }
    };
}

/// Allow IME only while a text field has focus (so games and buttons get
/// raw keys), and keep the candidate window next to the caret.
fn sync_ime(
    w: &winit::window::Window,
    state: &mut (bool, Option<irui_core::core::Rect>),
    area: Option<irui_core::core::Rect>,
) {
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    if state.0 != area.is_some() {
        w.set_ime_allowed(area.is_some());
        state.0 = area.is_some();
    }
    if let Some(r) = area.filter(|&r| Some(r) != state.1) {
        w.set_ime_cursor_area(
            PhysicalPosition::new(r.x as f64, r.y as f64),
            PhysicalSize::new(r.w.max(1.0) as f64, r.h.max(1.0) as f64),
        );
    }
    state.1 = area;
}

/// Shared winit event loop used by both GPU and CPU windowed runners.
pub fn run_winit_loop<P: Program, E: std::fmt::Debug + Send + 'static, B: WinitBackend<P, E>>(
    model: P::Model,
    title: &str,
    size: Size,
    trace: bool,
    backend: B,
) -> Result<(), Box<dyn std::error::Error>> {
    use winit::application::ApplicationHandler;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
    use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

    struct Loop<P: Program, E: 'static, B> {
        model: Option<P::Model>,
        title: String,
        size: Size,
        app: Option<App<P>>,
        window: Option<Arc<Window>>,
        input: WinitInput,
        /// IME state pushed to the window: allowed, and the caret area.
        ime: (bool, Option<irui_core::core::Rect>),
        trace_path: Option<std::path::PathBuf>,
        deadline: Option<Instant>,
        waker_registered: bool,
        proxy: Option<EventLoopProxy<E>>,
        backend: B,
    }
    impl<P: Program, E: Send + 'static, B: WinitBackend<P, E>> ApplicationHandler<E> for Loop<P, E, B> {
        fn user_event(&mut self, _: &ActiveEventLoop, ev: E) {
            if self.backend.on_user_event(ev, self.app.as_mut()) {
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
        }
        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            if let Some(d) = self.deadline {
                if Instant::now() >= d {
                    el.exit();
                } else if let Some(w) = &self.window {
                    w.request_redraw();
                }
                return;
            }
            match self
                .backend
                .wake_deadline(self.app.as_ref().and_then(|a| a.wake_deadline()))
            {
                Some(t) => {
                    el.set_control_flow(ControlFlow::WaitUntil(t));
                    if Instant::now() >= t {
                        if let Some(w) = &self.window {
                            w.request_redraw();
                        }
                    }
                }
                None => el.set_control_flow(ControlFlow::Wait),
            }
        }
        fn resumed(&mut self, el: &ActiveEventLoop) {
            if !self.waker_registered {
                self.waker_registered = true;
                if let Some(p) = self.proxy.clone() {
                    irui_core::core::register_wakeup(move || {
                        let _ = p.send_event(B::wake_event());
                    });
                }
            }
            let mut attrs = WindowAttributes::default()
                .with_title(self.title.clone())
                .with_inner_size(winit::dpi::PhysicalSize::new(
                    self.size.w as u32,
                    self.size.h as u32,
                ));
            if self.deadline.is_some() {
                attrs = attrs.with_window_level(WindowLevel::AlwaysOnTop);
            }
            if self.backend.hide_until_ready() {
                attrs = attrs.with_visible(false);
            }
            let window = match el.create_window(attrs) {
                Ok(w) => Arc::new(w),
                Err(e) => {
                    eprintln!("irui: failed to create window: {e}");
                    el.exit();
                    return;
                }
            };
            let phys = window.inner_size();
            let mut app = App::new(
                self.model.take().expect("model set once"),
                Size::new(phys.width as f32, phys.height as f32),
            );
            if self.trace_path.is_some() {
                app.enable_perfetto_trace();
            }
            if let Err(e) = self.backend.on_init(
                el,
                self.proxy.as_ref().expect("proxy set"),
                &window,
                &mut app,
                self.deadline.is_some(),
            ) {
                eprintln!("irui: {e}");
                el.exit();
                return;
            }
            if self.backend.hide_until_ready() {
                window.set_visible(true);
            }
            window.request_redraw();
            (self.app, self.window) = (Some(app), Some(window));
        }
        fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
            if let Some(w) = &self.window {
                self.backend.on_window_event(w, &ev);
            }
            match ev {
                WindowEvent::CloseRequested => el.exit(),
                WindowEvent::Resized(s) if s.width > 0 && s.height > 0 => {
                    let sz = Size::new(s.width as f32, s.height as f32);
                    if let Some(a) = &mut self.app {
                        a.resize(sz);
                    }
                    self.backend.on_resize(sz);
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
                WindowEvent::Resized(_) => {}
                WindowEvent::RedrawRequested => {
                    if let Some(a) = &mut self.app {
                        self.backend.on_redraw(a, &mut self.input);
                        if let Some(t) = a.take_copied_text() {
                            self.backend.copy(&t);
                        }
                        if let Some(w) = &self.window {
                            sync_ime(w, &mut self.ime, a.ime_cursor_area());
                        }
                    }
                }
                other => match self.input.on_event(other, || self.backend.paste()) {
                    InputResponse::Redraw => {
                        if let Some(w) = &self.window {
                            w.request_redraw();
                        }
                    }
                    InputResponse::Exit => el.exit(),
                    InputResponse::NoRedraw => {}
                },
            }
        }
    }

    let mut runner = Loop {
        model: Some(model),
        title: title.to_owned(),
        size,
        app: None,
        window: None,
        input: WinitInput::default(),
        ime: (false, None),
        trace_path: trace
            .then(|| std::env::var_os("IRUI_TRACE_FILE").map(Into::into))
            .flatten(),
        deadline: std::env::var("IRUI_SMOKE_SECONDS")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .map(|s| Instant::now() + Duration::from_secs_f64(s)),
        waker_registered: false,
        proxy: None,
        backend,
    };
    let el = EventLoop::<E>::with_user_event().build()?;
    runner.proxy = Some(el.create_proxy());
    if runner.deadline.is_some() {
        el.set_control_flow(ControlFlow::Poll);
    }
    el.run_app(&mut runner)?;
    if let (Some(path), Some(app)) = (runner.trace_path, runner.app) {
        use std::io::{BufWriter, Write};
        let mut f = BufWriter::new(std::fs::File::create_new(path)?);
        app.write_perfetto_trace(&mut f)?;
        f.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, TouchPhase};

    #[test]
    fn pointer_key_paste_and_ime() {
        let (mut inp, did, no_cb) = (WinitInput::default(), DeviceId::dummy(), || panic!());
        let wh = |delta| WindowEvent::MouseWheel {
            device_id: did,
            delta,
            phase: TouchPhase::Moved,
        };
        let (line, pad) = (
            MouseScrollDelta::LineDelta(7.0, 1.0),
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(10.0, -2.25)),
        );
        assert_eq!(inp.on_event(wh(line), no_cb), InputResponse::NoRedraw);
        let btn = |state| WindowEvent::MouseInput {
            device_id: did,
            state,
            button: MouseButton::Left,
        };
        for e in [
            WindowEvent::CursorMoved {
                device_id: did,
                position: PhysicalPosition::new(12.25, 8.5),
            },
            wh(line),
            wh(pad),
            btn(ElementState::Pressed),
            btn(ElementState::Released),
        ] {
            assert_eq!(inp.on_event(e, no_cb), InputResponse::Redraw);
        }
        let norm = || FrameInput {
            mouse: Some(Point::new(4.0, 2.0)),
            mouse_down: true,
            ..Default::default()
        };
        let f = inp.take_frame(Some(norm()), Some(19));
        assert_eq!(
            (f.mouse, f.scroll_y, f.access_click),
            (Some(Point::new(12.25, 8.5)), -25.75, Some(19))
        );
        assert!(f.click_edge && f.mouse_down);
        let n = inp.take_frame(Some(norm()), None);
        assert_eq!(
            (n.mouse, n.scroll_y, n.click_edge),
            (Some(Point::new(4.0, 2.0)), 0.0, false)
        );
        assert!(!inp.take_frame(None, None).mouse_down);
        assert_eq!(
            inp.on_event(WindowEvent::CursorLeft { device_id: did }, || None),
            InputResponse::NoRedraw
        );
        assert!(inp.take_frame(None, None).mouse.is_none());

        let code = PhysicalKey::Code;
        let (none, v) = (Key::Named(NamedKey::Tab), Key::Character("v".into()));
        assert_eq!(
            inp.on_event(
                WindowEvent::ModifiersChanged(ModifiersState::SHIFT.into()),
                no_cb
            ),
            InputResponse::NoRedraw
        );
        inp.press(code(KeyCode::Tab), &none, true, Some("\t"), no_cb);
        let f = inp.take_frame(None, None);
        assert!(f.key == Some(KeyAction::BackTab) && f.text.is_empty());
        for (rep, act) in [(false, Some(KeyAction::Enter)), (true, None)] {
            inp.press(code(KeyCode::NumpadEnter), &none, rep, Some("\r"), no_cb);
            assert_eq!(inp.take_frame(None, None).key, act);
        }
        inp.press(code(KeyCode::Backspace), &none, true, Some("\u{8}"), no_cb);
        inp.press(code(KeyCode::Space), &none, true, Some(" "), no_cb);
        inp.press(code(KeyCode::KeyV), &v, false, Some("é\n\r\u{7}"), no_cb);
        inp.on_event(
            WindowEvent::ModifiersChanged(ModifiersState::CONTROL.into()),
            no_cb,
        );
        inp.press(code(KeyCode::KeyV), &v, false, None, || {
            Some("paste".into())
        });
        inp.press(code(KeyCode::KeyV), &v, true, None, || None);
        let f = inp.take_frame(None, None);
        assert_eq!(
            (f.backspace, f.key, f.text.as_str(), f.paste.as_deref()),
            (true, None, " é\n", Some("paste"))
        );
        assert!(!inp.take_frame(None, None).has_events());

        let pre = |s: &str| WindowEvent::Ime(Ime::Preedit(s.into(), None));
        assert_eq!(inp.on_event(pre("日"), || None), InputResponse::Redraw);
        assert_eq!(
            inp.take_frame(None, None).ime_composition.as_deref(),
            Some("日")
        );
        assert_eq!(
            inp.take_frame(None, None).ime_composition.as_deref(),
            Some("日")
        );
        assert_eq!(inp.on_event(pre(""), || None), InputResponse::Redraw);
        assert!(inp.take_frame(None, None).ime_composition.is_none());
        inp.on_event(pre("に"), || None);
        inp.on_event(WindowEvent::Ime(Ime::Commit("日本".into())), || None);
        let c = inp.take_frame(None, None);
        assert_eq!(
            (c.ime_composition, c.ime_commit.as_deref()),
            (None, Some("日本"))
        );
        assert!(inp.take_frame(None, None).ime_commit.is_none());
    }
    #[test]
    fn shortcuts_modifiers_and_arrows() {
        let (mut inp, no_cb) = (WinitInput::default(), || None);
        let code = PhysicalKey::Code;
        let ch = |c: &str| Key::Character(c.into());
        let mods = |inp: &mut WinitInput, m: ModifiersState| {
            inp.on_event(WindowEvent::ModifiersChanged(m.into()), || None);
        };
        let cmd = if cfg!(target_os = "macos") {
            ModifiersState::SUPER
        } else {
            ModifiersState::CONTROL
        };
        mods(&mut inp, cmd);
        for (k, want) in [
            ("a", EditCommand::SelectAll),
            ("C", EditCommand::Copy),
            ("x", EditCommand::Cut),
            ("z", EditCommand::Undo),
            ("y", EditCommand::Redo),
        ] {
            inp.press(code(KeyCode::KeyQ), &ch(k), false, Some(k), no_cb);
            let f = inp.take_frame(None, None);
            assert_eq!((f.command, f.text.as_str()), (Some(want), ""), "{k}");
        }
        mods(&mut inp, cmd | ModifiersState::SHIFT);
        inp.press(code(KeyCode::KeyZ), &ch("z"), false, Some("Z"), no_cb);
        assert_eq!(inp.take_frame(None, None).command, Some(EditCommand::Redo));
        // AltGr (Ctrl+Alt on Windows layouts) types text, not shortcuts.
        if !cfg!(target_os = "macos") {
            mods(&mut inp, ModifiersState::CONTROL | ModifiersState::ALT);
            inp.press(code(KeyCode::KeyQ), &ch("@"), false, Some("@"), no_cb);
            let f = inp.take_frame(None, None);
            assert_eq!((f.command, f.text.as_str()), (None, "@"));
        }
        let word = if cfg!(target_os = "macos") {
            ModifiersState::ALT
        } else {
            ModifiersState::CONTROL
        };
        mods(&mut inp, word | ModifiersState::SHIFT);
        let named = Key::Named(NamedKey::ArrowLeft);
        inp.press(code(KeyCode::ArrowLeft), &named, false, None, no_cb);
        let f = inp.take_frame(None, None);
        assert_eq!(
            (f.key, f.mods),
            (
                Some(KeyAction::Left),
                KeyMods {
                    shift: true,
                    word: true
                }
            )
        );
        mods(&mut inp, ModifiersState::empty());
        for (c, k) in [
            (KeyCode::ArrowUp, KeyAction::Up),
            (KeyCode::ArrowDown, KeyAction::Down),
        ] {
            inp.press(code(c), &named, false, None, no_cb);
            let f = inp.take_frame(None, None);
            assert_eq!((f.key, f.mods), (Some(k), KeyMods::default()));
        }
        inp.on_event(
            WindowEvent::Ime(Ime::Preedit("にほ".into(), Some((3, 3)))),
            || None,
        );
        let f = inp.take_frame(None, None);
        assert_eq!(
            (f.ime_composition.as_deref(), f.ime_cursor),
            (Some("にほ"), Some(3))
        );
        inp.on_event(WindowEvent::Ime(Ime::Disabled), || None);
        assert!(inp.take_frame(None, None).ime_composition.is_none());
    }
}
