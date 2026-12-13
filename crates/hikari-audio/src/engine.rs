//! Listening: the wake word, the request that follows it, and answer windows.
//!
//! [`Ears`] is fed microphone audio in small chunks and reports what happened.
//! The models sit behind small traits so the logic is tested with fakes.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const RATE: usize = 16_000;
/// Audio kept from before speech was noticed: 0.8 s.
const LEAD_IN: usize = RATE * 8 / 10;
/// Extra audio kept from before the estimated end of the wake word: 0.25 s.
const WAKE_MARGIN: usize = RATE / 4;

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
    /// The pause that ends speech, as the speech detector is set up.
    pub end_silence: Duration,
}

impl Default for EarSettings {
    fn default() -> Self {
        Self {
            max_request: Duration::from_secs(12),
            wake_wait: Duration::from_secs(5),
            pre_roll: Duration::from_millis(400),
            end_silence: Duration::from_millis(800),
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
    /// A finished request, ready to transcribe. `open` when it was heard
    /// without the wake word, while listening openly.
    Utterance { audio: Vec<f32>, answer: bool, open: bool },
    /// The window closed with no speech.
    Nothing { answer: bool },
    /// Microphone level, 0 to 1.
    Level(f32),
    /// A stop word ("stop", "cancel", ...) while Hikari spoke with the HUD
    /// shown: cut it short.
    Stop(String),
}

/// Why the ears are recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// After the wake word.
    Wake,
    /// An answer window after a question.
    Answer,
    /// Open listening while the HUD is showing: every phrase is a request.
    Open,
}

struct Session {
    kind: Kind,
    audio: Vec<f32>,
    /// Samples at the start that came from before listening began.
    pre_roll: usize,
    /// Give up if speech has not started by this many samples.
    wait_limit: usize,
    speech_from: Option<usize>,
    speaking: bool,
    /// A short burst just after the wake word, likely the end of the word
    /// itself, held while waiting for the request proper.
    held: Option<usize>,
    /// Audio length at the last partial transcript.
    partial_at: usize,
}

impl Session {
    fn answer(&self) -> bool {
        self.kind == Kind::Answer
    }

    /// Where the request's audio starts, for speech that began at `from`.
    fn start_of(&self, from: usize) -> usize {
        // Speech that ran straight on from the wake word keeps everything
        // heard since the word, as its start may be in there. Otherwise drop
        // silence before the speech. The detector notices speech about half a
        // second late, and later still for a soft start like "m", so keep a
        // little more than that.
        if self.kind == Kind::Wake && from <= self.pre_roll + RATE / 2 { 0 } else { from.saturating_sub(LEAD_IN) }
    }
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
    /// Treat every phrase as a request, without the wake word.
    pub attend: bool,
    /// Hikari is speaking: open listening pauses so it does not hear itself.
    pub paused: bool,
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
            attend: false,
            paused: false,
        }
    }

    pub fn has_wake_word(&self) -> bool {
        self.wake.is_some()
    }

    /// Replace the wake-word spotter (to change how strict it is).
    pub fn set_wake(&mut self, wake: Option<Box<dyn WakeWord>>) {
        self.wake = wake;
    }

    /// Recording while listening openly, without the wake word.
    pub fn is_open(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.kind == Kind::Open)
    }

    /// Recording a wake request or an answer (not just listening openly).
    pub fn is_listening(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.kind != Kind::Open)
    }

    /// Listen without the wake word for `window`. `answer` marks a reply to a question.
    pub fn listen(&mut self, window: Duration, answer: bool) -> Heard {
        // A little audio from just before, in case the answer came quickly.
        let pre = self.recent(RATE * 3 / 10);
        let kind = if answer { Kind::Answer } else { Kind::Wake };
        self.start(kind, pre, (window.as_secs_f32() * RATE as f32) as usize);
        Heard::Listening
    }

    /// Stop listening and wait for the wake word again.
    pub fn stop(&mut self) {
        self.session = None;
        self.vad.reset();
    }

    /// The last `n` samples heard (at most two seconds).
    pub fn recent_audio(&self, n: usize) -> Vec<f32> {
        self.recent(n)
    }

    fn recent(&self, n: usize) -> Vec<f32> {
        let n = n.min(self.ring.len());
        self.ring.iter().skip(self.ring.len() - n).copied().collect()
    }

    fn start(&mut self, kind: Kind, pre_roll: Vec<f32>, wait_limit: usize) {
        self.vad.reset();
        let pre = pre_roll.len();
        self.session = Some(Session {
            kind,
            audio: pre_roll,
            pre_roll: pre,
            wait_limit: wait_limit.saturating_add(pre),
            speech_from: None,
            speaking: false,
            held: None,
            partial_at: 0,
        });
    }

    /// The request so far, while someone is speaking and at least `every`
    /// samples have come since the last call: for showing words as they are said.
    pub fn partial(&mut self, every: usize) -> Option<Vec<f32>> {
        let s = self.session.as_mut()?;
        let from = s.speech_from.filter(|_| s.speaking)?;
        if s.audio.len() < s.partial_at + every {
            return None;
        }
        s.partial_at = s.audio.len();
        Some(s.audio[s.start_of(from)..].to_vec())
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
        // Open listening stops while Hikari speaks, so it does not hear itself;
        // the wake word still works then, to interrupt.
        if self.paused && self.session.as_ref().is_some_and(|s| s.kind == Kind::Open) {
            self.stop();
        }
        if self.session.is_none() {
            let mute = self.mute_wake;
            let spotted = self.wake.as_mut().and_then(|w| w.accept(chunk));
            // A stop word only counts while Hikari talks with the HUD shown;
            // otherwise it takes "Hikari, stop".
            let (stop, wake) = match spotted {
                Some(d) => match crate::models::stop_word(&d.keyword) {
                    Some(word) => (Some(word), None),
                    None => (None, Some(d)),
                },
                None => (None, None),
            };
            if let Some(word) = stop.filter(|_| self.attend && self.paused) {
                out.push(Heard::Stop(word));
                return out;
            }
            if let Some(d) = wake.filter(|_| !mute) {
                // Where the wake word ended is an estimate, and a request said
                // straight after it ("Hikari mute") starts right there: keep a
                // little more, so its first sound isn't cut. Any end of
                // "Hikari" this catches is removed from the text afterwards.
                let pre = d
                    .samples_after
                    .map(|n| n + WAKE_MARGIN)
                    .unwrap_or((self.settings.pre_roll.as_secs_f32() * RATE as f32) as usize)
                    .min(RATE * 3 / 2);
                let pre = self.recent(pre);
                self.start(Kind::Wake, pre, (self.settings.wake_wait.as_secs_f32() * RATE as f32) as usize);
                out.push(Heard::Wake);
                return out;
            }
            if !(self.attend && !self.paused) {
                return out;
            }
            self.start(Kind::Open, Vec::new(), usize::MAX);
        }

        let speaking = self.vad.accept(chunk);
        self.chunks = self.chunks.wrapping_add(1);
        if self.chunks.is_multiple_of(2) {
            out.push(Heard::Level(level(chunk)));
        }
        let max = (self.settings.max_request.as_secs_f32() * RATE as f32) as usize;
        let end_silence = (self.settings.end_silence.as_secs_f32() * RATE as f32) as usize;
        let s = self.session.as_mut().expect("listening");
        s.audio.extend_from_slice(chunk);
        // Waiting openly: keep only the last moment of silence (enough for
        // the start of speech the detector noticed late).
        if s.kind == Kind::Open && s.speech_from.is_none() && s.audio.len() > RATE * 3 / 2 {
            let drop = s.audio.len() - LEAD_IN;
            s.audio.drain(..drop);
            s.partial_at = 0;
        }
        if speaking && s.speech_from.is_none() {
            s.speech_from = Some(s.audio.len().saturating_sub(chunk.len()));
            out.push(Heard::SpeechStarted);
        }
        let mut ended = s.speaking && !speaking;
        s.speaking = speaking;
        // The speech detector often catches the end of "Hikari" itself, and a
        // short pause after it would then end the request before it began.
        // Hold such a burst and keep waiting for the request.
        if ended
            && s.kind == Kind::Wake
            && s.held.is_none()
            && let Some(from) = s.speech_from
            && from <= s.pre_roll + RATE / 2
            && s.audio.len() - from < end_silence + RATE * 7 / 10
        {
            s.held = Some(from);
            s.speech_from = None;
            // Long enough to start the request after a pause, short enough
            // that "Hikari, stop" said in one breath still ends promptly.
            s.wait_limit = s.audio.len() + RATE * 3 / 2;
            ended = false;
        }
        let timed_out = s.speech_from.is_none() && s.audio.len() >= s.wait_limit;
        let too_long = s.speech_from.is_some_and(|from| s.audio.len() >= from + max);
        if ended || timed_out || too_long {
            let s = self.session.take().expect("listening");
            self.vad.reset();
            let answer = s.answer();
            let open = s.kind == Kind::Open;
            out.push(match s.speech_from.or(s.held) {
                Some(from) => Heard::Utterance { audio: s.audio[s.start_of(from)..].to_vec(), answer, open },
                None => Heard::Nothing { answer },
            });
        }
        out
    }
}

/// Get a clip ready for the recogniser.
///
/// - The offset a cheap microphone can add is removed.
/// - A quiet clip is turned up (by at most 10 times) so its loudest part sits
///   near half of full scale. Soft sounds at the start of a word, like the
///   hum of an "m" or "n", then reach the model clearly.
/// - A quarter second of silence goes before it and a third after: the models
///   tend to drop a first sound that starts right at the edge of a clip.
pub fn prepare(audio: &[f32]) -> Vec<f32> {
    const BEFORE: usize = RATE / 4;
    const AFTER: usize = RATE / 3;
    let mut out = Vec::with_capacity(audio.len() + BEFORE + AFTER);
    out.resize(BEFORE, 0.0);
    if audio.is_empty() {
        out.resize(BEFORE + AFTER, 0.0);
        return out;
    }
    let mean = audio.iter().sum::<f32>() / audio.len() as f32;
    // The loudest part, ignoring the odd click: the 99.9th percentile.
    let mut mags: Vec<f32> = audio.iter().map(|s| (s - mean).abs()).collect();
    let k = ((mags.len() as f32 * 0.999) as usize).min(mags.len() - 1);
    let peak = *mags.select_nth_unstable_by(k, f32::total_cmp).1;
    let gain = if peak > 1e-4 { (0.5 / peak).clamp(1.0, 10.0) } else { 1.0 };
    out.extend(audio.iter().map(|s| ((s - mean) * gain).clamp(-1.0, 1.0)));
    out.resize(out.len() + AFTER, 0.0);
    out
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
            match s.first() {
                Some(&0.77) => Some(Detection { keyword: "HIKARI".into(), samples_after: Some(0) }),
                Some(&0.66) => Some(Detection { keyword: "STOP".into(), samples_after: Some(0) }),
                _ => None,
            }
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
        // FakeVad ends speech after 3 quiet chunks, about 0.1 s.
        let settings = EarSettings { end_silence: Duration::from_millis(96), ..EarSettings::default() };
        Ears::new(Some(Box::new(FakeWake)), Box::new(FakeVad { quiet: 0, hang: 3, on: false }), settings)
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

    fn stop_word() -> Vec<f32> {
        let mut v = silence();
        v[0] = 0.66;
        v
    }

    #[test]
    fn stop_words_count_only_while_talking_with_the_hud_shown() {
        let mut e = ears();
        // Hidden HUD, Hikari talking: "stop" alone does nothing.
        e.paused = true;
        assert_eq!(run(&mut e, &[stop_word()]), Vec::<Heard>::new());
        // HUD shown, Hikari quiet: not a stop word (open listening hears it instead).
        e.attend = true;
        e.paused = false;
        assert!(!run(&mut e, &[stop_word()]).iter().any(|h| matches!(h, Heard::Stop(_))));
        e.stop();
        // HUD shown and Hikari talking: it stops.
        e.paused = true;
        assert_eq!(run(&mut e, &[stop_word()]), vec![Heard::Stop("stop".into())]);
        // The name still interrupts as before.
        assert_eq!(run(&mut e, &[wake()]), vec![Heard::Wake]);
    }

    fn run(e: &mut Ears, chunks: &[Vec<f32>]) -> Vec<Heard> {
        chunks.iter().flat_map(|c| e.feed(c)).filter(|h| !matches!(h, Heard::Level(_))).collect()
    }

    fn speech_in(audio: &[f32]) -> usize {
        audio.iter().filter(|s| **s == 0.5).count() / CHUNK
    }

    #[test]
    fn wake_then_request() {
        let mut e = ears();
        let mut chunks = vec![silence(), silence(), wake()];
        // About 1.3 s of request.
        chunks.extend(std::iter::repeat_n(speech(), 40));
        chunks.extend(std::iter::repeat_n(silence(), 5));
        let heard = run(&mut e, &chunks);
        assert_eq!(heard[0], Heard::Wake);
        assert_eq!(heard[1], Heard::SpeechStarted);
        match &heard[2] {
            Heard::Utterance { audio, answer, .. } => {
                assert!(!answer);
                assert_eq!(speech_in(audio), 40);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(heard.len(), 3);
        assert!(!e.is_listening());
    }

    #[test]
    fn the_end_of_the_wake_word_does_not_end_the_request() {
        let mut e = ears();
        let mut chunks = vec![wake()];
        // "…ri", a pause of about 1 s, then the request.
        chunks.extend(std::iter::repeat_n(speech(), 4));
        chunks.extend(std::iter::repeat_n(silence(), 30));
        chunks.extend(std::iter::repeat_n(speech(), 30));
        chunks.extend(std::iter::repeat_n(silence(), 5));
        let heard = run(&mut e, &chunks);
        assert_eq!(heard[..3], [Heard::Wake, Heard::SpeechStarted, Heard::SpeechStarted]);
        match &heard[3] {
            // Only the request, without the fragment or the pause before it.
            Heard::Utterance { audio, .. } => {
                assert_eq!(speech_in(audio), 30);
                assert!(audio.len() < 30 * CHUNK + LEAD_IN + 6 * CHUNK, "{}", audio.len());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn open_listening_hears_every_phrase() {
        let mut e = ears();
        e.attend = true;
        let mut chunks: Vec<_> = std::iter::repeat_n(silence(), 200).collect();
        for _ in 0..2 {
            chunks.extend(std::iter::repeat_n(speech(), 20));
            chunks.extend(std::iter::repeat_n(silence(), 10));
        }
        let heard = run(&mut e, &chunks);
        let utterances: Vec<usize> = heard
            .iter()
            .filter_map(|h| match h {
                Heard::Utterance { audio, answer: false, .. } => Some(speech_in(audio)),
                _ => None,
            })
            .collect();
        assert_eq!(utterances, [20, 20]);
        assert!(!heard.contains(&Heard::Wake) && !heard.iter().any(|h| matches!(h, Heard::Nothing { .. })));
        // Long silence before the first phrase is not kept.
        if let Some(Heard::Utterance { audio, .. }) = heard.iter().find(|h| matches!(h, Heard::Utterance { .. })) {
            assert!(audio.len() < 20 * CHUNK + RATE, "{}", audio.len());
        }
    }

    #[test]
    fn open_listening_pauses_while_hikari_speaks() {
        let mut e = ears();
        e.attend = true;
        e.paused = true;
        let speech_chunks: Vec<_> =
            std::iter::repeat_n(speech(), 20).chain(std::iter::repeat_n(silence(), 10)).collect();
        assert!(run(&mut e, &speech_chunks).is_empty());
        // The wake word still interrupts.
        let heard = run(&mut e, &[wake()]);
        assert_eq!(heard, [Heard::Wake]);
        e.stop();
        e.paused = false;
        let heard = run(&mut e, &speech_chunks);
        assert!(heard.iter().any(|h| matches!(h, Heard::Utterance { .. })));
    }

    #[test]
    fn partial_transcripts_while_speaking() {
        let mut e = ears();
        e.attend = true;
        let mut partials = Vec::new();
        for c in std::iter::repeat_n(speech(), 40) {
            e.feed(&c);
            if let Some(a) = e.partial(10 * CHUNK) {
                partials.push(speech_in(&a));
            }
        }
        // Every 10 chunks, growing.
        assert!(partials.len() >= 3 && partials.windows(2).all(|w| w[0] < w[1]), "{partials:?}");
        for c in std::iter::repeat_n(silence(), 10) {
            e.feed(&c);
        }
        assert!(e.partial(10 * CHUNK).is_none());
    }

    #[test]
    fn a_short_command_in_one_breath_still_ends() {
        let mut e = ears();
        // "Hikari, stop": a short burst, then silence.
        let mut chunks = vec![wake()];
        chunks.extend(std::iter::repeat_n(speech(), 10));
        // 0.1 s of hang plus 1.5 s of waiting is about 50 chunks.
        chunks.extend(std::iter::repeat_n(silence(), 60));
        let heard = run(&mut e, &chunks);
        assert_eq!(heard[..2], [Heard::Wake, Heard::SpeechStarted]);
        match &heard[2] {
            Heard::Utterance { audio, .. } => assert_eq!(speech_in(audio), 10),
            other => panic!("{other:?}"),
        }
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
            Heard::Utterance { audio, answer, .. } => {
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
    fn clips_are_padded_centred_and_turned_up() {
        // A quiet clip with an offset.
        let audio: Vec<f32> = (0..1600).map(|i| 0.1 + 0.02 * ((i as f32) * 0.3).sin()).collect();
        let out = prepare(&audio);
        assert_eq!(out.len(), 1600 + RATE / 4 + RATE / 3);
        assert!(out[..RATE / 4].iter().all(|s| *s == 0.0));
        let body = &out[RATE / 4..RATE / 4 + 1600];
        let mean = body.iter().sum::<f32>() / body.len() as f32;
        let peak = body.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(mean.abs() < 0.01, "{mean}");
        assert!((0.15..=0.55).contains(&peak), "{peak}");
        // Loud audio is left as loud as it was; silence stays silent.
        let loud: Vec<f32> = (0..1600).map(|i| 0.9 * ((i as f32) * 0.3).sin()).collect();
        let out = prepare(&loud);
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((0.85..=0.91).contains(&peak), "{peak}");
        assert!(prepare(&[0.0; 100]).iter().all(|s| *s == 0.0));
        assert_eq!(prepare(&[]).len(), RATE / 4 + RATE / 3);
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
