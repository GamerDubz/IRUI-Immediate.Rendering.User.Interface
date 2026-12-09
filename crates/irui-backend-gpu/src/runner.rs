//! winit runner for the wgpu renderer (feature `window`): event loop
//! feeding `FrameInput` with IME and optional AccessKit and clipboard support.

use crate::gpu::WgpuRenderer;
use irui_core::core::*;
#[cfg(feature = "accesskit-winit")]
use irui_frontends::ui::FrameInput;
use irui_frontends::ui::{App, Program};
use irui_frontends::winit_input::{InputResponse, WinitInput};
use std::sync::Arc;
// ---------------------------------------------------------------- winit runner

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowAttributes, WindowId};

/// User event posted by the signal waker (see `register_wakeup`): a
/// `Signal::set` from any thread wakes the loop to request a redraw, so idle
/// apps sleep in `ControlFlow::Wait` instead of spinning view+hash.
#[derive(Debug)]
pub struct IruiWake;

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

struct Runner<P: Program> {
    model: Option<P::Model>,
    title: String,
    size: Size,
    app: Option<App<P>>,
    window: Option<Arc<Window>>,
    renderer: Option<WgpuRenderer>,
    input: WinitInput,
    trace_path: Option<std::path::PathBuf>,
    /// Set from `IRUI_SMOKE_SECONDS`: exit after this long (smoke runs).
    deadline: Option<std::time::Instant>,
    waker_registered: bool,
    proxy: Option<winit::event_loop::EventLoopProxy<RunnerEvent>>,
    #[cfg(feature = "ui-events-winit")]
    reducer: ui_events_winit::WindowEventReducer,
    #[cfg(feature = "ui-events-winit")]
    ui_input: irui_frontends::input::UiEventsInput,
    #[cfg(feature = "accesskit-winit")]
    adapter: Option<accesskit_winit::Adapter>,
    #[cfg(feature = "accesskit-winit")]
    pending_click: Option<NodeId>,
}

impl<P: Program> Runner<P> {
    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

impl<P: Program> ApplicationHandler<RunnerEvent> for Runner<P> {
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
            // Poll mode + periodic redraw so the deadline is observed and the
            // surface keeps presenting during smoke runs.
            self.request_redraw();
            return;
        }
        // Sleep until the app's next scheduled wakeup (animation/timer), if
        // any; the deadline expiry itself produces a redraw.
        match self.app.as_ref().and_then(|a| a.wake_deadline()) {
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
                let _ = event_loop;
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
            // Smoke runs: raise above other windows so captures see the surface.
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
                eprintln!("irui: failed to create window: {e}");
                event_loop.exit();
                return;
            }
        };
        let phys = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = match instance.create_surface(window.clone()) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("irui: create_surface failed: {e:?}");
                event_loop.exit();
                return;
            }
        };
        match WgpuRenderer::for_surface(&instance, surface, phys.width, phys.height) {
            Ok(mut r) => {
                r.resize(Size::new(phys.width as f32, phys.height as f32));
                println!(
                    "irui windowed: adapter={:?} surface={}x{} deadline={:?}",
                    r.adapter_name,
                    phys.width,
                    phys.height,
                    self.deadline.is_some()
                );
                self.renderer = Some(r);
            }
            Err(e) => {
                eprintln!("irui: wgpu init failed: {e}");
                event_loop.exit();
                return;
            }
        }
        let mut app = App::new(
            self.model.take().expect("model set once"),
            Size::new(phys.width as f32, phys.height as f32),
        );
        if self.trace_path.is_some() {
            app.enable_perfetto_trace();
        }
        self.app = Some(app);
        #[cfg(feature = "shaped-text")]
        {
            let sys = std::rc::Rc::new(irui_layout::shaping::CosmicTextSystem::new());
            if let Some(app) = &mut self.app {
                app.set_text_system(sys.clone());
            }
            if let Some(renderer) = &mut self.renderer {
                renderer.set_dynamic_text_system(sys);
            }
        }
        #[cfg(feature = "accesskit-winit")]
        {
            if let Some(proxy) = self.proxy.clone() {
                let mut adapter =
                    accesskit_winit::Adapter::with_event_loop_proxy(event_loop, &window, proxy);
                if let (Some(app), Some(renderer)) = (&mut self.app, &mut self.renderer) {
                    let _ = app.frame_with(&FrameInput::default(), renderer);
                    let upd = irui_frontends::extend::build_accesskit_tree_update(app);
                    adapter.update_if_active(move || upd);
                }
                self.adapter = Some(adapter);
                println!("irui windowed: accesskit adapter installed");
            }
            window.set_visible(true);
        }
        self.window = Some(window);
        self.request_redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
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
                let size = Size::new(s.width as f32, s.height as f32);
                if let Some(app) = &mut self.app {
                    app.resize(size);
                }
                if let Some(r) = &mut self.renderer {
                    r.resize(size);
                }
                self.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let (Some(app), Some(renderer)) = (&mut self.app, &mut self.renderer) else {
                    return;
                };
                let input = self.input.take_frame(
                    #[cfg(feature = "ui-events-winit")]
                    Some(self.ui_input.take()),
                    #[cfg(not(feature = "ui-events-winit"))]
                    None,
                    #[cfg(feature = "accesskit-winit")]
                    self.pending_click.take(),
                    #[cfg(not(feature = "accesskit-winit"))]
                    None,
                );
                app.frame_with(&input, renderer);
                #[cfg(feature = "accesskit-winit")]
                if self.adapter.is_some() {
                    let upd = irui_frontends::extend::build_accesskit_tree_update(app);
                    if let Some(adapter) = &mut self.adapter {
                        adapter.update_if_active(move || upd);
                    }
                }
            }
            event => match self.input.on_event(event, || {
                #[cfg(feature = "clipboard")]
                return arboard::Clipboard::new().ok()?.get_text().ok();
                #[cfg(not(feature = "clipboard"))]
                None
            }) {
                InputResponse::Redraw => self.request_redraw(),
                InputResponse::Exit => event_loop.exit(),
                InputResponse::NoRedraw => {}
            },
        }
    }
}

/// Open a real window and run the Elm loop until closed. Coordinates are
/// physical pixels (text sizes are in device pixels; scale-factor handling is
/// the caller's `App::resize`).
pub fn run_windowed<P: Program>(
    model: P::Model,
    title: &str,
    size: Size,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut runner = Runner::<P> {
        model: Some(model),
        title: title.to_owned(),
        size,
        app: None,
        window: None,
        renderer: None,
        input: WinitInput::default(),
        trace_path: std::env::var_os("IRUI_TRACE_FILE").map(Into::into),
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
        event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);
    }
    event_loop.run_app(&mut runner)?;
    if let (Some(path), Some(app)) = (runner.trace_path, runner.app) {
        use std::io::{BufWriter, Write};
        let mut file = BufWriter::new(std::fs::File::create_new(path)?);
        app.write_perfetto_trace(&mut file)?;
        file.flush()?;
    }
    Ok(())
}
