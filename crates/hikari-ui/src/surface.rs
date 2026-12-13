//! Where each window goes on its monitor, in X screen pixels.

use hikari_core::dashboard::{Dashboard, Edge, Mode};
use hikari_core::ipc::Screen;
use hikari_display::x11::{Rect, Side};

/// The window for dashboard `d` on `s`. Sizes in dashboards are logical
/// pixels; `scale` (the desktop's text scale on X11) turns them into pixels.
pub fn rect(d: &Dashboard, s: &Screen, scale: f32) -> Rect {
    let px = |v: u32| (v as f32 * scale.max(0.5)).round() as u32;
    let (sw, sh) = (s.width_px, s.height_px);
    match d.mode {
        Mode::Fullscreen => Rect { x: s.x, y: s.y, width: sw, height: sh },
        Mode::Sidebar | Mode::Panel => {
            let across = if matches!(d.edge, Edge::Left | Edge::Right) { sw } else { sh };
            let n = px(d.size).clamp(1, across.max(1));
            match d.edge {
                Edge::Left => Rect { x: s.x, y: s.y, width: n, height: sh },
                Edge::Right => Rect { x: s.x + (sw - n) as i32, y: s.y, width: n, height: sh },
                Edge::Top => Rect { x: s.x, y: s.y, width: sw, height: n },
                Edge::Bottom => Rect { x: s.x, y: s.y + (sh - n) as i32, width: sw, height: n },
            }
        }
        Mode::Windowed => {
            let w = px(d.size).min(sw * 9 / 10).max(1);
            let h = (w * 9 / 16).min(sh * 9 / 10).max(1);
            centered(s, w, h)
        }
    }
}

/// A `w` × `h` rectangle in the middle of `s`.
pub fn centered(s: &Screen, w: u32, h: u32) -> Rect {
    let (w, h) = (w.min(s.width_px.max(1)), h.min(s.height_px.max(1)));
    Rect { x: s.x + ((s.width_px - w) / 2) as i32, y: s.y + ((s.height_px - h) / 2) as i32, width: w, height: h }
}

/// Toast number `slot` (0 at the top) in the top right corner of `s`.
pub fn toast(s: &Screen, slot: usize, scale: f32) -> Rect {
    let px = |v: f32| (v * scale.max(0.5)).round() as u32;
    let (w, h, gap) = (px(440.0).min(s.width_px), px(118.0), px(24.0));
    Rect {
        x: s.x + s.width_px.saturating_sub(w + gap) as i32,
        y: s.y + (gap + slot as u32 * (h + px(12.0))) as i32,
        width: w,
        height: h,
    }
}

pub fn side(edge: Edge) -> Side {
    match edge {
        Edge::Left => Side::Left,
        Edge::Right => Side::Right,
        Edge::Top => Side::Top,
        Edge::Bottom => Side::Bottom,
    }
}

/// Whether a window at `rect` docked on `side` touches the outer edge of the
/// whole desktop. EWMH measures reserved space from those edges, so space
/// reserved on an edge between two monitors would cover the next monitor too.
pub fn outer_edge(rect: Rect, side: Side, screens: &[Screen]) -> bool {
    if screens.is_empty() {
        return true;
    }
    let right = |x: i32, w: u32| x + w as i32;
    match side {
        Side::Left => screens.iter().map(|s| s.x).min() == Some(rect.x),
        Side::Top => screens.iter().map(|s| s.y).min() == Some(rect.y),
        Side::Right => screens.iter().map(|s| right(s.x, s.width_px)).max() == Some(right(rect.x, rect.width)),
        Side::Bottom => screens.iter().map(|s| right(s.y, s.height_px)).max() == Some(right(rect.y, rect.height)),
    }
}

/// Two screens cover the same pixels.
pub fn same_place(a: &Screen, b: &Screen) -> bool {
    (a.x, a.y, a.width_px, a.height_px) == (b.x, b.y, b.width_px, b.height_px)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_core::dashboard::Dashboards;

    fn screen() -> Screen {
        Screen {
            id: "GBT".into(),
            connector: "DP-1".into(),
            label: "Gigabyte M27UP".into(),
            internal: false,
            primary: true,
            x: 1920,
            y: 0,
            width_px: 3840,
            height_px: 2160,
            scale: 1.0,
            refresh_mhz: 60_000,
        }
    }

    #[test]
    fn docked_windows_hug_their_edge() {
        let all = Dashboards::from_sources(&hikari_core::dashboard::examples());
        let s = screen();
        // 380 logical pixels at a text scale of 2.
        let r = rect(all.get("sidebar").unwrap(), &s, 2.0);
        assert_eq!(r, Rect { x: 1920 + 3840 - 760, y: 0, width: 760, height: 2160 });
        let r = rect(all.get("voice-panel").unwrap(), &s, 1.0);
        assert_eq!(r, Rect { x: 1920, y: 2160 - 260, width: 3840, height: 260 });
        assert_eq!(rect(all.get("main-hud").unwrap(), &s, 1.0), Rect { x: 1920, y: 0, width: 3840, height: 2160 });
        // The right edge of the right monitor is an outer edge; the left monitor's is not.
        let mut laptop = s.clone();
        (laptop.x, laptop.width_px) = (0, 1920);
        let both = [laptop.clone(), s.clone()];
        assert!(outer_edge(r, Side::Bottom, &both));
        let side = rect(all.get("sidebar").unwrap(), &laptop, 1.0);
        assert!(!outer_edge(side, Side::Right, &both));
        assert!(outer_edge(rect(all.get("sidebar").unwrap(), &s, 1.0), Side::Right, &both));
        let t = toast(&s, 1, 1.0);
        assert_eq!((t.x, t.y, t.width), (1920 + 3840 - 464, 24 + 130, 440));
    }
}
