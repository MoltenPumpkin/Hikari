//! Finding the speech runtime and models on disk.
//!
//! Layout under `~/.local/share/hikari/voice` (written by `install.sh`):
//!
//! ```text
//! runtime/lib/libsherpa-onnx-c-api.so   with libonnxruntime.so beside it
//! kws/<model>/                          wake-word model (encoder, decoder, joiner, tokens.txt)
//! vad/silero_vad.onnx
//! stt/<model>/                          Moonshine or Whisper
//! tts/<voice>/                          Piper voices (*.onnx, *.onnx.json, tokens.txt)
//! ```

use std::path::{Path, PathBuf};

/// The keyword lines for "Hikari" and the stop words, in the wake-word
/// model's BPE tokens.
///
/// The model writes what it hears in English word pieces, and "Hikari" said
/// aloud comes out several ways, so each common hearing is listed, encoded
/// with the model's own `bpe.model`. Spellings that begin everyday words
/// ("he carries") are left out, as they would wake Hikari by mistake.
///
/// The stop words ("stop", "cancel", "be quiet", ...) count only while Hikari
/// is talking and the HUD is shown, to cut it short without saying its name.
/// Each needs a surer match (`#0.25`) than the name does.
pub const KEYWORDS: &str = "\
▁HI K A RI @HIKARI
▁HI ▁K A RI @HIKARI
▁HE ▁K A RI @HIKARI
▁HE K A RI @HIKARI
▁HE E ▁K A RI @HIKARI
▁HI K AR Y @HIKARI
▁HI ▁C AR RY @HIKARI
▁HE ▁C AR RY @HIKARI
▁I K A RI @HIKARI
▁I ▁K A RI @HIKARI
▁ST O P #0.25 @STOP
▁CAN CE L #0.25 @CANCEL
▁QU I ET #0.25 @QUIET
▁S H U T ▁UP #0.25 @SHUT_UP
▁EN O UGH #0.25 @ENOUGH
▁NEVER ▁MIN D #0.25 @NEVER_MIND
▁HU SH #0.25 @HUSH
";

/// The voice `tts_voice = "auto"` picks when it is installed (scripts/get-voice.sh
/// installs it by default): a British man.
pub const DEFAULT_VOICE: &str = "en_GB-alan-medium";

/// The keyword the spotter reports for the wake word; every other keyword in
/// [`KEYWORDS`] is a stop word.
pub const WAKE_KEYWORD: &str = "HIKARI";

/// The words a spotted stop keyword stands for ("NEVER_MIND" is "never mind").
pub fn stop_word(keyword: &str) -> Option<String> {
    (keyword != WAKE_KEYWORD).then(|| keyword.replace('_', " ").to_lowercase())
}

/// What stops Hikari talking, as the recogniser writes it.
const STOP_PHRASES: &[&str] =
    &["stop", "cancel", "quiet", "shut up", "enough", "never mind", "nevermind", "hush", "silence"];

/// The stop word in transcribed `text`, if any, other than one `own` says
/// is in Hikari's own words (and may be its echo).
pub fn stop_said(text: &str, own: impl Fn(&str) -> bool) -> Option<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect::<String>())
        .filter(|w| !w.is_empty())
        .collect();
    let joined = format!(" {} ", words.join(" "));
    STOP_PHRASES.iter().find(|p| joined.contains(&format!(" {p} ")) && !own(p)).map(|p| (*p).to_string())
}

/// Whether transcribed `text` begins with something like "Hikari" ("Hi Kari",
/// "Hey Hikari", "Hekari"), for spotting wake words the spotter missed.
pub fn begins_with_wake_word(text: &str) -> bool {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect::<String>())
        .filter(|w| !w.is_empty())
        .take(4)
        .collect();
    // The name, perhaps split in two, as the first word or after "hey", "hi" or "ok".
    let starts = if words.first().is_some_and(|w| matches!(w.as_str(), "hey" | "hi" | "ok" | "okay")) {
        &[0, 1][..]
    } else {
        &[0][..]
    };
    starts.iter().any(|&i| {
        (i + 1..=(i + 2).min(words.len())).any(|j| {
            let joined = words[i..j].concat();
            joined.len() >= 5 && edit_distance(&joined, "hikari") <= 2
        })
    })
}

/// Drop the tail of "Hikari" from the start of a request heard after it
/// ("ri, mute the sound" → "mute the sound"). The recording starts a little
/// before the word's estimated end, so its last sound is sometimes caught.
pub fn strip_wake_tail(text: &str) -> String {
    const TAILS: &[&str] = &["ri", "re", "ree", "rie", "rhee", "kari", "cari", "curry", "ari", "hikari"];
    let trimmed = text.trim_start();
    let Some((first, rest)) = trimmed.split_once(char::is_whitespace) else { return text.to_string() };
    let word: String = first.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect();
    if TAILS.contains(&word.as_str()) && rest.chars().any(char::is_alphanumeric) {
        let rest = rest.trim_start();
        let mut c = rest.chars();
        // Keep the sentence capitalised, as the recogniser wrote it.
        match (first.chars().next().is_some_and(char::is_uppercase), c.next()) {
            (true, Some(f)) => f.to_uppercase().chain(c).collect(),
            _ => rest.to_string(),
        }
    } else {
        text.to_string()
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let next = (row[j + 1] + 1).min(row[j] + 1).min(prev + usize::from(ca != cb));
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// Speech recognition models, best first, when `stt_model = "auto"`.
pub const STT_PREFERENCE: &[&str] =
    &["moonshine-base-en", "moonshine-tiny-en", "whisper-base.en", "whisper-tiny.en", "whisper-small.en"];

/// Where the voice files live.
#[derive(Debug, Clone)]
pub struct VoiceDir {
    pub root: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KwsFiles {
    pub dir: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SttKind {
    Whisper {
        encoder: PathBuf,
        decoder: PathBuf,
    },
    Moonshine {
        preprocessor: Option<PathBuf>,
        encoder: PathBuf,
        uncached: Option<PathBuf>,
        cached: Option<PathBuf>,
        merged: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct SttFiles {
    pub name: String,
    pub dir: PathBuf,
    pub tokens: PathBuf,
    pub kind: SttKind,
}

impl SttFiles {
    /// Every model file, for keeping them in the page cache.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut v = vec![self.tokens.clone()];
        match &self.kind {
            SttKind::Whisper { encoder, decoder } => v.extend([encoder.clone(), decoder.clone()]),
            SttKind::Moonshine { preprocessor, encoder, uncached, cached, merged } => {
                v.push(encoder.clone());
                v.extend([preprocessor, uncached, cached, merged].into_iter().flatten().cloned());
            }
        }
        v
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TtsFiles {
    pub name: String,
    pub dir: PathBuf,
    pub model: PathBuf,
    pub tokens: PathBuf,
    pub lexicon: Option<PathBuf>,
    /// The espeak-ng voice the model was trained with (Piper voices).
    pub espeak_voice: Option<String>,
    pub noise_scale: f32,
    pub noise_w: f32,
    pub length_scale: f32,
}

impl VoiceDir {
    pub fn new(data_dir: &Path) -> Self {
        Self { root: data_dir.join("voice") }
    }

    /// The runtime library; `HIKARI_SHERPA_LIB` overrides it.
    pub fn runtime(&self) -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("HIKARI_SHERPA_LIB").map(PathBuf::from) {
            return Some(p);
        }
        let p = self.root.join("runtime/lib/libsherpa-onnx-c-api.so");
        p.is_file().then_some(p)
    }

    pub fn vad(&self) -> Option<PathBuf> {
        let p = self.root.join("vad/silero_vad.onnx");
        p.is_file().then_some(p)
    }

    pub fn kws(&self) -> Option<KwsFiles> {
        subdirs(&self.root.join("kws")).into_iter().find_map(|d| kws_in(&d))
    }

    /// The recognition model: `wanted` is `auto` or a folder name.
    pub fn stt(&self, wanted: &str) -> Result<SttFiles, String> {
        let base = self.root.join("stt");
        let dirs = subdirs(&base);
        if !is_auto(wanted) {
            let dir = base.join(wanted);
            return stt_in(&dir).ok_or_else(|| {
                format!("no speech recognition model named {wanted} in {} (found: {})", base.display(), names(&dirs))
            });
        }
        let rank = |d: &Path| {
            let n = file_name(d);
            STT_PREFERENCE.iter().position(|p| n.contains(p)).unwrap_or(STT_PREFERENCE.len())
        };
        let mut sorted = dirs.clone();
        sorted.sort_by_key(|d| (rank(d), file_name(d)));
        sorted
            .iter()
            .find_map(|d| stt_in(d))
            .ok_or_else(|| format!("no speech recognition model in {}; run install.sh", base.display()))
    }

    /// The voice: `wanted` is `auto` or a folder name.
    pub fn tts(&self, wanted: &str) -> Result<TtsFiles, String> {
        let base = self.root.join("tts");
        let dirs = subdirs(&base);
        if !is_auto(wanted) {
            // The folder's name, or part of it ("alan" for en_GB-alan-medium).
            let part = wanted.to_lowercase().replace(['-', ' '], "_");
            let near = dirs.iter().filter(|d| file_name(d).to_lowercase().replace('-', "_").contains(&part));
            return std::iter::once(base.join(wanted))
                .chain(near.cloned())
                .find_map(|d| tts_in(&d))
                .ok_or_else(|| format!("no voice named {wanted} in {} (found: {})", base.display(), names(&dirs)));
        }
        // The default voice when it is installed, else any.
        let preferred = dirs.iter().filter(|d| file_name(d) == DEFAULT_VOICE);
        preferred
            .chain(dirs.iter())
            .find_map(|d| tts_in(d))
            .ok_or_else(|| format!("no voice in {}; run install.sh", base.display()))
    }
}

fn is_auto(s: &str) -> bool {
    s.is_empty() || s.eq_ignore_ascii_case("auto")
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn names(dirs: &[PathBuf]) -> String {
    if dirs.is_empty() { "none".into() } else { dirs.iter().map(|d| file_name(d)).collect::<Vec<_>>().join(", ") }
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// The `.onnx` file with `part` as a whole word of its name (words split at
/// `-` and `.`), preferring int8: `cached_decode` must not match
/// `uncached_decode.int8.onnx`.
fn onnx(dir: &Path, all: &[String], part: &str) -> Option<PathBuf> {
    let matching: Vec<&String> =
        all.iter().filter(|f| f.ends_with(".onnx") && f.split(['-', '.']).any(|w| w == part)).collect();
    matching.iter().find(|f| f.contains("int8")).or(matching.first()).map(|f| dir.join(f))
}

fn kws_in(dir: &Path) -> Option<KwsFiles> {
    let all = files(dir);
    Some(KwsFiles {
        dir: dir.to_path_buf(),
        encoder: onnx(dir, &all, "encoder")?,
        decoder: onnx(dir, &all, "decoder")?,
        joiner: onnx(dir, &all, "joiner")?,
        tokens: Some(dir.join("tokens.txt")).filter(|p| p.is_file())?,
    })
}

fn stt_in(dir: &Path) -> Option<SttFiles> {
    let all = files(dir);
    let tokens = all.iter().find(|f| f.ends_with("tokens.txt")).map(|f| dir.join(f))?;
    let name = file_name(dir);
    let kind = if let Some(merged) = onnx(dir, &all, "merged_decode") {
        SttKind::Moonshine {
            preprocessor: None,
            encoder: onnx(dir, &all, "encode")?,
            uncached: None,
            cached: None,
            merged: Some(merged),
        }
    } else if let Some(pre) = onnx(dir, &all, "preprocess") {
        SttKind::Moonshine {
            preprocessor: Some(pre),
            encoder: onnx(dir, &all, "encode")?,
            uncached: Some(onnx(dir, &all, "uncached_decode")?),
            cached: Some(onnx(dir, &all, "cached_decode")?),
            merged: None,
        }
    } else {
        SttKind::Whisper { encoder: onnx(dir, &all, "encoder")?, decoder: onnx(dir, &all, "decoder")? }
    };
    Some(SttFiles { name, dir: dir.to_path_buf(), tokens, kind })
}

fn tts_in(dir: &Path) -> Option<TtsFiles> {
    let all = files(dir);
    let model = all.iter().find(|f| f.ends_with(".onnx")).map(|f| dir.join(f))?;
    let tokens = Some(dir.join("tokens.txt")).filter(|p| p.is_file())?;
    let lexicon = Some(dir.join("lexicon.txt")).filter(|p| p.is_file());
    let json = std::fs::read_to_string(model.with_extension("onnx.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let num = |path: &[&str], default: f32| {
        let mut v = json.as_ref();
        for p in path {
            v = v.and_then(|x| x.get(p));
        }
        v.and_then(serde_json::Value::as_f64).map_or(default, |x| x as f32)
    };
    let espeak_voice = json
        .as_ref()
        .and_then(|j| j.get("espeak")?.get("voice")?.as_str().map(str::to_string))
        .or_else(|| (lexicon.is_none()).then(|| "en-us".to_string()));
    Some(TtsFiles {
        name: file_name(dir),
        dir: dir.to_path_buf(),
        noise_scale: num(&["inference", "noise_scale"], 0.667),
        noise_w: num(&["inference", "noise_w"], 0.8),
        length_scale: num(&["inference", "length_scale"], 1.0),
        model,
        tokens,
        lexicon,
        espeak_voice,
    })
}

/// Ask the kernel to keep `paths` in the page cache, so a model that was
/// unloaded to save memory loads again from RAM rather than disk.
pub fn keep_cached(paths: &[PathBuf]) {
    use std::os::fd::AsRawFd;
    for p in paths {
        if let Ok(f) = std::fs::File::open(p) {
            // SAFETY: a valid descriptor; fadvise only hints the kernel.
            unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_WILLNEED) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(dir: &Path, names: &[&str]) {
        std::fs::create_dir_all(dir).unwrap();
        for n in names {
            std::fs::write(dir.join(n), "x").unwrap();
        }
    }

    #[test]
    fn wake_word_tails() {
        assert_eq!(strip_wake_tail("Ri, mute the sound."), "Mute the sound.");
        assert_eq!(strip_wake_tail("re music"), "music");
        assert_eq!(strip_wake_tail("Kari. Minimize."), "Minimize.");
        assert_eq!(strip_wake_tail("Mute."), "Mute.");
        assert_eq!(strip_wake_tail("Carry on"), "Carry on");
        assert_eq!(strip_wake_tail("Re."), "Re.");
        assert_eq!(strip_wake_tail("read the time"), "read the time");
    }

    #[test]
    fn wake_word_in_text() {
        for yes in ["Hikari, what time is it?", "Hi Kari what time", "Hey Hikari.", "Hekari, stop", "hikary open files"]
        {
            assert!(begins_with_wake_word(yes), "{yes}");
        }
        for no in ["What time is it?", "Hi there", "Hickory dickory dock", "I carry it", "", "Okay"] {
            assert!(!begins_with_wake_word(no), "{no}");
        }
    }

    #[test]
    fn stop_words_in_what_was_heard() {
        let none = |_: &str| false;
        assert_eq!(stop_said("Stop!", none).as_deref(), Some("stop"));
        assert_eq!(stop_said("the weather today is okay, stop", none).as_deref(), Some("stop"));
        assert_eq!(stop_said("Never mind.", none).as_deref(), Some("never mind"));
        // Words that only sound alike are not stop words.
        assert_eq!(stop_said("and now the forecast", none), None);
        assert_eq!(stop_said("unstoppable enoughness", none), None);
        // Hikari saying it is no proof anyone else did.
        assert_eq!(stop_said("that's enough for today", |w| w == "enough"), None);
    }

    #[test]
    fn finds_models() {
        let t = tempfile::tempdir().unwrap();
        let v = VoiceDir::new(t.path());
        assert!(v.kws().is_none());
        assert!(v.stt("auto").is_err());

        touch(
            &v.root.join("kws/zipformer"),
            &["encoder-a.onnx", "encoder-a.int8.onnx", "decoder-a.onnx", "joiner-a.int8.onnx", "tokens.txt"],
        );
        let k = v.kws().unwrap();
        assert!(k.encoder.ends_with("encoder-a.int8.onnx"));
        assert!(k.decoder.ends_with("decoder-a.onnx"));

        touch(
            &v.root.join("stt/whisper-base.en"),
            &["base.en-encoder.int8.onnx", "base.en-decoder.int8.onnx", "base.en-tokens.txt"],
        );
        touch(
            &v.root.join("stt/moonshine-tiny-en"),
            &[
                "preprocess.onnx",
                "encode.int8.onnx",
                "uncached_decode.int8.onnx",
                "cached_decode.int8.onnx",
                "tokens.txt",
            ],
        );
        let s = v.stt("auto").unwrap();
        assert_eq!(s.name, "moonshine-tiny-en");
        match &s.kind {
            SttKind::Moonshine { cached: Some(c), uncached: Some(u), merged: None, .. } => {
                assert!(c.ends_with("cached_decode.int8.onnx") && !c.ends_with("uncached_decode.int8.onnx"));
                assert!(u.ends_with("uncached_decode.int8.onnx"));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(s.files().len(), 5);
        let w = v.stt("whisper-base.en").unwrap();
        assert!(matches!(w.kind, SttKind::Whisper { .. }));
        assert!(v.stt("nope").unwrap_err().contains("moonshine-tiny-en, whisper-base.en"));

        let voice = v.root.join("tts/en_GB-alba-medium");
        touch(&voice, &["en_GB-alba-medium.onnx", "tokens.txt"]);
        std::fs::write(
            voice.join("en_GB-alba-medium.onnx.json"),
            r#"{"espeak":{"voice":"en-gb-x-rp"},"inference":{"noise_scale":0.5,"length_scale":1.1,"noise_w":0.7}}"#,
        )
        .unwrap();
        let tts = v.tts("auto").unwrap();
        assert_eq!(tts.espeak_voice.as_deref(), Some("en-gb-x-rp"));
        assert_eq!(tts.length_scale, 1.1);
        assert_eq!(tts.noise_scale, 0.5);

        // The default voice wins "auto" when it is there; a voice can be
        // named by part of its folder's name.
        let alan = v.root.join(format!("tts/{DEFAULT_VOICE}"));
        touch(&alan, &[&format!("{DEFAULT_VOICE}.onnx"), "tokens.txt"]);
        touch(&v.root.join("tts/en_US-ryan-medium"), &["en_US-ryan-medium.onnx", "tokens.txt"]);
        assert_eq!(v.tts("auto").unwrap().name, DEFAULT_VOICE);
        assert_eq!(v.tts("ryan").unwrap().name, "en_US-ryan-medium");
        assert_eq!(v.tts("alba").unwrap().name, "en_GB-alba-medium");
        assert!(v.tts("bob").is_err());
    }
}
