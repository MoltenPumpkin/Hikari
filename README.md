# Hikari

A personal desktop assistant for Linux, written in Rust: voice control,
a holographic HUD across all your monitors, and hundreds of built-in commands
that work fully offline. Claude is an optional fallback, never a requirement.

Hikari runs on any distribution, desktop, display server (X11 or Wayland),
audio server and GPU. It detects your machine and picks sensible defaults;
every detected value can be overridden.

> **Status: phase 5 of 9.** Detection, `hikari doctor`, the background
> service, the Core HUD, the voice loop (wake word, speech recognition,
> spoken replies), full-screen dashboards on every monitor (the periodic
> table, the Earth, today, this computer) with profiles that follow
> what is plugged in, a programmable boot sequence, and the first 96
> commands, including Spotify, work today. The full command library comes
> next.

## Try it

You need a Rust toolchain ([rustup](https://rustup.rs)) and a C linker.

```bash
git clone https://github.com/MoltenPumpkin/Hikari.git
```

```bash
cd Hikari && ./install.sh
```

`install.sh` builds Hikari, downloads its speech engine and models (about
380 MB, once; every file is checked against a pinned checksum, and after this
nothing needs the internet), copies `hikari`, `hikarid`, `hikari-shell` and
`hikari-voice` to `~/.local/bin`, and makes sure that folder is on your PATH (it adds a short,
marked block to `~/.profile` and to `~/.bashrc`, `~/.zshrc` or fish's
`conf.d` if you use those), so `hikari` works in every new terminal. Use
`./install.sh --system` to install to `/usr/local/bin` for all users instead.
If you build with `cargo build --release` yourself, `./target/release/hikari
install` does the same copy and `scripts/get-voice.sh` fetches the models.
`./install.sh --no-voice` skips the models (typed commands still work), and
`--stt moonshine-tiny-en` picks a smaller recogniser. Hikari's voice also
needs espeak-ng, which every distribution packages; the script offers to
install it if it is missing. `hikari uninstall` removes the programs and the
PATH lines and keeps your settings.

Then it runs `hikari doctor`, which prints everything Hikari detected and lists missing
dependencies with the exact install command for your distribution.

| Command | What it does |
|---|---|
| `hikari doctor` | Full detection report and dependency check |
| `hikari doctor --build` | Also checks what building from source needs |
| `hikari doctor --watch` | Keeps running and re-detects when you plug in a monitor, battery, mic or network device |
| `hikari doctor --offline` | Skips the IP-geolocation fallback |
| `hikari doctor --json` | Machine-readable report |
| `hikari profile` | Prints the detected profile as TOML (`--json` for JSON, `--cached` for the last run) |

`hikari doctor` exits with status 1 when a required dependency is missing,
so scripts can check it.

## Run Hikari

```bash
hikari start
```

This starts `hikarid`, Hikari's background service, which opens the HUD on
the monitor your mouse pointer is on (set `ui.monitor` in
[configuration](docs/configuration.md) to pin it to one monitor instead). Press Esc to hide it and `hikari toggle` to bring it
back. Bind `hikari toggle` to Super+H in your desktop's keyboard settings for
now; Hikari registers the shortcut itself in phase 9. Shortcuts read PATH at
login, so until you next log in use the full path, `~/.local/bin/hikari toggle`
(written out, e.g. `/home/you/.local/bin/hikari toggle`).

You can also just say so: "minimize" (or "hide", "go away") puts the HUD away,
and "switch monitors" moves it to your other screen. "Move to the left
monitor", "monitor 2", "laptop screen", "external monitor" and "come here"
(the monitor your mouse is on) work too. A moved HUD stays put until you hide
it; next time it opens where your mouse is again.

### Every monitor

Hikari can put a **dashboard** on each monitor: the full HUD, a big clock,
the periodic table, the Earth and the solar system today, today's news and
your day, this computer's live readings, or one you design from widgets.
Say "show me the periodic table" (and "go back"), "put the system dashboard
on the left screen", and "save this layout as presenting" to keep it. Layouts are **profiles**: Hikari picks the
one that matches the monitors plugged in, restores a monitor's layout when it
comes back, moves its dashboards to the other screens when it goes, and asks
what to do with a monitor it has never seen. "Identify monitors" puts a big
number and name on each screen. See [docs/dashboards.md](docs/dashboards.md).

| Command | What it does |
|---|---|
| `hikari monitors` | Each monitor, the names it answers to (`left`, `laptop`, `2`, …) and what it shows |
| `hikari monitors identify` | A big number and name on every screen for a few seconds |
| `hikari monitors assign minimal clock on left` | Put a dashboard on a monitor (saved in the profile in use) |
| `hikari monitors remove system` / `clear 2` | Take a dashboard away, or everything off a monitor |
| `hikari monitors save presenting` / `profile desk` / `profile auto` | Save the layout as a profile, use one by hand, or go back to choosing automatically |
| `hikari monitors name 2 big` | Give a monitor a name to call it by |
| `hikari dashboards` | The dashboards there are, built in and your own; `show NAME` / `back` to look at one in the HUD's place; `--widgets` for what a dashboard can hold |

| Command | What it does |
|---|---|
| `hikari start` / `hikari stop` | Start or stop Hikari (`--hidden` starts without showing the HUD) |
| `hikari status` | Whether the service and the UI are running, which monitor the HUD uses, warnings |
| `hikari show` / `hide` / `toggle` | Show or hide the HUD; `show` and `toggle` start Hikari if needed |
| `hikari move` | Move the HUD to the next monitor; or `left`, `right`, `here` (under the mouse), `laptop`, `external`, or a number counting from the left (X11); a full-screen dashboard on that monitor swaps places with it |
| `hikari theme` | List themes; `hikari theme arctic` switches and saves (`--session` to not save) |
| `hikari boot` | The boot sequence: when it plays and how it went; `--preview` to play it now, `--validate` to check your `boot.toml`, `--skip` |
| `hikari demo` | A 20-second run through every orb state |
| `hikari orb listening` | Set the orb by hand: `idle`, `listening`, `thinking`, `speaking`; add `--claude` for Claude's colour |
| `hikari caption "text"` | Show text under the orb (`--heard` for a transcript, no text to clear) |
| `hikari reload` | Re-read settings and themes (they also reload by themselves when the files change) |
| `hikari install` / `uninstall` | Copy the programs to `~/.local/bin` and add it to PATH, or undo that (`--system` for `/usr/local/bin`) |

The HUD shows the time and date in your locale's format, a greeting, the orb,
a row of level bars that move with your voice, what Hikari heard or is saying,
and a ruler marking how far through the day you are. On the left, a transcript
shows everything said since the service started, your words appearing as you
speak them; on the right, while you talk, commands that match what you have
said so far. The orb has four states (idle, listening, thinking, speaking) and
turns violet whenever Claude is the one thinking or speaking.

`hikari-shell --preview` opens the HUD in a normal window without the service,
looping the demo. Add `--theme phosphor`, `--state thinking --claude`,
`--conversation` for a sample transcript, `--music wake-word` for the
now-playing panel, `--dashboard periodic-table` for another dashboard,
`--boot default` for the boot sequence, `--overlay identify` or `--overlay toast` for the
notices, or `--screenshot hud.png` to save an image.

## The boot sequence

When Hikari starts with your computer, it plays a short boot sequence: a
chime, a grid drawing out on every monitor, the orb assembling where the
voice is, a quick self-test of the display, audio, network and voice, and a
greeting. Press Esc or say "skip" to skip it. The sequence is a file,
`~/.config/hikari/boot.toml`, made of steps (animations, sounds, speech, text,
widgets, checks, commands, waits, conditions and Rhai scripts) that can run
in order or together and aim at chosen monitors. `hikari boot --example
diagnostics` prints one of the examples to start from, `hikari boot --preview`
plays it, and `hikari boot --validate` points at any mistake by line. See
[docs/boot.md](docs/boot.md).

## Talk to Hikari

Say **"Hikari"**, then your request. The orb lights up while it listens:

> Hikari, set a timer for 10 minutes.
> Hikari, what's 15 percent of 80, and then turn the volume down.
> Hikari, remind me to call Mum at 6 pm.

While the HUD is on screen Hikari listens all the time, so you can skip the
wake word: just say "what time is it". Without the wake word, only a request
that clearly matches a command gets a reply, so talk not meant for Hikari is
shown in the transcript and otherwise left alone. Hiding the HUD goes back to
waiting for "Hikari" (set `voice.listen_while_visible = false` to always need
it), and so does locking the screen: while it is locked, only "Hikari" is heard.

**Two claps** work like saying "Hikari" while the HUD is hidden. With the HUD
on screen they play "Should I Stay or Should I Go" by The Clash on Spotify;
`voice.double_clap_visible` changes that to any request, and
`voice.double_clap = false` turns clapping off. A clap is told from talking,
typing and music by how suddenly it starts, how bright it sounds and how fast
it dies away, and two only count with quiet before and after.

"A" and "the" never matter: "add a periodic table to the left screen", "add
the periodic table to the left screen" and "add periodic table to left screen"
are the same request.

Several requests can share one sentence. Anything that is hard to undo
(shutting down, restarting, logging out) is always confirmed first, and for a
few seconds after a question "yes", "no", "skip" and "cancel" work without
saying "Hikari" again. Saying "Hikari" while it is talking interrupts it, and
with the HUD on screen so do "stop", "cancel", "be quiet", "shut up",
"enough", "never mind" and "hush" on their own (each is checked by the
recogniser first, so Hikari's own voice can't stop it). With the HUD hidden it takes
"Hikari, stop", which also silences a ringing alarm. Everything runs on your machine;
nothing you say leaves it.

| Command | What it does |
|---|---|
| `hikari say what time is it` | Ask by typing; the answer is shown, printed and spoken (`-q` to not speak). Answer questions with `hikari say yes` |
| `hikari listen` | Listen now without the wake word (bind it to a key for push-to-talk) |
| `hikari speak "text"` | Say something in Hikari's voice |
| `hikari hush` | Stop talking and silence alarms |
| `hikari commands` | Every command with example phrases (`hikari commands timer` to filter) |
| `hikari mics` | List microphones, for `voice.microphone` |
| `hikari spotify login` | Connect Spotify once, so "play …" plays anything (`hikari spotify` shows the account and devices) |
| `hikari voice` | Load every speech model and report how long each takes (`--mic` for a live microphone test showing the level, the wake word and what was heard; `--transcribe file.wav`; `--speak "text"`) |

The 96 built-in commands cover the time and date, time zones, timers, alarms,
reminders, a stopwatch, arithmetic and unit conversion, volume and the
microphone, media playback, Spotify, screen brightness, battery, CPU, memory, disk and
temperature, opening, closing and switching apps, network status, power
actions, themes, the HUD, and the dashboards on your monitors. Add your own, which can run programs, in
`~/.config/hikari/commands/`; see [docs/commands.md](docs/commands.md).

The speech engine is [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx): a
small keyword spotter listens for "Hikari", Silero VAD hears when you stop
speaking, [Moonshine](https://github.com/usefulsensors/moonshine) transcribes
the request, and a [Piper](https://github.com/rhasspy/piper) voice replies:
a British man by default, about a third faster than the voice's own pace,
with brief pauses between sentences (`voice.tts_voice`, `voice.speech_rate` and
`voice.sentence_pause_ms`; `scripts/get-voice.sh --voice ryan` adds an
American man, `--voice alba` the earlier Scottish woman).
The recogniser loads the moment the wake word fires, while you are still
talking (your words are buffered meanwhile), stays loaded while the HUD is
shown, and unloads after five idle minutes. Each clip is levelled and padded
before it is transcribed, so soft first sounds ("mute", "minimize") come
through, and the command matcher accepts words that sound like the ones it
expects ("moot" or "mood" for "mute", "mike" for "mic"). The speech engine runs in its own process, `hikari-voice`, which the
service restarts if it ever stops.

### Themes

Four themes are built in: **Hikari** (white-gold and cyan, the default),
**Crimson Forge** (red and gold), **Arctic** (icy blue and white) and
**Phosphor** (green terminal). Make your own in
`~/.config/hikari/themes/`; see [docs/configuration.md](docs/configuration.md).

### Displays and compositors

| Session | How dashboards are placed |
|---|---|
| X11 (Cinnamon, MATE, Xfce, KDE on X11, i3, …) | Each dashboard on its own monitor: full-screen ones made fullscreen there with EWMH hints, sidebars and panels as docks on every workspace, windowed ones centred; identify cards and notices drawn over everything; translucent when a compositor runs |
| Wayland (Sway, Hyprland, KDE, GNOME, …) | One dashboard (the one with the voice), fullscreen on the output the compositor chooses, usually the focused one. Placing dashboards on chosen outputs and docking them needs the layer-shell protocol, which comes in a later phase |

On X11, the HUD keeps the compositor on for its window so the glass
background stays translucent while fullscreen. A sidebar or panel that is
always shown reserves its edge so maximised windows keep clear of it, but
only on an outer edge of the desktop: the standard measures reserved space
from the desktop's edges, so an edge between two monitors cannot be reserved
without blocking the monitor beyond it.

### Resource use

With the HUD hidden and no dashboard set to stay up, `hikarid` and
`hikari-shell` measured 0% CPU and about 30 MiB of memory together. A
dashboard that stays up (`show = "always"`) redraws at the idle frame rate.
With the HUD showing, the parts of the orb that are not moving are cached and the window redraws at 20 frames per second
when idle (10 on battery), 60 only while something changes. The frame rates
are configurable.

### Spotify

Ask for any song, artist, album or playlist by name:

> Hikari, play Back in Black by AC/DC.
> Hikari, play the album Random Access Memories.
> Hikari, play my workout playlist. Then: shuffle on, like this song, queue Mr. Brightside.

This needs Spotify Premium (Spotify only lets apps start music on Premium) and
a one-time `hikari spotify login`, which walks you through making a free
Client ID at developer.spotify.com and signing in in your browser. Music plays
wherever Spotify is already playing, else on this computer (Hikari opens the
Spotify app if needed), else on your phone or speaker. Pause, next, previous
and "what's playing" work with any player without signing in. See
[docs/spotify.md](docs/spotify.md).

### Music

Hikari knows when music is playing, from media players and, while the HUD is
shown, from the speakers themselves, and keeps it from being taken for you:
while anything plays, every request needs "Hikari" first, anything heard
without it is ignored, the wake word gets stricter, and the music drops to a
quiet murmur from the moment you say "Hikari" until it has answered. The HUD
shows what's playing, with a scope of the music held back at a gate that
"Hikari" opens. See [docs/music.md](docs/music.md).

## What Hikari detects

| Area | Source |
|---|---|
| Distribution, package manager, init system | `/etc/os-release`, `$PATH`, `/proc/1/comm`, `/run` |
| Display server, desktop, compositor | Session environment, a short Wayland or X11 connection |
| Wayland protocol support | Compositor globals (layer-shell, idle, window list, gamma, fractional scale, blur) |
| Monitors | Kernel DRM connectors (EDID) plus RandR or `wl_output` for position, mode and scale |
| Audio server and sound cards | PipeWire/PulseAudio sockets and processes, `/proc/asound` |
| CPU, memory, disks, batteries, network, sensors | `/proc` and `/sys` |
| GPUs and VRAM | `/sys/class/drm`, `pci.ids`, `nvidia-smi`, Vulkan ICD files |
| Speech plan | Estimates which recogniser size keeps up in real time on this CPU and GPU |
| Locale, clock format, units, time zone | Locale variables, desktop settings, `/etc/localtime` |
| Location | GeoClue2, then an IP lookup (cached for a day) |
| Your name | The full name in your account (GECOS), falling back to your username |
| Theme | xdg-desktop-portal, then desktop settings |

Monitors are identified by EDID (manufacturer, model and serial), so moving a
cable to another port keeps their dashboard assignments.

Device changes are picked up from the kernel's own event stream, so hotplug
works with or without udev, eudev or mdev.

## Overriding detected values

See [docs/configuration.md](docs/configuration.md).

## Layout

| Crate | Purpose |
|---|---|
| `hikari-core` | Shared types: the system profile, settings, themes, dashboards, monitor profiles, the IPC protocol, XDG paths, logging |
| `hikari-detect` | Hardware and environment detection, hotplug, dependency checks |
| `hikari-display` | Monitor names and numbers, which dashboard goes where, and placing windows on a monitor |
| `hikari-intents` | Understanding requests: normalising speech, slots (durations, times, units, places, maths), fuzzy phrase matching, splitting one sentence into several commands |
| `hikari-commands` | The built-in commands, their handlers, and timers, alarms and reminders |
| `hikari-audio` | `hikari-voice`: microphone and speaker, the wake word, recognition and speech |
| `hikari-widgets` | Data for the dashboards: the 118 elements, the Sun, Moon and planets for any moment, the Earth's outline, and this computer's live readings |
| `hikari-boot` | The boot sequence: reading and checking `boot.toml`, templates, conditions and sandboxed Rhai scripts |
| `hikari-daemon` | `hikarid`: the background service; holds the conversation, supervises the UI and the speech worker and restarts them if they stop |
| `hikari-ui` | `hikari-shell`: a window per dashboard, the HUD and dashboard widgets, the orb, identify cards and notices |
| `hikari-cli` | The `hikari` command |
| `commands/` | The built-in command files |

The service, UI and CLI talk over a Unix socket in `$XDG_RUNTIME_DIR/hikari/`
that only your user can open. Logs rotate daily in `~/.local/state/hikari/`
and a week is kept.

The Claude fallback (`hikari-llm`) arrives in a later phase.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at
your option.

The bundled fonts, [Jost](https://github.com/indestructible-type/Jost) and
[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono), are under the
SIL Open Font License 1.1; see `crates/hikari-ui/assets/fonts/`.
