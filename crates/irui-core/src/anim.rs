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
