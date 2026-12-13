//! Speaking: one thread turns text into audio a sentence at a time while
//! another plays it, so speech starts after the first sentence is ready and
//! can be cut off at once.

use crate::device::{Output, Playback};
use crate::engine::{Lazy, Synth, level};
use crate::espeak::split_sentences;
use crate::protocol::{Event, Sound};
use crate::sound::{CHIME_RATE, chime};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

enum Job {
    Speak { id: u64, text: String, generation: u64 },
    Chime { sound: Sound, generation: u64 },
}

enum Out {
    Start { id: u64, generation: u64, text: String },
    Audio { generation: u64, samples: Vec<f32>, rate: u32 },
    End { id: u64, generation: u64 },
    Chime { generation: u64, samples: Vec<f32> },
}

/// Hikari's voice.
pub struct Voice {
    jobs: Sender<Job>,
    generation: Arc<AtomicU64>,
    speaking: Arc<AtomicBool>,
    /// What is being said, lower case; empty when quiet.
    saying: Arc<Mutex<String>>,
    /// When speech last ended.
    ended: Arc<Mutex<Option<Instant>>>,
}

impl Voice {
    /// `synth` is `None` when no voice is installed: replies are then only shown.
    /// `pause_ms` is the silence left between sentences.
    pub fn start(
        synth: Option<Lazy<Box<dyn Synth>>>,
        output: Box<dyn Output>,
        speed: f32,
        pause_ms: u32,
        events: Sender<Event>,
    ) -> Self {
        let (jobs, job_rx) = channel();
        let (out_tx, out_rx) = channel();
        let generation = Arc::new(AtomicU64::new(0));
        let speaking = Arc::new(AtomicBool::new(false));
        let saying = Arc::new(Mutex::new(String::new()));
        let ended = Arc::new(Mutex::new(None));
        {
            let generation = generation.clone();
            let events = events.clone();
            std::thread::Builder::new()
                .name("synth".into())
                .spawn(move || synth_loop(synth, speed, pause_ms, job_rx, out_tx, generation, events))
                .expect("spawn synth thread");
        }
        {
            let generation = generation.clone();
            let speaking = speaking.clone();
            let saying = saying.clone();
            let ended = ended.clone();
            std::thread::Builder::new()
                .name("playback".into())
                .spawn(move || play_loop(output, out_rx, generation, speaking, saying, ended, events))
                .expect("spawn playback thread");
        }
        Self { jobs, generation, speaking, saying, ended }
    }

    pub fn speak(&self, id: u64, text: String) {
        let generation = self.generation.load(Ordering::SeqCst);
        let _ = self.jobs.send(Job::Speak { id, text, generation });
    }

    pub fn chime(&self, sound: Sound) {
        let generation = self.generation.load(Ordering::SeqCst);
        let _ = self.jobs.send(Job::Chime { sound, generation });
    }

    /// Stop speaking and drop everything queued.
    pub fn hush(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::SeqCst)
    }

    /// Speaking, or stopped less than `tail` ago: the room may still carry
    /// the last words.
    pub fn is_speaking_or_within(&self, tail: Duration) -> bool {
        self.is_speaking()
            || self.ended.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some_and(|t| t.elapsed() < tail)
    }

    /// True while saying something that contains "Hikari", which must not wake it.
    pub fn says_own_name(&self) -> bool {
        self.says("hikari")
    }

    /// True while saying something that contains `word` (lower case), so that
    /// hearing it may only be the speaker's echo.
    pub fn says(&self, word: &str) -> bool {
        self.is_speaking() && self.saying.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(word)
    }
}

/// Trim the silence the voice leaves around a sentence: at most a hundredth
/// of a second before it, and `pause_ms` after it (the gap to the next one).
pub fn tidy_pauses(samples: &[f32], rate: u32, pause_ms: u32) -> &[f32] {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak <= 0.0 {
        return &samples[..0];
    }
    let quiet = (peak * 0.02).max(0.002);
    let Some(first) = samples.iter().position(|s| s.abs() > quiet) else { return &samples[..0] };
    let last = samples.iter().rposition(|s| s.abs() > quiet).unwrap_or(first);
    let lead = rate as usize / 100;
    let tail = (rate as u64 * u64::from(pause_ms) / 1000) as usize;
    &samples[first.saturating_sub(lead)..(last + 1 + tail).min(samples.len())]
}

#[allow(clippy::too_many_arguments)]
fn synth_loop(
    mut synth: Option<Lazy<Box<dyn Synth>>>,
    speed: f32,
    pause_ms: u32,
    jobs: Receiver<Job>,
    out: Sender<Out>,
    generation: Arc<AtomicU64>,
    events: Sender<Event>,
) {
    let mut warned = false;
    loop {
        let job = match jobs.recv_timeout(Duration::from_secs(20)) {
            Ok(j) => j,
            Err(RecvTimeoutError::Timeout) => {
                if let Some(s) = synth.as_mut() {
                    s.tick(Instant::now());
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let current = |g: u64| g == generation.load(Ordering::SeqCst);
        match job {
            Job::Chime { sound, generation: g } => {
                if current(g) {
                    let _ = out.send(Out::Chime { generation: g, samples: chime(sound) });
                }
            }
            Job::Speak { id, text, generation: g } => {
                let _ = out.send(Out::Start { id, generation: g, text: text.to_lowercase() });
                for sentence in split_sentences(&text) {
                    if !current(g) {
                        break;
                    }
                    let Some(lazy) = synth.as_mut() else { break };
                    let result = lazy.get().and_then(|s| {
                        let rate = s.rate();
                        s.synth(&sentence, speed).map(|samples| (samples, rate))
                    });
                    match result {
                        Ok((samples, rate)) => {
                            let samples = tidy_pauses(&samples, rate, pause_ms).to_vec();
                            let _ = out.send(Out::Audio { generation: g, samples, rate });
                        }
                        Err(e) => {
                            if !warned {
                                let _ = events.send(Event::Warning { message: format!("Speech failed: {e}") });
                                warned = true;
                            }
                            break;
                        }
                    }
                }
                let _ = out.send(Out::End { id, generation: g });
            }
        }
    }
}

/// Write `samples` in short slices, stopping if hushed. Returns false when hushed.
fn play(
    stream: &mut dyn Playback,
    samples: &[f32],
    rate: u32,
    generation: u64,
    current: &AtomicU64,
    levels: Option<&Sender<Event>>,
) -> Result<bool, String> {
    let slice = (rate as usize / 25).max(1);
    for (i, part) in samples.chunks(slice).enumerate() {
        if current.load(Ordering::SeqCst) != generation {
            stream.flush();
            return Ok(false);
        }
        stream.write(part)?;
        if let Some(tx) = levels
            && i % 2 == 0
        {
            let _ = tx.send(Event::Level { level: level(part) });
        }
    }
    Ok(true)
}

fn play_loop(
    output: Box<dyn Output>,
    rx: Receiver<Out>,
    generation: Arc<AtomicU64>,
    speaking: Arc<AtomicBool>,
    saying: Arc<Mutex<String>>,
    ended: Arc<Mutex<Option<Instant>>>,
    events: Sender<Event>,
) {
    let mut stream: Option<(Box<dyn Playback>, u32)> = None;
    let mut interrupted = false;
    let mut warned = false;
    let mut open = |stream: &mut Option<(Box<dyn Playback>, u32)>, rate: u32| -> bool {
        if stream.as_ref().is_some_and(|(_, r)| *r == rate) {
            return true;
        }
        *stream = None;
        match output.open(rate) {
            Ok(s) => {
                *stream = Some((s, rate));
                true
            }
            Err(e) => {
                if !warned {
                    let _ = events.send(Event::Warning { message: format!("The speaker could not be opened: {e}") });
                    warned = true;
                }
                false
            }
        }
    };
    while let Ok(msg) = rx.recv() {
        let current = |g: u64| g == generation.load(Ordering::SeqCst);
        match msg {
            Out::Start { id, generation: g, text } => {
                interrupted = !current(g);
                *saying.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = text;
                speaking.store(true, Ordering::SeqCst);
                let _ = events.send(Event::Speaking { id });
            }
            Out::Audio { generation: g, samples, rate } => {
                if interrupted || !current(g) {
                    interrupted = true;
                    continue;
                }
                if !open(&mut stream, rate) {
                    continue;
                }
                let (s, _) = stream.as_mut().expect("opened");
                match play(s.as_mut(), &samples, rate, g, &generation, Some(&events)) {
                    Ok(true) => {}
                    Ok(false) => {
                        interrupted = true;
                        stream = None;
                    }
                    Err(e) => {
                        let _ = events.send(Event::Warning { message: e });
                        stream = None;
                    }
                }
            }
            Out::End { id, generation: g } => {
                let cut = interrupted || !current(g);
                if let Some((s, _)) = stream.as_mut() {
                    if cut {
                        s.flush();
                    } else {
                        let _ = s.drain();
                    }
                }
                stream = None;
                *ended.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
                speaking.store(false, Ordering::SeqCst);
                saying.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
                let _ = events.send(Event::Spoke { id, interrupted: cut });
                interrupted = false;
            }
            Out::Chime { generation: g, samples } => {
                if !current(g) || !open(&mut stream, CHIME_RATE) {
                    continue;
                }
                let (s, _) = stream.as_mut().expect("opened");
                if let Ok(true) = play(s.as_mut(), &samples, CHIME_RATE, g, &generation, None) {
                    let _ = s.drain();
                }
                stream = None;
                // Its own chime is no clap or request either.
                *ended.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<String>>>);

    struct FakeStream(Log, u32);
    impl Playback for FakeStream {
        fn write(&mut self, s: &[f32]) -> Result<(), String> {
            self.0.0.lock().unwrap().push(format!("write {} @{}", s.len(), self.1));
            std::thread::sleep(Duration::from_millis(2));
            Ok(())
        }
        fn drain(&mut self) -> Result<(), String> {
            self.0.0.lock().unwrap().push("drain".into());
            Ok(())
        }
        fn flush(&mut self) {
            self.0.0.lock().unwrap().push("flush".into());
        }
    }

    struct FakeOut(Log);
    impl Output for FakeOut {
        fn open(&self, rate: u32) -> Result<Box<dyn Playback>, String> {
            Ok(Box::new(FakeStream(self.0.clone(), rate)))
        }
        fn describe(&self) -> String {
            "fake".into()
        }
    }

    /// One second of audio per sentence at 1 kHz.
    struct FakeSynth;
    impl Synth for FakeSynth {
        fn rate(&self) -> u32 {
            1000
        }
        fn synth(&mut self, text: &str, _speed: f32) -> Result<Vec<f32>, String> {
            if text.contains("fail") { Err("boom".into()) } else { Ok(vec![0.2; 1000]) }
        }
    }

    #[test]
    fn pauses_between_sentences_are_trimmed() {
        // At 1 kHz: half a second of silence, a sound, then a second of silence.
        let mut clip = vec![0.0; 500];
        clip.extend(std::iter::repeat_n(0.3, 200));
        clip.extend(std::iter::repeat_n(0.001, 1000));
        let t = tidy_pauses(&clip, 1000, 150);
        // Ten milliseconds before, 150 after.
        assert_eq!(t.len(), 10 + 200 + 150);
        assert_eq!(t[10], 0.3);
        assert!(tidy_pauses(&[0.0; 100], 1000, 150).is_empty());
        // Never longer than it was.
        assert_eq!(tidy_pauses(&[0.5; 50], 1000, 150).len(), 50);
    }

    fn voice(log: &Log) -> (Voice, Receiver<Event>) {
        let (tx, rx) = channel();
        let synth: Lazy<Box<dyn Synth>> =
            Lazy::new(|| Ok(Box::new(FakeSynth) as Box<dyn Synth>), vec![], Duration::ZERO);
        (Voice::start(Some(synth), Box::new(FakeOut(log.clone())), 1.0, 150, tx), rx)
    }

    fn until_spoke(rx: &Receiver<Event>, id: u64) -> Vec<Event> {
        let mut seen = Vec::new();
        loop {
            let e = rx.recv_timeout(Duration::from_secs(5)).expect("event");
            let done = matches!(e, Event::Spoke { id: i, .. } if i == id);
            if !matches!(e, Event::Level { .. }) {
                seen.push(e);
            }
            if done {
                return seen;
            }
        }
    }

    #[test]
    fn speaks_each_sentence_then_reports() {
        let log = Log::default();
        let (v, rx) = voice(&log);
        v.speak(1, "One. Two.".into());
        let seen = until_spoke(&rx, 1);
        assert_eq!(seen, vec![Event::Speaking { id: 1 }, Event::Spoke { id: 1, interrupted: false }]);
        let lines = log.0.lock().unwrap().clone();
        // Two sentences of 1000 samples in 40-sample slices, then a drain.
        assert_eq!(lines.iter().filter(|l| l.starts_with("write")).count(), 50);
        assert_eq!(lines.last().unwrap(), "drain");
        assert!(!v.is_speaking());
    }

    #[test]
    fn hush_cuts_speech_short() {
        let log = Log::default();
        let (v, rx) = voice(&log);
        v.speak(7, "Hikari here. A long sentence. Another one. And more.".into());
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Event::Speaking { id: 7 });
        std::thread::sleep(Duration::from_millis(20));
        assert!(v.says_own_name());
        // Words it is saying may echo back; others are the user's.
        assert!(v.says("long sentence") && !v.says("stop"));
        v.hush();
        let seen = until_spoke(&rx, 7);
        assert_eq!(seen.last(), Some(&Event::Spoke { id: 7, interrupted: true }));
        let writes = log.0.lock().unwrap().iter().filter(|l| l.starts_with("write")).count();
        assert!(writes < 100, "{writes}");
        // The next request plays normally.
        v.speak(8, "Fine.".into());
        assert_eq!(until_spoke(&rx, 8).last(), Some(&Event::Spoke { id: 8, interrupted: false }));
        assert!(!v.says("fine"), "nothing is said once speech ends");
    }

    #[test]
    fn failed_speech_still_finishes() {
        let log = Log::default();
        let (v, rx) = voice(&log);
        v.speak(2, "This will fail.".into());
        let seen = until_spoke(&rx, 2);
        assert!(seen.iter().any(|e| matches!(e, Event::Warning { .. })));
        assert_eq!(seen.last(), Some(&Event::Spoke { id: 2, interrupted: false }));
    }

    #[test]
    fn chimes_play_at_their_rate() {
        let log = Log::default();
        let (v, _rx) = voice(&log);
        v.chime(Sound::Done);
        for _ in 0..200 {
            if log.0.lock().unwrap().iter().any(|l| l == "drain") {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let lines = log.0.lock().unwrap().clone();
        assert!(lines.iter().any(|l| l.ends_with(&format!("@{CHIME_RATE}"))), "{lines:?}");
    }
}
