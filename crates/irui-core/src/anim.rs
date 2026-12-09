//! Zero-allocation animation primitives (Floem transitions/springs, Rosace
//! easing): a spring integrator and keyframe tracks over `f64`, intended to
//! be driven by `App::wake_in` at frame rate and read via `Signal`s.

use alloc::vec::Vec;

/// Damped spring toward a target: `a = (target - x) * stiffness - v * damping`.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    /// Current position.
    pub x: f64,
    /// Current velocity, in units per second.
    pub v: f64,
    /// Position the spring pulls toward. Change it to retarget mid-flight.
    pub target: f64,
    /// Pull per unit of distance from the target. Higher is snappier.
    pub stiffness: f64,
    /// Drag per unit of velocity. Higher settles with less overshoot.
    pub damping: f64,
}

impl Spring {
    /// A spring at rest at `x`, heading for `target`, with a lively default tuning (stiffness 90, damping 14).
    pub fn new(x: f64, target: f64) -> Self {
        Self {
            x,
            v: 0.0,
            target,
            stiffness: 90.0,
            damping: 14.0,
        }
    }
    /// A spring that reaches `target` as fast as possible without overshooting. `omega` is its natural frequency in radians per second.
    pub fn critically_damped(x: f64, target: f64, omega: f64) -> Self {
        Self {
            x,
            v: 0.0,
            target,
            stiffness: omega * omega,
            damping: 2.0 * omega,
        }
    }
    /// Semi-implicit Euler step; returns false when settled (|dx|,|dv| tiny).
    pub fn step(&mut self, dt: f64) -> bool {
        let a = (self.target - self.x) * self.stiffness - self.v * self.damping;
        self.v += a * dt;
        self.x += self.v * dt;
        !self.is_settled()
    }
    /// Exact closed-form step over `dt` (damped-oscillator solution):
    /// frame-rate independent and unconditionally stable, unlike
    /// [`step`](Spring::step) whose Euler integration diverges when a
    /// frame hitch makes `dt` large. Returns false when settled.
    /// `stiffness <= 0` falls back to [`step`](Spring::step).
    /// std-only: exp/cos/sin are libm, like the OKLab conversions.
    #[cfg(feature = "std")]
    pub fn step_exact(&mut self, dt: f64) -> bool {
        if self.stiffness <= 0.0 || dt <= 0.0 {
            return self.step(dt);
        }
        let (omega, a, v0) = (self.stiffness.sqrt(), self.x - self.target, self.v);
        let zeta = self.damping / (2.0 * omega);
        let (x, v) = if (zeta - 1.0).abs() < 1e-9 {
            let (e, c) = ((-omega * dt).exp(), v0 + omega * a);
            (self.target + e * (a + c * dt), e * (v0 - omega * c * dt))
        } else if zeta < 1.0 {
            let (wd, decay) = (
                omega * (1.0 - zeta * zeta).sqrt(),
                (-zeta * omega * dt).exp(),
            );
            let ((cos, sin), b) = (
                ((wd * dt).cos(), (wd * dt).sin()),
                (v0 + zeta * omega * a) / wd,
            );
            (
                self.target + decay * (a * cos + b * sin),
                decay * (v0 * cos - (a * wd + zeta * omega * b) * sin),
            )
        } else {
            let r2 = -omega * (zeta + (zeta * zeta - 1.0).sqrt());
            let r1 = self.stiffness / r2;
            let a1 = (v0 - r2 * a) / (r1 - r2);
            let (a2, e1, e2) = (a - a1, (r1 * dt).exp(), (r2 * dt).exp());
            (self.target + a1 * e1 + a2 * e2, a1 * r1 * e1 + a2 * r2 * e2)
        };
        (self.x, self.v) = (x, v);
        !self.is_settled()
    }
    /// Whether the spring is close enough to its target, and slow enough, to stop animating.
    pub fn is_settled(&self) -> bool {
        (self.x - self.target).abs() < 1e-4 && self.v.abs() < 1e-3
    }
}

/// Easing curves that map linear progress `t` in 0..=1 to eased progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Easing {
    /// Constant speed.
    Linear,
    /// Starts slow and speeds up (quadratic).
    EaseIn,
    /// Starts fast and slows down (quadratic).
    EaseOut,
    /// Slow at both ends (quadratic).
    EaseInOut,
    /// Slow at both ends (cubic `3t² − 2t³`).
    Smoothstep,
}

impl Easing {
    /// Eased progress for `t`, clamped to 0..=1 first.
    pub fn apply(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::EaseIn => t * t,
            Self::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Self::EaseInOut if t < 0.5 => 2.0 * t * t,
            Self::EaseInOut => {
                let d = -2.0 * t + 2.0;
                1.0 - d * d / 2.0
            }
            Self::Smoothstep => t * t * (3.0 - 2.0 * t),
        }
    }
}

/// Keyframed scalar track: `(time_secs, value)` keys, eased between keys.
#[derive(Debug, Clone)]
pub struct Keyframes {
    /// `(time_secs, value)` pairs in ascending time order.
    pub keys: Vec<(f64, f64)>,
    /// Curve applied between each pair of keys.
    pub easing: Easing,
}

impl Keyframes {
    /// A track over `keys` with linear easing.
    pub fn new(keys: Vec<(f64, f64)>) -> Self {
        Self {
            keys,
            easing: Easing::Linear,
        }
    }
    /// This track with a different easing curve.
    pub fn with_easing(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }
    /// The value at time `t` seconds. Before the first key it holds the first value; after the last, the last value. An empty track gives 0.
    pub fn value_at(&self, t: f64) -> f64 {
        let Some(&(t0, v0)) = self.keys.first() else {
            return 0.0;
        };
        if t <= t0 {
            return v0;
        }
        for w in self.keys.windows(2) {
            let ((t0, v0), (t1, v1)) = (w[0], w[1]);
            if t <= t1 {
                let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
                return v0 + (v1 - v0) * self.easing.apply(f);
            }
        }
        self.keys.last().unwrap().1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(target: f64, stiffness: f64, damping: f64) -> Spring {
        Spring {
            x: 0.0,
            v: 0.0,
            target,
            stiffness,
            damping,
        }
    }

    #[test]
    fn spring_and_keyframes() {
        let mut s = Spring::critically_damped(0.0, 100.0, 8.0);
        assert!((0..600).any(|_| !s.step(1.0 / 60.0)) && (s.x - 100.0).abs() < 0.01);
        let mut u = mk(1.0, 120.0, 4.0);
        assert!(
            (0..300).fold(0.0f64, |m, _| {
                u.step(1.0 / 60.0);
                m.max(u.x)
            }) > 1.05
        );
        let lin = Keyframes::new(vec![(0.0, 0.0), (1.0, 10.0)]);
        assert_eq!((lin.value_at(0.5), lin.value_at(2.0)), (5.0, 10.0));
        let e = lin.with_easing(Easing::Smoothstep);
        assert!((e.value_at(0.5) - 5.0).abs() < 1e-9 && e.value_at(0.25) < 2.5);
    }

    #[cfg(feature = "std")]
    #[test]
    fn exact_spring_regimes() {
        let (mut e, mut ex) = (
            Spring::critically_damped(0.0, 100.0, 8.0),
            Spring::critically_damped(0.0, 100.0, 8.0),
        );
        for _ in 0..600 {
            e.step(1.0 / 60.0);
            ex.step_exact(1.0 / 60.0);
        }
        assert!((ex.x - e.x).abs() < 1.0 && (ex.x - 100.0).abs() < 0.01);

        let (mut ex, mut e) = (
            Spring::critically_damped(0.0, 100.0, 8.0),
            Spring::critically_damped(0.0, 100.0, 8.0),
        );
        let settled = (0..40).any(|_| {
            let d = !ex.step_exact(0.25);
            assert!(ex.x <= 100.0 + 1e-9);
            d
        });
        for _ in 0..200 {
            e.step(0.25);
        }
        assert!(settled && !e.is_settled() && e.x.abs() > 150.0);

        let (mut whole, mut split) = (mk(1.0, 120.0, 4.0), mk(1.0, 120.0, 4.0));
        whole.step_exact(0.3);
        for _ in 0..6 {
            split.step_exact(0.05);
        }
        assert!((whole.x - split.x).abs() < 1e-9 && (whole.v - split.v).abs() < 1e-9);
        let mut s = mk(1.0, 120.0, 4.0);
        assert!(
            (0..300).fold(0.0f64, |m, _| {
                s.step_exact(1.0 / 60.0);
                m.max(s.x)
            }) > 1.05
        );

        let mut over = mk(10.0, 50.0, 40.0);
        for _ in 0..600 {
            if !over.step_exact(1.0 / 60.0) {
                break;
            }
        }
        assert!(over.is_settled() && (over.x - 10.0).abs() < 0.01);

        let mut slow = mk(1.0, 1.0, 1e16);
        slow.step_exact(1e16);
        assert!((slow.x - (1.0 - (-1.0f64).exp())).abs() < 1e-12);
    }
}
