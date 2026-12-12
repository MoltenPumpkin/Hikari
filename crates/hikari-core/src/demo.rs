//! The orb demo: a short script that walks through every voice state, used by
//! `hikari demo` and by `hikari-shell --preview` until the voice loop exists.

use crate::ipc::{Caption, CaptionKind, Speaker, VoicePhase, VoiceState};

struct Step {
    phase: VoicePhase,
    speaker: Speaker,
    caption: Option<(CaptionKind, &'static str)>,
    secs: f32,
}

const STEPS: &[Step] = &[
    Step { phase: VoicePhase::Idle, speaker: Speaker::Hikari, caption: None, secs: 1.5 },
    Step { phase: VoicePhase::Listening, speaker: Speaker::Hikari, caption: None, secs: 1.2 },
    Step {
        phase: VoicePhase::Listening,
        speaker: Speaker::Hikari,
        caption: Some((CaptionKind::Heard, "Hikari, show me what you can do")),
        secs: 2.4,
    },
    Step {
        phase: VoicePhase::Thinking,
        speaker: Speaker::Hikari,
        caption: Some((CaptionKind::Heard, "Hikari, show me what you can do")),
        secs: 1.8,
    },
    Step {
        phase: VoicePhase::Speaking,
        speaker: Speaker::Hikari,
        caption: Some((CaptionKind::Said, "This is how I look while I speak. Voice control arrives in phase three.")),
        secs: 4.0,
    },
    Step {
        phase: VoicePhase::Listening,
        speaker: Speaker::Hikari,
        caption: Some((CaptionKind::Heard, "Ask Claude for a haiku about winter")),
        secs: 2.6,
    },
    Step {
        phase: VoicePhase::Thinking,
        speaker: Speaker::Claude,
        caption: Some((CaptionKind::Heard, "Ask Claude for a haiku about winter")),
        secs: 1.8,
    },
    Step {
        phase: VoicePhase::Speaking,
        speaker: Speaker::Claude,
        caption: Some((
            CaptionKind::Said,
            "Claude says... Frost on the window, the kettle starts its soft song, the morning holds still.",
        )),
        secs: 5.0,
    },
];

/// Length of one pass through the script, in seconds.
pub fn duration() -> f32 {
    STEPS.iter().map(|s| s.secs).sum()
}

/// The orb state and caption `t` seconds into the demo. Past the end it is idle.
pub fn state_at(t: f32) -> (VoiceState, Option<Caption>) {
    let mut start = 0.0;
    for step in STEPS {
        if t < start + step.secs {
            let local = t - start;
            let level = match step.phase {
                VoicePhase::Listening | VoicePhase::Speaking => synthetic_level(local),
                _ => 0.0,
            };
            let caption =
                step.caption.map(|(kind, text)| Caption { text: text.to_string(), kind, speaker: step.speaker });
            return (VoiceState { phase: step.phase, speaker: step.speaker, level }, caption);
        }
        start += step.secs;
    }
    (VoiceState::default(), None)
}

/// A plausible speech envelope: syllable-rate pulses under a slower phrase swell.
pub fn synthetic_level(t: f32) -> f32 {
    let syllables = (t * 9.3).sin().abs();
    let phrase = 0.55 + 0.45 * (t * 1.7).sin();
    let grain = ((t * 37.0).sin() * (t * 23.0).cos()).abs() * 0.25;
    (0.12 + 0.7 * syllables * phrase + grain).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_every_phase_and_ends_idle() {
        let mut seen = Vec::new();
        let mut t = 0.0;
        while t < duration() {
            let (v, _) = state_at(t);
            if !seen.contains(&(v.phase, v.speaker)) {
                seen.push((v.phase, v.speaker));
            }
            assert!((0.0..=1.0).contains(&v.level));
            t += 0.05;
        }
        for phase in VoicePhase::ALL {
            assert!(seen.iter().any(|(p, _)| *p == phase), "{phase:?} never shown");
        }
        assert!(seen.contains(&(VoicePhase::Speaking, Speaker::Claude)));
        assert_eq!(state_at(duration() + 1.0), (VoiceState::default(), None));
    }

    #[test]
    fn claude_lines_carry_the_prefix() {
        let mut t = 0.0;
        while t < duration() {
            if let (_, Some(c)) = state_at(t)
                && c.speaker == Speaker::Claude
                && c.kind == CaptionKind::Said
            {
                assert!(c.text.starts_with("Claude says..."));
            }
            t += 0.1;
        }
    }
}
