# Configuration

Hikari follows the XDG base-directory specification:

| Path | Contents |
|---|---|
| `~/.config/hikari/` | Your configuration and overrides |
| `~/.config/hikari/monitors.toml` | Which dashboards go on which monitor, and monitor names (see [dashboards.md](dashboards.md)) |
| `~/.config/hikari/dashboards/` | Your own dashboards |
| `~/.cache/hikari/profile.toml` | The last detection result (safe to delete) |
| `~/.local/share/hikari/` | Models and databases |
| `~/.local/state/hikari/` | Logs, history, and the monitors Hikari has seen |

Each honours its `XDG_*_HOME` variable.

## Settings: `hikari.toml`

`~/.config/hikari/hikari.toml` holds Hikari's own settings. Every key is
optional, and the file reloads by itself when you save it. Misspelled keys
are ignored and listed by `hikari status`.

```toml
# ~/.config/hikari/hikari.toml

[ui]
theme = "hikari"          # hikari, crimson-forge, arctic, phosphor, nebula, solar,
                          # sakura, abyss, graphite, or your own
monitor = "cursor"        # where the HUD opens when no monitor profile says:
                          # cursor (whichever monitor the mouse pointer is on
                          # when the HUD opens), primary, internal, external,
                          # largest, a connector (DP-1), a monitor id from
                          # `hikari doctor`, or part of its name ("M27UP")
show_on_start = true
reduced_motion = false    # no rotation, breathing or transitions
idle_fps = 20             # frame rate for the slow idle motion
battery_fps = 10          # the same, on battery
active_fps = 60           # while listening, speaking or animating
# opacity = 0.9           # glass opacity, overriding the theme (needs a compositor)
clock_seconds = true

[voice]
enabled = true            # false: no listening or speaking, typed commands only
microphone = "auto"       # "auto" follows the system default; or a name from `hikari mics`
speaker = "auto"
wake_sensitivity = 0.65   # 0 (strict, fewer false wakes) to 1 (eager)
stt_model = "auto"        # or a folder in ~/.local/share/hikari/voice/stt
tts_voice = "auto"        # alan (British man, the default), or ryan, northern, alba;
                          # get others with scripts/get-voice.sh --voice NAME
speech_rate = 1.3         # 0.5 to 2; 1 is the voice's own pace
sentence_pause_ms = 220   # the pause between sentences
speak_replies = true      # false: show replies without speaking them
end_silence_ms = 800      # the pause that ends a request
listen_while_visible = true # while the HUD is shown, hear requests without "Hikari"
max_request_s = 12        # the longest request
answer_window_s = 6       # how long a yes/no question waits without the wake word
unload_after_s = 300      # free the recogniser's memory after this long idle (0: keep it)
threads = 0               # threads for the speech models; 0 picks for your CPU
duck_music = 0.4          # music volume while Hikari listens (mixer scale: 0.5 a little down, 0.2 quiet, 0.1 silent); 1.0: leave it, 0.0: pause it
duck_music_speaking = 0.6 # music volume while Hikari speaks; back to normal as soon as it finishes
duck_fade_ms = 400        # each change of the music's volume fades over this long; 0: at once
music_wake_sensitivity = 0.45 # the wake word while music plays on the speakers
double_clap = true        # two claps wake Hikari, like saying its name (HUD hidden)
double_clap_visible = "play Should I Stay or Should I Go - Remastered by The Clash"
                          # what two claps do with the HUD showing; "" for nothing
clap_sensitivity = 0.6    # 0 to 1: higher hears softer claps and claps over more noise

[spotify]
enabled = true
client_id = ""            # set by `hikari spotify login`; only needed here to share one
device = "auto"           # auto, or part of a device's name ("kitchen", "phone")
open_app = true           # open the Spotify app when there's nowhere to play
hide_app = true           # ...and minimise its window as soon as it appears (X11)

[welcome_home]            # say "wake up, daddy's home"
enabled = true
lines = ["Good to have you back. Bringing everything online.", "..."]
song = ""                 # a song to play on Spotify after the lines ("Song by Artist"); none by default

[today]                   # the Today dashboard; see dashboards.md
online = true             # read Wikipedia's daily feed (headlines, this day in history)
language = ""             # which Wikipedia ("en", "de", …); empty follows your language
log = true                # keep a log of your day on this computer, for 14 days

[boot]                    # the boot sequence; see boot.md
when = "startup"          # startup (first start after the computer does), daily, always or never
sound = true              # its chime and sounds
speak = true              # its words aloud (shown either way)
```

Changing anything under `[voice]` restarts the speech worker by itself.

Text in the HUD follows your desktop's text-size setting (Cinnamon and GNOME
"text scaling factor").

## Commands

Your own commands go in `~/.config/hikari/commands/*.toml`; see
[commands.md](commands.md). They reload when you save the file, and
`hikari status` lists any mistakes.

## Themes

A theme is a TOML file in `~/.config/hikari/themes/`; its file name is its id.
Start from a built-in theme with `extends` and change only what you want:

```toml
# ~/.config/hikari/themes/dusk.toml
extends = "arctic"
name = "Dusk"
description = "Arctic with a warm core"

[colors]
primary = "#ffc27a"
```

Then run `hikari theme dusk`. The HUD, every dashboard and the boot sequence
draw with these colours, so a theme changes all of them at once. Built in:
`hikari`, `crimson-forge`, `arctic`, `phosphor`, `nebula`, `solar`, `sakura`,
`abyss` and `graphite` (`hikari theme` lists them with a description). Every
token:

| Key | Meaning |
|---|---|
| `name`, `description` | Shown by `hikari theme` |
| `glass_opacity` | Background opacity, 0 to 1, when a compositor allows translucency |
| `glow` | Glow strength, 0 (off) to 3; 1 is the designed look |
| `colors.background` | The glass behind everything |
| `colors.primary` | Main glow: the orb at rest, key figures |
| `colors.secondary` | Detail: rings, rulers, listening |
| `colors.text`, `colors.text_dim` | Text, and secondary text |
| `colors.grid` | Faint guide lines |
| `colors.warning`, `colors.critical` | Alerts (amber and red by default) |
| `colors.claude` | Anything Claude is doing or saying |
| `colors.series` | Optional list of colours for telling categories apart (the periodic table's families, the planets); mixed from the colours above when left out |
| `fonts.sans`, `fonts.mono` | Font families; `Jost*` and `JetBrains Mono` are bundled, any installed font works |

Colours are `#rgb`, `#rrggbb` or `#rrggbbaa`. A theme with a mistake is skipped
and the problem is listed by `hikari status`; a theme file named after a
built-in theme replaces it.

## Overriding detected values

Hikari writes what it detects to `~/.cache/hikari/profile.toml`. To change
any value, put the same key in `~/.config/hikari/system.toml`. Only the keys
you write are changed; everything else stays detected.

Tables merge key by key. Lists (monitors, GPUs, disks) replace the detected
list completely.

```toml
# ~/.config/hikari/system.toml

[user]
display_name = "Boss"          # what Hikari calls you

[location]                     # skips GeoClue and the IP lookup entirely
latitude = 53.35
longitude = -6.26
city = "Dublin"
country = "Ireland"

[locale]
clock_24h = true
units = "metric"
temperature = "celsius"

[speech]
backend = "cpu"                # cuda, rocm, vulkan or cpu
model = "small"                # tiny, base, small, medium or large-v3-turbo
threads = 6

[theme]
color_scheme = "dark"
```

Run `hikari doctor` to see which overrides were applied. Keys that do not
exist are listed as ignored, and a value of the wrong type (such as
`threads = "lots"`) makes Hikari ignore the file and say why.

## Location and privacy

Hikari asks GeoClue2 for a city-level location first. If that fails it looks
up your public IP's approximate location (city level) once, then reuses the
result for 24 hours. The default lookup service is
[ifconfig.co](https://ifconfig.co).

To keep all lookups off the network, set `[location]` in `system.toml` or run
`hikari doctor --offline`.

## Logs and debugging

`hikarid` and `hikari-shell` log to `~/.local/state/hikari/`, one file per
process per day, keeping a week. Set `RUST_LOG=debug` (or pass `--log debug`)
for more detail. `HIKARI_FRAME_TIMES=1 hikari-shell --preview` prints how long
each HUD frame takes to build.
