# Hikari

A personal desktop assistant for Linux, written in Rust: voice control,
a holographic HUD across all your monitors, and hundreds of built-in commands
that work fully offline. Claude is an optional fallback, never a requirement.

Hikari runs on any distribution, desktop, display server (X11 or Wayland),
audio server and GPU. It detects your machine and picks sensible defaults;
every detected value can be overridden.

> **Status: phase 3 of 9.** Detection, `hikari doctor`, the background
> service, the Core HUD, the voice loop (wake word, speech recognition,
> spoken replies) and the first 72 commands work today. Multi-monitor
> placement, the boot sequence and the full command library come next.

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

| Command | What it does |
|---|---|
| `hikari start` / `hikari stop` | Start or stop Hikari (`--hidden` starts without showing the HUD) |
| `hikari status` | Whether the service and the UI are running, which monitor the HUD uses, warnings |
| `hikari show` / `hide` / `toggle` | Show or hide the HUD; `show` and `toggle` start Hikari if needed |
| `hikari move` | Move the HUD to the next monitor; or `left`, `right`, `here` (under the mouse), `laptop`, `external`, or a number counting from the left (X11) |
| `hikari theme` | List themes; `hikari theme arctic` switches and saves (`--session` to not save) |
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
`--conversation` for a sample transcript, or `--screenshot hud.png` to save an
image.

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
it).

Several requests can share one sentence. Anything that is hard to undo
(shutting down, restarting, logging out) is always confirmed first, and for a
few seconds after a question "yes", "no", "skip" and "cancel" work without
saying "Hikari" again. Saying "Hikari" while it is talking interrupts it, and
with the HUD on screen so do "stop", "cancel", "be quiet", "shut up",
"enough", "never mind" and "hush" on their own. With the HUD hidden it takes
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
| `hikari voice` | Load every speech model and report how long each takes (`--mic` for a live microphone test showing the level, the wake word and what was heard; `--transcribe file.wav`; `--speak "text"`) |

The 79 built-in commands cover the time and date, time zones, timers, alarms,
reminders, a stopwatch, arithmetic and unit conversion, volume and the
microphone, media playback, screen brightness, battery, CPU, memory, disk and
temperature, opening, closing and switching apps, network status, power
actions, themes and the HUD. Add your own, which can run programs, in
`~/.config/hikari/commands/`; see [docs/commands.md](docs/commands.md).

The speech engine is [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx): a
small keyword spotter listens for "Hikari", Silero VAD hears when you stop
speaking, [Moonshine](https://github.com/usefulsensors/moonshine) transcribes
the request, and a [Piper](https://github.com/rhasspy/piper) voice replies.
The recogniser loads the moment the wake word fires, while you are still
talking (your words are buffered meanwhile), stays loaded while the HUD is
shown, and unloads after five idle minutes. The speech engine runs in its own process, `hikari-voice`, which the
service restarts if it ever stops.

### Themes

Four themes are built in: **Hikari** (white-gold and cyan, the default),
**Crimson Forge** (red and gold), **Arctic** (icy blue and white) and
**Phosphor** (green terminal). Make your own in
`~/.config/hikari/themes/`; see [docs/configuration.md](docs/configuration.md).

### Displays and compositors

| Session | How the HUD is placed |
|---|---|
| X11 (Cinnamon, MATE, Xfce, KDE on X11, i3, …) | Moved onto the monitor under the pointer (or the one you chose), then made fullscreen with EWMH hints; translucent when a compositor runs |
| Wayland (Sway, Hyprland, KDE, GNOME, …) | Fullscreen on the output the compositor chooses, usually the focused one; per-output placement and layer-shell surfaces arrive in phase 4 |

On X11, the HUD keeps the compositor on for its window so the glass
background stays translucent while fullscreen.

### Resource use

With the HUD hidden, `hikarid` and `hikari-shell` measured 0% CPU and about
30 MiB of memory together. With the HUD showing, the parts of the orb that
are not moving are cached and the window redraws at 20 frames per second
when idle (10 on battery), 60 only while something changes. The frame rates
are configurable.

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
| `hikari-core` | Shared types: the system profile, settings, themes, the IPC protocol, XDG paths, logging |
| `hikari-detect` | Hardware and environment detection, hotplug, dependency checks |
| `hikari-display` | Choosing a monitor and placing windows on it |
| `hikari-intents` | Understanding requests: normalising speech, slots (durations, times, units, places, maths), fuzzy phrase matching, splitting one sentence into several commands |
| `hikari-commands` | The built-in commands, their handlers, and timers, alarms and reminders |
| `hikari-audio` | `hikari-voice`: microphone and speaker, the wake word, recognition and speech |
| `hikari-daemon` | `hikarid`: the background service; holds the conversation, supervises the UI and the speech worker and restarts them if they stop |
| `hikari-ui` | `hikari-shell`: the HUD, its drawing components and the orb |
| `hikari-cli` | The `hikari` command |
| `commands/` | The built-in command files |

The service, UI and CLI talk over a Unix socket in `$XDG_RUNTIME_DIR/hikari/`
that only your user can open. Logs rotate daily in `~/.local/state/hikari/`
and a week is kept.

More crates (llm, boot, widgets) arrive in later phases.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at
your option.

The bundled fonts, [Jost](https://github.com/indestructible-type/Jost) and
[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono), are under the
SIL Open Font License 1.1; see `crates/hikari-ui/assets/fonts/`.
