//! Text to phonemes with espeak-ng, the way Piper voices were trained.
//!
//! sherpa-onnx 2 no longer bundles espeak-ng, so Hikari opens the system's
//! `libespeak-ng.so.1` at run time and hands sherpa-onnx the phonemes. The
//! voice's own `espeak-ng-data` is used when it suits the library, and the
//! system's data otherwise.

use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

const AUDIO_OUTPUT_SYNCHRONOUS: c_int = 2;
/// Return errors instead of exiting the process.
const ESPEAK_INITIALIZE_DONT_EXIT: c_int = 0x8000;
const ESPEAK_CHARS_UTF8: c_int = 1;
const ESPEAK_PHONEMES_IPA: c_int = 0x02;

type Initialize = unsafe extern "C" fn(c_int, c_int, *const c_char, c_int) -> c_int;
type SetVoiceByName = unsafe extern "C" fn(*const c_char) -> c_int;
type TextToPhonemes = unsafe extern "C" fn(*mut *const c_void, c_int, c_int) -> *const c_char;
type Terminate = unsafe extern "C" fn() -> c_int;

/// An initialised espeak-ng.
pub struct Espeak {
    _lib: Library,
    to_phonemes: TextToPhonemes,
    terminate: Terminate,
}

impl Espeak {
    /// Load espeak-ng with data from `voice_dir/espeak-ng-data` (or the system's)
    /// and select `voice`, such as `en-gb-x-rp`.
    pub fn open(voice_dir: &Path, voice: &str) -> Result<Self, String> {
        // SAFETY: loading a system library.
        let lib = unsafe { Library::new("libespeak-ng.so.1") }
            .map_err(|_| "espeak-ng is not installed (it turns text into speech sounds)".to_string())?;
        // SAFETY: the symbol types match espeak-ng's speak_lib.h.
        let (init, set_voice, to_phonemes, terminate) = unsafe {
            let init: Initialize = *lib.get(b"espeak_Initialize\0").map_err(|e| e.to_string())?;
            let set_voice: SetVoiceByName = *lib.get(b"espeak_SetVoiceByName\0").map_err(|e| e.to_string())?;
            let to_phonemes: TextToPhonemes = *lib.get(b"espeak_TextToPhonemes\0").map_err(|e| e.to_string())?;
            let terminate: Terminate = *lib.get(b"espeak_Terminate\0").map_err(|e| e.to_string())?;
            (init, set_voice, to_phonemes, terminate)
        };
        let voice_c = CString::new(voice).map_err(|_| "bad espeak voice name".to_string())?;
        let own =
            voice_dir.join("espeak-ng-data").is_dir().then(|| CString::new(voice_dir.to_string_lossy().as_bytes()));
        let mut tried = Vec::new();
        for data in [own.and_then(Result::ok), None] {
            let path = data.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
            // SAFETY: path is null or NUL-terminated; synchronous mode starts no threads of ours.
            let rate = unsafe { init(AUDIO_OUTPUT_SYNCHRONOUS, 0, path, ESPEAK_INITIALIZE_DONT_EXIT) };
            // SAFETY: voice_c is NUL-terminated.
            if rate > 0 && unsafe { set_voice(voice_c.as_ptr()) } == 0 {
                return Ok(Self { _lib: lib, to_phonemes, terminate });
            }
            tried.push(if data.is_some() { "the voice's data" } else { "the system data" });
            // SAFETY: safe to call after a failed or successful initialise.
            unsafe { terminate() };
        }
        Err(format!("espeak-ng could not load voice {voice} (tried {})", tried.join(" and ")))
    }

    /// Phonemes for each sentence of `text`, as Unicode code points.
    pub fn phonemize(&mut self, text: &str) -> Result<Vec<Vec<i32>>, String> {
        let mut sentences = Vec::new();
        for sentence in split_sentences(text) {
            let mut out = String::new();
            for (clause, punct) in split_clauses(&sentence) {
                let phonemes = self.clause(&clause)?;
                if phonemes.is_empty() {
                    continue;
                }
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push_str(&phonemes);
                if let Some(p) = punct {
                    out.push(p);
                }
            }
            let out = out.trim().nfd().collect::<String>();
            if !out.is_empty() {
                sentences.push(out.chars().map(|c| c as i32).collect());
            }
        }
        Ok(sentences)
    }

    fn clause(&mut self, clause: &str) -> Result<String, String> {
        let text = CString::new(clause.replace('\0', "")).map_err(|e| e.to_string())?;
        let mut ptr: *const c_void = text.as_ptr().cast();
        let mut parts = Vec::new();
        // espeak-ng moves `ptr` past each piece it converts and nulls it at the end.
        for _ in 0..64 {
            if ptr.is_null() {
                break;
            }
            // SAFETY: ptr points into `text`, which outlives the loop; the result
            // is a static buffer copied before the next call.
            let p = unsafe { (self.to_phonemes)(&mut ptr, ESPEAK_CHARS_UTF8, ESPEAK_PHONEMES_IPA) };
            if p.is_null() {
                break;
            }
            // SAFETY: non-null and NUL-terminated.
            let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().trim().to_string();
            if !s.is_empty() {
                parts.push(s);
            }
        }
        Ok(parts.join(" "))
    }
}

impl Drop for Espeak {
    fn drop(&mut self) {
        // SAFETY: initialised in `open`.
        unsafe { (self.terminate)() };
    }
}

/// Split text into sentences, keeping their end punctuation.
pub fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        cur.push(c);
        let ends = matches!(c, '.' | '!' | '?' | '\n')
            && chars.get(i + 1).is_none_or(|n| n.is_whitespace())
            // "3.5" and "a.m." are not sentence ends.
            && !(c == '.' && i > 0 && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()))
            && !(c == '.' && i >= 2 && chars[i - 2] == '.');
        if ends {
            let s = cur.trim().to_string();
            if !s.is_empty() {
                out.push(s);
            }
            cur.clear();
        }
    }
    let s = cur.trim().to_string();
    if !s.is_empty() {
        out.push(s);
    }
    out
}

/// Split a sentence at punctuation, returning each clause with the mark that ends it.
pub fn split_clauses(sentence: &str) -> Vec<(String, Option<char>)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = sentence.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let next_space = chars.get(i + 1).is_none_or(|n| n.is_whitespace());
        let mark = match c {
            '.' | '!' | '?' | ';' | ':' if next_space => Some(c),
            ',' if next_space => Some(','),
            _ => None,
        };
        match mark {
            Some(m) => {
                let text = cur.trim().to_string();
                if !text.is_empty() {
                    out.push((text, Some(m)));
                }
                cur.clear();
            }
            None => cur.push(c),
        }
    }
    let text = cur.trim().to_string();
    if !text.is_empty() {
        out.push((text, None));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences() {
        assert_eq!(
            split_sentences("It's 3:45 PM. The timer is set for 2.5 minutes! Ready?"),
            vec!["It's 3:45 PM.", "The timer is set for 2.5 minutes!", "Ready?"]
        );
        assert_eq!(split_sentences("Alarm at 7 a.m. tomorrow."), vec!["Alarm at 7 a.m. tomorrow."]);
        assert!(split_sentences("  ").is_empty());
    }

    #[test]
    fn clauses() {
        assert_eq!(
            split_clauses("Okay, five minutes; starting now."),
            vec![
                ("Okay".to_string(), Some(',')),
                ("five minutes".to_string(), Some(';')),
                ("starting now".to_string(), Some('.'))
            ]
        );
        assert_eq!(split_clauses("1,000 steps"), vec![("1,000 steps".to_string(), None)]);
    }

    /// Runs only where espeak-ng is installed.
    #[test]
    fn phonemizes_when_espeak_is_present() {
        let dir = tempfile::tempdir().unwrap();
        let Ok(mut e) = Espeak::open(dir.path(), "en-gb-x-rp") else { return };
        let s = e.phonemize("Hello there. How are you?").unwrap();
        assert_eq!(s.len(), 2);
        let first: String = s[0].iter().map(|&c| char::from_u32(c as u32).unwrap()).collect();
        assert!(first.ends_with('.'), "{first}");
        assert!(first.contains('ə') || first.contains('l'), "{first}");
    }
}
