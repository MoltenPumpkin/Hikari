# The boot sequence

When Hikari starts with your computer, it plays a short boot sequence across
your monitors: a chime, a grid drawing out on every screen, the orb assembling
where the voice is, a quick self-test, and a greeting. The whole sequence is a
file you can change: which animations play, on which monitors, what is said,
what is checked, and what runs.

Press **Esc** or say **"skip"** to skip it. Hikari carries on starting either
way, and a sequence that goes wrong never stops Hikari from starting: the
problem is logged and listed by `hikari boot`.

## When it plays

```toml
# ~/.config/hikari/hikari.toml
[boot]
when = "startup"   # startup, daily, always or never
sound = true       # its chime and sounds
speak = true       # its words aloud (they are shown either way)
```

| `when` | Plays |
|---|---|
| `startup` (the default) | The first time Hikari starts after the computer does |
| `daily` | The first time Hikari starts each day |
| `always` | Every time Hikari starts |
| `never` | Only when you ask for it |

```bash
hikari boot                     # when it plays, which file, how it went last time
hikari boot --preview           # play it now
hikari boot --preview --example morning   # play a built-in example
hikari boot --validate          # check ~/.config/hikari/boot.toml
hikari boot --validate my.toml  # or any file
hikari boot --skip              # skip one that is playing
hikari boot --example minimal   # print an example, to start from
hikari boot --variables         # what templates, conditions and scripts can read
```

`hikari-shell --preview --boot default` shows a sequence in a window without
the service, looping (`--boot minimal`, `--boot path/to/boot.toml`; add
`--boot-other` to see what a monitor without the voice shows).

## Your own sequence

```bash
hikari boot --example default > ~/.config/hikari/boot.toml
```

`~/.config/hikari/boot.toml` replaces the built-in sequence. Hikari checks it
as soon as you save it and tells you if it has a mistake; it never plays a
file with errors (the built-in one plays instead only if you remove yours).

There are four to start from, all in `crates/hikari-boot/data/`:

| Example | |
|---|---|
| `default` | The chime and a grid on every monitor; the orb on the voice's monitor and the name on the others; display, audio, network and voice checks; a greeting, longer the first time today |
| `minimal` | The chime, the name on every monitor, a greeting |
| `diagnostics` | A glitch, a scan over every other monitor, rings and live processor and memory widgets on the voice's, all ten checks, and a warning if the battery is low |
| `morning` | The orb and rings, and a script that greets you differently at the weekend, early in the morning and late at night |

A sequence is a list of steps, run one after another:

```toml
name = "Mine"
description = "A chime, the logo, and hello."

[[step]]
type = "play_sound"
sound = "boot"

[[step]]
type = "play_animation"
name = "logo"
duration = 2
monitors = "all"

[[step]]
type = "speak"
text = "{greeting}, {name}."
```

## Steps

| `type` | Fields | Does |
|---|---|---|
| `play_animation` | `name` (default `orb`), `duration` (seconds, default 2) | Plays an animation (below) |
| `play_sound` | `sound`, or `file` (a WAV) | Plays a sound (below); does not wait for it |
| `speak` | `text`, `wait` (default `true`) | Says `text`, shown as a caption; with `wait = false` the next step starts at once |
| `show_text` | `text`, `style`, `duration` | Shows text: `style` is `title` (the default), `subtitle`, `line` or `caption`. Without `duration` it stays until the sequence ends |
| `typewriter` | `text`, `style` (default `line`), `speed` (letters a second, default 40), `duration` | Types text out; the next step starts when it has finished |
| `reveal_widget` | `widget`, `place`, `transition`, `duration` | Shows a dashboard widget (any from `hikari dashboards --widgets`) with live data: `place` is `center` (the default), `left`, `right`, `top`, `bottom` or `full`; `transition` is `fade` (the default), `slide`, `flicker` or `expand` |
| `run_check` | `check`, `label` | Runs a check (below) and lists it with OK, WARN or FAIL |
| `run_command` | `say`, `speak` (default `false`) | Runs a Hikari command, as if you had typed it: `say = "play my focus playlist"`. Its answer is shown, and spoken with `speak = true`. A command that needs confirming asks first, as always |
| `run_script` | `code`, or `file` | Runs a Rhai script (below) |
| `wait` | `seconds` | Waits |
| `if` | `when`, `then`, `else` | Runs `then` if the condition holds, else `else` |
| `parallel` | `steps` | Runs its steps at the same time, and finishes when they all have |

Steps inside `if` and `parallel` are written as sub-tables:

```toml
[[step]]
type = "parallel"

  [[step.steps]]
  type = "play_sound"
  sound = "boot"

  [[step.steps]]
  type = "play_animation"
  name = "grid"
  duration = 1.2

[[step]]
type = "if"
when = "on_battery && battery_percent < 20"

  [[step.then]]
  type = "speak"
  text = "Battery at {battery_percent} percent."

  [[step.else]]
  type = "speak"
  text = "All systems ready."
```

### Monitors

Any step can say where it shows with `monitors`, one name or a list:

| | |
|---|---|
| `"all"` | Every monitor |
| `"voice"` (or `"main"`) | The monitor the voice is on |
| `"others"` | Every monitor but that one |
| `"primary"` | The primary monitor |
| anything else | A monitor by any name `hikari monitors` lists: `"left"`, `"2"`, `"laptop"`, `"DP-1"`, a name you gave it |

Without `monitors`, animations play on every monitor and everything else
shows on the voice's monitor. Steps inside `parallel` and `if` inherit the
`monitors` of the step around them. A name that matches no monitor connected
now is passed over.

### Animations

| | |
|---|---|
| `orb` | The orb assembling from its rings |
| `rings` | Rings drawing themselves around the centre, with turning ticks |
| `scan` | A scan line sweeping down over a grid |
| `grid` | A grid drawing outward from the centre |
| `glitch` | A burst of flicker and offset bars |
| `logo` | HIKARI, letter by letter, with a rule drawing under it |

Every animation is drawn in the colours of your theme.

### Sounds

`boot` (the chime), `blip`, `done`, `wake`, `error` and `alert`, or
`file = "sounds/hello.wav"` for your own (relative to `~/.config/hikari/`).
With `[boot] sound = false` none of them play.

### Checks

| | Passes when |
|---|---|
| `network` | There is a network route out of this computer |
| `internet` | A DNS lookup works (nothing else is sent) |
| `audio` | There is a sound server to play through |
| `microphone` | There is a microphone to listen with |
| `voice` | The speech engine is installed |
| `display` | The monitors are known |
| `disk` | The home drive has space free |
| `memory` | There is memory free |
| `battery` | The battery has charge, or the computer is on mains power |
| `temperature` | The processor is not hot |

A check that fails is shown and noted; the sequence carries on.

## Templates

Text in `speak`, `show_text`, `typewriter` and `run_command` can use
variables in braces: `"{greeting}, {name}. It's {time}."`. `{{` and `}}` are
literal braces. `hikari boot --variables` lists every variable with an
example:

| Variable | |
|---|---|
| `name` | Your first name |
| `greeting` | Good morning, afternoon or evening |
| `time`, `date` | The time and date, in your locale's style |
| `hour`, `minute` | Numbers: 0–23 and 0–59 |
| `time_of_day` | `morning` (5–12), `afternoon` (12–17), `evening` (17–22) or `night` |
| `day_of_week` | `monday` … `sunday` |
| `weekend` | Saturday or Sunday |
| `first_boot_today` | This is the first boot sequence today |
| `on_battery`, `battery_percent` | Running on battery; the charge, or -1 without a battery |
| `monitor_count` | Monitors connected |
| `network_up` | There is a network route out |
| `hostname`, `version` | This computer's name; Hikari's version |
| `weather_summary`, `calendar_next` | Empty for now; filled once the weather and calendar arrive |

## Conditions

`when` in an `if` step is a small expression over the same variables:

```toml
when = "first_boot_today"
when = "time_of_day == \"morning\" && !weekend"
when = "monitor_count > 1"
when = "on_battery && battery_percent < 20"
when = "day_of_week == \"friday\" || hour >= 18"
```

## Scripts

A `run_script` step runs a [Rhai](https://rhai.rs) script, written in place
with `code = '''…'''` or kept in a file with `file = "boot.rhai"` (relative to
`~/.config/hikari/`). The script reads the variables above and lines up steps
with these functions, which run in order once the script has finished:

| | |
|---|---|
| `speak(text)` | Say something |
| `show(text)`, `show(text, style)` | Show text (`title`, `subtitle`, `line` or `caption`) |
| `typewriter(text)` | Type text out |
| `command(words)` | Run a Hikari command |
| `wait(seconds)` | Wait |
| `sound(name)` | Play a sound |
| `animation(name, seconds)` | Play an animation |
| `reveal(widget)` | Show a widget |
| `check(name)` | Run a check |

```rhai
if weekend {
    speak(`${greeting}, ${name}. It's the weekend.`);
} else if hour < 7 {
    speak(`You're up early, ${name}.`);
} else {
    speak(`${greeting}, ${name}. It's ${time}.`);
}
if on_battery && battery_percent < 30 {
    show(`BATTERY ${battery_percent}%`, "line");
    sound("alert");
}
```

Scripts are sandboxed: they cannot read or write files, reach the network or
start programs (except through `command`, which runs Hikari's own commands),
and each run is stopped if it takes too long.

## Mistakes

`hikari boot --validate` lists every mistake with its line:

```text
boot.toml:4: error: unknown step type "wiat" (did you mean "wait"?); use one of play_animation, …
boot.toml:7: error: `when`: there is no variable `on_batery` (did you mean `on_battery`?)
boot.toml:15: warning: `speed` does nothing in a play_animation step; it is ignored
boot.toml: 2 errors, 1 warning
```

A misspelled field name (`duraton`) is an error too. Errors in a script are
given at their line in `boot.toml`. A file with errors
does not play (Hikari says so when it starts); warnings are shown but the
sequence plays. Problems while it plays, such as a check that fails or a
command that does not work, are listed by `hikari boot` afterwards, and in
the log.
