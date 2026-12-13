# Monitors and dashboards

Hikari can show something on every monitor: the full HUD on one, a clock on
another, a sidebar down the edge of a third. Each of those is a **dashboard**.
Which dashboard goes on which monitor is a **profile**, and Hikari picks the
profile that matches the monitors plugged in.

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
hikari monitors assign sidebar external
hikari monitors remove sidebar                     # take one away
hikari monitors clear 2                            # take everything off monitor 2
```

By voice: "put the minimal clock on the left screen", "show the sidebar on
monitor 2", "remove the voice panel", "clear the laptop screen".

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
hidden, a dashboard that stays up (a sidebar, say) takes over. Other orbs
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
laptop = ["minimal-clock", "sidebar"]   # ...or several
```

Monitors in a profile can be written any way `hikari monitors` lists:
`left`, `2`, `laptop`, a name from `[names]`, a connector or an id. Ids are
the safest, since `left` depends on what else is plugged in. Hikari writes ids
when it saves.

## Writing a dashboard

Dashboards live in `~/.config/hikari/dashboards/`, one file each; the file
name is the dashboard's id. A file with the same name as a built-in one
replaces it. Changes apply as soon as you save.

```toml
# ~/.config/hikari/dashboards/desk-clock.toml
name = "Desk clock"
mode = "windowed"        # fullscreen, sidebar, panel or windowed
size = 800               # sidebar width, panel height or window width, in logical pixels
show = "always"          # with-hud (only while the HUD is open) or always
theme = "phosphor"       # optional; the HUD's theme otherwise
orb = true               # whether this dashboard may have the voice
grid = [4, 3]            # columns and rows
widgets = [
  { kind = "clock", at = [0, 0], size = [4, 2] },
  { kind = "screen", at = [0, 2], size = [4, 1] },
]
```

| Setting | Default | |
|---|---|---|
| `name` | the id | What Hikari calls it |
| `mode` | `fullscreen` | `fullscreen` covers the monitor; `sidebar` and `panel` dock to an edge; `windowed` is an ordinary window |
| `edge` | `right` for sidebars, `bottom` for panels | `left`, `right`, `top` or `bottom` |
| `size` | 380 (sidebar), 240 (panel), 1280 (window) | Logical pixels; the window is 16:9 |
| `show` | `with-hud` | `always` keeps it up while the HUD is hidden |
| `theme` | the HUD's | Any theme id |
| `orb` | `false` | Whether it can have the voice (it also needs an `orb` widget, or `layout = "core"`) |
| `layout` | `grid` | `core` draws the full HUD instead of widgets |
| `grid` | `[12, 8]` | Columns and rows |
| `widgets` | none | `kind`, `at = [column, row]` from 0, and `size = [columns, rows]` (default `[1, 1]`) |

Widgets:

| Kind | Shows |
|---|---|
| `clock` | The time, scaled to fill its cell, with seconds or AM/PM beside it |
| `date` | The date |
| `greeting` | "Good evening" and your name |
| `day` | A ruler of the day with a marker at now |
| `orb` | The voice orb; with room below it, the state, the level bars and the caption |
| `transcript` | What was said, newest at the bottom |
| `suggestions` | Commands that match what you are saying |
| `screen` | The monitor's name, connector and resolution |

The built-in dashboards are `main-hud`, `minimal-clock`, `sidebar` and
`voice-panel`; their files are in `crates/hikari-core/data/dashboards/` as
examples. `hikari-shell --preview --dashboard sidebar --size 380x1080` shows
one without the service (`--overlay identify` or `--overlay toast` shows the
notices).

Mistakes in a file are listed by `hikari status` and `hikari monitors`, and
that file is left out until fixed.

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
