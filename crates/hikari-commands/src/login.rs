//! logind (or elogind): brightness, locking, suspend, reboot, power off and
//! logging out, without root.

use crate::bus::{self, Buses};
use crate::util::{run, which};

const LOGIN1: &str = "org.freedesktop.login1";
const MANAGER: &str = "/org/freedesktop/login1";

/// The object path of the user's graphical session. "auto" only works when
/// Hikari runs inside the session, not when started by the user service manager.
async fn session_path(buses: &Buses) -> Result<String, String> {
    let conn = buses.system().await?;
    let auto = "/org/freedesktop/login1/session/auto";
    if bus::property(conn, LOGIN1, auto, "org.freedesktop.login1.Session", "Id", bus::as_string).await.is_some() {
        return Ok("/org/freedesktop/login1/session/auto".into());
    }
    if let Ok(id) = std::env::var("XDG_SESSION_ID")
        && let Ok(reply) =
            bus::call(conn, LOGIN1, MANAGER, "org.freedesktop.login1.Manager", "GetSession", &(id,)).await
        && let Ok(path) = reply.body().deserialize::<zbus::OwnedObjectPath>()
    {
        return Ok(path.as_str().to_string());
    }
    // The user's display session.
    let display = bus::property(
        conn,
        LOGIN1,
        "/org/freedesktop/login1/user/self",
        "org.freedesktop.login1.User",
        "Display",
        |v| match bus::unwrap(v) {
            zbus::Variant::Structure(s) => s.fields().get(1).and_then(bus::as_string),
            _ => None,
        },
    )
    .await;
    display.filter(|p| p != "/").ok_or_else(|| "could not find your login session".into())
}

pub async fn set_brightness(buses: &Buses, device: &str, value: u32) -> Result<(), String> {
    let path = session_path(buses).await?;
    let conn = buses.system().await?;
    bus::call(conn, LOGIN1, &path, "org.freedesktop.login1.Session", "SetBrightness", &("backlight", device, value))
        .await
        .map(drop)
}

/// Lock the screen: the desktop's own locker when known, else logind's Lock
/// (which screen lockers listen for).
pub async fn lock(buses: &Buses, desktop: Option<&str>) -> Result<(), String> {
    let d = desktop.unwrap_or("").to_lowercase();
    let tries: &[(&str, &[&str])] = if d.contains("cinnamon") {
        &[("cinnamon-screensaver-command", &["--lock"])]
    } else if d.contains("mate") {
        &[("mate-screensaver-command", &["--lock"])]
    } else if d.contains("xfce") {
        &[("xflock4", &[])]
    } else {
        &[]
    };
    for (prog, args) in tries {
        if which(prog).is_some() && run(prog, args).await.is_ok() {
            return Ok(());
        }
    }
    let path = session_path(buses).await?;
    let conn = buses.system().await?;
    bus::call(conn, LOGIN1, &path, "org.freedesktop.login1.Session", "Lock", &()).await.map(drop)
}

/// Screen savers that say over D-Bus whether they are up: (name, path).
const SAVERS: &[(&str, &str)] = &[
    ("org.cinnamon.ScreenSaver", "/org/cinnamon/ScreenSaver"),
    ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"),
    ("org.mate.ScreenSaver", "/org/mate/ScreenSaver"),
    ("org.freedesktop.ScreenSaver", "/ScreenSaver"),
];

/// Whether the screen is locked (or the screen saver is up): any running
/// screen saver that says so, or logind's LockedHint. `None` when nothing
/// could be asked. Only screen savers already running are asked, so none is
/// started by asking.
pub async fn locked(buses: &Buses) -> Option<bool> {
    let mut known = None;
    if let Ok(conn) = buses.session().await {
        let running = bus::names(conn, "org.").await;
        for (name, path) in SAVERS.iter().filter(|(n, _)| running.iter().any(|r| r == n)) {
            if let Ok(reply) = bus::call(conn, name, path, name, "GetActive", &()).await
                && let Ok(active) = reply.body().deserialize::<bool>()
            {
                if active {
                    return Some(true);
                }
                known = Some(false);
            }
        }
    }
    if let Ok(path) = session_path(buses).await
        && let Ok(conn) = buses.system().await
        && let Some(hint) =
            bus::property(conn, LOGIN1, &path, "org.freedesktop.login1.Session", "LockedHint", bus::as_bool).await
    {
        return Some(hint || known.unwrap_or(false));
    }
    known
}

async fn manager(buses: &Buses, method: &str) -> Result<(), String> {
    let conn = buses.system().await?;
    // `false`: do not ask for authentication interactively; logind allows
    // these for the active local user without it.
    bus::call(conn, LOGIN1, MANAGER, "org.freedesktop.login1.Manager", method, &(false,)).await.map(drop)
}

pub async fn suspend(buses: &Buses) -> Result<(), String> {
    manager(buses, "Suspend").await
}

pub async fn reboot(buses: &Buses) -> Result<(), String> {
    manager(buses, "Reboot").await
}

pub async fn power_off(buses: &Buses) -> Result<(), String> {
    manager(buses, "PowerOff").await
}

/// Log out through the desktop, so apps can save; logind as a last resort.
pub async fn log_out(buses: &Buses, desktop: Option<&str>) -> Result<(), String> {
    let d = desktop.unwrap_or("").to_lowercase();
    let tries: &[(&str, &[&str])] = &[
        ("cinnamon-session-quit", &["--logout", "--no-prompt"]),
        ("gnome-session-quit", &["--logout", "--no-prompt"]),
        ("mate-session-save", &["--logout"]),
        ("xfce4-session-logout", &["--logout"]),
        ("lxqt-leave", &["--logout"]),
        ("qdbus6", &["org.kde.Shutdown", "/Shutdown", "logout"]),
        ("qdbus", &["org.kde.ksmserver", "/KSMServer", "logout", "0", "0", "0"]),
    ];
    let wanted = |prog: &str| {
        (prog.starts_with("cinnamon") && d.contains("cinnamon"))
            || (prog.starts_with("gnome") && (d.contains("gnome") || d.contains("unity") || d.contains("budgie")))
            || (prog.starts_with("mate") && d.contains("mate"))
            || (prog.starts_with("xfce") && d.contains("xfce"))
            || (prog.starts_with("lxqt") && d.contains("lxqt"))
            || (prog.starts_with("qdbus") && d.contains("kde"))
    };
    for (prog, args) in tries.iter().filter(|(p, _)| wanted(p)) {
        if which(prog).is_some() && run(prog, args).await.is_ok() {
            return Ok(());
        }
    }
    let path = session_path(buses).await?;
    let conn = buses.system().await?;
    bus::call(conn, LOGIN1, &path, "org.freedesktop.login1.Session", "Terminate", &()).await.map(drop)
}
