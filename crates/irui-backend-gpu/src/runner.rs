//! winit runner for the wgpu renderer (feature `window`): event loop
//! feeding `FrameInput` with IME and optional AccessKit and clipboard support.

use crate::gpu::WgpuRenderer;
use irui_core::core::*;
use irui_frontends::ui::{App, Program};
use irui_frontends::winit_input::{run_winit_loop, WinitBackend, WinitInput};
use std::sync::Arc;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::Window;

/// User event posted by the signal waker (see `register_wakeup`): a
/// `Signal::set` from any thread wakes the loop to request a redraw, so idle
/// apps sleep in `ControlFlow::Wait` instead of spinning view+hash.
#[derive(Debug)]
pub struct IruiWake;

irui_frontends::define_winit_runner_extras!();

#[derive(Default)]
struct GpuBackend {
    renderer: Option<WgpuRenderer>,
    extras: RunnerExtras,
}

impl<P: Program> WinitBackend<P, RunnerEvent> for GpuBackend {
    fn wake_event() -> RunnerEvent {
        RunnerEvent::Wake
    }
    fn hide_until_ready(&self) -> bool {
        cfg!(feature = "accesskit-winit")
    }
    fn on_init(
        &mut self,
        _el: &ActiveEventLoop,
        _proxy: &EventLoopProxy<RunnerEvent>,
        window: &Arc<Window>,
        app: &mut App<P>,
        smoke: bool,
    ) -> Result<(), String> {
        let phys = window.inner_size();
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surf = inst
            .create_surface(window.clone())
            .map_err(|e| format!("create_surface failed: {e:?}"))?;
        let mut r = WgpuRenderer::for_surface(&inst, surf, phys.width, phys.height)
            .map_err(|e| format!("wgpu init failed: {e}"))?;
        r.resize(Size::new(phys.width as f32, phys.height as f32));
        println!(
            "irui windowed: adapter={:?} surface={}x{} deadline={smoke}",
            r.adapter_name, phys.width, phys.height
        );
        #[cfg(feature = "shaped-text")]
        {
            let sys = std::rc::Rc::new(irui_layout::shaping::CosmicTextSystem::new());
            app.set_text_system(sys.clone());
            r.set_dynamic_text_system(sys);
        }
        #[cfg(feature = "accesskit-winit")]
        {
            let _ = app.frame_with(&irui_frontends::ui::FrameInput::default(), &mut r);
            self.extras
                .install_a11y(_el, window, _proxy, app, "windowed");
            // That frame ran only to build the accessibility tree while the
            // window is hidden; forget it so the first visible frame paints.
            app.resize(app.viewport);
        }
        let _ = app;
        self.renderer = Some(r);
        Ok(())
    }
    fn on_user_event(&mut self, ev: RunnerEvent, app: Option<&mut App<P>>) -> bool {
        self.extras.on_user_event(ev, app)
    }
    fn on_window_event(&mut self, w: &Window, ev: &WindowEvent) {
        self.extras.on_window_event(w, ev);
    }
    fn on_resize(&mut self, size: Size) {
        if let Some(r) = &mut self.renderer {
            r.resize(size);
        }
    }
    fn on_redraw(&mut self, app: &mut App<P>, input: &mut WinitInput) {
        let Some(r) = &mut self.renderer else { return };
        app.frame_with(&self.extras.take_frame(input), r);
        self.extras.after_frame(app);
    }
    fn paste(&self) -> Option<String> {
        RunnerExtras::paste()
    }
    fn copy(&self, text: &str) {
        RunnerExtras::copy(text);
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
    run_winit_loop::<P, RunnerEvent, _>(model, title, size, true, GpuBackend::default())
}
