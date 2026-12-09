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

#[cfg(feature = "softbuffer")]
fn prepare_cpu_present(
    target: &mut [u32],
    source: &[u32],
    (w, h): (u32, u32),
    age: u8,
    force_full: bool,
    damage: &[Rect],
) -> Vec<softbuffer::Rect> {
    if age == 1 && !force_full && damage.is_empty() {
        return Vec::new();
    }
    let mut rects = Vec::new();
    if !force_full {
        for r in damage {
            if ![r.x, r.y, r.right(), r.bottom()]
                .iter()
                .all(|v| v.is_finite())
            {
                rects.clear();
                break;
            }
            let (x, y) = ((r.x as u32).min(w), (r.y as u32).min(h));
            let (rx, by) = (
                (r.right().ceil() as u32).min(w),
                (r.bottom().ceil() as u32).min(h),
            );
            if !r.is_empty() {
                if let (Some(width), Some(height)) = (
                    NonZeroU32::new(rx.saturating_sub(x)),
                    NonZeroU32::new(by.saturating_sub(y)),
                ) {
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
    let copy = |dst: &mut [u32], src: &[u32]| {
        for (o, p) in dst.iter_mut().zip(src) {
            *o = p & 0x00ff_ffff;
        }
    };
    let area = rects.iter().fold(0u64, |s, r| {
        s.saturating_add(u64::from(r.width.get()) * u64::from(r.height.get()))
    });
    if age == 1 && !rects.is_empty() && area < u64::from(w) * u64::from(h) / 2 {
        for r in &rects {
            for y in r.y..r.y + r.height.get() {
                let s = y as usize * w as usize + r.x as usize;
                let e = s + r.width.get() as usize;
                copy(&mut target[s..e], &source[s..e]);
            }
        }
    } else {
        copy(target, source);
    }
    rects
}

#[cfg(feature = "softbuffer")]
#[derive(Default)]
struct PresentRetry(Option<std::time::Instant>);

#[cfg(feature = "softbuffer")]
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
#[cfg(feature = "softbuffer")]
pub fn run_windowed_cpu<P: Program>(
    model: P::Model,
    title: &str,
    size: Size,
) -> Result<(), Box<dyn std::error::Error>> {
    struct CpuBackend {
        surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
        force_full: bool,
        retry: PresentRetry,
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
            if self.force_full && surface.resize(w, h).is_err() {
                return false;
            }
            let Ok(mut buf) = surface.buffer_mut() else {
                return false;
            };
            let sz = (buf.width().get(), buf.height().get());
            if sz != (app.renderer.w, app.renderer.h) {
                return false;
            }
            let age = buf.age();
            let dmg = prepare_cpu_present(
                &mut buf,
                &app.renderer.fb,
                sz,
                age,
                self.force_full,
                app.last_damage_rects(),
            );
            (if dmg.is_empty() {
                buf.present()
            } else {
                buf.present_with_damage(&dmg)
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
            app: &mut App<P>,
            _: bool,
        ) -> Result<(), String> {
            let phys = window.inner_size();
            let ctx = softbuffer::Context::new(window.clone())
                .map_err(|e| format!("softbuffer context failed: {e:?}"))?;
            let mut surface = softbuffer::Surface::new(&ctx, window.clone())
                .map_err(|e| format!("softbuffer surface failed: {e:?}"))?;
            let _ = surface.resize(
                NonZeroU32::new(phys.width.max(1)).unwrap(),
                NonZeroU32::new(phys.height.max(1)).unwrap(),
            );
            drop(ctx);
            self.surface = Some(surface);
            #[cfg(feature = "accesskit-winit")]
            {
                app.frame(&irui_frontends::ui::FrameInput::default());
                self.extras
                    .install_a11y(_el, window, _proxy, app, "windowed-cpu");
                // That frame ran only to build the accessibility tree while
                // the window is hidden; forget it so the first visible frame paints.
                app.resize(app.viewport);
            }
            #[cfg(feature = "shaped-text")]
            app.set_text_system(std::rc::Rc::new(
                irui_layout::shaping::CosmicTextSystem::new(),
            ));
            let _ = app;
            println!(
                "irui windowed-cpu: softbuffer surface={}x{}",
                phys.width, phys.height
            );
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
            RunnerExtras::paste()
        }
        fn copy(&self, text: &str) {
            RunnerExtras::copy(text);
        }
    }

    run_winit_loop::<P, RunnerEvent, _>(
        model,
        title,
        size,
        false,
        CpuBackend {
            surface: None,
            force_full: true,
            retry: PresentRetry::default(),
            extras: RunnerExtras::default(),
        },
    )
}

#[cfg(all(test, feature = "softbuffer"))]
mod cpu_present_tests {
    use super::*;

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
        let rects = prepare_cpu_present(&mut target, &source, (8, 6), 1, false, &dmg);
        assert_eq!(rects.len(), 1);
        let r = rects[0];
        assert_eq!((r.x, r.y, r.width.get(), r.height.get()), (0, 1, 3, 2));
        assert_eq!(target, exp);

        let (src2, exp2) = ([0xff00_0012, 0x5500_ff00], [0x0000_0012, 0x0000_ff00]);
        for (age, forced) in [(1, false), (0, false), (2, false), (1, true)] {
            let mut t = if age == 1 && !forced { exp2 } else { [0; 2] };
            assert!(prepare_cpu_present(&mut t, &src2, (2, 1), age, forced, &[]).is_empty());
            assert_eq!(t, exp2);
        }
        for (age, retry) in [(0, false), (2, false), (1, true)] {
            let mut t = [0xffff_ffff; 16];
            let r = prepare_cpu_present(
                &mut t,
                &[0xe211_2233; 16],
                (4, 4),
                age,
                retry,
                &[Rect::new(0.0, 0.0, 1.0, 1.0)],
            );
            assert_eq!((t, r.is_empty()), ([0x0011_2233; 16], retry));
        }
    }
}
