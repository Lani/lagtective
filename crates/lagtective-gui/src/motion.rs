//! Spring physics. Every moving thing in the app is a [`Spring`], so motion
//! starts instantly, keeps its momentum when it is redirected, and never has
//! to finish before the user can go on.

use std::cell::Cell;
use std::f64::consts::TAU;

/// Seconds for a spring to more or less arrive.
pub const SNAPPY: f64 = 0.22;
pub const SMOOTH: f64 = 0.38;

/// Per-frame context for animations.
pub struct Motion {
    pub dt: f64,
    /// The user asked the system for less motion: springs jump to their target.
    pub reduced: bool,
    moving: Cell<bool>,
}

impl Motion {
    pub fn new(dt: f64, reduced: bool) -> Self {
        Self {
            // A stalled frame should not make things leap.
            dt: dt.min(0.05),
            reduced,
            moving: Cell::new(false),
        }
    }

    /// True if anything still moves, so another frame is needed.
    pub fn moving(&self) -> bool {
        self.moving.get()
    }
}

/// A critically damped spring: as fast as possible without overshooting.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub pos: f64,
    pub vel: f64,
    pub target: f64,
}

impl Spring {
    pub fn new(pos: f64) -> Self {
        Self {
            pos,
            vel: 0.0,
            target: pos,
        }
    }

    pub fn jump(&mut self, pos: f64) {
        *self = Self::new(pos);
    }

    /// Start over from `from`, heading for the current target.
    pub fn restart(&mut self, from: f64) {
        self.pos = from;
        self.vel = 0.0;
    }

    /// Advance one frame. `response` is roughly the settling time in seconds.
    /// This is the exact solution, so it is stable at any frame rate.
    pub fn step(&mut self, motion: &Motion, response: f64) -> f32 {
        if motion.reduced {
            self.jump(self.target);
            return self.pos as f32;
        }
        let omega = TAU / response;
        let offset = self.pos - self.target;
        let drive = self.vel + omega * offset;
        let decay = (-omega * motion.dt).exp();
        let new_offset = (offset + drive * motion.dt) * decay;
        self.vel = (self.vel - omega * drive * motion.dt) * decay;
        self.pos = self.target + new_offset;

        let scale = self.target.abs().max(1.0);
        if new_offset.abs() < 5e-4 * scale && self.vel.abs() < 5e-3 * scale {
            self.jump(self.target);
        } else {
            motion.moving.set(true);
        }
        self.pos as f32
    }

    pub fn toward(&mut self, target: f64, motion: &Motion, response: f64) -> f32 {
        self.target = target;
        self.step(motion, response)
    }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(fps: f64) -> (f64, f64) {
        let mut s = Spring::new(0.0);
        let motion = Motion::new(1.0 / fps, false);
        let mut at_100ms = 0.0;
        let mut peak = 0.0f64;
        for i in 0..fps as usize {
            s.toward(1.0, &motion, SNAPPY);
            peak = peak.max(s.pos);
            if i + 1 == (fps * 0.1) as usize {
                at_100ms = s.pos;
            }
        }
        assert_eq!(s.pos, 1.0);
        (at_100ms, peak)
    }

    #[test]
    fn spring_arrives_without_overshoot_at_any_frame_rate() {
        let (slow, peak) = settle(30.0);
        assert!(peak <= 1.0);
        let (fast, _) = settle(240.0);
        assert!((slow - fast).abs() < 1e-6, "{slow} {fast}");
    }

    #[test]
    fn reduced_motion_jumps() {
        let mut s = Spring::new(0.0);
        let motion = Motion::new(0.01, true);
        s.toward(5.0, &motion, SMOOTH);
        assert_eq!(s.pos, 5.0);
        assert!(!motion.moving());
    }
}
