# Monitors and dashboards

Hikari can show something on every monitor: the HUD on one, the periodic
table on another, this computer's live readings on a third. Each of those is a
**dashboard**. Which dashboard goes on which monitor is a **profile**, and
Hikari picks the profile that matches the monitors plugged in.

## The dashboards

| Id | Shows |
|---|---|
| `main-hud` | The HUD: the voice orb, the clock and the conversation |
| `minimal-clock` | A large clock, the date and a ruler of the day |
| `periodic-table` | All 118 elements by family, with one in detail (the element of the day, then the rest in turn) |
| `earth` | "Earth": the planet turning, with day and night and the Sun and Moon overhead; the season and daylight where you are; the Moon's phase; the planets where they are today and where to look for them tonight. Beneath it, the time in 38 cities from Honolulu to Auckland, west to east, each in 24-hour and 12-hour time, with where you are in the middle. All worked out offline from the time and your location |
| `today` | The date, today's headlines, this day in history and what people are reading, from Wikipedia; and your day so far (what you asked, what played, timers and reminders) |
| `system` | This computer: what it is, and live readings of the processor, memory, graphics, power, network, disks, sensors and the busiest programs, taken once a second while it is on screen |

Each fills the monitor it is on, and draws in the colours of the theme set in
`hikari.toml` (or its own `theme`). Change the theme and every dashboard
follows.

To look at one, say "show me the periodic table", "open the earth
dashboard", "switch to today" or "show me my system", and "go back" for the
HUD. From a terminal:

```bash
hikari dashboards                  # what there is, built in and your own
hikari dashboards show system      # in place of the HUD
hikari dashboards back
```

With no profile, Hikari behaves as it always has: the main HUD opens on the
monitor your mouse pointer is on.

## Finding your monitors

```bash
hikari monitors            # each monitor, the names it answers to, what it shows
hikari monitors identify   # a big number and name on every screen for a few seconds
```

Or say "Hikari, identify monitors" or "what's on my screens".

Monitors are numbered from left to right. Each one also answers to where it
is (`left`, `right`, `middle`, `top`, `bottom`), `laptop` for a built-in
panel, `external` for the main external one, `primary`, any name you give it,
part of its make and model ("the gigabyte"), its connector (`DP-1`) and its
id. The id comes from the monitor's EDID, so a monitor keeps its layout
whichever port you plug it into.

```bash
hikari monitors name 2 big      # now "the big screen" works too
```

## Putting dashboards on monitors

```bash
hikari dashboards                                  # what there is
hikari monitors assign minimal clock on left       # put one on a monitor
hikari monitors assign system external
hikari monitors remove system                      # take one away
hikari monitors clear 2                            # take everything off monitor 2
```

By voice: "put the minimal clock on the left screen", "add the earth dashboard
to the left screen", "add a periodic table to monitor 2", "remove the system
dashboard", "clear the laptop screen".

A dashboard is on one monitor at a time, so putting it somewhere moves it.
A monitor holds one full-screen dashboard, one docked dashboard per edge and
any number of windowed ones. Putting a full-screen dashboard on a monitor
replaces the full-screen one already there, and Hikari tells you which.

Each change is saved straight away in `~/.config/hikari/monitors.toml`, in the
profile in use. If no profile matches the monitors connected now, Hikari
makes one (named `desk` for two or more monitors, `laptop` for the laptop
screen alone) holding what is on screen, then changes that.

## Profiles

```bash
hikari monitors save presenting    # the layout now, for these monitors
hikari monitors profile desk       # use one by hand
hikari monitors profile auto       # go back to choosing automatically
```

By voice: "save this layout as presenting", "switch to the desk profile",
"automatic layout".

Hikari chooses a profile by itself whenever the monitors change:

1. The first profile whose `monitors` are exactly the ones connected.
   Saving a profile puts it first, so the newest one for a set of monitors wins.
2. Otherwise a profile for a bigger set that includes all of them: unplug the
   external monitor and the `desk` profile still applies, with its dashboards
   moved to the screens that are left.
3. Otherwise none: the main HUD on the monitor under the pointer.

A profile picked by hand lasts until the monitors change.

### Plugging and unplugging

- **A monitor you have used before** gets its layout back.
- **A new monitor** gets a notice on that screen with its number and what to
  say to use it. Hikari remembers monitors it has seen (in
  `~/.local/state/hikari/seen-monitors.txt`), so it asks once.
- **Unplugging a monitor** moves its dashboards to the others. The one that
  can have the voice goes to the monitor under the pointer (or the primary
  one), replacing a full-screen dashboard there if it must; the rest go where
  there is room, and come back when the monitor does. A notice says what moved.
- **When the profile changes** because the monitors did, a notice says which.

## The voice

Only one dashboard shows the live orb and what you say at a time. While the
HUD is open, that is the full-screen dashboard (the main HUD), on the monitor
under the pointer when there is a choice, else the primary one. While it is
hidden, a dashboard that stays up (a sidebar with an orb, say) takes over. Other orbs
rest. "Switch monitors", "move to the left monitor" and `hikari move` move the
dashboard with the voice, swapping it with the full-screen dashboard on the
other monitor; this lasts until the monitors change or you choose a profile.

If no dashboard in a layout can have the voice (no orb), Hikari adds the main
HUD on the monitor under the pointer, so it always has somewhere to answer.

## monitors.toml

```toml
[names]
"GBT-273E-h93c1f187" = "big"

[[profile]]
name = "desk"
monitors = ["laptop", "big"]       # the exact set this profile is for

[profile.dashboards]
big = "main-hud"                   # one dashboard...
laptop = ["system", "sidebar"]     # ...or several (sidebar: one of your own)
```

Monitors in a profile can be written any way `hikari monitors` lists:
`left`, `2`, `laptop`, a name from `[names]`, a connector or an id. Ids are
the safest, since `left` depends on what else is plugged in. Hikari writes ids
when it saves.

## Writing a dashboard

Dashboards live in `~/.config/hikari/dashboards/`, one file each; the file
name is the dashboard's id. A file with the same name as a built-in one
replaces it. Changes apply as soon as you save. Removing a dashboard is deleting its file.

A dashboard is a grid with widgets placed on it. The grid is stretched over
the whole monitor (or the sidebar, panel or window), so the same file fills a
laptop screen and a 4K monitor alike.

```toml
# ~/.config/hikari/dashboards/desk.toml
name = "Desk"
description = "The time, this computer and the sky"
mode = "fullscreen"      # fullscreen, sidebar, panel or windowed
show = "always"          # with-hud (only while the HUD is open) or always
grid = [12, 8]           # columns and rows

[[widgets]]
kind = "header"
at = [0, 0]              # column, row, from 0
size = [12, 1]           # columns, rows

[[widgets]]
kind = "clock"
at = [0, 1]
size = [6, 3]

[[widgets]]
kind = "cpu"
at = [6, 1]
size = [6, 3]

[[widgets]]
kind = "globe"
at = [0, 4]
size = [6, 4]

[[widgets]]
kind = "world-clocks"
at = [6, 4]
size = [6, 4]
settings = { cities = "Europe/London, Asia/Tokyo, America/New_York" }
```

| Setting | Default | |
|---|---|---|
| `name` | the id | What Hikari calls it, and what "show me the …" answers to |
| `description` | none | One line for `hikari dashboards` |
| `mode` | `fullscreen` | `fullscreen` covers the monitor; `sidebar` and `panel` dock to an edge; `windowed` is an ordinary window |
| `edge` | `right` for sidebars, `bottom` for panels | `left`, `right`, `top` or `bottom` |
| `size` | 380 (sidebar), 240 (panel), 1280 (window) | Pixels on a 1080p monitor, scaled with the monitor; the window is 16:9 |
| `show` | `with-hud` | `always` keeps it up while the HUD is hidden |
| `theme` | the one in `hikari.toml` | Any theme id |
| `orb` | `false` | Whether it can have the voice (it also needs an `orb` widget, or `layout = "core"`) |
| `layout` | `grid` | `core` draws the full HUD instead of widgets |
| `grid` | `[12, 8]` | Columns and rows |
| `widgets` | none | `kind`, `at = [column, row]`, `size = [columns, rows]` (default `[1, 1]`) and `settings`, for the widgets that take any |

### Widgets

`hikari dashboards --widgets` lists them all with what each shows:

| Group | Widgets |
|---|---|
| Time and voice | `clock`, `date`, `greeting`, `day`, `orb`, `transcript`, `suggestions`, `screen`, `header`, `world-clocks` |
| The elements | `periodic-table`, `element` |
| The planet and the sky | `globe`, `earth`, `moon`, `solar-system`, `planets` |
| Today | `today`, `news`, `on-this-day`, `most-read`, `your-day` |
| This computer | `machine`, `cpu`, `memory`, `storage`, `network`, `sensors`, `power`, `graphics`, `processes` |

Every widget draws itself in the theme's colours and scales to the cell it is
given: give a widget more room and it shows more (more cores, more history,
more headlines). Widgets that need readings (this computer, the sky, today's
news) only take them while they are on screen.

The built-in dashboards are in `crates/hikari-core/data/dashboards/`, and two
more to copy are in `crates/hikari-core/data/examples/dashboards/`: a
`sidebar` that docks to the edge of a screen with the time and a small orb,
and a `voice-panel` along the bottom. To use one, copy it to
`~/.config/hikari/dashboards/`.

`hikari-shell --preview --dashboard system` shows a dashboard without the
service (add `--size 380x1080` for a sidebar, `--theme nebula` for another
theme, `--overlay identify` or `--overlay toast` for the notices).

Mistakes in a file are listed by `hikari status` and `hikari monitors`, and
that file is left out until fixed. A widget whose `kind` Hikari does not know,
or that does not fit the grid, is left out and the rest of the dashboard
shows.

### Adding a widget to Hikari

For people changing Hikari's code: a widget is a line in
`crates/hikari-core/src/widgets.rs` (its name, a summary and the data it
needs) and a file in `crates/hikari-ui/src/widgets/` that draws it, registered
in that folder's `REGISTRY`. A test checks that the two lists agree. Widgets
draw with the theme's colours only, so a new widget follows every theme.

### Today's news, and privacy

The `today` dashboard reads Wikipedia's daily feed (headlines, this day in
history, most read) once a day while one of those widgets is on screen. The
request names only the date and the language. Your own day comes from a log
Hikari keeps on this computer for 14 days, in
`~/.local/state/hikari/day/`. Either can be switched off:

```toml
# ~/.config/hikari/hikari.toml
[today]
online = false     # no Wikipedia; the widgets say so
log = false        # no log of your day
language = "de"    # which Wikipedia; empty follows your language
```

The globe's coastlines come from [Natural Earth](https://www.naturalearthdata.com)
(public domain). The positions of the Sun, the Moon and the planets are
worked out on this computer.

## Limits

- **X11** places every kind of dashboard. Sidebars and panels are docks:
  on every workspace and above other windows. One that is always shown
  reserves its edge so maximised windows keep clear, but only on an outer
  edge of the desktop: the window-manager standard measures reserved space
  from the edges of the whole desktop, so an edge between two monitors cannot
  be reserved without blocking the monitor beyond it. While the HUD is open
  over a monitor, its docked dashboards step aside.
- **Wayland** shows one dashboard, the one with the voice, on the output the
  compositor chooses. Placing a surface on a chosen output and docking to an
  edge need the layer-shell protocol, which comes in a later phase; until
  then, profiles still choose what that one dashboard is.
