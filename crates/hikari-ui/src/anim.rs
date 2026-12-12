//! Easing and smoothing. Values glide toward their targets rather than jump.

use hikari_core::ipc::{Speaker, VoicePhase, VoiceState};

/// Move `current` toward `target` exponentially; `rate` is 1/seconds.
pub fn approach(current: f32, target: f32, dt: f32, rate: f32) -> f32 {
    target + (current - target) * (-rate * dt).exp()
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `t` remapped so the part between `start` and `end` runs 0 → 1 (for staggering).
pub fn stagger(t: f32, start: f32, end: f32) -> f32 {
    ((t - start) / (end - start).max(1e-4)).clamp(0.0, 1.0)
}

/// The orb's animated state.
#[derive(Debug, Clone, Default)]
pub struct OrbMotion {
    /// Blend weights (0..1) for each phase, cross-fading between states.
    pub listen: f32,
    pub think: f32,
    pub speak: f32,
    /// How much Claude's colour applies.
    pub claude: f32,
    /// Smoothed audio level.
    pub level: f32,
    /// Integrated rotations, so speed changes never make rings jump.
    pub spin_inner: f32,
    pub spin_segments: f32,
    pub spin_sweep: f32,
    /// Phase of the ripples emitted while speaking.
    pub ripple: f32,
}

impl OrbMotion {
    fn targets(v: &VoiceState) -> [f32; 4] {
        let is = |p: VoicePhase| if v.phase == p { 1.0 } else { 0.0 };
        let claude = if v.speaker == Speaker::Claude && v.phase != VoicePhase::Idle { 1.0 } else { 0.0 };
        [is(VoicePhase::Listening), is(VoicePhase::Thinking), is(VoicePhase::Speaking), claude]
    }

    pub fn update(&mut self, target: &VoiceState, dt: f32, reduced_motion: bool) {
        let dt = dt.clamp(0.0, 0.25);
        let [l, t, s, c] = Self::targets(target);
        let rate = if reduced_motion { 30.0 } else { 7.0 };
        self.listen = approach(self.listen, l, dt, rate);
        self.think = approach(self.think, t, dt, rate);
        self.speak = approach(self.speak, s, dt, rate);
        self.claude = approach(self.claude, c, dt, rate);
        let level = target.level.clamp(0.0, 1.0);
        self.level = approach(self.level, level, dt, if level > self.level { 24.0 } else { 6.0 });
        if reduced_motion {
            return;
        }
        let think = self.think;
        self.spin_inner += dt * (0.10 + 1.3 * think);
        self.spin_segments -= dt * (0.06 + 2.1 * think);
        self.spin_sweep += dt * 3.2;
        self.ripple += dt * (0.55 + 1.4 * self.level) * self.speak.max(0.05);
    }

    /// True when nothing would visibly change without new input.
    pub fn settled(&self, target: &VoiceState) -> bool {
        let [l, t, s, c] = Self::targets(target);
        target.phase == VoicePhase::Idle
            && [(self.listen, l), (self.think, t), (self.speak, s), (self.claude, c), (self.level, target.level)]
                .iter()
                .all(|(a, b)| (a - b).abs() < 0.004)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approach_converges_without_overshoot() {
        let mut v = 0.0;
        for _ in 0..120 {
            let next = approach(v, 1.0, 1.0 / 60.0, 7.0);
            assert!(next >= v && next <= 1.0);
            v = next;
        }
        assert!(v > 0.99);
    }

    #[test]
    fn orb_crossfades_then_settles() {
        let mut m = OrbMotion::default();
        let speaking = VoiceState { phase: VoicePhase::Speaking, speaker: Speaker::Claude, level: 0.8 };
        for _ in 0..90 {
            m.update(&speaking, 1.0 / 60.0, false);
        }
        assert!(m.speak > 0.99 && m.claude > 0.99 && m.listen < 0.01);
        assert!(!m.settled(&speaking));
        let idle = VoiceState::default();
        for _ in 0..240 {
            m.update(&idle, 1.0 / 60.0, false);
        }
        assert!(m.settled(&idle));
    }

    #[test]
    fn reduced_motion_stops_rotation() {
        let mut m = OrbMotion::default();
        m.update(&VoiceState { phase: VoicePhase::Thinking, ..Default::default() }, 0.1, true);
        assert_eq!(m.spin_inner, 0.0);
        assert_eq!(m.spin_segments, 0.0);
    }

    #[test]
    fn stagger_clamps() {
        assert_eq!(stagger(0.1, 0.2, 0.6), 0.0);
        assert!((stagger(0.4, 0.2, 0.6) - 0.5).abs() < 1e-5);
        assert_eq!(stagger(0.9, 0.2, 0.6), 1.0);
    }
}
