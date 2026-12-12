# Hikari

A personal desktop assistant for Linux, written in Rust: voice control,
a holographic HUD across all your monitors, and hundreds of built-in commands
that work fully offline. Claude is an optional fallback, never a requirement.

Hikari runs on any distribution, desktop, display server (X11 or Wayland),
audio server and GPU. It detects your machine and picks sensible defaults;
every detected value can be overridden.

> **Status: phase 1 of 9.** Hardware and environment detection and
> `hikari doctor` work today. The daemon, HUD and voice loop come next.

## Try it

You need a Rust toolchain ([rustup](https://rustup.rs)) and a C linker.

```bash
git clone https://github.com/MoltenPumpkin/Hikari.git
```

```bash
cd Hikari && cargo build --release
```

```bash
./target/release/hikari doctor
```

`hikari doctor` prints everything Hikari detected and lists missing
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
| `hikari-core` | Shared types: the system profile, XDG paths, override layering |
| `hikari-detect` | Hardware and environment detection, hotplug, dependency checks |
| `hikari-cli` | The `hikari` command |

More crates (audio, intents, commands, llm, boot, display, widgets, ui)
arrive in later phases.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at
your option.
