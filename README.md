# Hikari

A personal desktop assistant for Linux, written in Rust: voice control,
a holographic HUD across all your monitors, and hundreds of built-in commands
that work fully offline. Claude is an optional fallback, never a requirement.

Hikari runs on any distribution, desktop, display server (X11 or Wayland),
audio server and GPU. It detects your machine and picks sensible defaults;
every detected value can be overridden.

> **Status: phase 2 of 9.** Detection, `hikari doctor`, the background
> service and the Core HUD (the orb and the clock) work today. Voice control
> and the command library come next.

## Try it

You need a Rust toolchain ([rustup](https://rustup.rs)) and a C linker.

```bash
git clone https://github.com/MoltenPumpkin/Hikari.git
```

```bash
cd Hikari && ./install.sh
```

`install.sh` builds Hikari, copies `hikari`, `hikarid` and `hikari-shell` to
`~/.local/bin`, and makes sure that folder is on your PATH (it adds a short,
marked block to `~/.profile` and to `~/.bashrc`, `~/.zshrc` or fish's
`conf.d` if you use those), so `hikari` works in every new terminal. Use
`./install.sh --system` to install to `/usr/local/bin` for all users instead.
If you build with `cargo build --release` yourself, `./target/release/hikari
install` does the same copy. `hikari uninstall` removes the programs and the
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

| Command | What it does |
|---|---|
| `hikari start` / `hikari stop` | Start or stop Hikari (`--hidden` starts without showing the HUD) |
| `hikari status` | Whether the service and the UI are running, which monitor the HUD uses, warnings |
| `hikari show` / `hide` / `toggle` | Show or hide the HUD; `show` and `toggle` start Hikari if needed |
| `hikari theme` | List themes; `hikari theme arctic` switches and saves (`--session` to not save) |
| `hikari demo` | A 20-second run through every orb state |
| `hikari orb listening` | Set the orb by hand: `idle`, `listening`, `thinking`, `speaking`; add `--claude` for Claude's colour |
| `hikari caption "text"` | Show text under the orb (`--heard` for a transcript, no text to clear) |
| `hikari reload` | Re-read settings and themes (they also reload by themselves when the files change) |
| `hikari install` / `uninstall` | Copy the programs to `~/.local/bin` and add it to PATH, or undo that (`--system` for `/usr/local/bin`) |

The HUD shows the time and date in your locale's format, a greeting, the orb,
what Hikari heard or is saying, and a ruler marking how far through the day
you are. The orb has four states (idle, listening, thinking, speaking) and
turns violet whenever Claude is the one thinking or speaking.

`hikari-shell --preview` opens the HUD in a normal window without the service,
looping the demo. Add `--theme phosphor`, `--state thinking --claude`, or
`--screenshot hud.png` to save an image.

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
| Speech-to-text plan | Picks CUDA, ROCm, Vulkan or CPU and a Whisper model size from the hardware |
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
| `hikari-daemon` | `hikarid`: the background service; supervises the UI and restarts it if it crashes |
| `hikari-ui` | `hikari-shell`: the HUD, its drawing components and the orb |
| `hikari-cli` | The `hikari` command |

The service, UI and CLI talk over a Unix socket in `$XDG_RUNTIME_DIR/hikari/`
that only your user can open. Logs rotate daily in `~/.local/state/hikari/`
and a week is kept.

More crates (audio, intents, commands, llm, boot, widgets) arrive in later
phases.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at
your option.

The bundled fonts, [Jost](https://github.com/indestructible-type/Jost) and
[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono), are under the
SIL Open Font License 1.1; see `crates/hikari-ui/assets/fonts/`.
