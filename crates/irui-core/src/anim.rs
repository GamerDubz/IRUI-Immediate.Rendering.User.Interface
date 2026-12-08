//! Zero-allocation animation primitives (Floem transitions/springs, Rosace
//! easing): a spring integrator and keyframe tracks over `f64`, intended to
//! be driven by `App::wake_in` at frame rate and read via `Signal`s.

use alloc::vec::Vec;

/// Damped spring toward a target: `a = (target - x) * stiffness - v * damping`.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub x: f64,
    pub v: f64,
    pub target: f64,
    pub stiffness: f64,
    pub damping: f64,
}

impl Spring {
    pub fn new(x: f64, target: f64) -> Self {
        Self {
            x,
            v: 0.0,
            target,
            stiffness: 90.0,
            damping: 14.0,
        }
    }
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
        !((self.x - self.target).abs() < 1e-4 && self.v.abs() < 1e-3)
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
        let omega = self.stiffness.sqrt();
        let zeta = self.damping / (2.0 * omega);
        let a = self.x - self.target;
        let v0 = self.v;
        let (x, v) = if (zeta - 1.0).abs() < 1e-9 {
            let e = (-omega * dt).exp();
            let x = self.target + e * (a + (v0 + omega * a) * dt);
            let v = e * (v0 - omega * (v0 + omega * a) * dt);
            (x, v)
        } else if zeta < 1.0 {
            let wd = omega * (1.0 - zeta * zeta).sqrt();
            let decay = (-zeta * omega * dt).exp();
            let (cos, sin) = ((wd * dt).cos(), (wd * dt).sin());
            let b = (v0 + zeta * omega * a) / wd;
            let x = self.target + decay * (a * cos + b * sin);
            let v = decay * (v0 * cos - (a * wd + zeta * omega * b) * sin);
            (x, v)
        } else {
            let r2 = -omega * (zeta + (zeta * zeta - 1.0).sqrt());
            // The product of the two roots is stiffness. This avoids
            // cancellation of the slow root at high damping.
            let r1 = self.stiffness / r2;
            let a1 = (v0 - r2 * a) / (r1 - r2);
            let a2 = a - a1;
            let (e1, e2) = ((r1 * dt).exp(), (r2 * dt).exp());
            let x = self.target + a1 * e1 + a2 * e2;
            let v = a1 * r1 * e1 + a2 * r2 * e2;
            (x, v)
        };
        self.x = x;
        self.v = v;
        !self.is_settled()
    }
    pub fn is_settled(&self) -> bool {
        (self.x - self.target).abs() < 1e-4 && self.v.abs() < 1e-3
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Smoothstep,
}

impl Easing {
    pub fn apply(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::EaseIn => t * t,
            Easing::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Easing::EaseInOut => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    {
                        let d = -2.0 * t + 2.0;
                        1.0 - d * d / 2.0
                    }
                }
            }
            Easing::Smoothstep => t * t * (3.0 - 2.0 * t),
        }
    }
}

/// Keyframed scalar track: `(time_secs, value)` keys, eased between keys.
#[derive(Debug, Clone)]
pub struct Keyframes {
    pub keys: Vec<(f64, f64)>,
    pub easing: Easing,
}

impl Keyframes {
    pub fn new(keys: Vec<(f64, f64)>) -> Self {
        Self {
            keys,
            easing: Easing::Linear,
        }
    }
    pub fn with_easing(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }
    pub fn value_at(&self, t: f64) -> f64 {
        if self.keys.is_empty() {
            return 0.0;
        }
        if t <= self.keys[0].0 {
            return self.keys[0].1;
        }
        for w in self.keys.windows(2) {
            let (t0, v0) = w[0];
            let (t1, v1) = w[1];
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

    #[test]
    fn spring_settles_on_target() {
        let mut s = Spring::critically_damped(0.0, 100.0, 8.0);
        let mut active = true;
        for _ in 0..600 {
            active = s.step(1.0 / 60.0);
            if !active {
                break;
            }
        }
        assert!(!active, "spring should settle");
        assert!((s.x - 100.0).abs() < 0.01, "x={}", s.x);
    }

    #[test]
    fn underdamped_spring_overshoots() {
        let mut s = Spring {
            x: 0.0,
            v: 0.0,
            target: 1.0,
            stiffness: 120.0,
            damping: 4.0,
        };
        let mut max = 0.0f64;
        for _ in 0..300 {
            s.step(1.0 / 60.0);
            max = max.max(s.x);
        }
        assert!(max > 1.05, "underdamped spring overshoots, max={max}");
    }

    #[cfg(feature = "std")]
    #[test]
    fn exact_step_agrees_with_euler_at_60hz() {
        let mut euler = Spring::critically_damped(0.0, 100.0, 8.0);
        let mut exact = euler;
        for _ in 0..600 {
            euler.step(1.0 / 60.0);
            exact.step_exact(1.0 / 60.0);
        }
        assert!(
            (exact.x - euler.x).abs() < 1.0,
            "exact={} euler={}",
            exact.x,
            euler.x
        );
        assert!((exact.x - 100.0).abs() < 0.01);
    }

    #[cfg(feature = "std")]
    #[test]
    fn exact_step_is_stable_at_big_dt_where_euler_diverges() {
        let mut exact = Spring::critically_damped(0.0, 100.0, 8.0);
        let mut euler = exact;
        let mut settled = false;
        for _ in 0..40 {
            settled = !exact.step_exact(0.25);
            assert!(
                exact.x <= 100.0 + 1e-9,
                "critical damping never overshoots: {}",
                exact.x
            );
            if settled {
                break;
            }
        }
        assert!(settled, "exact integrator settles at dt=0.25");
        for _ in 0..200 {
            euler.step(0.25);
        }
        assert!(
            !euler.is_settled() && euler.x.abs() > 150.0,
            "euler at dt=0.25 should diverge (x={})",
            euler.x
        );
    }

    #[cfg(feature = "std")]
    #[test]
    fn exact_step_splitting_is_consistent_and_preserves_overshoot() {
        let make = || Spring {
            x: 0.0,
            v: 0.0,
            target: 1.0,
            stiffness: 120.0,
            damping: 4.0,
        };
        let mut whole = make();
        whole.step_exact(0.3);
        let mut split = make();
        for _ in 0..6 {
            split.step_exact(0.05);
        }
        assert!((whole.x - split.x).abs() < 1e-9 && (whole.v - split.v).abs() < 1e-9);
        let mut max = 0.0f64;
        let mut s = make();
        for _ in 0..300 {
            s.step_exact(1.0 / 60.0);
            max = max.max(s.x);
        }
        assert!(
            max > 1.05,
            "underdamped exact step overshoots like euler: {max}"
        );
        // Overdamped branch settles without overshoot.
        let mut over = Spring {
            x: 0.0,
            v: 0.0,
            target: 10.0,
            stiffness: 50.0,
            damping: 40.0,
        };
        for _ in 0..600 {
            if !over.step_exact(1.0 / 60.0) {
                break;
            }
        }
        assert!(
            over.is_settled() && (over.x - 10.0).abs() < 0.01,
            "overdamped x={}",
            over.x
        );
    }

    #[cfg(feature = "std")]
    #[test]
    fn exact_step_preserves_the_slow_root_at_high_damping() {
        let mut spring = Spring {
            x: 0.0,
            v: 0.0,
            target: 1.0,
            stiffness: 1.0,
            damping: 1e16,
        };
        spring.step_exact(1e16);
        assert!((spring.x - (1.0 - (-1.0f64).exp())).abs() < 1e-12);
    }

    #[test]
    fn keyframes_interpolate_with_easing() {
        let linear = Keyframes::new(vec![(0.0, 0.0), (1.0, 10.0)]);
        assert_eq!(linear.value_at(0.5), 5.0);
        assert_eq!(linear.value_at(2.0), 10.0);
        let eased = Keyframes::new(vec![(0.0, 0.0), (1.0, 10.0)]).with_easing(Easing::Smoothstep);
        assert!((eased.value_at(0.5) - 5.0).abs() < 1e-9);
        assert!(eased.value_at(0.25) < 2.5, "smoothstep starts slow");
    }
}
