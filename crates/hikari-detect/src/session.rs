//! Display server, desktop environment and compositor capabilities.

use crate::host::Host;
use crate::wayland::WaylandProbe;
use crate::x11::X11Probe;
use hikari_core::profile::{DisplayServer, SessionInfo, WaylandSupport};

/// Desktop and compositor names Hikari knows how to integrate with.
const KNOWN_DESKTOPS: &[&str] = &[
    "cinnamon",
    "gnome",
    "kde",
    "xfce",
    "mate",
    "lxqt",
    "lxde",
    "budgie",
    "cosmic",
    "pantheon",
    "unity",
    "deepin",
    "enlightenment",
    "hyprland",
    "sway",
    "niri",
    "river",
    "wayfire",
    "labwc",
    "i3",
    "bspwm",
    "awesome",
    "openbox",
    "qtile",
    "xmonad",
    "dwm",
    "herbstluftwm",
    "icewm",
    "fluxbox",
    "gamescope",
];

/// Turn `XDG_CURRENT_DESKTOP`-style names into one canonical lowercase name.
pub fn normalize_desktop(raw: &str) -> Option<String> {
    let parts: Vec<String> = raw
        .split(':')
        .map(|p| {
            let p = p.trim().to_ascii_lowercase();
            let p = p.strip_prefix("x-").unwrap_or(&p).to_string();
            match p.as_str() {
                "plasma" | "kde-plasma" | "plasmawayland" => "kde".into(),
                "gnome-classic" | "gnome-flashback" | "ubuntu" | "zorin" | "pop" => "gnome".into(),
                "budgie-desktop" => "budgie".into(),
                "lxqt-session" => "lxqt".into(),
                "cinnamon2d" => "cinnamon".into(),
                _ => p,
            }
        })
        .filter(|p| !p.is_empty())
        .collect();
    // Prefer the most specific known entry: "Budgie:GNOME" is Budgie, "ubuntu:GNOME" is GNOME.
    parts
        .iter()
        .find(|p| KNOWN_DESKTOPS.contains(&p.as_str()) && p.as_str() != "gnome")
        .or_else(|| parts.iter().find(|p| KNOWN_DESKTOPS.contains(&p.as_str())))
        .or(parts.first())
        .cloned()
}

/// The desktop from the environment alone.
pub fn desktop_from_env(host: &Host) -> Option<String> {
    if host.env("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        return Some("hyprland".into());
    }
    if host.env("NIRI_SOCKET").is_some() {
        return Some("niri".into());
    }
    if host.env("SWAYSOCK").is_some() {
        return Some("sway".into());
    }
    if let Some(d) = host.env("XDG_CURRENT_DESKTOP").and_then(normalize_desktop) {
        return Some(d);
    }
    if let Some(d) = host.env("XDG_SESSION_DESKTOP").or(host.env("DESKTOP_SESSION")).and_then(normalize_desktop) {
        return Some(d);
    }
    if host.env("KDE_FULL_SESSION").is_some() {
        return Some("kde".into());
    }
    if host.env("I3SOCK").is_some() {
        return Some("i3".into());
    }
    None
}

/// The display server the session runs on, from the environment.
pub fn display_server_from_env(host: &Host) -> DisplayServer {
    match host.env("XDG_SESSION_TYPE") {
        Some("wayland") => return DisplayServer::Wayland,
        Some("x11") => return DisplayServer::X11,
        Some("tty") if host.env("WAYLAND_DISPLAY").is_none() && host.env("DISPLAY").is_none() => {
            return DisplayServer::Tty;
        }
        _ => {}
    }
    if host.env("WAYLAND_DISPLAY").is_some() {
        DisplayServer::Wayland
    } else if host.env("DISPLAY").is_some() {
        DisplayServer::X11
    } else if host.env("XDG_SESSION_TYPE").is_some() {
        DisplayServer::Tty
    } else {
        DisplayServer::Unknown
    }
}

/// Whether a D-Bus session bus is reachable.
pub fn has_session_bus(host: &Host) -> bool {
    host.env("DBUS_SESSION_BUS_ADDRESS").is_some()
        || host.env("XDG_RUNTIME_DIR").is_some_and(|d| host.exists(format!("{d}/bus")))
}

/// Combine the environment with live probe results.
pub fn build_session(host: &Host, wayland: Option<&WaylandProbe>, x11: Option<&X11Probe>) -> SessionInfo {
    let mut display_server = display_server_from_env(host);
    if display_server == DisplayServer::Unknown || display_server == DisplayServer::Tty {
        if wayland.is_some() {
            display_server = DisplayServer::Wayland;
        } else if x11.is_some() {
            display_server = DisplayServer::X11;
        }
    }
    let wayland_support = wayland.map(|w| support_from_globals(&w.globals)).unwrap_or_default();
    let window_manager = x11.and_then(|x| x.wm_name.clone());
    let desktop = desktop_from_env(host).or_else(|| window_manager.as_deref().and_then(normalize_desktop));
    let text_scale = crate::monitors::text_scale(host, desktop.as_deref());
    SessionInfo {
        compositing: match display_server {
            DisplayServer::Wayland => true,
            _ => x11.is_some_and(|x| x.compositing),
        },
        display_server,
        desktop,
        window_manager,
        x11_available: x11.is_some(),
        dbus_session: has_session_bus(host),
        text_scale,
        wayland: wayland_support,
    }
}

/// Which optional protocols a compositor offers, from its global interface names.
pub fn support_from_globals(globals: &[String]) -> WaylandSupport {
    let has = |name: &str| globals.iter().any(|g| g == name);
    let mut globals: Vec<String> = globals.to_vec();
    globals.sort();
    globals.dedup();
    WaylandSupport {
        layer_shell: has("zwlr_layer_shell_v1"),
        idle_notify: has("ext_idle_notifier_v1"),
        foreign_toplevel: has("ext_foreign_toplevel_list_v1") || has("zwlr_foreign_toplevel_manager_v1"),
        gamma_control: has("zwlr_gamma_control_manager_v1"),
        fractional_scale: has("wp_fractional_scale_manager_v1"),
        blur: has("ext_background_effect_manager_v1") || has("org_kde_kwin_blur_manager"),
        globals,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fixture::Fixture;

    #[test]
    fn desktop_names() {
        assert_eq!(normalize_desktop("X-Cinnamon").as_deref(), Some("cinnamon"));
        assert_eq!(normalize_desktop("ubuntu:GNOME").as_deref(), Some("gnome"));
        assert_eq!(normalize_desktop("Budgie:GNOME").as_deref(), Some("budgie"));
        assert_eq!(normalize_desktop("KDE").as_deref(), Some("kde"));
        assert_eq!(normalize_desktop("Hyprland").as_deref(), Some("hyprland"));
        assert_eq!(normalize_desktop("SomethingNew").as_deref(), Some("somethingnew"));
        assert_eq!(normalize_desktop(""), None);
    }

    #[test]
    fn cinnamon_x11_session() {
        let fx = Fixture::new();
        let host = fx.host(&[("XDG_SESSION_TYPE", "x11"), ("DISPLAY", ":0"), ("XDG_CURRENT_DESKTOP", "X-Cinnamon")]);
        let s = build_session(&host, None, None);
        assert_eq!(s.display_server, DisplayServer::X11);
        assert_eq!(s.desktop.as_deref(), Some("cinnamon"));
        assert!(!s.wayland.layer_shell);
    }

    #[test]
    fn compositor_env_signatures_win() {
        let fx = Fixture::new();
        let host = fx.host(&[
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("HYPRLAND_INSTANCE_SIGNATURE", "abc"),
            ("XDG_CURRENT_DESKTOP", "Hyprland"),
        ]);
        assert_eq!(desktop_from_env(&host).as_deref(), Some("hyprland"));
        assert_eq!(display_server_from_env(&host), DisplayServer::Wayland);
    }

    #[test]
    fn protocol_support_from_globals() {
        let globals: Vec<String> =
            ["wl_compositor", "zwlr_layer_shell_v1", "ext_idle_notifier_v1", "zwlr_foreign_toplevel_manager_v1"]
                .iter()
                .map(std::string::ToString::to_string)
                .collect();
        let s = support_from_globals(&globals);
        assert!(s.layer_shell && s.idle_notify && s.foreign_toplevel);
        assert!(!s.gamma_control && !s.blur);

        let gnome: Vec<String> = vec!["wl_compositor".into(), "xdg_wm_base".into()];
        assert!(!support_from_globals(&gnome).layer_shell);
    }
}
