//! Small, opt-in CPU ray-traced viewport. No change to IRUI's UI renderer.
//! Headless: cargo run --release --example ray_viewport
//! Add `-- --ray-query` to opt into native Vulkan ray queries with CPU fallback.
//! Interactive: cargo run --release --features window --example ray_viewport
use irui::*;
#[cfg(all(feature = "window", not(target_arch = "wasm32")))]
#[path = "ray_viewport/ray_query.rs"]
mod ray_query;
use std::{
    ops::{Add, Mul, Sub},
    rc::Rc,
};

const W: usize = 96;
const H: usize = 64;
const SCALE: f32 = 5.0;
const SIZE: Size = Size { w: 512.0, h: 450.0 };

#[derive(Clone, Copy)]
struct V(f32, f32, f32);
impl V {
    fn dot(self, b: Self) -> f32 {
        self.0 * b.0 + self.1 * b.1 + self.2 * b.2
    }
    fn unit(self) -> Self {
        self * self.dot(self).sqrt().recip()
    }
}
impl Add for V {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(self.0 + b.0, self.1 + b.1, self.2 + b.2)
    }
}
impl Sub for V {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        self + b * -1.0
    }
}
impl Mul<f32> for V {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        Self(self.0 * k, self.1 * k, self.2 * k)
    }
}

const SPHERES: [(V, f32, V); 2] = [
    (V(-0.65, -0.25, 3.0), 0.75, V(0.25, 0.52, 0.78)),
    (V(0.8, -0.44, 3.45), 0.56, V(0.9, 0.35, 0.12)),
];
const LIGHT: V = V(-2.0, 4.0, -1.0);
const BIAS: f32 = 0.001;

struct Hit {
    t: f32,
    normal: V,
    color: V,
    mirror: f32,
}

fn intersect(origin: V, ray: V, limit: f32) -> Option<Hit> {
    let floor = (-1.0 - origin.1) / ray.1;
    let mut hit = if ray.1 < 0.0 && floor > BIAS && floor < limit {
        let p = origin + ray * floor;
        let cell = (p.0.floor() + p.2.floor()).rem_euclid(2.0);
        let tint = if cell == 0.0 { 0.24 } else { 0.58 };
        Some(Hit {
            t: floor,
            normal: V(0.0, 1.0, 0.0),
            color: V(tint, tint, tint),
            mirror: 0.0,
        })
    } else {
        None
    };
    let mut nearest = hit.as_ref().map_or(limit, |h| h.t);
    for (center, radius, color) in SPHERES {
        let oc = origin - center;
        let b = oc.dot(ray);
        let d = b * b - oc.dot(oc) + radius * radius;
        if d < 0.0 {
            continue;
        }
        let near = -b - d.sqrt();
        let t = if near > BIAS { near } else { -b + d.sqrt() };
        if t > BIAS && t < nearest {
            nearest = t;
            hit = Some(Hit {
                t,
                normal: (origin + ray * t - center) * radius.recip(),
                color,
                mirror: 0.4,
            });
        }
    }
    hit
}

fn shade(origin: V, ray: V, reflection: bool) -> V {
    let Some(hit) = intersect(origin, ray, f32::INFINITY) else {
        return V(0.12, 0.19, 0.33) + V(0.19, 0.15, 0.10) * (1.0 - ray.1.max(0.0));
    };
    let point = origin + ray * hit.t + hit.normal * BIAS;
    let to_light = LIGHT - point;
    let light_dir = to_light.unit();
    let diffuse = hit.normal.dot(light_dir).max(0.0);
    let lit = diffuse > 0.0 && intersect(point, light_dir, to_light.dot(to_light).sqrt()).is_none();
    let direct = hit.color * (0.18 + if lit { 0.82 * diffuse } else { 0.0 });
    if reflection && hit.mirror > 0.0 {
        let bounced = ray - hit.normal * (2.0 * ray.dot(hit.normal));
        direct * (1.0 - hit.mirror) + shade(point, bounced, false) * hit.mirror
    } else {
        direct
    }
}

fn camera_origin(camera: bool) -> V {
    V(if camera { 0.6 } else { -0.6 }, 0.12, 0.0)
}

fn trace(camera: bool) -> impl Iterator<Item = Color> {
    let origin = camera_origin(camera);
    let channel = |v: f32, levels: f32| (v.clamp(0.0, 1.0).sqrt() * levels).round() as u8;
    (0..W * H).map(move |i| {
        let (x, y) = (i % W, i / W);
        let ray = V(
            (2.0 * x as f32 + 1.0 - W as f32) / H as f32 * 0.55 - origin.0 * 0.28,
            (H as f32 - 2.0 * y as f32 - 1.0) / H as f32 * 0.55 - 0.08,
            1.0,
        )
        .unit();
        let V(r, g, b) = shade(origin, ray, true);
        Color::rgb(
            channel(r, 31.0) * 8,
            channel(g, 63.0) * 4,
            channel(b, 31.0) * 8,
        )
    })
}

// Merge equal horizontal pixels into a single ordinary IRUI paint rectangle.
type Run = (usize, usize, usize, Color);
fn runs(pixels: impl IntoIterator<Item = Color>) -> Rc<[Run]> {
    let mut out: Vec<Run> = Vec::new();
    for (i, color) in pixels.into_iter().enumerate() {
        let (x, y) = (i % W, i / W);
        if x != 0 {
            if let Some((_, _, width, last)) = out.last_mut() {
                if *last == color {
                    *width += 1;
                    continue;
                }
            }
        }
        out.push((x, y, 1, color));
    }
    out.into()
}

#[derive(Clone)]
struct Preview {
    camera: bool,
    runs: Rc<[Run]>,
}
impl CustomWidget for Preview {
    fn measure(&self, _: Size) -> Size {
        Size::new(W as f32 * SCALE, H as f32 * SCALE)
    }
    fn paint(&self, rect: Rect, out: &mut Vec<DisplayItem>) {
        for &(x, y, width, color) in self.runs.iter() {
            out.push(DisplayItem::Rect {
                rect: Rect::new(
                    rect.x + x as f32 * SCALE,
                    rect.y + y as f32 * SCALE,
                    width as f32 * SCALE,
                    SCALE,
                ),
                color,
                radius: 0.0,
                border: None,
            });
        }
    }
    fn damage_key(&self) -> u64 {
        u64::from(self.camera)
    }
    fn accessibility(&self) -> Option<AccessInfo> {
        Some(AccessInfo {
            role: AccessRole::Generic,
            label: "Ray-traced spheres with shadows and reflections".into(),
        })
    }
}

struct Model {
    camera: bool,
    frames: [Rc<[Run]>; 2],
    mode: &'static str,
}
impl Model {
    fn cpu() -> Self {
        Self {
            camera: false,
            frames: [false, true].map(|c| runs(trace(c))),
            mode: "CPU ray tracing",
        }
    }

    #[cfg(all(feature = "window", not(target_arch = "wasm32")))]
    fn ray_query() -> Result<Self, Box<dyn std::error::Error>> {
        let (tracer, adapter) = pollster::block_on(ray_query::Tracer::new())?;
        let mode = if adapter.device_type == wgpu::DeviceType::Cpu {
            "Vulkan ray queries (software adapter)"
        } else {
            "Vulkan ray queries"
        };
        eprintln!("{mode}: {}", adapter.name);
        Ok(Self {
            camera: false,
            frames: [runs(tracer.trace(false)?), runs(tracer.trace(true)?)],
            mode,
        })
    }
}
enum Viewport {}
impl Program for Viewport {
    type Model = Model;
    type Msg = ();
    fn update(_: &mut Model, _: ()) {}
    fn view(model: &mut Model, ui: &mut Ui<'_, ()>) {
        ui.column(Style::default().padding_all(16.0).gap(10.0), |ui| {
            ui.label(model.mode);
            if ui.button_enabled_styled("Switch camera", true, Style::default().height(44.0)) {
                model.camera = !model.camera;
            }
            ui.custom(
                Box::new(Preview {
                    camera: model.camera,
                    runs: Rc::clone(&model.frames[usize::from(model.camera)]),
                }),
                Style::default().size(W as f32 * SCALE, H as f32 * SCALE),
            );
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut headless = !cfg!(feature = "window");
    let mut query = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--headless" => headless = true,
            "--ray-query" => query = true,
            _ => return Err("usage: ray_viewport [--headless] [--ray-query]".into()),
        }
    }
    let model = if query {
        #[cfg(all(feature = "window", not(target_arch = "wasm32")))]
        {
            Model::ray_query().unwrap_or_else(|error| {
                eprintln!("Ray queries unavailable: {error}. Using CPU.");
                Model::cpu()
            })
        }
        #[cfg(not(all(feature = "window", not(target_arch = "wasm32"))))]
        return Err("--ray-query requires a native build with --features window".into());
    } else {
        Model::cpu()
    };
    #[cfg(feature = "window")]
    if !headless {
        run_windowed::<Viewport>(model, "IRUI ray tracing", SIZE)?;
        return Ok(());
    }
    let _ = headless;
    let mut app = App::<Viewport>::new(model, SIZE);
    app.frame(&FrameInput::default());
    std::fs::create_dir_all("target")?;
    app.write_ppm("target/ray_viewport.ppm")?;
    println!("Wrote target/ray_viewport.ppm ({})", app.model.mode);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_nearest_hit_and_shadow_occlusion() {
        let center = SPHERES[0].0;
        let origin = V(center.0, center.1, 0.0);
        let ray = V(0.0, 0.0, 1.0);
        assert!((intersect(origin, ray, 4.0).unwrap().t - 2.25).abs() < 1e-5);
        assert!(intersect(origin, ray, 2.0).is_none());
        let floor = center + (center - LIGHT) * ((-1.0 - center.1) / (center.1 - LIGHT.1));
        let to_light = LIGHT - floor;
        assert!(intersect(floor, to_light.unit(), to_light.dot(to_light).sqrt()).is_some());
        let V(a, _, _) = shade(origin, ray, true);
        let V(b, _, _) = shade(origin, ray, false);
        assert!((a - b).abs() > 0.01);
    }

    #[cfg(all(feature = "window", not(target_arch = "wasm32")))]
    #[test]
    #[ignore = "requires a Vulkan adapter with experimental ray query support"]
    fn ray_queries_match_the_cpu_scene() {
        let (tracer, adapter) = pollster::block_on(ray_query::Tracer::new()).unwrap();
        eprintln!(
            "Ray-query adapter: {} ({:?})",
            adapter.name, adapter.device_type
        );
        for camera in [false, true] {
            let gpu = tracer.trace(camera).unwrap();
            assert_eq!(gpu.len(), W * H);
            let errors = gpu
                .iter()
                .zip(trace(camera))
                .filter(|(a, b)| **a != *b)
                .count();
            eprintln!("camera {camera}: {errors} differing pixels");
            assert!(errors < W * H / 100);
        }
    }

    #[test]
    fn ray_frame_reaches_the_viewport_and_idle_does_no_work() {
        let mut host = TestHarness::<Viewport>::new(Model::cpu(), SIZE);
        let switch = host
            .find_access(AccessRole::Button, "Switch camera")
            .unwrap();
        assert!(switch.rect.w >= 44.0 && switch.rect.h >= 44.0);
        let before = host.app.renderer.fb.clone();
        let preview = Rc::clone(&host.app.model.frames[0]);
        assert_eq!(preview.iter().map(|run| run.2).sum::<usize>(), W * H);
        assert!(preview.len() < W * H);
        let region = host
            .find_access(
                AccessRole::Generic,
                "Ray-traced spheres with shadows and reflections",
            )
            .unwrap()
            .rect;
        let &(x, y, _, color) = &preview[0];
        assert_eq!(
            host.app.renderer.pixel(
                (region.x + SCALE * x as f32) as u32,
                (region.y + SCALE * y as f32) as u32
            ),
            color
        );
        assert!(host.frame(&FrameInput::default()).skipped);
        assert!(Rc::ptr_eq(&preview, &host.app.model.frames[0]));
        host.press(KeyAction::Enter);
        host.frame(&FrameInput::default());
        assert!(host.app.model.camera);
        assert_ne!(host.app.renderer.fb, before);
        assert!(host.frame(&FrameInput::default()).skipped);
        host.press(KeyAction::Enter);
        host.frame(&FrameInput::default());
        assert_eq!(host.app.renderer.fb, before);
    }
}
