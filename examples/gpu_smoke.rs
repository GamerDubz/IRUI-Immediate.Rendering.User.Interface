//! Offscreen wgpu proof: compares GPU readback against CPU renderer.
#[cfg(feature = "window")]
fn main() {
    use irui::*;

    #[derive(Clone)]
    enum Msg {
        Inc,
    }
    struct CounterApp;
    impl Program for CounterApp {
        type Model = i32;
        type Msg = Msg;
        fn update(m: &mut i32, _: Msg) -> Task<Self::Msg> {
            *m += 1;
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
                    let title = if cfg!(feature = "shaped-text") {
                        "IRUI Counter — É Ω"
                    } else {
                        "IRUI Counter"
                    };
                    ui.label_styled(title, Style::default().font_size(20.0).fg(Color::WHITE));
                    ui.label(&format!("count: {m}"));
                    ui.row(Style::default().gap(8.0), |ui| {
                        ui.add(Button::new("+").on_press(Msg::Inc));
                    });
                },
            );
        }
    }

    let (w, h) = (520u32, 300u32);
    let mut cpu = App::<CounterApp>::new(7, Size::new(w as f32, h as f32));
    #[cfg(feature = "shaped-text")]
    let sys = std::rc::Rc::new(CosmicTextSystem::new());
    #[cfg(feature = "shaped-text")]
    cpu.set_text_system(sys.clone());
    cpu.frame(&FrameInput::default());
    let btn = cpu.find_rect("+").expect("button");
    let (bx, by) = ((btn.x + 3.0) as u32, (btn.y + 3.0) as u32);
    let (cpu_bg, cpu_btn) = (cpu.renderer.pixel(4, 4), cpu.renderer.pixel(bx, by));

    let mut gpu = App::<CounterApp>::new(7, Size::new(w as f32, h as f32));
    let mut ren = WgpuRenderer::new_offscreen(w, h).expect("wgpu offscreen");
    #[cfg(feature = "shaped-text")]
    {
        gpu.set_text_system(sys.clone());
        ren.set_dynamic_text_system(sys);
    }
    let prof = ren.enable_profiling();
    let s = gpu.frame_with(&FrameInput::default(), &mut ren);
    if prof {
        let _ = gpu.frame_with(
            &FrameInput {
                mouse: Some(Point::new(10.0, 10.0)),
                ..Default::default()
            },
            &mut ren,
        );
        println!("last gpu draw: {:?} us", ren.last_gpu_us());
    }
    println!(
        "adapter={} nodes={} items={} batches={} presented={}",
        ren.adapter_name, s.nodes, s.items, s.batches, ren.frames_presented
    );
    let (gw, gh, px) = ren.read_offscreen().expect("readback");
    assert_eq!((gw, gh), (w, h));
    let gp = |x: u32, y: u32| {
        let i = ((y * gw + x) * 4) as usize;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    let close = |a: u8, b: u8| a.abs_diff(b) <= 4;
    let ((gr, gg, gb, ga), (br, bgc, bb, ba)) = (gp(4, 4), gp(bx, by));
    assert!(close(gr, cpu_bg.r) && close(gg, cpu_bg.g) && close(gb, cpu_bg.b) && ga == 255);
    assert!(close(br, cpu_btn.r) && close(bgc, cpu_btn.g) && close(bb, cpu_btn.b) && ba == 255);
    let white = (20..45)
        .flat_map(|y| (20..260).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let (r, g, b, _) = gp(x, y);
            r > 200 && g > 200 && b > 200
        })
        .count();
    assert!(white > 20, "GPU text atlas did not render");
    println!("GPU SMOKE OK (white title pixels: {white})");
}

#[cfg(not(feature = "window"))]
fn main() {
    eprintln!("gpu_smoke needs --features window");
    std::process::exit(2);
}
