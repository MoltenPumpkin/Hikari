//! The speech models, run by sherpa-onnx.
//!
//! `libsherpa-onnx-c-api.so` (and the ONNX Runtime beside it) is installed
//! into `~/.local/share/hikari/voice/runtime` by `install.sh` and opened at
//! run time, so building Hikari needs no C++ toolchain or model files.

#[allow(unsafe_op_in_unsafe_fn, clippy::all)]
mod sys;

use crate::engine::{Detection, Recognizer, SpeechDetector, Synth, WakeWord};
use crate::espeak::Espeak;
use crate::models::{KwsFiles, SttFiles, SttKind, TtsFiles};
use std::ffi::{CStr, CString, c_char};
use std::path::Path;
use std::sync::Arc;
use sys::*;

/// The loaded runtime.
pub struct Sherpa {
    lib: SherpaOnnx,
}

macro_rules! require {
    ($lib:expr, $($name:ident),+ $(,)?) => {
        $( if let Err(e) = &$lib.$name {
            return Err(format!("{} lacks {}: {e}", stringify!($lib), stringify!($name)));
        } )+
    };
}

impl Sherpa {
    /// Open `libsherpa-onnx-c-api.so` at `path`.
    pub fn load(path: &Path) -> Result<Arc<Self>, String> {
        // SAFETY: loading the speech runtime; its initialisers only set up ONNX Runtime.
        let lib = unsafe { SherpaOnnx::new(path) }.map_err(|e| format!("{}: {e}", path.display()))?;
        require!(
            lib,
            SherpaOnnxGetVersionStr,
            SherpaOnnxCreateKeywordSpotter,
            SherpaOnnxDestroyKeywordSpotter,
            SherpaOnnxCreateKeywordStream,
            SherpaOnnxIsKeywordStreamReady,
            SherpaOnnxDecodeKeywordStream,
            SherpaOnnxResetKeywordStream,
            SherpaOnnxGetKeywordResult,
            SherpaOnnxDestroyKeywordResult,
            SherpaOnnxOnlineStreamAcceptWaveform,
            SherpaOnnxDestroyOnlineStream,
            SherpaOnnxCreateVoiceActivityDetector,
            SherpaOnnxDestroyVoiceActivityDetector,
            SherpaOnnxVoiceActivityDetectorAcceptWaveform,
            SherpaOnnxVoiceActivityDetectorEmpty,
            SherpaOnnxVoiceActivityDetectorDetected,
            SherpaOnnxVoiceActivityDetectorFront,
            SherpaOnnxVoiceActivityDetectorPop,
            SherpaOnnxVoiceActivityDetectorReset,
            SherpaOnnxDestroySpeechSegment,
            SherpaOnnxCreateOfflineRecognizer,
            SherpaOnnxDestroyOfflineRecognizer,
            SherpaOnnxCreateOfflineStream,
            SherpaOnnxDestroyOfflineStream,
            SherpaOnnxAcceptWaveformOffline,
            SherpaOnnxDecodeOfflineStream,
            SherpaOnnxGetOfflineStreamResult,
            SherpaOnnxDestroyOfflineRecognizerResult,
            SherpaOnnxCreateOfflineTts,
            SherpaOnnxDestroyOfflineTts,
            SherpaOnnxOfflineTtsSampleRate,
            SherpaOnnxOfflineTtsGenerateWithConfig,
            SherpaOnnxDestroyOfflineTtsGeneratedAudio,
        );
        Ok(Arc::new(Self { lib }))
    }

    pub fn version(&self) -> String {
        // SAFETY: returns a static NUL-terminated string.
        unsafe { cstr(self.lib.SherpaOnnxGetVersionStr()) }
    }
}

/// Copy a C string, treating null as empty.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated string.
unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

/// Owns the C strings a config points into, for the length of one call.
#[derive(Default)]
struct Strings(Vec<CString>);

impl Strings {
    fn add(&mut self, s: impl AsRef<str>) -> *const c_char {
        let c = CString::new(s.as_ref().replace('\0', "")).unwrap_or_default();
        let p = c.as_ptr();
        self.0.push(c);
        p
    }

    fn path(&mut self, p: &Path) -> *const c_char {
        self.add(p.to_string_lossy())
    }
}

fn threads(n: u32) -> i32 {
    n.clamp(1, 8) as i32
}

// ---------------------------------------------------------------------------
// Wake word

/// The keyword spotter listening for "Hikari".
pub struct Kws {
    sherpa: Arc<Sherpa>,
    spotter: *const SherpaOnnxKeywordSpotter,
    stream: *const SherpaOnnxOnlineStream,
    /// Samples fed since the stream was created.
    fed: usize,
}

// SAFETY: the handles are only used from the thread that owns this value.
unsafe impl Send for Kws {}

impl Kws {
    /// `keywords` is keywords.txt text; `sensitivity` runs from 0 (strict) to 1 (eager).
    pub fn new(
        sherpa: Arc<Sherpa>,
        files: &KwsFiles,
        keywords: &str,
        sensitivity: f32,
        threads_: u32,
    ) -> Result<Self, String> {
        let mut s = Strings::default();
        // SAFETY: an all-zero config is valid: null strings and zero numbers mean "default".
        let mut c: SherpaOnnxKeywordSpotterConfig = unsafe { std::mem::zeroed() };
        c.feat_config.sample_rate = 16_000;
        c.feat_config.feature_dim = 80;
        c.model_config.transducer.encoder = s.path(&files.encoder);
        c.model_config.transducer.decoder = s.path(&files.decoder);
        c.model_config.transducer.joiner = s.path(&files.joiner);
        c.model_config.tokens = s.path(&files.tokens);
        // One thread: the model is tiny and runs every 32 ms, and a second
        // thread would spin between calls, costing far more than it saves.
        let _ = threads_;
        c.model_config.num_threads = 1;
        c.model_config.provider = s.add("cpu");
        c.max_active_paths = 4;
        c.num_trailing_blanks = 1;
        // Eager settings lower the threshold and raise the keyword bonus.
        let sensitivity = sensitivity.clamp(0.0, 1.0);
        // At the default 0.5: threshold 0.20, bonus 2.5 (sherpa's own defaults
        // are 0.25 and 1.0, which missed most real "Hikari"s).
        c.keywords_threshold = 0.35 - 0.30 * sensitivity;
        c.keywords_score = 1.5 + 2.0 * sensitivity;
        c.keywords_buf = s.add(keywords);
        c.keywords_buf_size = keywords.len() as i32;
        // SAFETY: the config and its strings are valid for the call.
        let spotter = unsafe { sherpa.lib.SherpaOnnxCreateKeywordSpotter(&c) };
        if spotter.is_null() {
            return Err("the wake-word model would not load (see the log)".into());
        }
        // SAFETY: spotter is valid.
        let stream = unsafe { sherpa.lib.SherpaOnnxCreateKeywordStream(spotter) };
        if stream.is_null() {
            // SAFETY: spotter is valid and destroyed once.
            unsafe { sherpa.lib.SherpaOnnxDestroyKeywordSpotter(spotter) };
            return Err("the wake-word stream could not be created".into());
        }
        Ok(Self { sherpa, spotter, stream, fed: 0 })
    }
}

impl WakeWord for Kws {
    fn accept(&mut self, samples: &[f32]) -> Option<Detection> {
        let lib = &self.sherpa.lib;
        // SAFETY: stream and spotter are valid; samples outlive the call.
        unsafe {
            lib.SherpaOnnxOnlineStreamAcceptWaveform(self.stream, 16_000, samples.as_ptr(), samples.len() as i32);
        };
        self.fed += samples.len();
        let mut found = None;
        // SAFETY: as above.
        while unsafe { lib.SherpaOnnxIsKeywordStreamReady(self.spotter, self.stream) } != 0 {
            unsafe { lib.SherpaOnnxDecodeKeywordStream(self.spotter, self.stream) };
            let r = unsafe { lib.SherpaOnnxGetKeywordResult(self.spotter, self.stream) };
            if r.is_null() {
                continue;
            }
            // SAFETY: r is a valid result until destroyed below.
            let res = unsafe { &*r };
            let keyword = unsafe { cstr(res.keyword) };
            if !keyword.is_empty() {
                // Seconds from the stream start to the start of the last token.
                let last = (res.count > 0 && !res.timestamps.is_null())
                    .then(|| res.start_time + unsafe { *res.timestamps.add(res.count as usize - 1) });
                let after = last.map(|t| {
                    // The last token ("RI") takes about 0.15 s.
                    let end = ((t + 0.15) * 16_000.0) as usize;
                    self.fed.saturating_sub(end)
                });
                found = Some(Detection { keyword, samples_after: after });
                unsafe { lib.SherpaOnnxResetKeywordStream(self.spotter, self.stream) };
            }
            unsafe { lib.SherpaOnnxDestroyKeywordResult(r) };
        }
        found
    }
}

impl Drop for Kws {
    fn drop(&mut self) {
        // SAFETY: both handles are valid and destroyed once.
        unsafe {
            self.sherpa.lib.SherpaOnnxDestroyOnlineStream(self.stream);
            self.sherpa.lib.SherpaOnnxDestroyKeywordSpotter(self.spotter);
        }
    }
}

// ---------------------------------------------------------------------------
// Voice activity

/// Silero VAD: is someone speaking?
pub struct Vad {
    sherpa: Arc<Sherpa>,
    vad: *const SherpaOnnxVoiceActivityDetector,
}

// SAFETY: used only from the owning thread.
unsafe impl Send for Vad {}

impl Vad {
    /// `end_silence_ms` is the pause that ends speech.
    pub fn new(sherpa: Arc<Sherpa>, model: &Path, end_silence_ms: u32) -> Result<Self, String> {
        let mut s = Strings::default();
        // SAFETY: zeroed is a valid default config.
        let mut c: SherpaOnnxVadModelConfig = unsafe { std::mem::zeroed() };
        c.silero_vad.model = s.path(model);
        c.silero_vad.threshold = 0.5;
        c.silero_vad.min_silence_duration = end_silence_ms as f32 / 1000.0;
        c.silero_vad.min_speech_duration = 0.2;
        c.silero_vad.window_size = 512;
        c.silero_vad.max_speech_duration = 30.0;
        c.sample_rate = 16_000;
        c.num_threads = 1;
        c.provider = s.add("cpu");
        // SAFETY: config valid for the call.
        let vad = unsafe { sherpa.lib.SherpaOnnxCreateVoiceActivityDetector(&c, 60.0) };
        if vad.is_null() {
            return Err("the voice activity model would not load".into());
        }
        Ok(Self { sherpa, vad })
    }
}

impl SpeechDetector for Vad {
    fn accept(&mut self, samples: &[f32]) -> bool {
        let lib = &self.sherpa.lib;
        // SAFETY: vad is valid; samples outlive the call.
        unsafe {
            lib.SherpaOnnxVoiceActivityDetectorAcceptWaveform(self.vad, samples.as_ptr(), samples.len() as i32);
            // Finished segments are not needed; free them as they appear.
            while lib.SherpaOnnxVoiceActivityDetectorEmpty(self.vad) == 0 {
                let seg = lib.SherpaOnnxVoiceActivityDetectorFront(self.vad);
                if !seg.is_null() {
                    lib.SherpaOnnxDestroySpeechSegment(seg);
                }
                lib.SherpaOnnxVoiceActivityDetectorPop(self.vad);
            }
            lib.SherpaOnnxVoiceActivityDetectorDetected(self.vad) != 0
        }
    }

    fn reset(&mut self) {
        // SAFETY: vad is valid.
        unsafe { self.sherpa.lib.SherpaOnnxVoiceActivityDetectorReset(self.vad) };
    }
}

impl Drop for Vad {
    fn drop(&mut self) {
        // SAFETY: destroyed once.
        unsafe { self.sherpa.lib.SherpaOnnxDestroyVoiceActivityDetector(self.vad) };
    }
}

// ---------------------------------------------------------------------------
// Speech recognition

/// Whisper or Moonshine.
pub struct Stt {
    sherpa: Arc<Sherpa>,
    rec: *const SherpaOnnxOfflineRecognizer,
}

// SAFETY: used only from the owning thread.
unsafe impl Send for Stt {}

impl Stt {
    pub fn new(sherpa: Arc<Sherpa>, files: &SttFiles, threads_: u32) -> Result<Self, String> {
        let mut s = Strings::default();
        // SAFETY: zeroed is a valid default config.
        let mut c: SherpaOnnxOfflineRecognizerConfig = unsafe { std::mem::zeroed() };
        c.feat_config.sample_rate = 16_000;
        c.feat_config.feature_dim = 80;
        let m = &mut c.model_config;
        m.tokens = s.path(&files.tokens);
        m.num_threads = threads(threads_);
        m.provider = s.add("cpu");
        match &files.kind {
            SttKind::Whisper { encoder, decoder } => {
                m.whisper.encoder = s.path(encoder);
                m.whisper.decoder = s.path(decoder);
                m.whisper.language = s.add("en");
                m.whisper.task = s.add("transcribe");
                m.whisper.tail_paddings = -1;
            }
            SttKind::Moonshine { preprocessor, encoder, uncached, cached, merged } => {
                if let Some(p) = preprocessor {
                    m.moonshine.preprocessor = s.path(p);
                }
                m.moonshine.encoder = s.path(encoder);
                if let Some(p) = uncached {
                    m.moonshine.uncached_decoder = s.path(p);
                }
                if let Some(p) = cached {
                    m.moonshine.cached_decoder = s.path(p);
                }
                if let Some(p) = merged {
                    m.moonshine.merged_decoder = s.path(p);
                }
            }
        }
        c.decoding_method = s.add("greedy_search");
        // SAFETY: config valid for the call.
        let rec = unsafe { sherpa.lib.SherpaOnnxCreateOfflineRecognizer(&c) };
        if rec.is_null() {
            return Err(format!("the speech recognition model in {} would not load", files.dir.display()));
        }
        Ok(Self { sherpa, rec })
    }
}

impl Recognizer for Stt {
    fn transcribe(&mut self, samples: &[f32]) -> Result<String, String> {
        let lib = &self.sherpa.lib;
        // SAFETY: rec is valid; the stream and result are destroyed below.
        unsafe {
            let stream = lib.SherpaOnnxCreateOfflineStream(self.rec);
            if stream.is_null() {
                return Err("could not start recognition".into());
            }
            let samples = crate::engine::prepare(samples);
            lib.SherpaOnnxAcceptWaveformOffline(stream, 16_000, samples.as_ptr(), samples.len() as i32);
            lib.SherpaOnnxDecodeOfflineStream(self.rec, stream);
            let r = lib.SherpaOnnxGetOfflineStreamResult(stream);
            let text = if r.is_null() { String::new() } else { cstr((*r).text) };
            if !r.is_null() {
                lib.SherpaOnnxDestroyOfflineRecognizerResult(r);
            }
            lib.SherpaOnnxDestroyOfflineStream(stream);
            Ok(text.trim().to_string())
        }
    }
}

impl Drop for Stt {
    fn drop(&mut self) {
        // SAFETY: destroyed once.
        unsafe { self.sherpa.lib.SherpaOnnxDestroyOfflineRecognizer(self.rec) };
    }
}

// ---------------------------------------------------------------------------
// Speech

/// A Piper (VITS) voice.
pub struct Tts {
    sherpa: Arc<Sherpa>,
    tts: *const SherpaOnnxOfflineTts,
    rate: u32,
    /// Turns text into phonemes for voices trained on espeak-ng phonemes.
    espeak: Option<Espeak>,
}

// SAFETY: used only from the owning thread.
unsafe impl Send for Tts {}

impl Tts {
    pub fn new(sherpa: Arc<Sherpa>, files: &TtsFiles, threads_: u32) -> Result<Self, String> {
        let espeak = match &files.espeak_voice {
            Some(voice) => Some(Espeak::open(&files.dir, voice)?),
            None => None,
        };
        let mut s = Strings::default();
        // SAFETY: zeroed is a valid default config.
        let mut c: SherpaOnnxOfflineTtsConfig = unsafe { std::mem::zeroed() };
        let v = &mut c.model.vits;
        v.model = s.path(&files.model);
        v.tokens = s.path(&files.tokens);
        if let Some(l) = &files.lexicon {
            v.lexicon = s.path(l);
        }
        v.noise_scale = files.noise_scale;
        v.noise_scale_w = files.noise_w;
        v.length_scale = files.length_scale;
        c.model.num_threads = threads(threads_);
        c.model.provider = s.add("cpu");
        c.max_num_sentences = 1;
        c.silence_scale = 0.2;
        // SAFETY: config valid for the call.
        let tts = unsafe { sherpa.lib.SherpaOnnxCreateOfflineTts(&c) };
        if tts.is_null() {
            return Err(format!("the voice in {} would not load", files.dir.display()));
        }
        // SAFETY: tts is valid.
        let rate = unsafe { sherpa.lib.SherpaOnnxOfflineTtsSampleRate(tts) }.max(8000) as u32;
        Ok(Self { sherpa, tts, rate, espeak })
    }
}

impl Synth for Tts {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn synth(&mut self, text: &str, speed: f32) -> Result<Vec<f32>, String> {
        let mut s = Strings::default();
        let text_c = s.add(text);
        // SAFETY: zeroed is a valid default generation config.
        let mut g: SherpaOnnxGenerationConfig = unsafe { std::mem::zeroed() };
        g.speed = speed.clamp(0.5, 2.0);
        g.silence_scale = 0.2;
        let (flat, lens): (Vec<i32>, Vec<i32>);
        if let Some(e) = &mut self.espeak {
            let sentences = e.phonemize(text)?;
            if sentences.is_empty() {
                return Ok(Vec::new());
            }
            lens = sentences.iter().map(|p| p.len() as i32).collect();
            flat = sentences.into_iter().flatten().collect();
            g.phoneme_codepoints = flat.as_ptr();
            g.phoneme_codepoints_lens = lens.as_ptr();
            g.phoneme_codepoints_num_sentences = lens.len() as i32;
        }
        let lib = &self.sherpa.lib;
        // SAFETY: tts, text and the phoneme arrays are valid for the call.
        unsafe {
            let a = lib.SherpaOnnxOfflineTtsGenerateWithConfig(self.tts, text_c, &g, None, std::ptr::null_mut());
            if a.is_null() {
                return Err("speech synthesis failed".into());
            }
            let audio = &*a;
            let out = if audio.samples.is_null() || audio.n <= 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(audio.samples, audio.n as usize).to_vec()
            };
            lib.SherpaOnnxDestroyOfflineTtsGeneratedAudio(a);
            Ok(out)
        }
    }
}

impl Drop for Tts {
    fn drop(&mut self) {
        // SAFETY: destroyed once.
        unsafe { self.sherpa.lib.SherpaOnnxDestroyOfflineTts(self.tts) };
    }
}
