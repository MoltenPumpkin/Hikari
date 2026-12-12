# Configuration

Hikari follows the XDG base-directory specification:

| Path | Contents |
|---|---|
| `~/.config/hikari/` | Your configuration and overrides |
| `~/.cache/hikari/profile.toml` | The last detection result (safe to delete) |
| `~/.local/share/hikari/` | Models and databases |
| `~/.local/state/hikari/` | Logs and history |

Each honours its `XDG_*_HOME` variable.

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
