//! Messages between `hikarid` and the `hikari-voice` worker.
//!
//! One JSON object per line: requests on the worker's stdin, events on its
//! stdout. The worker writes its log to stderr.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};

/// What the daemon asks of the worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Say `text` aloud, after anything already queued.
    Speak { id: u64, text: String },
    /// Stop speaking now and drop anything queued.
    Hush,
    /// Listen for `seconds` without the wake word (an answer to a question).
    Listen { seconds: f32 },
    /// Stop listening and go back to waiting for the wake word.
    StopListening,
    /// Listen to every phrase without the wake word (while the HUD shows), or stop.
    Attend { on: bool },
    /// Play a short sound.
    Chime { sound: Sound },
    /// Listen to what the speakers play (their monitor), or stop. `bands`
    /// asks for loudness by frequency, for drawing; otherwise only the level.
    Playback { on: bool, bands: bool },
    /// Make the wake word stricter (lower) or more eager (higher), 0 to 1.
    /// Set while music plays, so a lyric does not wake Hikari.
    WakeSensitivity { value: f32 },
    /// Exit cleanly.
    Shutdown,
}

/// The worker's short sounds, made in code so they need no files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sound {
    /// The wake word was heard.
    Wake,
    /// A request finished.
    Done,
    /// Something failed or was not understood.
    Error,
    /// A timer or alarm is ringing; the daemon repeats it until stopped.
    Alarm,
    /// The boot sequence starts: a rising chord.
    Boot,
    /// A tiny tick, for steps in a boot sequence.
    Blip,
}

/// What the worker tells the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// The worker is running. `wake` is false when no wake-word model was found,
    /// and `stt`/`tts` name the models in use, if any.
    Ready { microphone: String, speaker: String, wake: bool, stt: Option<String>, tts: Option<String> },
    /// The wake word was heard; Hikari is listening.
    Wake,
    /// Listening started without the wake word (after [`Request::Listen`]).
    Listening,
    /// Speech has begun; the request is being recorded.
    SpeechStarted,
    /// The request was recorded and is being transcribed.
    Thinking,
    /// The words so far, while someone is still speaking. `open` when heard
    /// while listening openly, without the wake word.
    Partial {
        text: String,
        #[serde(default)]
        open: bool,
    },
    /// What was said. `answer` is true when this was heard in an answer window;
    /// `overheard` when it was heard while listening openly and did not start
    /// with the wake word, so it may not have been meant for Hikari.
    Heard {
        text: String,
        answer: bool,
        #[serde(default)]
        overheard: bool,
    },
    /// A stop word ("stop", "cancel", ...) cut Hikari short while the HUD was
    /// shown; speech has already stopped.
    Stopped { word: String },
    /// Two claps.
    Clap,
    /// Nothing was said before the window closed.
    NothingHeard { answer: bool },
    /// Microphone level (0 to 1) while listening, or the voice level while speaking.
    Level { level: f32 },
    /// Speaking `id` has started.
    Speaking { id: u64 },
    /// Speaking `id` has finished; `interrupted` when cut short.
    Spoke { id: u64, interrupted: bool },
    /// What the speakers are playing (after [`Request::Playback`]): their
    /// level, 0 to 1; loudness by frequency band when asked for; how loud the
    /// microphone is meanwhile; and whether part of it is Hikari's own voice.
    Playback {
        level: f32,
        #[serde(default)]
        bands: Vec<f32>,
        heard: f32,
        #[serde(default)]
        own_voice: bool,
    },
    /// A problem the user may need to know about; the worker carries on.
    Warning { message: String },
}

/// Write one message as a line of JSON.
pub fn write_line<T: Serialize>(out: &mut impl Write, msg: &T) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(msg).map_err(std::io::Error::other)?;
    line.push(b'\n');
    out.write_all(&line)?;
    out.flush()
}

/// Read one message; `Ok(None)` at end of input. Blank lines are skipped.
pub fn read_line<T: for<'de> Deserialize<'de>>(input: &mut impl BufRead) -> std::io::Result<Option<T>> {
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if !line.trim().is_empty() {
            return serde_json::from_str(line.trim())
                .map(Some)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut buf = Vec::new();
        write_line(&mut buf, &Request::Speak { id: 3, text: "Hello".into() }).unwrap();
        write_line(&mut buf, &Request::Chime { sound: Sound::Wake }).unwrap();
        write_line(&mut buf, &Event::Heard { text: "set a timer".into(), answer: false, overheard: false }).unwrap();
        let text = String::from_utf8(buf.clone()).unwrap();
        assert!(text.starts_with("{\"type\":\"speak\",\"id\":3"), "{text}");
        let mut r = std::io::Cursor::new(buf);
        assert_eq!(read_line::<Request>(&mut r).unwrap(), Some(Request::Speak { id: 3, text: "Hello".into() }));
        assert_eq!(read_line::<Request>(&mut r).unwrap(), Some(Request::Chime { sound: Sound::Wake }));
        assert!(matches!(read_line::<Event>(&mut r).unwrap(), Some(Event::Heard { answer: false, .. })));
        assert_eq!(read_line::<Event>(&mut r).unwrap(), None);
    }
}
