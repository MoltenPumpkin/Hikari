//! A short-lived X11 connection: window manager, compositing and RandR monitors.

use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};

/// What the X server told us.
#[derive(Debug, Clone, Default)]
pub struct X11Probe {
    pub wm_name: Option<String>,
    pub compositing: bool,
    /// `Xft.dpi` from the resource database, when set.
    pub xft_dpi: Option<f64>,
    pub outputs: Vec<X11Output>,
}

/// An active RandR output.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct X11Output {
    pub name: String,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32,
    pub width_mm: u32,
    pub height_mm: u32,
    pub edid: Vec<u8>,
}

/// Connect to `$DISPLAY` and read what Hikari needs.
pub fn probe(display: Option<&str>) -> Option<X11Probe> {
    let (conn, screen_num) = x11rb::connect(display).ok()?;
    let root = conn.setup().roots.get(screen_num)?.root;
    let atom = |name: &str| conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok().map(|r| r.atom);

    let wm_name = (|| {
        let check = atom("_NET_SUPPORTING_WM_CHECK")?;
        let reply = conn.get_property(false, root, check, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?;
        let wm: Window = reply.value32()?.next()?;
        let utf8 = atom("UTF8_STRING")?;
        let name_atom = atom("_NET_WM_NAME")?;
        let reply = conn.get_property(false, wm, name_atom, utf8, 0, 256).ok()?.reply().ok()?;
        let s = String::from_utf8_lossy(&reply.value).trim().to_string();
        (!s.is_empty()).then_some(s)
    })();

    let compositing = atom(&format!("_NET_WM_CM_S{screen_num}"))
        .and_then(|a| conn.get_selection_owner(a).ok()?.reply().ok())
        .is_some_and(|r| r.owner != 0);

    let xft_dpi = conn
        .get_property(false, root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, 0, 1 << 16)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| parse_xft_dpi(&String::from_utf8_lossy(&r.value)));

    let outputs = randr_outputs(&conn, root, &atom).unwrap_or_default();
    Some(X11Probe { wm_name, compositing, xft_dpi, outputs })
}

/// Find `Xft.dpi` in an X resource database string.
pub fn parse_xft_dpi(resources: &str) -> Option<f64> {
    resources
        .lines()
        .find_map(|l| l.strip_prefix("Xft.dpi:"))
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|d| *d > 0.0)
}

fn randr_outputs(conn: &impl Connection, root: Window, atom: &dyn Fn(&str) -> Option<u32>) -> Option<Vec<X11Output>> {
    let version = conn.randr_query_version(1, 5).ok()?.reply().ok()?;
    if (version.major_version, version.minor_version) < (1, 3) {
        return None;
    }
    let resources = conn.randr_get_screen_resources_current(root).ok()?.reply().ok()?;
    let primary = conn.randr_get_output_primary(root).ok()?.reply().ok().map(|r| r.output).unwrap_or(0);
    let edid_atom = atom("EDID");
    let mut out = Vec::new();
    for &output in &resources.outputs {
        let Some(info) =
            conn.randr_get_output_info(output, resources.config_timestamp).ok().and_then(|c| c.reply().ok())
        else {
            continue;
        };
        if info.crtc == 0 {
            continue;
        }
        let Some(crtc) =
            conn.randr_get_crtc_info(info.crtc, resources.config_timestamp).ok().and_then(|c| c.reply().ok())
        else {
            continue;
        };
        let refresh_mhz = resources
            .modes
            .iter()
            .find(|m| m.id == crtc.mode)
            .map(|m| {
                let total = u64::from(m.htotal) * u64::from(m.vtotal);
                (u64::from(m.dot_clock) * 1000).checked_div(total).unwrap_or(0) as u32
            })
            .unwrap_or(0);
        let edid = edid_atom
            .and_then(|a| conn.randr_get_output_property(output, a, AtomEnum::ANY, 0, 256, false, false).ok())
            .and_then(|c| c.reply().ok())
            .map(|r| r.data)
            .unwrap_or_default();
        out.push(X11Output {
            name: String::from_utf8_lossy(&info.name).into_owned(),
            primary: output == primary,
            x: i32::from(crtc.x),
            y: i32::from(crtc.y),
            width: u32::from(crtc.width),
            height: u32::from(crtc.height),
            refresh_mhz,
            width_mm: info.mm_width,
            height_mm: info.mm_height,
            edid,
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xft_dpi() {
        assert_eq!(parse_xft_dpi("Xft.antialias:\t1\nXft.dpi:\t192\n"), Some(192.0));
        assert_eq!(parse_xft_dpi("Xcursor.size: 24\n"), None);
    }
}
