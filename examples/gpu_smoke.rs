//! Offscreen wgpu proof: renders the dashboard scene to a GPU texture,
//! reads it back, and compares pixels against the CPU renderer.
//! Run: cargo run --release --features window --example gpu_smoke
#[cfg(feature = "window")]
fn main() {
    use irui::*;

    struct Model {
        count: i32,
    }
    #[derive(Clone)]
    enum Msg {
        #[allow(dead_code)]
        Inc,
    }
    struct CounterApp;
    impl Program for CounterApp {
        type Model = Model;
        type Msg = Msg;
        fn update(m: &mut Model, _msg: Msg) {
            m.count += 1;
        }
        fn view(m: &mut Model, ui: &mut Ui<'_, Msg>) {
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
                    ui.label(&format!("count: {}", m.count));
                    ui.row(Style::default().gap(8.0), |ui| {
                        ui.button_msg("+", Msg::Inc);
                    });
                },
            );
        }
    }

    let (w, h) = (520u32, 300u32);
    // CPU reference frame.
    let mut cpu = App::<CounterApp>::new(Model { count: 7 }, Size::new(w as f32, h as f32));
    #[cfg(feature = "shaped-text")]
    let sys = std::rc::Rc::new(CosmicTextSystem::new());
    #[cfg(feature = "shaped-text")]
    cpu.set_text_system(sys.clone());
    cpu.frame(&FrameInput::default());
    let btn = cpu.find_rect("+").expect("button laid out");
    let cpu_bg = cpu.renderer.pixel(4, 4);
    // Sample inside the button but clear of its "+" glyph.
    let (bx, by) = ((btn.x + 3.0) as u32, (btn.y + 3.0) as u32);
    let cpu_btn = cpu.renderer.pixel(bx, by);

    // GPU frame (offscreen texture, no window).
    let mut gpu = App::<CounterApp>::new(Model { count: 7 }, Size::new(w as f32, h as f32));
    let mut renderer = WgpuRenderer::new_offscreen(w, h).expect("wgpu offscreen renderer");
    println!("adapter: {}", renderer.adapter_name);
    #[cfg(feature = "shaped-text")]
    {
        gpu.set_text_system(sys.clone());
        renderer.set_dynamic_text_system(sys);
        println!("shaped atlas: bounded on-demand glyphs");
    }
    let profiling = renderer.enable_profiling();
    println!("gpu timestamp profiling enabled: {profiling}");
    let s = gpu.frame_with(&FrameInput::default(), &mut renderer);
    if profiling {
        // One more draw so timestamps from a steady-state frame are measured.
        let _ = gpu.frame_with(
            &FrameInput {
                mouse: Some(Point::new(10.0, 10.0)),
                ..Default::default()
            },
            &mut renderer,
        );
        println!("last gpu draw: {:?} us", renderer.last_gpu_us());
    }
    println!(
        "frame: {} nodes, {} items, {} batches, presented={}",
        s.nodes, s.items, s.batches, renderer.frames_presented
    );
    let (gw, gh, px) = renderer.read_offscreen().expect("readback");
    assert_eq!((gw, gh), (w, h));
    let gp = |x: u32, y: u32| {
        let i = ((y * gw + x) * 4) as usize;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    let (gr, gg, gb, ga) = gp(4, 4);
    let (br, bgc, bb, ba) = gp(bx, by);
    println!("bg   cpu={cpu_bg:?} gpu=rgba({gr},{gg},{gb},{ga})");
    println!("btn  cpu={cpu_btn:?} gpu=rgba({br},{bgc},{bb},{ba}) at ({bx},{by})");
    let close = |a: u8, b: u8| a.abs_diff(b) <= 4;
    assert!(
        close(gr, cpu_bg.r) && close(gg, cpu_bg.g) && close(gb, cpu_bg.b) && ga == 255,
        "GPU bg pixel mismatch"
    );
    assert!(
        close(br, cpu_btn.r) && close(bgc, cpu_btn.g) && close(bb, cpu_btn.b) && ba == 255,
        "GPU button pixel mismatch"
    );
    // Text must have rasterized on GPU too: some white-ish pixels in the title line.
    let mut white = 0u32;
    for y in 20..45 {
        for x in 20..260 {
            let (r, g, b, _) = gp(x, y);
            if r > 200 && g > 200 && b > 200 {
                white += 1;
            }
        }
    }
    println!("bright title pixels on GPU: {white}");
    assert!(white > 20, "GPU text atlas did not render");
    println!("GPU SMOKE OK: wgpu scene matches CPU renderer at sampled pixels");
}

#[cfg(not(feature = "window"))]
fn main() {
    eprintln!(
        "gpu_smoke needs the window feature: cargo run --features window --example gpu_smoke"
    );
    std::process::exit(2);
}
