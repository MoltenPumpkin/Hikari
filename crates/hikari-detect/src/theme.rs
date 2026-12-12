//! Light/dark preference, accent colour and desktop theme names.

use crate::host::Host;
use hikari_core::profile::{ColorScheme, ThemeInfo};

/// Values read from the `org.freedesktop.appearance` portal namespace.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PortalAppearance {
    /// 0 = no preference, 1 = dark, 2 = light.
    pub color_scheme: Option<u32>,
    /// sRGB components in 0..=1; out-of-range values mean "unset".
    pub accent: Option<(f64, f64, f64)>,
}

/// Turn an RGB triple in 0..=1 into `#rrggbb`.
pub fn hex_color((r, g, b): (f64, f64, f64)) -> Option<String> {
    let ok = |c: f64| (0.0..=1.0).contains(&c);
    (ok(r) && ok(g) && ok(b)).then(|| {
        let c = |v: f64| (v * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}", c(r), c(g), c(b))
    })
}

fn scheme_from_name(name: &str) -> ColorScheme {
    if name.to_ascii_lowercase().contains("dark") { ColorScheme::Dark } else { ColorScheme::Light }
}

/// Read a GTK theme name from `gsettings` for the given desktop.
fn gsettings(host: &Host, desktop: Option<&str>, key: &str) -> Option<String> {
    let schema = match desktop {
        Some("cinnamon") => "org.cinnamon.desktop.interface",
        Some("mate") => "org.mate.interface",
        _ => "org.gnome.desktop.interface",
    };
    let v = host.run("gsettings", &["get", schema, key])?;
    let v = v.trim().trim_matches('\'').to_string();
    (!v.is_empty()).then_some(v)
}

fn ini_value(text: &str, key: &str) -> Option<String> {
    text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_string())
}

pub fn detect_theme(host: &Host, desktop: Option<&str>, portal: Option<PortalAppearance>) -> ThemeInfo {
    let gtk_theme = gsettings(host, desktop, "gtk-theme")
        .or_else(|| host.env("GTK_THEME").map(|t| t.split(':').next().unwrap_or(t).to_string()));
    let icon_theme = gsettings(host, desktop, "icon-theme");
    let home = host.env("HOME").unwrap_or("/root").to_string();
    let config = host.env("XDG_CONFIG_HOME").map(str::to_string).unwrap_or_else(|| format!("{home}/.config"));

    let mut info = ThemeInfo { gtk_theme: gtk_theme.clone(), icon_theme, ..ThemeInfo::default() };

    if let Some(p) = &portal {
        info.accent = p.accent.and_then(hex_color);
        match p.color_scheme {
            Some(1) => (info.color_scheme, info.source) = (ColorScheme::Dark, "xdg-desktop-portal".into()),
            Some(2) => (info.color_scheme, info.source) = (ColorScheme::Light, "xdg-desktop-portal".into()),
            _ => {}
        }
        if info.source == "xdg-desktop-portal" {
            return info;
        }
    }

    // GNOME 42+ stores the preference directly.
    if matches!(desktop, Some("gnome" | "budgie" | "unity" | "pantheon"))
        && let Some(cs) = gsettings(host, desktop, "color-scheme")
        && cs != "default"
    {
        info.color_scheme = if cs.contains("dark") { ColorScheme::Dark } else { ColorScheme::Light };
        info.source = "gsettings color-scheme".into();
        return info;
    }

    if desktop == Some("kde")
        && let Some(scheme) = host.read(format!("{config}/kdeglobals")).and_then(|t| ini_value(&t, "ColorScheme"))
    {
        info.color_scheme = scheme_from_name(&scheme);
        info.source = "kdeglobals".into();
        return info;
    }

    if let Some(t) = &gtk_theme {
        info.color_scheme = scheme_from_name(t);
        info.source = "gtk theme name".into();
        return info;
    }

    if let Some(settings) = host.read(format!("{config}/gtk-3.0/settings.ini")) {
        if ini_value(&settings, "gtk-application-prefer-dark-theme").as_deref().is_some_and(|v| v == "1" || v == "true")
        {
            info.color_scheme = ColorScheme::Dark;
        } else if let Some(name) = ini_value(&settings, "gtk-theme-name") {
            info.color_scheme = scheme_from_name(&name);
            info.gtk_theme = Some(name);
        }
        info.source = "gtk-3.0/settings.ini".into();
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::FakeRunner;
    use crate::host::fixture::Fixture;

    #[test]
    fn portal_wins() {
        let fx = Fixture::new();
        let t = detect_theme(
            &fx.host(&[]),
            None,
            Some(PortalAppearance { color_scheme: Some(1), accent: Some((0.2, 0.6, 1.0)) }),
        );
        assert_eq!(t.color_scheme, ColorScheme::Dark);
        assert_eq!(t.accent.as_deref(), Some("#3399ff"));
        assert_eq!(t.source, "xdg-desktop-portal");
    }

    #[test]
    fn cinnamon_theme_name() {
        let fx = Fixture::new().bin("gsettings");
        let runner = FakeRunner::default()
            .with("gsettings get org.cinnamon.desktop.interface gtk-theme", "'Mint-Y-Dark-Aqua'\n")
            .with("gsettings get org.cinnamon.desktop.interface icon-theme", "'Mint-Y-Sand'\n");
        let t = detect_theme(&fx.host_with(&[], runner), Some("cinnamon"), Some(PortalAppearance::default()));
        assert_eq!(t.color_scheme, ColorScheme::Dark);
        assert_eq!(t.gtk_theme.as_deref(), Some("Mint-Y-Dark-Aqua"));
        assert_eq!(t.icon_theme.as_deref(), Some("Mint-Y-Sand"));
    }

    #[test]
    fn kde_and_gtk_ini_fallbacks() {
        let fx = Fixture::new().file("home/ada/.config/kdeglobals", "[General]\nColorScheme=BreezeLight\n");
        let t = detect_theme(&fx.host(&[("HOME", "/home/ada")]), Some("kde"), None);
        assert_eq!(t.color_scheme, ColorScheme::Light);

        let fx = Fixture::new()
            .file("home/ada/.config/gtk-3.0/settings.ini", "[Settings]\ngtk-application-prefer-dark-theme=1\n");
        let t = detect_theme(&fx.host(&[("HOME", "/home/ada")]), Some("i3"), None);
        assert_eq!(t.color_scheme, ColorScheme::Dark);
    }

    #[test]
    fn invalid_accent_ignored() {
        assert_eq!(hex_color((-1.0, 0.0, 0.0)), None);
        assert_eq!(hex_color((1.0, 1.0, 1.0)).as_deref(), Some("#ffffff"));
    }
}
