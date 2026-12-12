//! Listening: the wake word, the request that follows it, and answer windows.
//!
//! [`Ears`] is fed microphone audio in small chunks and reports what happened.
//! The models sit behind small traits so the logic is tested with fakes.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const RATE: usize = 16_000;

/// The wake word was spotted.
#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    pub keyword: String,
    /// How many of the most recent samples came after the keyword ended, when known.
    pub samples_after: Option<usize>,
}

pub trait WakeWord: Send {
    fn accept(&mut self, samples: &[f32]) -> Option<Detection>;
}

pub trait SpeechDetector: Send {
    /// Feed samples; true while speech is going on.
    fn accept(&mut self, samples: &[f32]) -> bool;
    fn reset(&mut self);
}

pub trait Recognizer: Send {
    fn transcribe(&mut self, samples: &[f32]) -> Result<String, String>;
}

pub trait Synth: Send {
    fn rate(&self) -> u32;
    fn synth(&mut self, text: &str, speed: f32) -> Result<Vec<f32>, String>;
}

/// A model loaded on first use and unloaded after sitting idle.
///
/// While unloaded its files are kept in the page cache, so loading it again
/// reads from memory, not disk.
pub struct Lazy<T> {
    loader: Box<dyn FnMut() -> Result<T, String> + Send>,
    value: Option<T>,
    files: Vec<PathBuf>,
    unload_after: Option<Duration>,
    last_used: Instant,
    last_warmed: Instant,
}

impl<T> Lazy<T> {
    /// `unload_after` of zero keeps the model loaded.
    pub fn new(
        loader: impl FnMut() -> Result<T, String> + Send + 'static,
        files: Vec<PathBuf>,
        unload_after: Duration,
    ) -> Self {
        crate::models::keep_cached(&files);
        Self {
            loader: Box::new(loader),
            value: None,
            files,
            unload_after: (!unload_after.is_zero()).then_some(unload_after),
            last_used: Instant::now(),
            last_warmed: Instant::now(),
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.value.is_some()
    }

    /// The model, loading it if needed.
    pub fn get(&mut self) -> Result<&mut T, String> {
        self.last_used = Instant::now();
        if self.value.is_none() {
            self.value = Some((self.loader)()?);
        }
        Ok(self.value.as_mut().expect("just loaded"))
    }

    /// Unload if idle too long, and keep the files cached. Returns true when it unloaded.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut unloaded = false;
        if let Some(after) = self.unload_after
            && self.value.is_some()
            && now.duration_since(self.last_used) >= after
        {
            self.value = None;
            unloaded = true;
            crate::models::keep_cached(&self.files);
            self.last_warmed = now;
        }
        if self.value.is_none() && now.duration_since(self.last_warmed) >= Duration::from_secs(600) {
            crate::models::keep_cached(&self.files);
            self.last_warmed = now;
        }
        unloaded
    }
}

/// Timing for [`Ears`].
#[derive(Debug, Clone)]
pub struct EarSettings {
    /// Longest request.
    pub max_request: Duration,
    /// How long to wait for speech to start after the wake word.
    pub wake_wait: Duration,
    /// Audio kept from before the wake word fired, if its end time is unknown.
    pub pre_roll: Duration,
}

impl Default for EarSettings {
    fn default() -> Self {
        Self {
            max_request: Duration::from_secs(12),
            wake_wait: Duration::from_secs(5),
            pre_roll: Duration::from_millis(400),
        }
    }
}

/// What [`Ears::feed`] noticed.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// The wake word: a request follows.
    Wake,
    /// An answer window opened.
    Listening,
    /// Speech began.
    SpeechStarted,
    /// A finished request, ready to transcribe.
    Utterance { audio: Vec<f32>, answer: bool },
    /// The window closed with no speech.
    Nothing { answer: bool },
    /// Microphone level, 0 to 1.
    Level(f32),
}

struct Session {
    audio: Vec<f32>,
    /// Samples at the start that came from before listening began.
    pre_roll: usize,
    answer: bool,
    /// Give up if speech has not started by this many samples.
    wait_limit: usize,
    speech_from: Option<usize>,
    speaking: bool,
}

/// Turns microphone audio into wake events and finished requests.
pub struct Ears {
    wake: Option<Box<dyn WakeWord>>,
    vad: Box<dyn SpeechDetector>,
    settings: EarSettings,
    ring: VecDeque<f32>,
    session: Option<Session>,
    chunks: u32,
    /// Ignore the wake word (while Hikari says its own name).
    pub mute_wake: bool,
}

impl Ears {
    pub fn new(wake: Option<Box<dyn WakeWord>>, vad: Box<dyn SpeechDetector>, settings: EarSettings) -> Self {
        Self {
            wake,
            vad,
            settings,
            ring: VecDeque::with_capacity(2 * RATE),
            session: None,
            chunks: 0,
            mute_wake: false,
        }
    }

    pub fn has_wake_word(&self) -> bool {
        self.wake.is_some()
    }

    pub fn is_listening(&self) -> bool {
        self.session.is_some()
    }

    /// Listen without the wake word for `window`. `answer` marks a reply to a question.
    pub fn listen(&mut self, window: Duration, answer: bool) -> Heard {
        // A little audio from just before, in case the answer came quickly.
        let pre = self.recent(RATE * 3 / 10);
        self.start(pre, (window.as_secs_f32() * RATE as f32) as usize, answer);
        Heard::Listening
    }

    /// Stop listening and wait for the wake word again.
    pub fn stop(&mut self) {
        self.session = None;
        self.vad.reset();
    }

    fn recent(&self, n: usize) -> Vec<f32> {
        let n = n.min(self.ring.len());
        self.ring.iter().skip(self.ring.len() - n).copied().collect()
    }

    fn start(&mut self, pre_roll: Vec<f32>, wait_limit: usize, answer: bool) {
        self.vad.reset();
        let pre = pre_roll.len();
        self.session = Some(Session {
            audio: pre_roll,
            pre_roll: pre,
            answer,
            wait_limit: wait_limit + pre,
            speech_from: None,
            speaking: false,
        });
    }

    /// Feed the next chunk of 16 kHz audio.
    pub fn feed(&mut self, chunk: &[f32]) -> Vec<Heard> {
        let mut out = Vec::new();
        for &s in chunk {
            if self.ring.len() == 2 * RATE {
                self.ring.pop_front();
            }
            self.ring.push_back(s);
        }
        if self.session.is_none() {
            let mute = self.mute_wake;
            if let Some(d) = self.wake.as_mut().and_then(|w| w.accept(chunk)).filter(|_| !mute) {
                let pre = d
                    .samples_after
                    .unwrap_or((self.settings.pre_roll.as_secs_f32() * RATE as f32) as usize)
                    .min(RATE * 3 / 2);
                let pre = self.recent(pre);
                self.start(pre, (self.settings.wake_wait.as_secs_f32() * RATE as f32) as usize, false);
                out.push(Heard::Wake);
            }
            return out;
        }

        let speaking = self.vad.accept(chunk);
        self.chunks = self.chunks.wrapping_add(1);
        if self.chunks.is_multiple_of(2) {
            out.push(Heard::Level(level(chunk)));
        }
        let max = (self.settings.max_request.as_secs_f32() * RATE as f32) as usize;
        let s = self.session.as_mut().expect("listening");
        s.audio.extend_from_slice(chunk);
        if speaking && s.speech_from.is_none() {
            s.speech_from = Some(s.audio.len().saturating_sub(chunk.len()));
            out.push(Heard::SpeechStarted);
        }
        let ended = s.speaking && !speaking;
        s.speaking = speaking;
        let timed_out = s.speech_from.is_none() && s.audio.len() >= s.wait_limit;
        let too_long = s.audio.len() >= max + s.pre_roll;
        if ended || timed_out || too_long {
            let s = self.session.take().expect("listening");
            self.vad.reset();
            out.push(match s.speech_from {
                Some(from) => {
                    // Drop silence before the speech (the detector notices speech
                    // about half a second late, so keep that much).
                    let trimmed = from.saturating_sub(RATE * 6 / 10);
                    // After the wake word, the audio straight after it may hold
                    // the start of the request, so it is always kept.
                    let start = if s.answer { trimmed } else { trimmed.min(s.pre_roll) };
                    Heard::Utterance { audio: s.audio[start..].to_vec(), answer: s.answer }
                }
                None => Heard::Nothing { answer: s.answer },
            });
        }
        out
    }
}

/// A 0 to 1 loudness for the orb: −60 dBFS and below is 0, −10 dBFS is 1.
pub fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
    if rms <= 1e-6 {
        return 0.0;
    }
    ((20.0 * rms.log10() + 60.0) / 50.0).clamp(0.0, 1.0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Fires when a chunk's first sample is exactly 0.77.
    pub struct FakeWake;
    impl WakeWord for FakeWake {
        fn accept(&mut self, s: &[f32]) -> Option<Detection> {
            (s.first() == Some(&0.77)).then(|| Detection { keyword: "HIKARI".into(), samples_after: Some(0) })
        }
    }

    /// Speech is any chunk louder than 0.1, ending after `hang` quiet chunks.
    pub struct FakeVad {
        pub quiet: usize,
        pub hang: usize,
        pub on: bool,
    }
    impl SpeechDetector for FakeVad {
        fn accept(&mut self, s: &[f32]) -> bool {
            if s.iter().any(|x| x.abs() > 0.1) {
                self.on = true;
                self.quiet = 0;
            } else if self.on {
                self.quiet += 1;
                if self.quiet >= self.hang {
                    self.on = false;
                }
            }
            self.on
        }
        fn reset(&mut self) {
            self.on = false;
            self.quiet = 0;
        }
    }

    const CHUNK: usize = 512;

    fn ears() -> Ears {
        Ears::new(Some(Box::new(FakeWake)), Box::new(FakeVad { quiet: 0, hang: 3, on: false }), EarSettings::default())
    }

    fn silence() -> Vec<f32> {
        vec![0.0; CHUNK]
    }
    fn speech() -> Vec<f32> {
        vec![0.5; CHUNK]
    }
    fn wake() -> Vec<f32> {
        let mut v = silence();
        v[0] = 0.77;
        v
    }

    fn run(e: &mut Ears, chunks: &[Vec<f32>]) -> Vec<Heard> {
        chunks.iter().flat_map(|c| e.feed(c)).filter(|h| !matches!(h, Heard::Level(_))).collect()
    }

    #[test]
    fn wake_then_request() {
        let mut e = ears();
        let mut chunks = vec![silence(), silence(), wake()];
        chunks.extend(std::iter::repeat_n(speech(), 10));
        chunks.extend(std::iter::repeat_n(silence(), 5));
        let heard = run(&mut e, &chunks);
        assert_eq!(heard[0], Heard::Wake);
        assert_eq!(heard[1], Heard::SpeechStarted);
        match &heard[2] {
            Heard::Utterance { audio, answer } => {
                assert!(!answer);
                assert!(audio.iter().filter(|s| **s == 0.5).count() == 10 * CHUNK);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(heard.len(), 3);
        assert!(!e.is_listening());
    }

    #[test]
    fn speech_without_the_wake_word_is_ignored() {
        let mut e = ears();
        let chunks: Vec<_> = std::iter::repeat_n(speech(), 20).collect();
        assert!(run(&mut e, &chunks).is_empty());
    }

    #[test]
    fn wake_with_no_request_times_out() {
        let mut e = ears();
        let mut chunks = vec![wake()];
        // Five seconds of silence is about 157 chunks.
        chunks.extend(std::iter::repeat_n(silence(), 170));
        let heard = run(&mut e, &chunks);
        assert_eq!(heard, vec![Heard::Wake, Heard::Nothing { answer: false }]);
    }

    #[test]
    fn answer_window() {
        let mut e = ears();
        assert_eq!(e.listen(Duration::from_secs(6), true), Heard::Listening);
        let mut chunks: Vec<_> = std::iter::repeat_n(silence(), 20).collect();
        chunks.extend(std::iter::repeat_n(speech(), 8));
        chunks.extend(std::iter::repeat_n(silence(), 4));
        let heard = run(&mut e, &chunks);
        assert_eq!(heard[0], Heard::SpeechStarted);
        match &heard[1] {
            Heard::Utterance { audio, answer } => {
                assert!(answer);
                // Leading silence beyond ~0.6 s is trimmed.
                assert!(audio.len() < 20 * CHUNK + 12 * CHUNK, "{}", audio.len());
            }
            other => panic!("{other:?}"),
        }
        // An unanswered window closes.
        e.listen(Duration::from_secs(1), true);
        let heard = run(&mut e, &std::iter::repeat_n(silence(), 40).collect::<Vec<_>>());
        assert_eq!(heard, vec![Heard::Nothing { answer: true }]);
    }

    #[test]
    fn long_requests_are_cut_off() {
        let mut e = Ears::new(
            Some(Box::new(FakeWake)),
            Box::new(FakeVad { quiet: 0, hang: 3, on: false }),
            EarSettings { max_request: Duration::from_secs(2), ..Default::default() },
        );
        let mut chunks = vec![wake()];
        chunks.extend(std::iter::repeat_n(speech(), 200));
        let heard = run(&mut e, &chunks);
        assert!(matches!(heard[2], Heard::Utterance { .. }));
    }

    #[test]
    fn muted_wake_word() {
        let mut e = ears();
        e.mute_wake = true;
        assert!(run(&mut e, &[wake()]).is_empty());
        e.mute_wake = false;
        assert_eq!(run(&mut e, &[wake()]), vec![Heard::Wake]);
    }

    #[test]
    fn levels() {
        assert_eq!(level(&[0.0; 10]), 0.0);
        assert!(level(&[0.3; 10]) > 0.8);
        assert!(level(&[0.003; 10]) < 0.2);
    }

    #[test]
    fn lazy_loads_and_unloads() {
        let loads = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let l2 = loads.clone();
        let mut lazy = Lazy::new(
            move || {
                l2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(5)
            },
            vec![],
            Duration::from_secs(10),
        );
        assert!(!lazy.is_loaded());
        assert_eq!(*lazy.get().unwrap(), 5);
        assert_eq!(*lazy.get().unwrap(), 5);
        assert_eq!(loads.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(!lazy.tick(Instant::now()));
        assert!(lazy.tick(Instant::now() + Duration::from_secs(11)));
        assert!(!lazy.is_loaded());
        lazy.get().unwrap();
        assert_eq!(loads.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
}
