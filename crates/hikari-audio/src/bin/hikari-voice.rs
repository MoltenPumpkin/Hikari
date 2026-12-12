//! `hikari-voice`: Hikari's speech worker.
//!
//! The daemon starts it with no arguments and talks to it over stdin and
//! stdout. The other modes are for trying the voice by hand:
//!
//! ```text
//! hikari-voice --check                 load every model and time it
//! hikari-voice --transcribe FILE.wav   print what the recogniser hears
//! hikari-voice --speak "TEXT" [--out FILE.wav]
//! ```

use hikari_audio::device::{Backend, MIC_RATE};
use hikari_audio::engine::Detection;
use hikari_audio::engine::{SpeechDetector, WakeWord};
use hikari_audio::models::{KEYWORDS, VoiceDir};
use hikari_audio::sherpa::{Kws, Vad};
use hikari_audio::sound::{read_wav, resample, write_wav};
use hikari_audio::worker::{self, default_threads};
use hikari_core::config::{Config, VoiceConfig};
use hikari_core::paths::Paths;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    let paths = Paths::from_process_env();
    let loaded = Config::load(&paths.config_file());
    for w in &loaded.warnings {
        eprintln!("hikari-voice: {w}");
    }
    let cfg = loaded.config.voice;
    let dir = VoiceDir::new(&paths.data);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    match args.first().map(String::as_str) {
        None => {
            worker::run(cfg, dir);
            ExitCode::SUCCESS
        }
        Some("--check") => check(&cfg, &dir),
        Some("--transcribe") => match arg("--transcribe") {
            Some(file) => transcribe(&cfg, &dir, Path::new(&file)),
            None => usage(),
        },
        Some("--speak") => match arg("--speak") {
            Some(text) => speak(&cfg, &dir, &text, arg("--out").as_deref().map(Path::new)),
            None => usage(),
        },
        Some("--help" | "-h") => {
            print!("{}", HELP);
            ExitCode::SUCCESS
        }
        Some(_) => usage(),
    }
}

const HELP: &str = "\
hikari-voice: Hikari's speech worker (started by hikarid)

  hikari-voice --check                  load every model and report timings
  hikari-voice --transcribe FILE.wav    print what the recogniser hears
  hikari-voice --speak TEXT [--out FILE.wav]
                                        say TEXT, or write it to a file
";

fn usage() -> ExitCode {
    eprint!("{HELP}");
    ExitCode::from(2)
}

fn check(cfg: &VoiceConfig, dir: &VoiceDir) -> ExitCode {
    println!("Voice files: {}", dir.root.display());
    println!("Threads: {}", default_threads(cfg));
    let t = Instant::now();
    let mut loaded = worker::load(cfg, dir);
    match &loaded.sherpa {
        Some(s) => println!("Runtime: sherpa-onnx {} (loaded in {} ms)", s.version(), t.elapsed().as_millis()),
        None => println!("Runtime: missing"),
    }
    println!("Wake word: {}", if loaded.wake.is_some() { "ready" } else { "missing" });
    println!("Voice activity: {}", if loaded.vad.is_some() { "ready" } else { "missing" });
    let mut ok = loaded.problems.is_empty();
    if let Some((name, lazy)) = loaded.stt.as_mut() {
        let t = Instant::now();
        match lazy.get() {
            Ok(rec) => {
                let load_ms = t.elapsed().as_millis();
                let t = Instant::now();
                let _ = rec.transcribe(&vec![0.0; MIC_RATE as usize * 2]);
                println!(
                    "Speech recognition: {name} (loaded in {load_ms} ms; 2 s of audio in {} ms)",
                    t.elapsed().as_millis()
                );
            }
            Err(e) => {
                println!("Speech recognition: {name} failed: {e}");
                ok = false;
            }
        }
    }
    if let Some((name, lazy)) = loaded.tts.as_mut() {
        let t = Instant::now();
        match lazy.get() {
            Ok(tts) => {
                let load_ms = t.elapsed().as_millis();
                let t = Instant::now();
                match tts.synth("Hello, I'm Hikari. Your timer is set for five minutes.", cfg.speech_rate) {
                    Ok(a) => println!(
                        "Voice: {name} (loaded in {load_ms} ms; {:.1} s of speech made in {} ms)",
                        a.len() as f32 / tts.rate() as f32,
                        t.elapsed().as_millis()
                    ),
                    Err(e) => {
                        println!("Voice: {name} loaded but failed: {e}");
                        ok = false;
                    }
                }
            }
            Err(e) => {
                println!("Voice: {name} failed: {e}");
                ok = false;
            }
        }
    }
    match Backend::open() {
        Ok(b) => match b.capture(&cfg.microphone) {
            Ok(mut mic) => {
                let mut buf = vec![0.0; MIC_RATE as usize / 2];
                match mic.read(&mut buf) {
                    Ok(()) => println!(
                        "Microphone: {} {} (level {:.2})",
                        b.name(),
                        cfg.microphone,
                        hikari_audio::engine::level(&buf)
                    ),
                    Err(e) => {
                        println!("Microphone: {e}");
                        ok = false;
                    }
                }
            }
            Err(e) => {
                println!("Microphone: {e}");
                ok = false;
            }
        },
        Err(e) => {
            println!("Sound: {e}");
            ok = false;
        }
    }
    for p in &loaded.problems {
        println!("Problem: {p}");
    }
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn transcribe(cfg: &VoiceConfig, dir: &VoiceDir, file: &Path) -> ExitCode {
    let (samples, rate) = match read_wav(file) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let audio = resample(&samples, rate, MIC_RATE);
    let mut loaded = worker::load(cfg, dir);
    // Show where the wake word and speech fall, as the worker would see them.
    if let Some(sherpa) = &loaded.sherpa {
        if let Some(files) = dir.kws()
            && let Ok(mut kws) = Kws::new(sherpa.clone(), &files, KEYWORDS, cfg.wake_sensitivity, 1)
        {
            for (i, chunk) in audio.chunks(512).enumerate() {
                if let Some(Detection { keyword, samples_after }) = kws.accept(chunk) {
                    println!(
                        "wake word {keyword} at {:.2} s ({samples_after:?} samples after)",
                        (i + 1) as f32 * 512.0 / 16000.0
                    );
                }
            }
        }
        if let Some(model) = dir.vad()
            && let Ok(mut vad) = Vad::new(sherpa.clone(), &model, cfg.end_silence_ms)
        {
            let mut was = false;
            for (i, chunk) in audio.chunks(512).enumerate() {
                let now = vad.accept(chunk);
                if now != was {
                    println!("speech {} at {:.2} s", if now { "starts" } else { "ends" }, i as f32 * 512.0 / 16000.0);
                    was = now;
                }
            }
        }
    }
    let Some((name, lazy)) = loaded.stt.as_mut() else {
        eprintln!("{}", loaded.problems.join("\n"));
        return ExitCode::FAILURE;
    };
    let t = Instant::now();
    let rec = match lazy.get() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let load_ms = t.elapsed().as_millis();
    let t = Instant::now();
    match rec.transcribe(&audio) {
        Ok(text) => {
            println!("{text}");
            eprintln!("({name}: loaded in {load_ms} ms, transcribed in {} ms)", t.elapsed().as_millis());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn speak(cfg: &VoiceConfig, dir: &VoiceDir, text: &str, out: Option<&Path>) -> ExitCode {
    let mut loaded = worker::load(cfg, dir);
    let Some((_, lazy)) = loaded.tts.as_mut() else {
        eprintln!("{}", loaded.problems.join("\n"));
        return ExitCode::FAILURE;
    };
    let t = Instant::now();
    let result = lazy.get().and_then(|tts| tts.synth(text, cfg.speech_rate).map(|a| (a, tts.rate())));
    let (audio, rate) = match result {
        Ok(x) => x,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("made {:.1} s of speech in {} ms", audio.len() as f32 / rate as f32, t.elapsed().as_millis());
    if let Some(path) = out {
        return match write_wav(path, &audio, rate) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let played = Backend::open().and_then(|b| {
        let mut s = b.output(&cfg.speaker).open(rate)?;
        s.write(&audio)?;
        s.drain()
    });
    match played {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
