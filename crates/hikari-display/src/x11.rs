//! Placing a window fullscreen on one monitor under X11, using EWMH hints.
//!
//! The window is moved onto the monitor first, so window managers that do not
//! know `_NET_WM_FULLSCREEN_MONITORS` still fullscreen it on the right screen.

use hikari_core::ipc::Screen;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask, PropMode, Window,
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
    }
}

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
        .and_then(|r| r.value32().map(|v| v.collect()))
        .unwrap_or_default();

    // Keep the compositor on for this window, so translucency still works when
    // it covers the whole monitor (Mutter and Muffin would otherwise unredirect it).
    conn.change_property32(PropMode::REPLACE, window, atoms._NET_WM_BYPASS_COMPOSITOR, AtomEnum::CARDINAL, &[2])?;

    conn.configure_window(
        window,
        &ConfigureWindowAux::new()
            .x(screen.x)
            .y(screen.y)
            .width(screen.width_px.max(1))
            .height(screen.height_px.max(1)),
    )?;

    let send = |kind: u32, data: [u32; 5]| -> Result<(), Box<dyn std::error::Error>> {
        let event = ClientMessageEvent::new(32, window, kind, data);
        conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, event)?;
        Ok(())
    };

    if supported.contains(&atoms._NET_WM_FULLSCREEN_MONITORS)
        && let Some(index) = xinerama_index(conn, root, screen)
    {
        send(atoms._NET_WM_FULLSCREEN_MONITORS, [index, index, index, index, SOURCE_USER])?;
    }
    send(
        atoms._NET_WM_STATE,
        [NET_WM_STATE_ADD, atoms._NET_WM_STATE_FULLSCREEN, atoms._NET_WM_STATE_ABOVE, SOURCE_USER, 0],
    )?;
    send(
        atoms._NET_WM_STATE,
        [NET_WM_STATE_ADD, atoms._NET_WM_STATE_SKIP_TASKBAR, atoms._NET_WM_STATE_SKIP_PAGER, SOURCE_USER, 0],
    )?;
    send(atoms._NET_ACTIVE_WINDOW, [SOURCE_USER, x11rb::CURRENT_TIME, 0, 0, 0])?;
    conn.flush()?;
    Ok(())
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
