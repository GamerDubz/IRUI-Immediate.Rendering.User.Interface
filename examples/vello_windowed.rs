//! Live window on the GPU Vello backend. Run: cargo run --features window,vello --example vello_windowed
#[cfg(all(feature = "window", feature = "vello"))]
fn main() {
    use irui::{vello_wgpu as wgpu, *};
    use std::sync::Arc;
    use winit::{
        application::ApplicationHandler,
        event::{ElementState, MouseButton, WindowEvent},
        event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
        window::{Window, WindowAttributes, WindowId},
    };

    #[derive(Clone)]
    enum Msg {
        Inc,
        Dec,
    }
    struct CounterApp;
    impl Program for CounterApp {
        type Model = i32;
        type Msg = Msg;
        fn update(m: &mut i32, msg: Msg) -> Task<Self::Msg> {
            match msg {
                Msg::Inc => *m += 1,
                Msg::Dec => *m -= 1,
            }
            Task::none()
        }
        fn view(m: &mut i32, ui: &mut Ui<'_, Msg>) {
            ui.column(
                Style::default()
                    .bg(Color::from_hex(0x1a1a24))
                    .padding_all(20.0)
                    .gap(10.0)
                    .grow(1.0),
                |ui| {
                    ui.label_styled(
                        "IRUI windowed (vello)",
                        Style::default().font_size(20.0).fg(Color::WHITE),
                    );
                    ui.label(&format!("count: {m}"));
                    ui.row(Style::default().gap(8.0), |ui| {
                        ui.add(Button::new("-").on_press(Msg::Dec));
                        ui.add(Button::new("+").on_press(Msg::Inc));
                    });
                },
            );
        }
    }

    struct Host {
        window: Option<Arc<Window>>,
        app: Option<App<CounterApp>>,
        dev: Option<VelloDevice>,
        mouse: Option<Point>,
        down: bool,
        click: bool,
        deadline: Option<std::time::Instant>,
    }
    impl Host {
        fn redraw(&mut self) {
            if let (Some(app), Some(dev)) = (&mut self.app, &mut self.dev) {
                let input = FrameInput {
                    mouse: self.mouse,
                    click_edge: self.click,
                    mouse_down: self.down,
                    ..Default::default()
                };
                self.click = false;
                app.frame_with(&input, dev);
            }
        }
    }
    impl ApplicationHandler for Host {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            let attrs = WindowAttributes::default()
                .with_title("IRUI — windowed (vello)")
                .with_inner_size(winit::dpi::PhysicalSize::new(520, 320));
            let Ok(w) = el.create_window(attrs).map(Arc::new) else {
                el.exit();
                return;
            };
            let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let Ok(surf) = inst.create_surface(w.clone()) else {
                el.exit();
                return;
            };
            #[allow(unused_mut)]
            let Ok(mut dev) = VelloDevice::for_surface(&inst, surf, 520, 320) else {
                el.exit();
                return;
            };
            #[cfg(feature = "shaped-text")]
            dev.set_text_system(std::rc::Rc::new(CosmicTextSystem::new()));
            self.dev = Some(dev);
            self.app = Some(App::<CounterApp>::new(0, Size::new(520.0, 320.0)));
            self.window = Some(w);
            self.redraw();
        }
        fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
            if self
                .deadline
                .is_some_and(|d| std::time::Instant::now() >= d)
            {
                el.exit();
                return;
            }
            match ev {
                WindowEvent::CloseRequested => el.exit(),
                WindowEvent::Resized(s) if s.width > 0 && s.height > 0 => {
                    if let Some(a) = &mut self.app {
                        a.resize(Size::new(s.width as f32, s.height as f32));
                    }
                    if let Some(d) = &mut self.dev {
                        d.resize(s.width, s.height);
                    }
                    self.redraw();
                }
                WindowEvent::CursorMoved { position: p, .. } => {
                    self.mouse = Some(Point::new(p.x as f32, p.y as f32));
                    self.redraw();
                }
                WindowEvent::MouseInput {
                    state,
                    button: MouseButton::Left,
                    ..
                } => {
                    self.down = state == ElementState::Pressed;
                    self.click = self.down;
                    self.redraw();
                }
                WindowEvent::KeyboardInput { event: k, .. }
                    if k.state == ElementState::Pressed
                        && k.logical_key
                            == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape) =>
                {
                    el.exit()
                }
                WindowEvent::RedrawRequested => self.redraw(),
                _ => {}
            }
        }
    }

    let deadline = std::env::var("IRUI_SMOKE_SECONDS")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .map(|s| std::time::Instant::now() + std::time::Duration::from_secs_f64(s));
    let el = EventLoop::new().expect("event loop");
    if deadline.is_some() {
        el.set_control_flow(ControlFlow::Poll);
    }
    el.run_app(&mut Host {
        window: None,
        app: None,
        dev: None,
        mouse: None,
        down: false,
        click: false,
        deadline,
    })
    .expect("run vello");
}

#[cfg(not(all(feature = "window", feature = "vello")))]
fn main() {
    eprintln!("vello_windowed needs --features window,vello");
    std::process::exit(2);
}
