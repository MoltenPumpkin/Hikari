# Design decisions

Answers to open questions, recorded so later phases follow them.

| Topic | Decision |
|---|---|
| Wake word | Every command that starts from silence needs "Hikari". One utterance may hold several commands. |
| Follow-up window | For about 6 s after Hikari asks a yes/no question, or while the boot sequence runs, "yes", "no", "cancel" and "skip" work without the wake word. |
| Claude model | `claude-sonnet-5-5` by default (configurable). "Ask Opus …" uses `claude-opus-5-5` for that one request only. |
| Speech engine | sherpa-onnx's C API, opened at run time from `~/.local/share/hikari/voice/runtime` (downloaded by install.sh with pinned checksums), so building needs no C++ toolchain. One runtime covers the keyword spotter, Silero VAD, Moonshine or Whisper, and Piper voices. It runs in a separate `hikari-voice` process so a fault there cannot stop the daemon. sherpa-onnx 2 dropped its bundled espeak-ng, so Piper voices get their phonemes from the system's `libespeak-ng.so.1`, also opened at run time. |
| Audio I/O | `libpulse-simple` (PulseAudio or PipeWire's PulseAudio server), falling back to ALSA, both opened at run time. |
| Router confidence | High at 0.8 and up with a 0.04 lead over the runner-up: run (or confirm if marked). Medium from 0.55: "Did you mean …?". Below: "not sure" now, Claude in phase 7. |
| Speech model memory | The recogniser unloads when idle so Hikari stays under 400 MB. Reloading must cost no perceptible time: the wake-word detector is always loaded, the model starts loading the moment the wake word fires (while you are still talking), captured audio is buffered until it is ready, and the model file stays in the page cache. |
| Calendar | None. Calendar widgets and commands are left out unless a source is configured later. |
| Display scale | Cinnamon/GNOME text scaling is kept separate from UI scale. Hikari's HUD follows both: UI scale for layout, text size for type. |
| License | MIT OR Apache-2.0. |
| Dashboards and monitors | The daemon decides every surface (which dashboard on which monitor, and which one has the voice); the shell only opens, places and draws windows. Monitors are keyed by EDID id; a profile applies to the exact set of monitors it lists, or else to a bigger set that includes the ones connected, with the missing monitors' dashboards moved. Voice and CLI changes edit the profile in use and save `monitors.toml` straight away. |
| Wayland multi-monitor | Deferred: the user is on X11. Until layer-shell support lands, Wayland shows only the dashboard with the voice, on the output the compositor picks. |
| Spotify | Web API with the PKCE sign-in: no client secret is stored, only your own app's Client ID and the tokens (`~/.local/state/hikari/spotify.json`, readable by you alone). Needs Premium to start playback. Pause, skip and "what's playing" stay on MPRIS, which needs no account. |
| Easter egg greeting | "Wake up, daddy's home" answers with lines written for Hikari (not quoted from anywhere), and can play a song on Spotify afterwards (none by default). Both are settings, so your own lines go in `hikari.toml`. |
| Music | Know music is on (MPRIS, and the speakers' monitor while the HUD is shown). While any music plays, wherever it plays (a headphone socket may have speakers in it, so the output isn't trusted): every request needs the wake word (anything overheard is dropped, even if it sounds like a command), the wake word is stricter, and the music is turned down to 0.15 on the mixer's scale (about 49 dB: quiet but still audible; 0.1 was found too quiet and 0.2 not quiet enough) from the wake word until the answer ends (stream volumes, restored only if unchanged; pausing as the fallback). An opt-in WebRTC echo canceller was tried and removed: on real hardware it made too little difference, and while it was on, listening without the wake word let music through. The shell shows the music held at a gate that the wake word opens; levels are only captured and sent while the HUD is shown. |
| Speech accuracy | Clips are levelled and padded before recognition, 0.8 s of audio is kept from before speech is noticed, and the matcher accepts sound-alike words (a phonetic key) at a small cost. |
