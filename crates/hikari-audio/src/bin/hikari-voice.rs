//! `hikari-voice`: Hikari's speech worker.
//!
//! The daemon starts it with no arguments and talks to it over stdin and
//! stdout. The other modes are for trying the voice by hand:
//!
//! ```text
//! hikari-voice --check                 load every model and time it
//! hikari-voice --mic [SECONDS]         live microphone test: level, wake word, text
//! hikari-voice --transcribe FILE.wav   print what the recogniser hears
//! hikari-voice --speak "TEXT" [--out FILE.wav]
//! ```

use hikari_audio::device::{Backend, MIC_RATE};
use hikari_audio::engine::Detection;
use hikari_audio::engine::{EarSettings, Ears, Heard, SpeechDetector, WakeWord};
use hikari_audio::models::{KEYWORDS, VoiceDir, begins_with_wake_word};
use hikari_audio::sherpa::{Kws, Vad};
use hikari_audio::sound::{read_wav, resample, write_wav};
use hikari_audio::worker::{self, default_threads};
use hikari_core::config::{Config, VoiceConfig};
use hikari_core::paths::Paths;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

fn main() -> ExitCode {
    let paths = Paths::from_process_env();
    let loaded = Config::load(&paths.config_file());
    for w in &loaded.warnings {
        eprintln!("hikari-voice: {w}");
    }
    let mut cfg = loaded.config.voice;
    // The daemon points the worker at another microphone, such as the
    // echo-cancelled one, without changing the settings file.
    if let Ok(mic) = std::env::var("HIKARI_MICROPHONE")
        && !mic.trim().is_empty()
    {
        cfg.microphone = mic;
    }
    let dir = VoiceDir::new(&paths.data);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    // Try another installed recogniser, e.g. `--transcribe FILE --stt whisper-base.en`.
    if let Some(name) = arg("--stt") {
        cfg.stt_model = name;
    }
    match args.first().map(String::as_str) {
        None => {
            worker::run(cfg, dir);
            ExitCode::SUCCESS
        }
        Some("--check") => check(&cfg, &dir),
        Some("--mic") => {
            let seconds = args.get(1).and_then(|a| a.parse::<f32>().ok()).unwrap_or(30.0).clamp(1.0, 600.0);
            mic_test(&cfg, &dir, seconds, &paths.cache.join("mic-test"))
        }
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
  hikari-voice --mic [SECONDS]          live microphone test (30 s): shows the
                                        level, the wake word and what was heard
  hikari-voice --transcribe FILE.wav [--stt NAME]
                                        print what the recogniser hears (NAME
                                        picks another installed recogniser)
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

/// Listen to the microphone as the worker does, showing what happens.
fn mic_test(cfg: &VoiceConfig, dir: &VoiceDir, seconds: f32, saved: &Path) -> ExitCode {
    let backend = match Backend::open() {
        Ok(b) => b,
        Err(e) => {
            println!("Sound: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut mic = match backend.capture(&cfg.microphone) {
        Ok(m) => m,
        Err(e) => {
            println!("Microphone: {e}");
            println!("List the microphones with `hikari mics` and set voice.microphone in hikari.toml.");
            return ExitCode::FAILURE;
        }
    };
    let device = if cfg.microphone == "auto" { "default input" } else { cfg.microphone.as_str() };
    println!("Microphone: {} {device}", backend.name());

    let mut loaded = worker::load(cfg, dir);
    for p in &loaded.problems {
        println!("Problem: {p}");
    }
    let has_wake = loaded.wake.is_some();
    let settings = EarSettings {
        max_request: Duration::from_secs_f32(cfg.max_request_s),
        end_silence: Duration::from_millis(u64::from(cfg.end_silence_ms)),
        ..EarSettings::default()
    };
    let mut ears = loaded.vad.take().map(|vad| Ears::new(loaded.wake.take(), vad, settings));
    let mut stt = loaded.stt.take();
    // A second detector for speech outside requests, so the test can show
    // what was said when the wake word did not fire.
    let mut free_vad = loaded
        .sherpa
        .as_ref()
        .zip(dir.vad())
        .and_then(|(sherpa, model)| Vad::new(sherpa.clone(), &model, cfg.end_silence_ms).ok());
    if let Some((_, lazy)) = stt.as_mut()
        && let Err(e) = lazy.get()
    {
        println!("Speech recognition: {e}");
    }
    match (&ears, has_wake) {
        (Some(_), true) => println!("Say \"Hikari\", then a request, for example \"Hikari, what time is it?\""),
        (Some(_), false) => println!("The wake word model is missing, so only the level is shown."),
        (None, _) => println!("The speech models are missing (run install.sh), so only the level is shown."),
    }
    // Keep what was heard, to play back or transcribe again.
    let _ = std::fs::remove_dir_all(saved);
    let _ = std::fs::create_dir_all(saved);
    let mut clips = 0;
    let mut save = |kind: &str, audio: &[f32]| -> String {
        clips += 1;
        let path = saved.join(format!("{clips:02}-{kind}.wav"));
        let file = match write_wav(&path, audio, MIC_RATE) {
            Ok(()) => format!(", {}", path.display()),
            Err(_) => String::new(),
        };
        format!("[{}{file}]", describe(audio))
    };
    println!("Listening for {seconds:.0} s. Press Ctrl+C to stop.\n");

    let live = std::io::stdout().is_terminal();
    let chunk = 512;
    let total = (seconds * MIC_RATE as f32) as usize;
    let mut buf = vec![0.0f32; chunk];
    let (mut read, mut loudest, mut since_draw, mut peak) = (0usize, f32::MIN, 0usize, 0.0f32);
    let (mut wakes, mut heard, mut missed, mut near) = (0, 0, 0, 0);
    // Speech heard outside a request, and the last 0.6 s (the detector
    // notices speech about half a second late).
    let (mut free, mut free_on, mut recent) = (Vec::new(), false, std::collections::VecDeque::new());
    // Let a request that is under way finish, up to 15 s past the end.
    let hard_stop = total + 15 * MIC_RATE as usize;
    let clear = |live: bool| {
        if live {
            print!("\r{:70}\r", "");
        }
    };
    while read < total || (read < hard_stop && ears.as_ref().is_some_and(|e| e.is_listening())) {
        if let Err(e) = mic.read(&mut buf) {
            clear(live);
            println!("Microphone stopped: {e}");
            return ExitCode::FAILURE;
        }
        read += chunk;
        let db = dbfs(&buf);
        loudest = loudest.max(db);
        peak = peak.max(db);
        since_draw += chunk;
        if live && since_draw >= MIC_RATE as usize / 10 {
            let filled = ((peak + 60.0) / 50.0 * 30.0).clamp(0.0, 30.0) as usize;
            print!("\r  level {:>6.1} dBFS  [{}{}]", peak, "#".repeat(filled), ".".repeat(30 - filled));
            let _ = std::io::stdout().flush();
            since_draw = 0;
            peak = f32::MIN;
        }
        for &x in &buf {
            if recent.len() == MIC_RATE as usize * 6 / 10 {
                recent.pop_front();
            }
            recent.push_back(x);
        }
        let Some(ears) = ears.as_mut() else { continue };
        let events = ears.feed(&buf);
        if ears.is_listening() {
            free.clear();
            free_on = false;
            if let Some(v) = free_vad.as_mut() {
                v.reset();
            }
        } else if let Some(v) = free_vad.as_mut() {
            let speaking = v.accept(&buf);
            if speaking && !free_on {
                free = recent.iter().copied().collect();
            } else if speaking {
                free.extend_from_slice(&buf);
            }
            if free_on && !speaking && !free.is_empty() {
                let text = stt.as_mut().and_then(|(_, lazy)| lazy.get().ok()?.transcribe(&free).ok());
                if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
                    missed += 1;
                    clear(live);
                    println!("  heard without the wake word: {}", text.trim());
                    println!("      {}", save("phrase", &free));
                    if begins_with_wake_word(&text) {
                        near += 1;
                        println!("      (this began with \"Hikari\" but did not wake it)");
                    }
                }
                free.clear();
            }
            free_on = speaking;
        }
        for event in events {
            match event {
                Heard::Wake => {
                    wakes += 1;
                    clear(live);
                    println!("  heard \"Hikari\" at {:.1} s; listening for the request", read as f32 / MIC_RATE as f32);
                }
                Heard::Nothing { .. } => {
                    clear(live);
                    println!("  no request followed");
                }
                Heard::Utterance { audio, .. } => {
                    clear(live);
                    let about = save("request", &audio);
                    match stt.as_mut().map(|(_, lazy)| lazy.get().and_then(|r| r.transcribe(&audio))) {
                        Some(Ok(text)) => {
                            heard += 1;
                            println!(
                                "  heard: {}",
                                if text.trim().is_empty() { "(nothing clear)" } else { text.trim() }
                            );
                        }
                        Some(Err(e)) => println!("  speech recognition failed: {e}"),
                        None => println!("  (speech heard; no recogniser installed)"),
                    }
                    println!("      {about}");
                }
                _ => {}
            }
        }
    }
    clear(live);
    println!("Loudest sound: {loudest:.1} dBFS.");
    if clips > 0 {
        println!("What was heard is saved in {}; play a file with `paplay FILE`.", saved.display());
    }
    if loudest < -50.0 {
        println!("That is near silence: the microphone is probably muted, turned down, or the wrong one.");
        println!("Check the input in Sound settings, or list them with `hikari mics` and set voice.microphone.");
    } else if has_wake && wakes == 0 {
        println!("Sound came through, but \"Hikari\" was never recognised. Try a short pause after it,");
        println!("or raise voice.wake_sensitivity in hikari.toml (now {:.2}; up to 1.0).", cfg.wake_sensitivity);
    } else if has_wake && near > 0 {
        println!("\"Hikari\" woke it {wakes} time(s) and was missed {near} time(s). To wake more easily,");
        println!("raise voice.wake_sensitivity in hikari.toml (now {:.2}; up to 1.0).", cfg.wake_sensitivity);
    } else if has_wake && wakes > 0 && missed == 0 {
        println!("\"Hikari\" woke it every time ({wakes}).");
    } else if wakes > 0 && heard == 0 {
        println!("The wake word worked, but no request was recognised.");
    }
    ExitCode::SUCCESS
}

/// Length, peak and clipping of a clip, e.g. `2.4 s, peak -3.1 dBFS, 0.8% clipped`.
fn describe(audio: &[f32]) -> String {
    let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let clipped = audio.iter().filter(|s| s.abs() >= 0.99).count() as f32 / audio.len().max(1) as f32;
    let mut out = format!(
        "{:.1} s, peak {:.1} dBFS, {:.1}% clipped",
        audio.len() as f32 / MIC_RATE as f32,
        20.0 * peak.max(1e-5).log10(),
        clipped * 100.0
    );
    if clipped > 0.002 {
        out.push_str(": the microphone is too loud, lower its input volume");
    }
    out
}

/// Loudness of a chunk, in dB relative to full scale.
fn dbfs(samples: &[f32]) -> f32 {
    let mean = samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32;
    10.0 * mean.max(1e-10).log10()
}
