//! The `hikari-voice` process: microphone in, events out, speech out.

use crate::device::{Backend, MIC_RATE};
use crate::engine::{EarSettings, Ears, Heard, Lazy, Recognizer, SpeechDetector, Synth, WakeWord};
use crate::models::{KEYWORDS, VoiceDir};
use crate::protocol::{Event, Request, read_line, write_line};
use crate::sherpa::{Kws, Sherpa, Stt, Tts, Vad};
use crate::speaker::Voice;
use hikari_core::config::VoiceConfig;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// Samples per chunk: 32 ms, the VAD's window.
const CHUNK: usize = 512;

enum Input {
    Audio(Vec<f32>),
    /// From the speakers' monitor: their level and, when asked, bands.
    Playback {
        level: f32,
        bands: Vec<f32>,
    },
    Request(Request),
    Closed,
}

/// Threads for the models: half the cores, at most four.
pub fn default_threads(cfg: &VoiceConfig) -> u32 {
    if cfg.threads > 0 {
        return cfg.threads;
    }
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get() as u32);
    (cores / 2).clamp(1, 4)
}

/// Everything loaded at start-up.
pub struct Loaded {
    pub sherpa: Option<Arc<Sherpa>>,
    pub wake: Option<Box<dyn WakeWord>>,
    pub vad: Option<Box<dyn SpeechDetector>>,
    pub stt: Option<(String, Lazy<Box<dyn Recognizer>>)>,
    pub tts: Option<(String, Lazy<Box<dyn Synth>>)>,
    pub problems: Vec<String>,
}

/// Load the runtime and models, collecting what is missing.
pub fn load(cfg: &VoiceConfig, dir: &VoiceDir) -> Loaded {
    let mut l = Loaded { sherpa: None, wake: None, vad: None, stt: None, tts: None, problems: Vec::new() };
    let Some(runtime) = dir.runtime() else {
        l.problems.push(format!(
            "The speech runtime is not installed (looked in {}); run install.sh",
            dir.root.join("runtime").display()
        ));
        return l;
    };
    let sherpa = match Sherpa::load(&runtime) {
        Ok(s) => s,
        Err(e) => {
            l.problems.push(format!("The speech runtime would not load: {e}"));
            return l;
        }
    };
    let threads = default_threads(cfg);
    let unload = Duration::from_secs(cfg.unload_after_s as u64);

    match dir.kws() {
        Some(files) => match Kws::new(sherpa.clone(), &files, KEYWORDS, cfg.wake_sensitivity, threads) {
            Ok(k) => l.wake = Some(Box::new(k)),
            Err(e) => l.problems.push(format!("Wake word: {e}")),
        },
        None => l.problems.push("No wake-word model is installed; say commands with `hikari listen`".into()),
    }
    match dir.vad() {
        Some(model) => match Vad::new(sherpa.clone(), &model, cfg.end_silence_ms) {
            Ok(v) => l.vad = Some(Box::new(v)),
            Err(e) => l.problems.push(format!("Voice activity: {e}")),
        },
        None => l.problems.push("The voice activity model (silero_vad.onnx) is not installed".into()),
    }
    match dir.stt(&cfg.stt_model) {
        Ok(files) => {
            let name = files.name.clone();
            let keep = files.files();
            let s = sherpa.clone();
            let lazy = Lazy::new(
                move || Ok(Box::new(Stt::new(s.clone(), &files, threads)?) as Box<dyn Recognizer>),
                keep,
                unload,
            );
            l.stt = Some((name, lazy));
        }
        Err(e) => l.problems.push(e),
    }
    match dir.tts(&cfg.tts_voice) {
        Ok(files) => {
            let name = files.name.clone();
            let keep = vec![files.model.clone()];
            let s = sherpa.clone();
            let lazy = Lazy::new(
                move || Ok(Box::new(Tts::new(s.clone(), &files, threads.min(2))?) as Box<dyn Synth>),
                keep,
                unload,
            );
            l.tts = Some((name, lazy));
        }
        Err(e) => l.problems.push(e),
    }
    l.sherpa = Some(sherpa);
    l
}

/// Run as the daemon's worker until stdin closes or `Shutdown` arrives.
pub fn run(cfg: VoiceConfig, dir: VoiceDir) {
    let (ev_tx, ev_rx) = channel::<Event>();
    std::thread::Builder::new()
        .name("events".into())
        .spawn(move || {
            let mut out = std::io::stdout().lock();
            while let Ok(e) = ev_rx.recv() {
                if write_line(&mut out, &e).is_err() {
                    break;
                }
            }
        })
        .expect("spawn event writer");

    let (in_tx, in_rx) = channel::<Input>();
    {
        let tx = in_tx.clone();
        std::thread::Builder::new()
            .name("requests".into())
            .spawn(move || {
                let mut input = std::io::stdin().lock();
                loop {
                    match read_line::<Request>(&mut input) {
                        Ok(Some(r)) => {
                            if tx.send(Input::Request(r)).is_err() {
                                break;
                            }
                        }
                        Ok(None) => {
                            let _ = tx.send(Input::Closed);
                            break;
                        }
                        Err(e) => eprintln!("hikari-voice: bad request: {e}"),
                    }
                }
            })
            .expect("spawn request reader");
    }

    let started = Instant::now();
    let mut loaded = load(&cfg, &dir);
    for p in &loaded.problems {
        eprintln!("hikari-voice: {p}");
        let _ = ev_tx.send(Event::Warning { message: p.clone() });
    }
    let tts_name = if cfg.speak_replies { loaded.tts.as_ref().map(|(n, _)| n.clone()) } else { None };
    let backend = Backend::open();
    let (speaker, voice) = match &backend {
        Ok(b) => {
            let out = b.output(&cfg.speaker);
            let name = out.describe();
            let synth = if cfg.speak_replies { loaded.tts.take().map(|(_, l)| l) } else { None };
            (name, Some(Voice::start(synth, out, cfg.speech_rate, cfg.sentence_pause_ms, ev_tx.clone())))
        }
        Err(e) => {
            let _ = ev_tx.send(Event::Warning { message: format!("No sound: {e}") });
            ("none".into(), None)
        }
    };
    let listening = cfg.enabled && loaded.vad.is_some() && backend.is_ok();
    let microphone = match (&backend, listening) {
        (Ok(b), true) => {
            spawn_capture(b.clone(), cfg.microphone.clone(), in_tx.clone(), ev_tx.clone());
            format!("{} {}", b.name(), if cfg.microphone == "auto" { "default input" } else { &cfg.microphone })
        }
        _ => "off".into(),
    };
    let _ = ev_tx.send(Event::Ready {
        microphone,
        speaker,
        wake: listening && loaded.wake.is_some(),
        stt: loaded.stt.as_ref().map(|(n, _)| n.clone()),
        tts: tts_name.filter(|_| voice.is_some()),
    });
    eprintln!("hikari-voice: ready in {} ms", started.elapsed().as_millis());

    let settings = EarSettings {
        max_request: Duration::from_secs_f32(cfg.max_request_s),
        end_silence: Duration::from_millis(u64::from(cfg.end_silence_ms)),
        ..EarSettings::default()
    };
    let mut ears = loaded.vad.take().map(|vad| Ears::new(loaded.wake.take(), vad, settings));
    let mut stt = loaded.stt.take().map(|(_, l)| l);
    // A new spotter with another sensitivity, for while music plays.
    let (sherpa, kws) = (loaded.sherpa.clone(), dir.kws());
    let make_wake = move |sensitivity: f32| -> Result<Box<dyn WakeWord>, String> {
        let (Some(sherpa), Some(files)) = (sherpa.as_ref(), kws.as_ref()) else {
            return Err("no wake-word model".into());
        };
        Ok(Box::new(Kws::new(sherpa.clone(), files, KEYWORDS, sensitivity, 1)?))
    };
    let playback = Arc::new(AtomicU8::new(PLAYBACK_OFF));
    if let Ok(b) = &backend {
        spawn_playback(b.clone(), playback.clone(), in_tx.clone(), ev_tx.clone());
    }
    let claps =
        (listening && (cfg.double_clap || !cfg.double_clap_visible.trim().is_empty())).then_some(cfg.clap_sensitivity);
    let parts = Parts { events: &ev_tx, voice: voice.as_ref(), make_wake: &make_wake, playback: &playback, claps };
    main_loop(in_rx, parts, ears.as_mut(), stt.as_mut());
}

const PLAYBACK_OFF: u8 = 0;
const PLAYBACK_LEVEL: u8 = 1;
const PLAYBACK_BANDS: u8 = 2;

/// The pieces of the worker the main loop uses besides the models.
struct Parts<'a> {
    events: &'a Sender<Event>,
    voice: Option<&'a Voice>,
    make_wake: &'a dyn Fn(f32) -> Result<Box<dyn WakeWord>, String>,
    playback: &'a AtomicU8,
    /// Listen for two claps, this sensitive.
    claps: Option<f32>,
}

/// Listen to what the speakers play, while asked to. The stream is closed
/// when not needed, so the output can go to sleep.
fn spawn_playback(backend: Backend, mode: Arc<AtomicU8>, tx: Sender<Input>, events: Sender<Event>) {
    std::thread::Builder::new()
        .name("playback".into())
        .spawn(move || {
            if !matches!(backend, Backend::Pulse(_)) {
                // ALSA has no monitor of the output to listen to.
                return;
            }
            let mut warned = false;
            loop {
                if mode.load(Ordering::Relaxed) == PLAYBACK_OFF {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                let mut monitor = match backend.capture("@DEFAULT_MONITOR@") {
                    Ok(m) => m,
                    Err(e) => {
                        if !warned {
                            let _ = events
                                .send(Event::Warning { message: format!("Can't listen to the speakers' output: {e}") });
                            warned = true;
                        }
                        std::thread::sleep(Duration::from_secs(5));
                        continue;
                    }
                };
                let mut window: Vec<f32> = Vec::with_capacity(crate::spectrum::WINDOW * 2);
                let mut chunks = 0u32;
                loop {
                    let m = mode.load(Ordering::Relaxed);
                    if m == PLAYBACK_OFF {
                        break;
                    }
                    let mut buf = vec![0.0; CHUNK];
                    if monitor.read(&mut buf).is_err() {
                        std::thread::sleep(Duration::from_millis(500));
                        break;
                    }
                    window.extend_from_slice(&buf);
                    let excess = window.len().saturating_sub(crate::spectrum::WINDOW);
                    window.drain(..excess);
                    chunks += 1;
                    // Bands about 15 times a second; the level alone 4 times.
                    let every = if m == PLAYBACK_BANDS { 2 } else { 8 };
                    if chunks.is_multiple_of(every) {
                        let level = crate::engine::level(&window);
                        let bands = if m == PLAYBACK_BANDS { crate::spectrum::bands(&window) } else { Vec::new() };
                        if tx.send(Input::Playback { level, bands }).is_err() {
                            return;
                        }
                    }
                }
            }
        })
        .expect("spawn playback thread");
}

fn spawn_capture(backend: Backend, device: String, tx: Sender<Input>, events: Sender<Event>) {
    std::thread::Builder::new()
        .name("microphone".into())
        .spawn(move || {
            let mut warned = false;
            loop {
                let mut mic = match backend.capture(&device) {
                    Ok(m) => {
                        warned = false;
                        m
                    }
                    Err(e) => {
                        if !warned {
                            let _ = events
                                .send(Event::Warning { message: format!("The microphone could not be opened: {e}") });
                            warned = true;
                        }
                        std::thread::sleep(Duration::from_secs(5));
                        continue;
                    }
                };
                loop {
                    let mut buf = vec![0.0; CHUNK];
                    if let Err(e) = mic.read(&mut buf) {
                        let _ = events.send(Event::Warning { message: e });
                        std::thread::sleep(Duration::from_secs(1));
                        break;
                    }
                    if tx.send(Input::Audio(buf)).is_err() {
                        return;
                    }
                }
            }
        })
        .expect("spawn microphone thread");
}

fn transcribe(stt: Option<&mut Lazy<Box<dyn Recognizer>>>, audio: &[f32]) -> Result<String, String> {
    let stt = stt.ok_or("no speech recognition model is installed")?;
    stt.get()?.transcribe(audio)
}

/// How long open listening waits after Hikari stops talking.
const ECHO_TAIL: Duration = Duration::from_millis(400);
/// The audio checked when a stop word is spotted: 1.6 seconds.
const STOP_CLIP: usize = MIC_RATE as usize * 8 / 5;

/// How much new speech (in samples) between partial transcripts.
const PARTIAL_EVERY: usize = MIC_RATE as usize / 2;

fn main_loop(
    rx: Receiver<Input>,
    parts: Parts<'_>,
    mut ears: Option<&mut Ears>,
    mut stt: Option<&mut Lazy<Box<dyn Recognizer>>>,
) {
    let Parts { events, voice, make_wake, playback, claps } = parts;
    let mut clap = claps.map(crate::clap::ClapDetector::new);
    let mut stt_warned = false;
    // The microphone's level, smoothed, to show how much of the music it hears.
    let mut heard = 0.0f32;
    let mut last_tick = Instant::now();
    loop {
        let input = rx.recv_timeout(Duration::from_secs(1));
        // Once a second, unload the recogniser if it has sat idle. Audio
        // arrives every 32 ms, so this cannot wait for a quiet moment.
        let now = Instant::now();
        if now.duration_since(last_tick) >= Duration::from_secs(1) {
            last_tick = now;
            // It stays loaded while listening openly or recording a request.
            let busy = ears.as_deref().is_some_and(|e| e.attend || e.is_listening());
            if let Some(s) = stt.as_deref_mut()
                && !busy
                && s.tick(now)
            {
                eprintln!("hikari-voice: unloaded the speech recognition model after sitting idle");
            }
        }
        let input = match input {
            Ok(i) => i,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match input {
            Input::Closed | Input::Request(Request::Shutdown) => return,
            Input::Request(Request::Speak { id, text }) => {
                if let Some(v) = voice {
                    v.speak(id, text)
                } else {
                    let _ = events.send(Event::Speaking { id });
                    let _ = events.send(Event::Spoke { id, interrupted: false });
                }
            }
            Input::Request(Request::Hush) => {
                if let Some(v) = voice {
                    v.hush();
                }
            }
            Input::Request(Request::Chime { sound }) => {
                if let Some(v) = voice {
                    v.chime(sound);
                }
            }
            Input::Request(Request::Playback { on, bands }) => {
                let mode = match (on, bands) {
                    (false, _) => PLAYBACK_OFF,
                    (true, false) => PLAYBACK_LEVEL,
                    (true, true) => PLAYBACK_BANDS,
                };
                playback.store(mode, Ordering::Relaxed);
            }
            Input::Request(Request::WakeSensitivity { value }) => {
                if let Some(e) = ears.as_deref_mut().filter(|e| e.has_wake_word()) {
                    match make_wake(value.clamp(0.0, 1.0)) {
                        Ok(w) => {
                            e.set_wake(Some(w));
                            eprintln!("hikari-voice: wake word sensitivity now {value:.2}");
                        }
                        Err(err) => eprintln!("hikari-voice: couldn't change the wake word: {err}"),
                    }
                }
            }
            Input::Playback { level, bands } => {
                let own_voice = voice.is_some_and(super::speaker::Voice::is_speaking);
                let _ = events.send(Event::Playback { level, bands, heard, own_voice });
            }
            Input::Request(Request::Listen { seconds }) => match ears.as_deref_mut() {
                Some(e) => {
                    e.listen(Duration::from_secs_f32(seconds.clamp(1.0, 60.0)), true);
                    let _ = events.send(Event::Listening);
                    // Have the recogniser ready by the time the answer ends.
                    if let Some(s) = stt.as_deref_mut()
                        && let Err(err) = s.get()
                    {
                        warn_once(events, &mut stt_warned, err);
                    }
                }
                None => {
                    let _ = events.send(Event::NothingHeard { answer: true });
                }
            },
            Input::Request(Request::StopListening) => {
                if let Some(e) = ears.as_deref_mut() {
                    e.stop();
                }
            }
            Input::Request(Request::Attend { on }) => {
                if let Some(e) = ears.as_deref_mut() {
                    e.attend = on;
                    if !on && !e.is_listening() {
                        e.stop();
                    }
                    if on
                        && let Some(s) = stt.as_deref_mut()
                        && let Err(err) = s.get()
                    {
                        warn_once(events, &mut stt_warned, err);
                    }
                }
            }
            Input::Audio(chunk) => {
                // Rises fast, falls over about a third of a second.
                let now = crate::engine::level(&chunk);
                heard = if now > heard { now } else { heard * 0.9 + now * 0.1 };
                if let Some(c) = clap.as_mut() {
                    // Hikari's own voice and chimes are not claps.
                    if voice.is_some_and(|v| v.is_speaking_or_within(ECHO_TAIL)) {
                        c.reset();
                    } else if c.feed(&chunk) {
                        eprintln!("hikari-voice: heard two claps");
                        // Listening openly, the claps were being taken for
                        // the start of a request: drop it.
                        if let Some(e) = ears.as_deref_mut().filter(|e| e.is_open()) {
                            e.stop();
                        }
                        let _ = events.send(Event::Clap);
                    }
                }
                let Some(e) = ears.as_deref_mut() else { continue };
                e.mute_wake = voice.is_some_and(super::speaker::Voice::says_own_name);
                // Open listening waits a moment after Hikari stops, so the
                // room's echo of its last words isn't heard as a request.
                e.paused = voice.is_some_and(|v| v.is_speaking_or_within(ECHO_TAIL));
                let heard_all = e.feed(&chunk);
                let finished = heard_all.iter().any(|h| matches!(h, Heard::Utterance { .. }));
                // Show the words as they are said: transcribe what there is so
                // far, about twice a second, if the recogniser is loaded.
                if !finished
                    && let Some(s) = stt.as_deref_mut()
                    && s.is_loaded()
                    && let Some(audio) = e.partial(PARTIAL_EVERY)
                    && let Ok(text) = transcribe(Some(s), &audio)
                    && !text.trim().is_empty()
                {
                    let _ = events.send(Event::Partial { text, open: e.is_open() });
                }
                for heard in heard_all {
                    match heard {
                        Heard::Stop(word) => {
                            // Hearing a word Hikari is saying may be its own echo.
                            match voice {
                                Some(v) if v.is_speaking() && !v.says(&word) => {
                                    // The spotter is quick but Hikari's own voice can
                                    // fool it: check what was said with the recogniser.
                                    let clip = e.recent_audio(STOP_CLIP);
                                    let heard = transcribe(stt.as_deref_mut(), &clip).unwrap_or_default();
                                    match crate::models::stop_said(&heard, |w| v.says(w)) {
                                        Some(said) => {
                                            v.hush();
                                            let _ = events.send(Event::Stopped { word: said });
                                        }
                                        None => eprintln!(
                                            "hikari-voice: ignored \"{word}\" while talking: the recogniser heard \"{}\"",
                                            heard.trim()
                                        ),
                                    }
                                }
                                _ => eprintln!("hikari-voice: ignored \"{word}\" heard while saying it"),
                            }
                        }
                        Heard::Wake => {
                            if let Some(v) = voice.filter(|v| v.is_speaking()) {
                                v.hush();
                            }
                            let _ = events.send(Event::Wake);
                            // Load now; audio queues meanwhile, so nothing is lost.
                            if let Some(s) = stt.as_deref_mut()
                                && let Err(err) = s.get()
                            {
                                warn_once(events, &mut stt_warned, err);
                            }
                        }
                        Heard::Listening => {
                            let _ = events.send(Event::Listening);
                        }
                        Heard::SpeechStarted => {
                            let _ = events.send(Event::SpeechStarted);
                        }
                        Heard::Level(level) => {
                            let _ = events.send(Event::Level { level });
                        }
                        Heard::Nothing { answer } => {
                            let _ = events.send(Event::NothingHeard { answer });
                        }
                        Heard::Utterance { audio, answer, open } => {
                            let _ = events.send(Event::Thinking);
                            let t = Instant::now();
                            match transcribe(stt.as_deref_mut(), &audio) {
                                Ok(text) if !text.trim().is_empty() => {
                                    eprintln!(
                                        "hikari-voice: transcribed {:.1} s of speech in {} ms",
                                        audio.len() as f32 / MIC_RATE as f32,
                                        t.elapsed().as_millis()
                                    );
                                    // After the wake word, the recording may begin with its last sound.
                                    let text =
                                        if !open && !answer { crate::models::strip_wake_tail(&text) } else { text };
                                    let overheard = open && !crate::models::begins_with_wake_word(&text);
                                    let _ = events.send(Event::Heard { text, answer, overheard });
                                }
                                Ok(_) => {
                                    let _ = events.send(Event::NothingHeard { answer });
                                }
                                Err(err) => {
                                    warn_once(events, &mut stt_warned, err);
                                    let _ = events.send(Event::NothingHeard { answer });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn warn_once(events: &Sender<Event>, warned: &mut bool, message: String) {
    eprintln!("hikari-voice: {message}");
    if !*warned {
        let _ = events.send(Event::Warning { message });
        *warned = true;
    }
}
