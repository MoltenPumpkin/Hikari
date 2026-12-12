//! Placing a window fullscreen on one monitor under X11, using EWMH hints.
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
        .and_then(|r| r.value32().map(|v| v.collect()))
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
