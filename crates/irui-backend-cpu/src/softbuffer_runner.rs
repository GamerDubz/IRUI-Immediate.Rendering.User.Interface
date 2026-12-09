//! CPU window runner (feature `softbuffer`): winit event loop over
//! softbuffer presentation from the CPU renderer.

use irui_core::core::*;
use irui_frontends::ui::{App, FrameInput, Program};
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowAttributes, WindowId};
/// Internal event-loop user event: signal wakeups + (optionally) AccessKit
/// adapter events delivered through the loop proxy.
#[derive(Debug)]
pub enum RunnerEvent {
    Wake,
    #[cfg(feature = "accesskit-winit")]
    A11y(accesskit_winit::Event),
}

#[cfg(feature = "accesskit-winit")]
impl From<accesskit_winit::Event> for RunnerEvent {
    fn from(ev: accesskit_winit::Event) -> Self {
        RunnerEvent::A11y(ev)
    }
}

// Match FrameInput's physical-pixel coordinates for touchpads and convert
// discrete wheel lines into a short, predictable distance.
fn wheel_pixels(delta: winit::event::MouseScrollDelta) -> f32 {
    use winit::event::MouseScrollDelta;
    match delta {
        MouseScrollDelta::LineDelta(_, y) => -y * 28.0,
        MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
    }
}

// ---------------------------------------------------------------- CPU window (softbuffer)

// A surface buffer of age 1 already contains the last presented frame.
// Older/new buffers still need all pixels populated before submission.
#[cfg(feature = "softbuffer")]
fn prepare_cpu_present(
    target: &mut [u32],
    source: &[u32],
    size: (u32, u32),
    age: u8,
    force_full: bool,
    damage: &[Rect],
) -> Vec<softbuffer::Rect> {
    use std::num::NonZeroU32;
    // The framebuffer did not change. Keep submitting the age-one buffer,
    // but it already holds the previous successful frame's RGB pixels.
    if age == 1 && !force_full && damage.is_empty() {
        return Vec::new();
    }
    let (width, height) = size;
    let mut rectangles = Vec::new();
    if !force_full {
        for r in damage {
            if ![r.x, r.y, r.right(), r.bottom()]
                .iter()
                .all(|v| v.is_finite())
            {
                rectangles.clear();
                break;
            }
            // Match the rasterizer's coverage: floor the origin, ceil the
            // right/bottom, then clip to the actual framebuffer dimensions.
            let (x, y) = ((r.x as u32).min(width), (r.y as u32).min(height));
            let right = (r.right().ceil() as u32).min(width);
            let bottom = (r.bottom().ceil() as u32).min(height);
            if let (Some(w), Some(h)) = (
                NonZeroU32::new(right.saturating_sub(x)),
                NonZeroU32::new(bottom.saturating_sub(y)),
            ) {
                if !r.is_empty() {
                    rectangles.push(softbuffer::Rect {
                        x,
                        y,
                        width: w,
                        height: h,
                    });
                }
            }
        }
    }
    let copy_pixels = |target: &mut [u32], source: &[u32]| {
        for (out, pixel) in target.iter_mut().zip(source) {
            *out = pixel & 0x00ff_ffff;
        }
    };
    let damage_pixels = rectangles.iter().fold(0u64, |sum, r| {
        sum.saturating_add(u64::from(r.width.get()) * u64::from(r.height.get()))
    });
    let partial = age == 1
        && !rectangles.is_empty()
        && damage_pixels < u64::from(width) * u64::from(height) / 2;
    if partial {
        for r in &rectangles {
            for y in r.y..r.y + r.height.get() {
                let start = y as usize * width as usize + r.x as usize;
                let end = start + r.width.get() as usize;
                copy_pixels(&mut target[start..end], &source[start..end]);
            }
        }
    } else {
        copy_pixels(target, source);
    }
    rectangles
}

#[cfg(feature = "softbuffer")]
#[derive(Default)]
struct PresentRetry(Option<std::time::Instant>);

#[cfg(feature = "softbuffer")]
impl PresentRetry {
    fn after_present(&mut self, success: bool) {
        const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(100);
        self.0 = (!success).then(|| std::time::Instant::now() + RETRY_DELAY);
    }

    fn wake_deadline(&self, app: Option<std::time::Instant>) -> Option<std::time::Instant> {
        self.0.into_iter().chain(app).min()
    }
}

#[cfg(all(test, feature = "softbuffer"))]
mod cpu_present_tests {
    use super::*;

    #[test]
    fn failed_present_wakes_an_idle_window_until_success() {
        let mut retry = PresentRetry::default();
        let now = std::time::Instant::now();
        retry.after_present(false);
        assert!(retry.wake_deadline(None).unwrap() > now);
        assert_eq!(retry.wake_deadline(Some(now)), Some(now));
        retry.after_present(true);
        assert_eq!(retry.wake_deadline(None), None);
    }

    #[test]
    fn preserves_undamaged_pixels_and_copies_fractional_coverage() {
        let mut target = [0x0000_00ff; 48];
        let source = [0x9aff_0012; 48];
        let mut expected = target;
        for y in 1..3 {
            for x in 0..3 {
                expected[y * 8 + x] = 0x00ff_0012;
            }
        }
        let rects = prepare_cpu_present(
            &mut target,
            &source,
            (8, 6),
            1,
            false,
            &[
                Rect::new(-0.3, 1.5, 2.5, 1.1),
                Rect::new(12.0, 1.0, 5.0, 5.0),
            ],
        );
        assert_eq!(rects.len(), 1);
        assert_eq!(
            (
                rects[0].x,
                rects[0].y,
                rects[0].width.get(),
                rects[0].height.get()
            ),
            (0, 1, 3, 2)
        );
        assert_eq!(target, expected);
    }

    #[test]
    fn empty_damage_keeps_full_submission_and_refreshes_only_stale_buffers() {
        let source = [0xff00_0012, 0x5500_ff00];
        let expected = [0x0000_0012, 0x0000_ff00];
        for (age, forced) in [(1, false), (0, false), (2, false), (1, true)] {
            let mut target = if age == 1 && !forced {
                expected
            } else {
                [0; 2]
            };
            let rectangles = prepare_cpu_present(&mut target, &source, (2, 1), age, forced, &[]);
            assert!(rectangles.is_empty());
            assert_eq!(target, expected);
        }
    }

    #[test]
    fn populates_old_buffers_and_retries_as_full_frames() {
        for (age, retry) in [(0, false), (2, false), (1, true)] {
            let mut target = [0xffff_ffff; 16];
            let source = [0xe211_2233; 16];
            let rects = prepare_cpu_present(
                &mut target,
                &source,
                (4, 4),
                age,
                retry,
                &[Rect::new(0.0, 0.0, 1.0, 1.0)],
            );
            assert_eq!(target, [0x0011_2233; 16]);
            assert_eq!(rects.is_empty(), retry);
        }
    }
}

/// Zero-GPU windowed path (feature `softbuffer`): winit events in, the
/// software CPU framebuffer blitted straight to the window. Same
/// `FrameInput` pipeline as the wgpu runner — no GPU required. Under
/// feature `accesskit-winit` it also feeds the live platform accessibility
/// tree (initial tree, per-frame updates, Click/Focus actions), like the
/// wgpu runner.
#[cfg(feature = "softbuffer")]
pub fn run_windowed_cpu<P: Program>(
    model: P::Model,
    title: &str,
    size: Size,
) -> Result<(), Box<dyn std::error::Error>> {
    struct CpuRunner<P: Program> {
        model: Option<P::Model>,
        title: String,
        size: Size,
        app: Option<App<P>>,
        window: Option<Arc<Window>>,
        surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
        force_full_present: bool,
        retry: PresentRetry,
        mouse: Option<Point>,
        mouse_down: bool,
        click_edge: bool,
        scroll_y: f32,
        text: String,
        backspace: bool,
        modifiers: winit::keyboard::ModifiersState,
        pending_paste: Option<String>,
        pending_key: Option<irui_core::core::KeyAction>,
        pending_comp: Option<String>,
        pending_commit: Option<String>,
        deadline: Option<std::time::Instant>,
        waker_registered: bool,
        proxy: Option<winit::event_loop::EventLoopProxy<RunnerEvent>>,
        #[cfg(feature = "accesskit-winit")]
        adapter: Option<accesskit_winit::Adapter>,
        #[cfg(feature = "accesskit-winit")]
        pending_click: Option<NodeId>,
        #[cfg(feature = "ui-events-winit")]
        reducer: ui_events_winit::WindowEventReducer,
        #[cfg(feature = "ui-events-winit")]
        ui_input: irui_frontends::input::UiEventsInput,
    }
    impl<P: Program> CpuRunner<P> {
        fn request_redraw(&self) {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        fn present(&mut self) -> bool {
            let (Some(surface), Some(app)) = (&mut self.surface, &self.app) else {
                return false;
            };
            let (Some(width), Some(height)) = (
                std::num::NonZeroU32::new(app.renderer.w),
                std::num::NonZeroU32::new(app.renderer.h),
            ) else {
                return false;
            };
            if self.force_full_present && surface.resize(width, height).is_err() {
                return false;
            }
            let Ok(mut buffer) = surface.buffer_mut() else {
                return false;
            };
            let size = (buffer.width().get(), buffer.height().get());
            if size != (app.renderer.w, app.renderer.h) {
                return false;
            }
            let age = buffer.age();
            let damage = prepare_cpu_present(
                &mut buffer,
                &app.renderer.fb,
                size,
                age,
                self.force_full_present,
                app.last_damage_rects(),
            );
            let result = if damage.is_empty() {
                buffer.present()
            } else {
                buffer.present_with_damage(&damage)
            };
            result.is_ok()
        }
    }
    impl<P: Program> ApplicationHandler<RunnerEvent> for CpuRunner<P> {
        fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: RunnerEvent) {
            match event {
                RunnerEvent::Wake => self.request_redraw(),
                #[cfg(feature = "accesskit-winit")]
                RunnerEvent::A11y(ev) => {
                    use accesskit_winit::WindowEvent as A11yEvent;
                    match ev.window_event {
                        A11yEvent::InitialTreeRequested => {
                            if let (Some(app), Some(adapter)) = (&self.app, &mut self.adapter) {
                                let upd = irui_frontends::extend::build_accesskit_tree_update(app);
                                adapter.update_if_active(move || upd);
                            }
                        }
                        A11yEvent::ActionRequested(req) => match req.action {
                            accesskit::Action::Click => {
                                self.pending_click = Some(req.target_node.0);
                                self.request_redraw();
                            }
                            accesskit::Action::Focus => {
                                if let Some(app) = &mut self.app {
                                    app.set_focus_by_id(Some(req.target_node.0));
                                }
                                self.request_redraw();
                            }
                            _ => {}
                        },
                        A11yEvent::AccessibilityDeactivated => {}
                    }
                }
            }
        }
        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            if let Some(d) = self.deadline {
                if std::time::Instant::now() >= d {
                    event_loop.exit();
                    return;
                }
                self.request_redraw();
                return;
            }
            match self
                .retry
                .wake_deadline(self.app.as_ref().and_then(|a| a.wake_deadline()))
            {
                Some(t) => {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(t));
                    if std::time::Instant::now() >= t {
                        self.request_redraw();
                    }
                }
                None => event_loop.set_control_flow(ControlFlow::Wait),
            }
        }
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            if !self.waker_registered {
                self.waker_registered = true;
                if let Some(proxy) = self.proxy.clone() {
                    irui_core::core::register_wakeup(move || {
                        let _ = proxy.send_event(RunnerEvent::Wake);
                    });
                }
            }
            let size = self.size;
            let mut attrs = WindowAttributes::default()
                .with_title(self.title.clone())
                .with_inner_size(winit::dpi::PhysicalSize::new(size.w as u32, size.h as u32));
            if self.deadline.is_some() {
                attrs = attrs.with_window_level(winit::window::WindowLevel::AlwaysOnTop);
            }
            #[cfg(feature = "accesskit-winit")]
            {
                // AccessKit adapter must be created before first show.
                attrs = attrs.with_visible(false);
            }
            let window = match event_loop.create_window(attrs) {
                Ok(w) => Arc::new(w),
                Err(e) => {
                    eprintln!("irui-cpu: create_window failed: {e}");
                    event_loop.exit();
                    return;
                }
            };
            let phys = window.inner_size();
            let context = match softbuffer::Context::new(window.clone()) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("irui-cpu: softbuffer context failed: {e:?}");
                    event_loop.exit();
                    return;
                }
            };
            let mut surface = match softbuffer::Surface::new(&context, window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("irui-cpu: softbuffer surface failed: {e:?}");
                    event_loop.exit();
                    return;
                }
            };
            let _ = surface.resize(
                std::num::NonZeroU32::new(phys.width.max(1)).unwrap(),
                std::num::NonZeroU32::new(phys.height.max(1)).unwrap(),
            );
            // Keep the context alive inside the surface's backend by leaking
            // it into a static-ish slot on the runner via the surface itself:
            // softbuffer surfaces borrow the context only at construction in
            // 0.4 (owned dispatch internally), so dropping ours is fine.
            drop(context);
            self.surface = Some(surface);
            self.app = Some(App::new(
                self.model.take().expect("model set once"),
                Size::new(phys.width as f32, phys.height as f32),
            ));
            #[cfg(feature = "accesskit-winit")]
            {
                if let Some(proxy) = self.proxy.clone() {
                    let mut adapter =
                        accesskit_winit::Adapter::with_event_loop_proxy(event_loop, &window, proxy);
                    if let Some(app) = &mut self.app {
                        app.frame(&FrameInput::default());
                        let upd = irui_frontends::extend::build_accesskit_tree_update(app);
                        adapter.update_if_active(move || upd);
                    }
                    self.adapter = Some(adapter);
                    println!("irui windowed-cpu: accesskit adapter installed");
                }
                window.set_visible(true);
            }
            #[cfg(feature = "shaped-text")]
            if let Some(app) = &mut self.app {
                app.set_text_system(std::rc::Rc::new(
                    irui_layout::shaping::CosmicTextSystem::new(),
                ));
            }
            println!(
                "irui windowed-cpu: softbuffer surface={}x{}",
                phys.width, phys.height
            );
            self.window = Some(window);
            self.request_redraw();
        }
        fn window_event(
            &mut self,
            event_loop: &ActiveEventLoop,
            _id: WindowId,
            event: WindowEvent,
        ) {
            #[cfg(feature = "accesskit-winit")]
            if let (Some(adapter), Some(window)) = (&mut self.adapter, &self.window) {
                adapter.process_event(window, &event);
            }
            #[cfg(feature = "ui-events-winit")]
            {
                let sf = self
                    .window
                    .as_ref()
                    .map(|w| w.scale_factor())
                    .unwrap_or(1.0);
                if let Some(ui_events_winit::WindowEventTranslation::Pointer(ev)) =
                    self.reducer.reduce(sf, &event)
                {
                    self.ui_input.on_pointer_event(&ev);
                }
            }
            match event {
                WindowEvent::CloseRequested => event_loop.exit(),
                WindowEvent::Resized(s) => {
                    if s.width == 0 || s.height == 0 {
                        return;
                    }
                    self.force_full_present = true;
                    let size = Size::new(s.width as f32, s.height as f32);
                    if let Some(app) = &mut self.app {
                        app.resize(size);
                    }
                    self.request_redraw();
                }
                WindowEvent::CursorLeft { .. } => self.mouse = None,
                WindowEvent::MouseWheel { delta, .. } => {
                    if self.mouse.is_some() {
                        self.scroll_y += wheel_pixels(delta);
                        self.request_redraw();
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    self.mouse = Some(Point::new(position.x as f32, position.y as f32));
                    self.request_redraw();
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    self.mouse_down = true;
                    self.click_edge = true;
                    self.request_redraw();
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Left,
                    ..
                } => {
                    self.mouse_down = false;
                    self.request_redraw();
                }
                WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
                WindowEvent::Ime(ime) => {
                    use winit::event::Ime;
                    match ime {
                        Ime::Commit(s) => {
                            self.pending_commit = Some(s);
                            self.pending_comp = None;
                        }
                        Ime::Preedit(s, _) if s.is_empty() => self.pending_comp = None,
                        Ime::Preedit(s, _) => self.pending_comp = Some(s),
                        _ => {}
                    }
                    self.request_redraw();
                }
                WindowEvent::KeyboardInput { event: key, .. } => {
                    use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
                    if key.state != ElementState::Pressed {
                        return;
                    }
                    if key.logical_key == Key::Named(NamedKey::Escape) {
                        event_loop.exit();
                        return;
                    }
                    if key.physical_key == PhysicalKey::Code(KeyCode::Backspace) {
                        self.backspace = true;
                    }
                    self.pending_key = match key.physical_key {
                        PhysicalKey::Code(KeyCode::Tab) => Some(if self.modifiers.shift_key() {
                            irui_core::core::KeyAction::BackTab
                        } else {
                            irui_core::core::KeyAction::Tab
                        }),
                        PhysicalKey::Code(KeyCode::ArrowLeft) => {
                            Some(irui_core::core::KeyAction::Left)
                        }
                        PhysicalKey::Code(KeyCode::ArrowRight) => {
                            Some(irui_core::core::KeyAction::Right)
                        }
                        PhysicalKey::Code(KeyCode::Home) => Some(irui_core::core::KeyAction::Home),
                        PhysicalKey::Code(KeyCode::End) => Some(irui_core::core::KeyAction::End),
                        PhysicalKey::Code(KeyCode::PageUp) => {
                            Some(irui_core::core::KeyAction::PageUp)
                        }
                        PhysicalKey::Code(KeyCode::PageDown) => {
                            Some(irui_core::core::KeyAction::PageDown)
                        }
                        PhysicalKey::Code(KeyCode::Delete) => {
                            Some(irui_core::core::KeyAction::Delete)
                        }
                        PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) if !key.repeat => {
                            Some(irui_core::core::KeyAction::Enter)
                        }
                        PhysicalKey::Code(KeyCode::Space) if !key.repeat => {
                            Some(irui_core::core::KeyAction::Space)
                        }
                        _ => None,
                    };
                    #[cfg(feature = "clipboard")]
                    if key.physical_key == PhysicalKey::Code(KeyCode::KeyV)
                        && self.modifiers.control_key()
                    {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            if let Ok(text) = cb.get_text() {
                                self.pending_paste = Some(text);
                            }
                        }
                    }
                    if let Some(t) = &key.text {
                        for ch in t.chars() {
                            if ch == '\n' || !ch.is_control() {
                                self.text.push(ch);
                            }
                        }
                    }
                    self.request_redraw();
                }
                WindowEvent::RedrawRequested => {
                    let Some(app) = &mut self.app else { return };
                    let (mouse, click_edge) = (self.mouse, self.click_edge);
                    #[cfg(feature = "ui-events-winit")]
                    let (mouse, click_edge, mouse_down) = {
                        let acc = self.ui_input.take();
                        (
                            acc.mouse.or(mouse),
                            click_edge || acc.click_edge,
                            acc.mouse_down,
                        )
                    };
                    #[cfg(not(feature = "ui-events-winit"))]
                    let mouse_down = self.mouse_down;
                    let mouse = if self.scroll_y != 0.0 {
                        self.mouse
                    } else {
                        mouse
                    };
                    let input = FrameInput {
                        mouse,
                        click_edge,
                        mouse_down,
                        scroll_y: std::mem::take(&mut self.scroll_y),
                        text: std::mem::take(&mut self.text),
                        backspace: self.backspace,
                        paste: self.pending_paste.take(),
                        ime_composition: self.pending_comp.clone(),
                        ime_commit: self.pending_commit.take(),
                        key: self.pending_key.take(),
                        #[cfg(feature = "accesskit-winit")]
                        access_click: self.pending_click.take(),
                        #[cfg(not(feature = "accesskit-winit"))]
                        access_click: None,
                    };
                    self.click_edge = false;
                    self.backspace = false;
                    let stats = app.frame(&input);
                    #[cfg(feature = "accesskit-winit")]
                    if self.adapter.is_some() {
                        let upd = irui_frontends::extend::build_accesskit_tree_update(app);
                        if let Some(adapter) = &mut self.adapter {
                            adapter.update_if_active(move || upd);
                        }
                    }
                    if !stats.skipped || self.force_full_present {
                        let success = self.present();
                        self.force_full_present = !success;
                        self.retry.after_present(success);
                    }
                }
                _ => {}
            }
        }
    }

    let mut runner = CpuRunner::<P> {
        model: Some(model),
        title: title.to_owned(),
        size,
        app: None,
        window: None,
        surface: None,
        force_full_present: true,
        retry: PresentRetry::default(),
        mouse: None,
        mouse_down: false,
        click_edge: false,
        scroll_y: 0.0,
        text: String::new(),
        backspace: false,
        modifiers: winit::keyboard::ModifiersState::empty(),
        pending_paste: None,
        pending_key: None,
        pending_comp: None,
        pending_commit: None,
        deadline: std::env::var("IRUI_SMOKE_SECONDS")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .map(|s| std::time::Instant::now() + std::time::Duration::from_secs_f64(s)),
        waker_registered: false,
        proxy: None,
        #[cfg(feature = "accesskit-winit")]
        adapter: None,
        #[cfg(feature = "accesskit-winit")]
        pending_click: None,
        #[cfg(feature = "ui-events-winit")]
        reducer: ui_events_winit::WindowEventReducer::default(),
        #[cfg(feature = "ui-events-winit")]
        ui_input: irui_frontends::input::UiEventsInput::new(),
    };
    let event_loop = EventLoop::<RunnerEvent>::with_user_event().build()?;
    runner.proxy = Some(event_loop.create_proxy());
    if runner.deadline.is_some() {
        event_loop.set_control_flow(ControlFlow::Poll);
    }
    event_loop.run_app(&mut runner)?;
    Ok(())
}
