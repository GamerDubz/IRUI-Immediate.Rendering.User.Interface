//! Live window on the GPU vello backend: winit events -> FrameInput,
//! `VelloDevice` (feature `vello`) renders the scene through
//! `render_to_texture` into an intermediate texture and blits to the
//! surface. Run: cargo run --features window,vello --example vello_windowed
//! (Esc closes; UNUI_SMOKE_SECONDS=<n> self-exits for smoke runs.)
#[cfg(all(feature = "window", feature = "vello"))]
fn main() {
    use std::sync::Arc;
    use unui::*;
    use winit::application::ApplicationHandler;
    use winit::event::{ElementState, MouseButton, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::window::{Window, WindowAttributes, WindowId};

    struct Model {
        count: i32,
    }
    #[derive(Clone)]
    enum Msg {
        Inc,
        Dec,
    }
    struct CounterApp;
    impl Program for CounterApp {
        type Model = Model;
        type Msg = Msg;
        fn update(m: &mut Model, msg: Msg) {
            match msg {
                Msg::Inc => m.count += 1,
                Msg::Dec => m.count -= 1,
            }
        }
        fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
            ui.column(
                Style::default()
                    .bg(Color::from_hex(0x1a1a24))
                    .padding_all(20.0)
                    .gap(10.0)
                    .grow(1.0),
                |ui| {
                    ui.label_styled(
                        "UNUI windowed (vello)",
                        Style::default().font_size(20.0).fg(Color::WHITE),
                    );
                    ui.label(&format!("count: {}", m.count));
                    ui.row(Style::default().gap(8.0), |ui| {
                        ui.button_msg("-", Msg::Dec);
                        ui.button_msg("+", Msg::Inc);
                    });
                },
            );
        }
    }

    struct App {
        window: Option<Arc<Window>>,
        app: Option<unui::App<CounterApp>>,
        dev: Option<VelloDevice>,
        mouse: Option<Point>,
        mouse_down: bool,
        click_edge: bool,
        deadline: Option<std::time::Instant>,
    }
    impl App {
        fn redraw(&mut self) {
            if let (Some(app), Some(dev)) = (&mut self.app, &mut self.dev) {
                let input = FrameInput {
                    mouse: self.mouse,
                    click_edge: self.click_edge,
                    mouse_down: self.mouse_down,
                    ..Default::default()
                };
                self.click_edge = false;
                app.frame_with(&input, dev);
            }
        }
    }
    impl ApplicationHandler for App {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            let attrs = WindowAttributes::default()
                .with_title("UNUI — windowed (vello)")
                .with_inner_size(winit::dpi::PhysicalSize::new(520, 320));
            let window = match event_loop.create_window(attrs) {
                Ok(w) => Arc::new(w),
                Err(e) => {
                    eprintln!("create_window failed: {e:?}");
                    event_loop.exit();
                    return;
                }
            };
            let instance =
                wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let surface = match instance.create_surface(window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("create_surface failed: {e:?}");
                    event_loop.exit();
                    return;
                }
            };
            match VelloDevice::for_surface(&instance, surface, 520, 320) {
                Ok(mut dev) => {
                    // Vector glyph outlines from cosmic-text; without a text
                    // system installed, VelloDevice skips Text items.
                    #[cfg(feature = "shaped-text")]
                    dev.set_text_system(std::rc::Rc::new(CosmicTextSystem::new()));
                    self.dev = Some(dev);
                }
                Err(e) => {
                    eprintln!("vello surface failed: {e}");
                    event_loop.exit();
                    return;
                }
            }
            self.app = Some(unui::App::<CounterApp>::new(
                Model { count: 0 },
                Size::new(520.0, 320.0),
            ));
            self.window = Some(window);
            self.redraw();
        }
        fn window_event(
            &mut self,
            event_loop: &ActiveEventLoop,
            _id: WindowId,
            event: WindowEvent,
        ) {
            if self
                .deadline
                .is_some_and(|d| std::time::Instant::now() >= d)
            {
                event_loop.exit();
                return;
            }
            match event {
                WindowEvent::CloseRequested => event_loop.exit(),
                WindowEvent::Resized(s) => {
                    if s.width == 0 || s.height == 0 {
                        return;
                    }
                    if let Some(app) = &mut self.app {
                        app.resize(Size::new(s.width as f32, s.height as f32));
                    }
                    if let Some(dev) = &mut self.dev {
                        dev.resize(s.width, s.height);
                    }
                    self.redraw();
                }
                WindowEvent::CursorMoved { position, .. } => {
                    self.mouse = Some(Point::new(position.x as f32, position.y as f32));
                    self.redraw();
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    self.mouse_down = true;
                    self.click_edge = true;
                    self.redraw();
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Left,
                    ..
                } => {
                    self.mouse_down = false;
                    self.redraw();
                }
                WindowEvent::KeyboardInput { event: key, .. } => {
                    if key.state == ElementState::Pressed
                        && key.logical_key
                            == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)
                    {
                        event_loop.exit();
                    }
                }
                WindowEvent::RedrawRequested => self.redraw(),
                _ => {}
            }
        }
    }

    let deadline = std::env::var("UNUI_SMOKE_SECONDS")
        .or_else(|_| std::env::var("FUSION_SMOKE_SECONDS"))
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .map(|s| std::time::Instant::now() + std::time::Duration::from_secs_f64(s));
    let event_loop = EventLoop::new().expect("event loop");
    if deadline.is_some() {
        event_loop.set_control_flow(ControlFlow::Poll);
    }
    let mut app = App {
        window: None,
        app: None,
        dev: None,
        mouse: None,
        mouse_down: false,
        click_edge: false,
        deadline,
    };
    event_loop.run_app(&mut app).expect("run vello windowed");
    println!("vello windowed smoke: exited cleanly");
}

#[cfg(not(all(feature = "window", feature = "vello")))]
fn main() {
    eprintln!(
        "vello_windowed needs window+vello: cargo run --features window,vello --example vello_windowed"
    );
    std::process::exit(2);
}
