//! Choosing monitors and placing Hikari's windows on them.
//!
//! Phase 2 covers one surface: the fullscreen Core HUD on one chosen monitor.
//! Multi-monitor dashboards, profiles and layer-shell surfaces come in phase 4.

pub mod x11;

use hikari_core::ipc::Screen;
use hikari_core::profile::Monitor;

/// The outcome of resolving the `ui.monitor` setting.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice<'a> {
    pub monitor: Option<&'a Monitor>,
    /// Set when the setting named a monitor that is not connected.
    pub warning: Option<String>,
}

/// Whether `wanted` asks for the monitor under the mouse pointer.
pub fn follows_cursor(wanted: &str) -> bool {
    matches!(wanted.trim().to_ascii_lowercase().as_str(), "cursor" | "pointer" | "mouse")
}

/// Pick a monitor for `wanted`: `primary`, `internal`, `external`, a monitor id,
/// a connector (`DP-1`) or part of a make and model (`M27UP`). Matching ignores
/// case. Unknown or disconnected names fall back to the primary monitor, as does
/// `cursor`, which the UI resolves itself each time the HUD opens.
pub fn choose<'a>(monitors: &'a [Monitor], wanted: &str) -> Choice<'a> {
    let enabled: Vec<&Monitor> = monitors.iter().filter(|m| m.enabled).collect();
    let primary = enabled.iter().copied().find(|m| m.primary).or_else(|| enabled.first().copied());
    let largest =
        |list: &[&'a Monitor]| list.iter().copied().max_by_key(|m| u64::from(m.width_px) * u64::from(m.height_px));
    let wanted = wanted.trim();
    let found = match wanted.to_ascii_lowercase().as_str() {
        "" | "primary" | "cursor" | "pointer" | "mouse" => primary,
        "internal" | "laptop" | "built-in" => enabled.iter().copied().find(|m| m.internal).or(primary),
        "external" => {
            let external: Vec<&Monitor> = enabled.iter().copied().filter(|m| !m.internal).collect();
            external.iter().copied().find(|m| m.primary).or_else(|| largest(&external)).or(primary)
        }
        "largest" => largest(&enabled),
        _ => {
            let by = |f: &dyn Fn(&Monitor) -> bool| enabled.iter().copied().find(|m| f(m));
            let hit = by(&|m| m.id.eq_ignore_ascii_case(wanted))
                .or_else(|| by(&|m| m.connector.eq_ignore_ascii_case(wanted)))
                .or_else(|| by(&|m| label(m).to_ascii_lowercase().contains(&wanted.to_ascii_lowercase())));
            if hit.is_none() {
                return Choice {
                    monitor: primary,
                    warning: Some(format!("ui.monitor = \"{wanted}\" is not connected; using the primary monitor")),
                };
            }
            hit
        }
    };
    Choice { monitor: found, warning: None }
}

/// "Gigabyte M27UP", falling back to the connector.
pub fn label(m: &Monitor) -> String {
    let known = |s: &str| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("unknown");
    let parts: Vec<&str> = [m.make.as_str(), m.model.as_str()].into_iter().filter(|s| known(s)).collect();
    if parts.is_empty() { m.connector.clone() } else { parts.join(" ") }
}

/// The UI's view of every enabled monitor.
pub fn screens(monitors: &[Monitor]) -> Vec<Screen> {
    monitors.iter().filter(|m| m.enabled).map(screen).collect()
}

/// The screen containing the point (`x`, `y`), in the same coordinates.
pub fn screen_at(screens: &[Screen], x: i32, y: i32) -> Option<&Screen> {
    screens.iter().find(|s| {
        x >= s.x
            && y >= s.y
            && i64::from(x) < i64::from(s.x) + i64::from(s.width_px)
            && i64::from(y) < i64::from(s.y) + i64::from(s.height_px)
    })
}

/// The UI's view of a monitor.
pub fn screen(m: &Monitor) -> Screen {
    Screen {
        id: m.id.clone(),
        connector: m.connector.clone(),
        label: label(m),
        internal: m.internal,
        x: m.x,
        y: m.y,
        width_px: m.width_px,
        height_px: m.height_px,
        scale: if m.scale > 0.0 { m.scale } else { 1.0 },
        refresh_mhz: m.refresh_mhz,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitors() -> Vec<Monitor> {
        vec![
            Monitor {
                id: "BOE-0D56-hd372e29d".into(),
                connector: "eDP-1".into(),
                make: "BOE".into(),
                model: "NV122WUM-N42".into(),
                internal: true,
                enabled: true,
                width_px: 1920,
                height_px: 1200,
                ..Default::default()
            },
            Monitor {
                id: "GBT-273E-h93c1f187".into(),
                connector: "DP-1".into(),
                make: "Gigabyte".into(),
                model: "M27UP".into(),
                enabled: true,
                primary: true,
                x: 1920,
                width_px: 3840,
                height_px: 2160,
                ..Default::default()
            },
            Monitor { id: "off".into(), connector: "HDMI-A-1".into(), enabled: false, ..Default::default() },
        ]
    }

    fn pick(wanted: &str) -> (String, bool) {
        let ms = monitors();
        let c = choose(&ms, wanted);
        (c.monitor.map(|m| m.connector.clone()).unwrap_or_default(), c.warning.is_some())
    }

    #[test]
    fn pointer() {
        assert!(follows_cursor("Cursor") && follows_cursor(" mouse ") && !follows_cursor("primary"));
        assert_eq!(pick("cursor"), ("DP-1".into(), false));
        let ss = screens(&monitors());
        assert_eq!(ss.len(), 2);
        assert_eq!(screen_at(&ss, 10, 10).map(|s| s.connector.as_str()), Some("eDP-1"));
        assert_eq!(screen_at(&ss, 1920, 0).map(|s| s.connector.as_str()), Some("DP-1"));
        assert_eq!(screen_at(&ss, 5759, 2159).map(|s| s.connector.as_str()), Some("DP-1"));
        assert_eq!(screen_at(&ss, 5760, 0), None);
        assert_eq!(screen_at(&ss, 100, 1500), None);
    }

    #[test]
    fn keywords() {
        assert_eq!(pick("primary"), ("DP-1".into(), false));
        assert_eq!(pick(""), ("DP-1".into(), false));
        assert_eq!(pick("internal"), ("eDP-1".into(), false));
        assert_eq!(pick("external"), ("DP-1".into(), false));
        assert_eq!(pick("largest"), ("DP-1".into(), false));
    }

    #[test]
    fn names_ids_and_models() {
        assert_eq!(pick("edp-1"), ("eDP-1".into(), false));
        assert_eq!(pick("BOE-0D56-hd372e29d"), ("eDP-1".into(), false));
        assert_eq!(pick("m27up"), ("DP-1".into(), false));
    }

    #[test]
    fn unknown_and_disabled_fall_back_with_a_warning() {
        assert_eq!(pick("HDMI-A-1"), ("DP-1".into(), true));
        assert_eq!(pick("nowhere"), ("DP-1".into(), true));
    }

    #[test]
    fn labels_skip_unknown_names() {
        let m = Monitor {
            connector: "HEADLESS-1".into(),
            make: "Unknown".into(),
            model: "Unknown".into(),
            ..Default::default()
        };
        assert_eq!(label(&m), "HEADLESS-1");
        let m =
            Monitor { connector: "DP-1".into(), make: "Gigabyte".into(), model: String::new(), ..Default::default() };
        assert_eq!(label(&m), "Gigabyte");
    }

    #[test]
    fn without_a_primary_the_first_enabled_monitor_is_used() {
        let mut ms = monitors();
        ms[1].primary = false;
        assert_eq!(choose(&ms, "primary").monitor.unwrap().connector, "eDP-1");
        assert!(choose(&[], "primary").monitor.is_none());
    }
}
