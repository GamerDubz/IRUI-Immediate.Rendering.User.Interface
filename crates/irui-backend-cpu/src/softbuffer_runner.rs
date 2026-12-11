//! CPU window runner (feature `softbuffer`): winit event loop over
//! softbuffer presentation from the CPU renderer.

use irui_core::core::*;
use irui_frontends::ui::{App, Program};
use irui_frontends::winit_input::{run_winit_loop, WinitBackend, WinitInput};
use std::num::NonZeroU32;
use std::sync::Arc;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::Window;

irui_frontends::define_winit_runner_extras!();

#[inline(always)]
fn copy_pixels(dst: &mut [u32], src: &[u32]) {
    let n = dst.len().min(src.len());
    let (dst_chunks, dst_tail) = dst[..n].as_chunks_mut::<8>();
    let (src_chunks, src_tail) = src[..n].as_chunks::<8>();
    for (dst, src) in dst_chunks.iter_mut().zip(src_chunks) {
        for i in 0..8 {
            dst[i] = src[i] & 0x00ff_ffff;
        }
    }
    for (dst, src) in dst_tail.iter_mut().zip(src_tail) {
        *dst = src & 0x00ff_ffff;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn copy_pixels_avx2(dst: &mut [u32], src: &[u32]) {
    copy_pixels(dst, src);
}

fn copy_full_buffer(dst: &mut [u32], src: &[u32]) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: this branch runs only when the processor supports AVX2.
        unsafe { copy_pixels_avx2(dst, src) };
        return;
    }
    copy_pixels(dst, src);
}

fn prepare_cpu_present(
    target: &mut [u32],
    source: &[u32],
    (w, h): (u32, u32),
    age: u8,
    force_full: bool,
    damage: &[Rect],
    rects: &mut Vec<softbuffer::Rect>,
) {
    rects.clear();
    if age == 1 && !force_full && damage.is_empty() {
        return;
    }
    if !force_full {
        for r in damage {
            if ![r.x, r.y, r.right(), r.bottom()]
                .iter()
                .all(|v| v.is_finite())
            {
                rects.clear();
                break;
            }
            if let Some((x, y, cw, ch)) = r.pixel_bounds(w, h) {
                if let (Some(width), Some(height)) = (NonZeroU32::new(cw), NonZeroU32::new(ch)) {
                    rects.push(softbuffer::Rect {
                        x,
                        y,
                        width,
                        height,
                    });
                }
            }
        }
    }
    let total_pixels = u64::from(w) * u64::from(h);
    let area = rects.iter().fold(0u64, |s, r| {
        s.saturating_add(u64::from(r.width.get()) * u64::from(r.height.get()))
    });
    if !rects.is_empty() && area >= total_pixels / 2 {
        // Large redraws copy the full buffer; clear damage rects so softbuffer
        // uses a single full-window `present()` instead of `present_with_damage`.
        rects.clear();
        copy_full_buffer(target, source);
    } else if age == 1 && !rects.is_empty() {
        let stride = w as usize;
        for r in rects.iter() {
            let rw = r.width.get() as usize;
            if r.x == 0 && rw == stride {
                let s = r.y as usize * stride;
                let e = (r.y + r.height.get()) as usize * stride;
                copy_pixels(&mut target[s..e], &source[s..e]);
            } else {
                for y in r.y..r.y + r.height.get() {
                    let s = y as usize * stride + r.x as usize;
                    let e = s + rw;
                    copy_pixels(&mut target[s..e], &source[s..e]);
                }
            }
        }
    } else {
        copy_full_buffer(target, source);
    }
}

#[derive(Default)]
struct PresentRetry(Option<std::time::Instant>);

impl PresentRetry {
    fn after_present(&mut self, ok: bool) {
        self.0 = (!ok).then(|| std::time::Instant::now() + std::time::Duration::from_millis(100));
    }
    fn wake_deadline(&self, app: Option<std::time::Instant>) -> Option<std::time::Instant> {
        self.0.into_iter().chain(app).min()
    }
}

/// Zero-GPU windowed path (feature `softbuffer`): winit events in, the
/// software CPU framebuffer blitted straight to the window. Same
/// `FrameInput` pipeline as the wgpu runner — no GPU required. Under
/// feature `accesskit-winit` it also feeds the live platform accessibility
/// tree (initial tree, per-frame updates, Click/Focus actions), like the
/// wgpu runner.
pub fn run_windowed_cpu<P: Program>(
    model: P::Model,
    title: &str,
    size: Size,
) -> Result<(), Box<dyn std::error::Error>> {
    struct CpuBackend {
        surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
        surface_size: (u32, u32),
        force_full: bool,
        retry: PresentRetry,
        damage_rects: Vec<softbuffer::Rect>,
        extras: RunnerExtras,
    }

    impl CpuBackend {
        fn present<P: Program>(&mut self, app: &App<P>) -> bool {
            let Some(surface) = &mut self.surface else {
                return false;
            };
            let (Some(w), Some(h)) = (
                NonZeroU32::new(app.renderer.w),
                NonZeroU32::new(app.renderer.h),
            ) else {
                return false;
            };
            let dims = (w.get(), h.get());
            if self.surface_size != dims {
                if surface.resize(w, h).is_err() {
                    return false;
                }
                self.surface_size = dims;
            }
            let Ok(mut buf) = surface.buffer_mut() else {
                return false;
            };
            let sz = (buf.width().get(), buf.height().get());
            if sz != (app.renderer.w, app.renderer.h) {
                return false;
            }
            let age = buf.age();
            prepare_cpu_present(
                &mut buf,
                &app.renderer.fb,
                sz,
                age,
                self.force_full,
                app.last_damage_rects(),
                &mut self.damage_rects,
            );
            (if self.damage_rects.is_empty() {
                buf.present()
            } else {
                buf.present_with_damage(&self.damage_rects)
            })
            .is_ok()
        }
    }

    impl<P: Program> WinitBackend<P, RunnerEvent> for CpuBackend {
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
            _app: &mut App<P>,
            _: bool,
        ) -> Result<(), Box<dyn std::error::Error>> {
            let phys = window.inner_size();
            let ctx = softbuffer::Context::new(window.clone())?;
            let mut surface = softbuffer::Surface::new(&ctx, window.clone())?;
            let init_w = phys.width.max(1);
            let init_h = phys.height.max(1);
            if surface
                .resize(
                    NonZeroU32::new(init_w).unwrap(),
                    NonZeroU32::new(init_h).unwrap(),
                )
                .is_ok()
            {
                self.surface_size = (init_w, init_h);
            }
            drop(ctx);
            self.surface = Some(surface);
            #[cfg(feature = "shaped-text")]
            _app.set_text_system(std::rc::Rc::new(
                irui_layout::shaping::CosmicTextSystem::new(),
            ));
            #[cfg(feature = "accesskit-winit")]
            {
                _app.frame(&irui_frontends::ui::FrameInput::default());
                self.extras
                    .install_a11y(_el, window, _proxy, _app, "windowed-cpu");
                // That frame ran only to build the accessibility tree while
                // the window is hidden; forget it so the first visible frame paints.
                _app.resize(_app.viewport);
            }
            Ok(())
        }
        fn on_user_event(&mut self, ev: RunnerEvent, app: Option<&mut App<P>>) -> bool {
            self.extras.on_user_event(ev, app)
        }
        fn on_window_event(&mut self, w: &Window, ev: &WindowEvent) {
            self.extras.on_window_event(w, ev);
        }
        fn on_resize(&mut self, _: Size) {
            self.force_full = true;
        }
        fn on_redraw(&mut self, app: &mut App<P>, input: &mut WinitInput) {
            let stats = app.frame(&self.extras.take_frame(input));
            self.extras.after_frame(app);
            if !stats.skipped || self.force_full {
                let ok = self.present(app);
                self.force_full = !ok;
                self.retry.after_present(ok);
            }
        }
        fn wake_deadline(&self, app: Option<std::time::Instant>) -> Option<std::time::Instant> {
            self.retry.wake_deadline(app)
        }
        fn paste(&self) -> Option<String> {
            self.extras.paste()
        }
        fn copy(&self, text: &str) {
            self.extras.copy(text);
        }
    }

    run_winit_loop::<P, RunnerEvent, _>(
        model,
        title,
        size,
        false,
        CpuBackend {
            surface: None,
            surface_size: (0, 0),
            force_full: true,
            retry: PresentRetry::default(),
            damage_rects: Vec::new(),
            extras: RunnerExtras::default(),
        },
    )
}

#[cfg(test)]
mod cpu_present_tests {
    use super::*;

    #[test]
    fn full_buffer_copy_matches_scalar_for_unaligned_slices_and_tail() {
        let source: Vec<_> = (0..203u32).map(|i| i.wrapping_mul(0xa3b4_c5d6)).collect();
        let mut target = [u32::MAX; 204];
        let mut reference = target;
        copy_full_buffer(&mut target[1..], &source[2..]);
        copy_pixels(&mut reference[1..], &source[2..]);
        assert_eq!(target, reference);
        assert_eq!(target[0], u32::MAX);
        assert_eq!(&target[202..], &[u32::MAX; 2]);
    }

    #[test]
    fn present_retry_and_damage_copy() {
        let (mut retry, now) = (PresentRetry::default(), std::time::Instant::now());
        retry.after_present(false);
        assert!(retry.wake_deadline(None).unwrap() > now);
        assert_eq!(retry.wake_deadline(Some(now)), Some(now));
        retry.after_present(true);
        assert_eq!(retry.wake_deadline(None), None);

        let (mut target, source) = ([0x0000_00ff; 48], [0x9aff_0012; 48]);
        let mut exp = target;
        for y in 1..3 {
            exp[y * 8..y * 8 + 3].fill(0x00ff_0012);
        }
        let dmg = [
            Rect::new(-0.3, 1.5, 2.5, 1.1),
            Rect::new(12.0, 1.0, 5.0, 5.0),
        ];
        let mut rects = Vec::new();
        prepare_cpu_present(&mut target, &source, (8, 6), 1, false, &dmg, &mut rects);
        assert_eq!(rects.len(), 1);
        let r = rects[0];
        assert_eq!((r.x, r.y, r.width.get(), r.height.get()), (0, 1, 3, 2));
        assert_eq!(target, exp);

        let (src2, exp2) = ([0xff00_0012, 0x5500_ff00], [0x0000_0012, 0x0000_ff00]);
        for (age, forced) in [(1, false), (0, false), (2, false), (1, true)] {
            let mut t = if age == 1 && !forced { exp2 } else { [0; 2] };
            prepare_cpu_present(&mut t, &src2, (2, 1), age, forced, &[], &mut rects);
            assert!(rects.is_empty());
            assert_eq!(t, exp2);
        }
        for (age, retry) in [(0, false), (2, false), (1, true)] {
            let mut t = [0xffff_ffff; 16];
            prepare_cpu_present(
                &mut t,
                &[0xe211_2233; 16],
                (4, 4),
                age,
                retry,
                &[Rect::new(0.0, 0.0, 1.0, 1.0)],
                &mut rects,
            );
            assert_eq!((t, rects.is_empty()), ([0x0011_2233; 16], retry));
        }

        // Large redraw (>= 50% area) falls back to full copy and clears damage
        // rects so softbuffer calls `present()` directly.
        let mut t = [0xffff_ffff; 16];
        prepare_cpu_present(
            &mut t,
            &[0xff22_3344; 16],
            (4, 4),
            1,
            false,
            &[Rect::new(0.0, 0.0, 4.0, 3.0)],
            &mut rects,
        );
        assert_eq!((t, rects.is_empty()), ([0x0022_3344; 16], true));
    }
}
