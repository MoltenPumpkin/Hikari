//! Placing windows on one monitor under X11, using EWMH hints: fullscreen,
//! docked to an edge (sidebars and panels), or simply moved.
//!
//! The window is moved onto the monitor first, so window managers that do not
//! know `_NET_WM_FULLSCREEN_MONITORS` still fullscreen it on the right screen.

use hikari_core::ipc::Screen;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask, MapState, PropMode, Window,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_SUPPORTED,
        _NET_WM_STATE,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_FULLSCREEN_MONITORS,
        _NET_WM_BYPASS_COMPOSITOR,
        _NET_ACTIVE_WINDOW,
        _NET_WM_STATE_STICKY,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_STRUT,
        _NET_WM_STRUT_PARTIAL,
        _NET_WM_DESKTOP,
    }
}

const NET_WM_STATE_REMOVE: u32 = 0;
const NET_WM_STATE_ADD: u32 = 1;
/// Source indication: a pager or other tool acting for the user.
const SOURCE_USER: u32 = 2;

/// Make `window` cover `screen`, above other windows, out of the taskbar, and focused.
pub fn place_fullscreen(window: u64, screen: &Screen) -> Result<(), String> {
    let (conn, screen_num) = RustConnection::connect(None).map_err(|e| format!("cannot open the X display: {e}"))?;
    place_on(&conn, screen_num, window as Window, screen).map_err(|e| format!("X11 placement failed: {e}"))
}

fn place_on(
    conn: &RustConnection,
    screen_num: usize,
    window: Window,
    screen: &Screen,
) -> Result<(), Box<dyn std::error::Error>> {
    let root = conn.setup().roots[screen_num].root;
    let atoms = Atoms::new(conn)?.reply()?;
    let supported: Vec<u32> = conn
        .get_property(false, root, atoms._NET_SUPPORTED, AtomEnum::ATOM, 0, 4096)?
        .reply()
        .ok()
        .and_then(|r| r.value32().map(std::iter::Iterator::collect))
        .unwrap_or_default();

    // Keep the compositor on for this window, so translucency still works when
    // it covers the whole monitor (Mutter and Muffin would otherwise unredirect it).
    conn.change_property32(PropMode::REPLACE, window, atoms._NET_WM_BYPASS_COMPOSITOR, AtomEnum::CARDINAL, &[2])?;

    let geometry =
        ConfigureWindowAux::new().x(screen.x).y(screen.y).width(screen.width_px.max(1)).height(screen.height_px.max(1));
    let state = [
        atoms._NET_WM_STATE_FULLSCREEN,
        atoms._NET_WM_STATE_ABOVE,
        atoms._NET_WM_STATE_SKIP_TASKBAR,
        atoms._NET_WM_STATE_SKIP_PAGER,
    ];

    // A window manager ignores state requests for a window it has not taken
    // charge of yet, and the window is often that new here. EWMH says to set
    // the initial state as a property before mapping instead, so do that, then
    // wait until the window manager has mapped it and ask again.
    let managed = || -> bool {
        conn.get_window_attributes(window)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|a| a.map_state == MapState::VIEWABLE)
    };
    if !managed() {
        conn.change_property32(PropMode::REPLACE, window, atoms._NET_WM_STATE, AtomEnum::ATOM, &state)?;
        conn.configure_window(window, &geometry)?;
        conn.flush()?;
        if !wait_for(Duration::from_secs(3), managed) {
            tracing::debug!("the window manager has not mapped the HUD yet; placing it anyway");
        }
    }
    // Move it onto the monitor first: window managers fullscreen a window on
    // the monitor it is on, and ignore moves once it is fullscreen.
    conn.configure_window(window, &geometry)?;

    let send = |kind: u32, data: [u32; 5]| -> Result<(), Box<dyn std::error::Error>> {
        let event = ClientMessageEvent::new(32, window, kind, data);
        conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, event)?;
        Ok(())
    };
    let request_state = || -> Result<(), Box<dyn std::error::Error>> {
        if supported.contains(&atoms._NET_WM_FULLSCREEN_MONITORS)
            && let Some(index) = xinerama_index(conn, root, screen)
        {
            send(atoms._NET_WM_FULLSCREEN_MONITORS, [index, index, index, index, SOURCE_USER])?;
        }
        send(atoms._NET_WM_STATE, [NET_WM_STATE_ADD, state[0], state[1], SOURCE_USER, 0])?;
        send(atoms._NET_WM_STATE, [NET_WM_STATE_ADD, state[2], state[3], SOURCE_USER, 0])?;
        conn.flush()?;
        Ok(())
    };
    request_state()?;
    send(atoms._NET_ACTIVE_WINDOW, [SOURCE_USER, x11rb::CURRENT_TIME, 0, 0, 0])?;
    conn.flush()?;

    // Check it took; ask once more if not (some window managers drop a request
    // that arrives while they are still setting the window up).
    let fullscreen = || -> bool {
        conn.get_property(false, window, atoms._NET_WM_STATE, AtomEnum::ATOM, 0, 64)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|mut v| v.any(|a| a == atoms._NET_WM_STATE_FULLSCREEN)))
            .unwrap_or(false)
    };
    if !wait_for(Duration::from_secs(1), fullscreen) {
        conn.configure_window(window, &geometry)?;
        request_state()?;
        if !wait_for(Duration::from_secs(1), fullscreen) {
            return Err("the window manager did not make the HUD fullscreen".into());
        }
    }

    // A window manager may have placed the window by its own rules (often on
    // the monitor with the focused window) and made it fullscreen there.
    // Leave fullscreen, move it, and go fullscreen again.
    let on_target = || -> bool {
        conn.translate_coordinates(window, root, 0, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|r| crate::screen_at(std::slice::from_ref(screen), r.dst_x.into(), r.dst_y.into()).is_some())
    };
    if !on_target() {
        send(atoms._NET_WM_STATE, [NET_WM_STATE_REMOVE, state[0], 0, SOURCE_USER, 0])?;
        conn.flush()?;
        wait_for(Duration::from_secs(1), || !fullscreen());
        conn.configure_window(window, &geometry)?;
        request_state()?;
        wait_for(Duration::from_secs(1), fullscreen);
        if !on_target() {
            tracing::debug!("the window manager kept the HUD off {}", screen.connector);
        }
    }
    Ok(())
}

/// A rectangle in X screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Which edge a docked window sits on, for the space it reserves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// Make `window` a dock at `rect`: on every workspace, above other windows,
/// out of the taskbar. With `reserve`, maximised windows keep clear of it
/// (`_NET_WM_STRUT_PARTIAL`); window managers may ignore space reserved on an
/// edge between two monitors.
pub fn place_docked(window: u64, rect: Rect, side: Side, reserve: bool) -> Result<(), String> {
    let (conn, screen_num) = RustConnection::connect(None).map_err(|e| format!("cannot open the X display: {e}"))?;
    dock_on(&conn, screen_num, window as Window, rect, side, reserve).map_err(|e| format!("X11 placement failed: {e}"))
}

fn dock_on(
    conn: &RustConnection,
    screen_num: usize,
    window: Window,
    rect: Rect,
    side: Side,
    reserve: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let root = conn.setup().roots[screen_num].root;
    let atoms = Atoms::new(conn)?.reply()?;
    let viewable = || -> bool {
        conn.get_window_attributes(window)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|a| a.map_state == MapState::VIEWABLE)
    };
    // The window type is read when the window is mapped, so take it off the
    // screen, set the type and hints, and map it again. The window manager
    // may still be mapping it the first time: wait for that first.
    wait_for(Duration::from_secs(3), viewable);
    conn.unmap_window(window)?;
    conn.flush()?;
    wait_for(Duration::from_secs(1), || !viewable());
    conn.change_property32(
        PropMode::REPLACE,
        window,
        atoms._NET_WM_WINDOW_TYPE,
        AtomEnum::ATOM,
        &[atoms._NET_WM_WINDOW_TYPE_DOCK],
    )?;
    let state = [
        atoms._NET_WM_STATE_ABOVE,
        atoms._NET_WM_STATE_STICKY,
        atoms._NET_WM_STATE_SKIP_TASKBAR,
        atoms._NET_WM_STATE_SKIP_PAGER,
    ];
    conn.change_property32(PropMode::REPLACE, window, atoms._NET_WM_STATE, AtomEnum::ATOM, &state)?;
    conn.change_property32(PropMode::REPLACE, window, atoms._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[0xFFFF_FFFF])?;
    conn.change_property32(PropMode::REPLACE, window, atoms._NET_WM_BYPASS_COMPOSITOR, AtomEnum::CARDINAL, &[2])?;
    if reserve {
        let g = conn.get_geometry(root)?.reply()?;
        let partial = strut(rect, side, i32::from(g.width), i32::from(g.height));
        conn.change_property32(PropMode::REPLACE, window, atoms._NET_WM_STRUT_PARTIAL, AtomEnum::CARDINAL, &partial)?;
        conn.change_property32(PropMode::REPLACE, window, atoms._NET_WM_STRUT, AtomEnum::CARDINAL, &partial[..4])?;
    } else {
        conn.delete_property(window, atoms._NET_WM_STRUT_PARTIAL)?;
        conn.delete_property(window, atoms._NET_WM_STRUT)?;
    }
    let geometry = ConfigureWindowAux::new().x(rect.x).y(rect.y).width(rect.width.max(1)).height(rect.height.max(1));
    conn.configure_window(window, &geometry)?;
    conn.map_window(window)?;
    conn.flush()?;
    if !wait_for(Duration::from_secs(3), viewable) {
        return Err("the window manager did not map the docked window".into());
    }
    // Some window managers place a newly mapped window by their own rules.
    conn.configure_window(window, &geometry)?;
    conn.flush()?;
    Ok(())
}

/// `_NET_WM_STRUT_PARTIAL` for a window at `rect` on `side`, measured from
/// the edges of the whole X screen (`root_w` × `root_h`).
pub fn strut(rect: Rect, side: Side, root_w: i32, root_h: i32) -> [u32; 12] {
    let (x0, y0) = (rect.x.max(0) as u32, rect.y.max(0) as u32);
    let (x1, y1) = ((rect.x + rect.width as i32 - 1).max(0) as u32, (rect.y + rect.height as i32 - 1).max(0) as u32);
    let mut v = [0u32; 12];
    match side {
        Side::Left => (v[0], v[4], v[5]) = ((rect.x + rect.width as i32).max(0) as u32, y0, y1),
        Side::Right => (v[1], v[6], v[7]) = ((root_w - rect.x).max(0) as u32, y0, y1),
        Side::Top => (v[2], v[8], v[9]) = ((rect.y + rect.height as i32).max(0) as u32, x0, x1),
        Side::Bottom => (v[3], v[10], v[11]) = ((root_h - rect.y).max(0) as u32, x0, x1),
    }
    v
}

/// Move and size an ordinary window once the window manager has mapped it.
pub fn place_window(window: u64, rect: Rect) -> Result<(), String> {
    let (conn, _) = RustConnection::connect(None).map_err(|e| format!("cannot open the X display: {e}"))?;
    let window = window as Window;
    let run = || -> Result<(), Box<dyn std::error::Error>> {
        let viewable = || {
            conn.get_window_attributes(window)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|a| a.map_state == MapState::VIEWABLE)
        };
        wait_for(Duration::from_secs(3), viewable);
        let geometry =
            ConfigureWindowAux::new().x(rect.x).y(rect.y).width(rect.width.max(1)).height(rect.height.max(1));
        conn.configure_window(window, &geometry)?;
        conn.flush()?;
        Ok(())
    };
    run().map_err(|e| format!("X11 placement failed: {e}"))
}

/// Poll `done` every 20 ms until it is true or `limit` passes.
fn wait_for(limit: Duration, done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The screen the mouse pointer is on, taken from `screens` when the pointer is
/// inside one of them, or else built from the X server's own monitor list (when
/// the cached layout is out of date).
pub fn screen_under_pointer(screens: &[Screen]) -> Result<Option<Screen>, String> {
    let (conn, screen_num) = RustConnection::connect(None).map_err(|e| format!("cannot open the X display: {e}"))?;
    let root = conn.setup().roots[screen_num].root;
    let err = |e: &dyn std::fmt::Display| format!("cannot read the pointer position: {e}");
    let p = conn.query_pointer(root).map_err(|e| err(&e))?.reply().map_err(|e| err(&e))?;
    let (x, y) = (i32::from(p.root_x), i32::from(p.root_y));
    if let Some(s) = crate::screen_at(screens, x, y) {
        return Ok(Some(s.clone()));
    }
    let monitors = conn.randr_get_monitors(root, true).map_err(|e| err(&e))?.reply().map_err(|e| err(&e))?.monitors;
    let live: Vec<Screen> = monitors
        .iter()
        .map(|m| {
            let name = conn
                .get_atom_name(m.name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                .unwrap_or_default();
            Screen {
                id: name.clone(),
                connector: name.clone(),
                label: name,
                internal: false,
                primary: m.primary,
                x: i32::from(m.x),
                y: i32::from(m.y),
                width_px: u32::from(m.width),
                height_px: u32::from(m.height),
                scale: 1.0,
                refresh_mhz: 0,
            }
        })
        .collect();
    Ok(crate::screen_at(&live, x, y).cloned())
}

/// The monitor's index in the RandR monitor list, which is the order X servers
/// use for Xinerama and therefore for `_NET_WM_FULLSCREEN_MONITORS`.
fn xinerama_index(conn: &RustConnection, root: Window, screen: &Screen) -> Option<u32> {
    let monitors = conn.randr_get_monitors(root, true).ok()?.reply().ok()?.monitors;
    monitors
        .iter()
        .position(|m| {
            i32::from(m.x) == screen.x
                && i32::from(m.y) == screen.y
                && u32::from(m.width) == screen.width_px
                && u32::from(m.height) == screen.height_px
        })
        .map(|i| i as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struts_count_from_the_screen_edges() {
        // Two monitors side by side: 1920 wide, then 3840 wide; 5760 in all.
        let right = Rect { x: 5760 - 380, y: 0, width: 380, height: 2160 };
        let v = strut(right, Side::Right, 5760, 2160);
        assert_eq!((v[1], v[6], v[7]), (380, 0, 2159));
        let left = Rect { x: 1920, y: 0, width: 380, height: 2160 };
        let v = strut(left, Side::Left, 5760, 2160);
        assert_eq!((v[0], v[4], v[5]), (2300, 0, 2159));
        let bottom = Rect { x: 0, y: 1200 - 260, width: 1920, height: 260 };
        let v = strut(bottom, Side::Bottom, 5760, 2160);
        assert_eq!((v[3], v[10], v[11]), (2160 - 940, 0, 1919));
    }
}
