//! The orb demo: a short script that walks through every voice state, used by
//! `hikari demo` and by `hikari-shell --preview` until the voice loop exists.

use crate::ipc::{
    Caption, CaptionKind, Live, Media, MediaLevels, MusicGuard, Speaker, Suggestion, TranscriptLine, VoicePhase,
    VoiceState,
};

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

/// A short sample conversation for previews and screenshots.
pub fn sample_transcript() -> Vec<TranscriptLine> {
    let line = |you, speaker, text: &str, time: &str| TranscriptLine {
        you,
        speaker,
        text: text.to_string(),
        time: time.to_string(),
    };
    vec![
        line(true, Speaker::Hikari, "What time is it?", "09:41"),
        line(false, Speaker::Hikari, "It's 9:41.", "09:41"),
        line(true, Speaker::Hikari, "Set the volume to 40 percent and open Firefox", "09:42"),
        line(false, Speaker::Hikari, "Volume 40%. Opening Firefox.", "09:42"),
        line(true, Speaker::Hikari, "Ask Claude for a haiku about winter", "09:44"),
        line(
            false,
            Speaker::Claude,
            "Claude says... Frost on the window, the kettle starts its soft song, the morning holds still.",
            "09:44",
        ),
    ]
}

/// Words being spoken right now, with what they may become, for previews.
pub fn sample_live() -> Live {
    let s = |phrase: &str, matched, summary: &str| Suggestion {
        phrase: phrase.to_string(),
        matched,
        summary: summary.to_string(),
    };
    Live {
        text: "Turn the brightness".to_string(),
        suggestions: vec![
            s("turn the brightness up", 3, "Raise screen brightness"),
            s("turn the brightness down", 3, "Lower screen brightness"),
            s("set brightness to 50 percent", 1, "Set screen brightness"),
            s("turn on night light", 1, "Warm the screen colours"),
        ],
    }
}

/// A plausible speech envelope: syllable-rate pulses under a slower phrase swell.
pub fn synthetic_level(t: f32) -> f32 {
    let syllables = (t * 9.3).sin().abs();
    let phrase = 0.55 + 0.45 * (t * 1.7).sin();
    let grain = ((t * 37.0).sin() * (t * 23.0).cos()).abs() * 0.25;
    (0.12 + 0.7 * syllables * phrase + grain).clamp(0.0, 1.0)
}

/// A made-up song for previews.
pub fn sample_media(guard: MusicGuard) -> Media {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    Media {
        player: "Spotify".into(),
        title: "Neon Harbour".into(),
        artist: Some("The Lanterns".into()),
        album: Some("Night Signals".into()),
        playing: true,
        position_ms: Some(83_000),
        read_at_ms: now,
        length_ms: Some(214_000),
        guard,
        ducked: false,
    }
}

/// Made-up speaker levels at `t` seconds: a beat in the low bands, a melody
/// wandering through the middle. `voice` is the microphone hearing you.
pub fn sample_media_levels(t: f32, guard: MusicGuard, voice: f32) -> MediaLevels {
    let beat = (t * std::f32::consts::TAU * 2.0).sin().max(0.0).powi(4);
    let bands: Vec<f32> = (0..24)
        .map(|k| {
            let k = k as f32;
            let body = 0.45 + 0.35 * (t * (0.9 + k * 0.13) + k * 0.7).sin();
            let low = if k < 5.0 { 0.35 + 0.65 * beat } else { 1.0 };
            (body * low * (1.0 - k / 34.0)).clamp(0.0, 1.0)
        })
        .collect();
    let level = 0.55 + 0.15 * beat;
    let leak = match guard {
        MusicGuard::WakeWordOnly => 0.6,
        MusicGuard::Off => 0.0,
    };
    MediaLevels { bands, level, heard: (level * leak + voice * 0.5).min(1.0) }
}

/// A made-up Today for previews: invented headlines, not real news.
pub fn sample_today(now_ms: u64) -> crate::today::Today {
    use crate::today::{DayEvent, DayKind, Event, Feed, Read, Today};
    let news = [
        "A research vessel maps a previously uncharted ridge on the floor of the southern ocean.",
        "A city opens the world's longest covered bicycle path, linking twelve neighbourhoods.",
        "Astronomers report a faint companion orbiting a nearby red dwarf.",
        "A national library finishes digitising its collection of medieval star charts.",
    ];
    let past = [
        (1998, "An imaginary observatory records the first light of its new telescope."),
        (1961, "A sample harbour bridge opens to traffic after six years of work."),
        (1903, "A demonstration flight lasts twelve seconds over a windswept beach."),
        (1843, "A made-up novella about a winter's night is published."),
        (1577, "An example expedition sets out to sail around the world."),
    ];
    let reads = [
        ("Aurora", "Natural light display in the sky", 412_000),
        ("Winter solstice", "Astronomical event", 268_000),
        ("Geminids", "Meteor shower", 151_000),
        ("Periodic table", "Tabular arrangement of the chemical elements", 98_000),
    ];
    let hour = 3_600_000;
    let day = [
        (8 * hour + 2 * 60_000, DayKind::Started, "Hikari started"),
        (8 * hour + 15 * 60_000, DayKind::Asked, "What's the weather like"),
        (9 * hour + 40 * 60_000, DayKind::Played, "Sample Song — Example Band"),
        (11 * hour, DayKind::Rang, "Timer for 25 minutes"),
        (13 * hour + 5 * 60_000, DayKind::Monitor, "Monitor 2 connected"),
        (14 * hour + 30 * 60_000, DayKind::Asked, "Show me the periodic table"),
    ];
    let midnight = now_ms - now_ms % (24 * hour);
    Today {
        feed: Some(Feed {
            date: String::new(),
            news: news.iter().map(|s| (*s).to_string()).collect(),
            on_this_day: past.iter().map(|(year, text)| Event { year: *year, text: (*text).into() }).collect(),
            most_read: reads
                .iter()
                .map(|(t, d, v)| Read { title: (*t).into(), description: (*d).into(), views: *v })
                .collect(),
        }),
        feed_note: String::new(),
        day: day
            .iter()
            .filter(|(at, ..)| midnight + at <= now_ms)
            .map(|(at, kind, text)| DayEvent { at_ms: midnight + at, kind: *kind, text: (*text).into() })
            .collect(),
    }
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
