//! Monitors: identity from EDID, geometry from the display server.
//!
//! The kernel's DRM connectors (`/sys/class/drm/cardN-CONNECTOR`) give every
//! connected monitor's EDID even without a display connection. X11 (RandR) or
//! Wayland (`wl_output` + `xdg_output`) adds position, current mode and scale.

use crate::edid::{Edid, vendor_name};
use crate::host::Host;
use crate::wayland::WaylandOutput;
use crate::x11::X11Output;
use hikari_core::profile::Monitor;

/// A connected DRM connector.
#[derive(Debug, Clone, PartialEq)]
pub struct Connector {
    pub name: String,
    pub enabled: bool,
    pub edid: Vec<u8>,
    /// First (preferred) mode from the `modes` file.
    pub preferred: Option<(u32, u32)>,
}

pub fn drm_connectors(host: &Host) -> Vec<Connector> {
    host.list("/sys/class/drm")
        .into_iter()
        .filter_map(|entry| {
            let (card, name) = entry.split_once('-')?;
            if !card.starts_with("card") || card[4..].is_empty() || !card[4..].chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let base = format!("/sys/class/drm/{entry}");
            if host.read_trim(format!("{base}/status")).as_deref() != Some("connected") {
                return None;
            }
            let preferred = host.read(format!("{base}/modes")).and_then(|m| {
                let (w, h) = m.lines().next()?.split_once('x')?;
                Some((w.parse().ok()?, h.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()?))
            });
            Some(Connector {
                name: name.to_string(),
                enabled: host.read_trim(format!("{base}/enabled")).as_deref() != Some("disabled"),
                edid: host.read_bytes(format!("{base}/edid")).unwrap_or_default(),
                preferred,
            })
        })
        .collect()
}

fn is_internal(connector: &str) -> bool {
    ["eDP", "LVDS", "DSI", "DPI"].iter().any(|p| connector.starts_with(p))
}

/// X11 drivers name connectors differently (`DP-1`, `DP1`, `DisplayPort-0`);
/// compare loosely when EDIDs are unavailable.
fn same_connector(a: &str, b: &str) -> bool {
    let norm = |s: &str| -> String {
        s.replace("DisplayPort", "DP")
            .replace("HDMI-A", "HDMI")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_uppercase()
    };
    norm(a) == norm(b)
}

fn from_edid(m: &mut Monitor, edid: Option<&Edid>, pnp_ids: Option<&str>) {
    if let Some(e) = edid {
        m.id = e.stable_id();
        m.make = vendor_name(&e.vendor_code, pnp_ids);
        m.model = e.name.clone().unwrap_or_else(|| format!("{:04X}", e.product));
        m.serial = e.serial();
        if m.width_mm == 0 {
            m.width_mm = e.width_mm;
            m.height_mm = e.height_mm;
        }
        if m.width_px == 0
            && let Some((w, h, r)) = e.preferred
        {
            (m.width_px, m.height_px, m.refresh_mhz) = (w, h, r);
        }
    }
}

/// An identifier for a monitor without a readable EDID (virtual displays,
/// some docks): it can only be tied to its connector.
fn fallback_id(m: &Monitor) -> String {
    let clean = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>();
    let parts: Vec<String> = [clean(&m.make), clean(&m.model)]
        .into_iter()
        .filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("unknown"))
        .collect();
    if parts.is_empty() {
        format!("noedid-{}", clean(&m.connector))
    } else {
        format!("{}-{}", parts.join("-"), clean(&m.connector))
    }
}

/// Merge the DRM view with whatever the display server reported.
pub fn merge(
    connectors: &[Connector],
    x11: Option<&[X11Output]>,
    wayland: Option<&[WaylandOutput]>,
    x11_scale: Option<f64>,
    pnp_ids: Option<&str>,
) -> Vec<Monitor> {
    let mut monitors = Vec::new();

    if let Some(outputs) = wayland.filter(|o| !o.is_empty()) {
        for o in outputs {
            let conn = connectors.iter().find(|c| c.name == o.name);
            let edid = conn.and_then(|c| Edid::parse(&c.edid));
            let (x, y) = o.logical.map(|(x, y, _, _)| (x, y)).unwrap_or(o.geometry_pos);
            let mut m = Monitor {
                connector: o.name.clone(),
                make: o.make.clone(),
                model: o.model.clone(),
                internal: is_internal(&o.name),
                enabled: true,
                width_px: o.mode_width,
                height_px: o.mode_height,
                refresh_mhz: o.refresh_mhz,
                x,
                y,
                scale: o.scale(),
                width_mm: o.width_mm,
                height_mm: o.height_mm,
                ..Default::default()
            };
            from_edid(&mut m, edid.as_ref(), pnp_ids);
            monitors.push(m);
        }
    } else if let Some(outputs) = x11.filter(|o| !o.is_empty()) {
        for o in outputs {
            let conn = connectors
                .iter()
                .find(|c| !o.edid.is_empty() && c.edid.get(..128) == o.edid.get(..128))
                .or_else(|| connectors.iter().find(|c| same_connector(&c.name, &o.name)));
            let edid = Edid::parse(&o.edid).or_else(|| conn.and_then(|c| Edid::parse(&c.edid)));
            let connector = conn.map(|c| c.name.clone()).unwrap_or_else(|| o.name.clone());
            let mut m = Monitor {
                internal: is_internal(&connector),
                connector,
                enabled: true,
                primary: o.primary,
                width_px: o.width,
                height_px: o.height,
                refresh_mhz: o.refresh_mhz,
                x: o.x,
                y: o.y,
                width_mm: o.width_mm,
                height_mm: o.height_mm,
                ..Default::default()
            };
            from_edid(&mut m, edid.as_ref(), pnp_ids);
            m.scale = x11_scale.unwrap_or_else(|| auto_scale(&m));
            monitors.push(m);
        }
    } else {
        // No display connection (a TTY, or running over SSH): report what the kernel knows.
        for c in connectors {
            let mut m = Monitor {
                connector: c.name.clone(),
                internal: is_internal(&c.name),
                enabled: c.enabled,
                ..Default::default()
            };
            if let Some((w, h)) = c.preferred {
                (m.width_px, m.height_px) = (w, h);
            }
            from_edid(&mut m, Edid::parse(&c.edid).as_ref(), pnp_ids);
            m.scale = auto_scale(&m);
            monitors.push(m);
        }
    }

    for m in &mut monitors {
        if m.id.is_empty() {
            m.id = fallback_id(m);
        }
    }
    // Two identical monitors without serial numbers would share an ID; keep them apart.
    let ids: Vec<String> = monitors.iter().map(|m| m.id.clone()).collect();
    for (i, m) in monitors.iter_mut().enumerate() {
        if ids.iter().filter(|id| **id == ids[i]).count() > 1 {
            m.id = format!("{}@{}", m.id, m.connector);
        }
    }
    // Wayland and bare DRM have no "primary"; use the monitor at the layout origin.
    if !monitors.iter().any(|m| m.primary)
        && let Some(first) = monitors.iter_mut().min_by_key(|m| (m.y, m.x, m.connector.clone()))
    {
        first.primary = true;
    }
    monitors.sort_by_key(|m| (m.y, m.x, m.connector.clone()));
    monitors
}

/// A HiDPI guess when the desktop does not state a scale: 2x at 190+ DPI on tall screens.
pub fn auto_scale(m: &Monitor) -> f64 {
    match m.dpi() {
        Some(dpi) if dpi >= 190.0 && m.height_px >= 1200 => 2.0,
        _ => 1.0,
    }
}

fn interface_schema(desktop: Option<&str>) -> Option<&'static str> {
    match desktop {
        Some("cinnamon") => Some("org.cinnamon.desktop.interface"),
        Some("gnome" | "budgie" | "unity" | "pantheon") => Some("org.gnome.desktop.interface"),
        Some("mate") => Some("org.mate.interface"),
        _ => None,
    }
}

fn gsettings_number(host: &Host, schema: &str, key: &str) -> Option<f64> {
    host.run("gsettings", &["get", schema, key])?.split_whitespace().last()?.parse::<f64>().ok()
}

/// The desktop's text-scaling factor (Accessibility > Text size), 1.0 when unset.
pub fn text_scale(host: &Host, desktop: Option<&str>) -> f64 {
    let Some(schema) = interface_schema(desktop) else { return 1.0 };
    gsettings_number(host, schema, "text-scaling-factor").filter(|f| *f > 0.0).unwrap_or(1.0)
}

/// The global X11 user-interface scale the desktop applies.
///
/// On X11, Cinnamon and GNOME set `Xft.dpi` to 96 × UI scale × text scale,
/// so the text-scaling factor is divided back out: a 1.25 text size on a
/// 1x desktop is not a 1.25x interface.
pub fn x11_global_scale(host: &Host, desktop: Option<&str>, xft_dpi: Option<f64>) -> Option<f64> {
    let schema = interface_schema(desktop);
    let key = if desktop == Some("mate") { "window-scaling-factor" } else { "scaling-factor" };
    if let Some(factor) = schema.and_then(|s| gsettings_number(host, s, key)).filter(|f| *f > 0.0) {
        return Some(factor);
    }
    if let Some(s) = host.env("GDK_SCALE").and_then(|v| v.parse::<f64>().ok()).filter(|f| *f > 0.0) {
        return Some(s);
    }
    let text = text_scale(host, desktop);
    xft_dpi.map(|d| ((d / 96.0 / text) * 4.0).round() / 4.0).filter(|s| (*s - 1.0).abs() > f64::EPSILON)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edid::tests::sample;
    use crate::host::FakeRunner;
    use crate::host::fixture::Fixture;

    fn laptop_and_4k() -> (Vec<Connector>, Vec<u8>, Vec<u8>) {
        let panel = sample("BOE", 0x0BCA, None, "NE135A1M-NY1");
        let dell = sample("DEL", 0x41A8, Some("7XYZ123"), "DELL U2723QE");
        let conns = vec![
            Connector { name: "eDP-1".into(), enabled: true, edid: panel.clone(), preferred: Some((2880, 1920)) },
            Connector { name: "DP-3".into(), enabled: true, edid: dell.clone(), preferred: Some((3840, 2160)) },
        ];
        (conns, panel, dell)
    }

    #[test]
    fn reads_drm_connectors() {
        let fx = Fixture::new()
            .file("sys/class/drm/card1-eDP-1/status", "connected\n")
            .file("sys/class/drm/card1-eDP-1/enabled", "enabled\n")
            .file("sys/class/drm/card1-eDP-1/modes", "2256x1504\n1920x1200\n")
            .file("sys/class/drm/card1-eDP-1/edid", sample("BOE", 0x0BCA, None, "NE135FBM-N41"))
            .file("sys/class/drm/card1-DP-1/status", "disconnected\n")
            .dir("sys/class/drm/card1")
            .dir("sys/class/drm/renderD128");
        let conns = drm_connectors(&fx.host(&[]));
        assert_eq!(conns.len(), 1);
        assert_eq!(conns[0].name, "eDP-1");
        assert_eq!(conns[0].preferred, Some((2256, 1504)));
        let mons = merge(&conns, None, None, None, None);
        assert_eq!(mons[0].make, "BOE");
        assert!(mons[0].internal && mons[0].primary);
    }

    #[test]
    fn x11_outputs_matched_by_edid_despite_driver_names() {
        let (conns, panel, dell) = laptop_and_4k();
        let outs = vec![
            X11Output {
                name: "eDP".into(),
                primary: false,
                x: 0,
                y: 0,
                width: 2880,
                height: 1920,
                refresh_mhz: 120_000,
                width_mm: 285,
                height_mm: 190,
                edid: panel,
            },
            X11Output {
                name: "DisplayPort-2".into(),
                primary: true,
                x: 2880,
                y: 0,
                width: 3840,
                height: 2160,
                refresh_mhz: 60_000,
                width_mm: 600,
                height_mm: 340,
                edid: dell,
            },
        ];
        let mons = merge(&conns, Some(&outs), None, Some(2.0), None);
        assert_eq!(mons.len(), 2);
        let dell = mons.iter().find(|m| m.connector == "DP-3").unwrap();
        assert_eq!(dell.id, "DEL-41A8-7XYZ123");
        assert_eq!(dell.make, "Dell");
        assert_eq!(dell.model, "DELL U2723QE");
        assert!(dell.primary && !dell.internal);
        assert_eq!(dell.scale, 2.0);
        let panel = mons.iter().find(|m| m.internal).unwrap();
        assert_eq!(panel.connector, "eDP-1");
        assert_eq!(panel.refresh_mhz, 120_000);
    }

    #[test]
    fn wayland_outputs_with_fractional_scale() {
        let (conns, _, _) = laptop_and_4k();
        let outs = vec![WaylandOutput {
            name: "eDP-1".into(),
            make: "BOE".into(),
            model: "0x0BCA".into(),
            mode_width: 2880,
            mode_height: 1920,
            refresh_mhz: 120_000,
            integer_scale: 2,
            logical: Some((0, 0, 1920, 1280)),
            ..Default::default()
        }];
        let mons = merge(&conns, None, Some(&outs), None, None);
        assert_eq!(mons[0].scale, 1.5);
        assert_eq!(mons[0].model, "NE135A1M-NY1");
        assert!(mons[0].id.starts_with("BOE-0BCA-h"));
    }

    #[test]
    fn identical_monitors_without_serials_get_distinct_ids() {
        let e = sample("AOC", 0x2402, None, "24G2");
        let conns = vec![
            Connector { name: "DP-1".into(), enabled: true, edid: e.clone(), preferred: None },
            Connector { name: "DP-2".into(), enabled: true, edid: e, preferred: None },
        ];
        let mons = merge(&conns, None, None, None, None);
        assert_ne!(mons[0].id, mons[1].id);
        assert!(mons[0].id.ends_with("@DP-1") || mons[0].id.ends_with("@DP-2"));
    }

    #[test]
    fn x11_scale_sources() {
        let fx = Fixture::new().bin("gsettings");
        let runner =
            FakeRunner::default().with("gsettings get org.cinnamon.desktop.interface scaling-factor", "uint32 2\n");
        let host = fx.host_with(&[], runner);
        assert_eq!(x11_global_scale(&host, Some("cinnamon"), None), Some(2.0));

        let auto =
            FakeRunner::default().with("gsettings get org.cinnamon.desktop.interface scaling-factor", "uint32 0\n");
        let host = fx.host_with(&[], auto);
        assert_eq!(x11_global_scale(&host, Some("cinnamon"), Some(144.0)), Some(1.5));
        assert_eq!(x11_global_scale(&host, Some("cinnamon"), Some(96.0)), None);

        // Text size 1.25 on a 1x desktop gives Xft.dpi 120: that is not a 1.25x interface.
        let text = FakeRunner::default()
            .with("gsettings get org.cinnamon.desktop.interface scaling-factor", "uint32 0\n")
            .with("gsettings get org.cinnamon.desktop.interface text-scaling-factor", "1.25\n");
        let host = fx.host_with(&[], text);
        assert_eq!(x11_global_scale(&host, Some("cinnamon"), Some(120.0)), None);
        assert_eq!(text_scale(&host, Some("cinnamon")), 1.25);
    }
}
