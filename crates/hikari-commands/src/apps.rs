//! Installed apps, from their `.desktop` entries, and their windows (X11).

use crate::util::{spawn_detached, which};
use hikari_intents::template::similarity;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    /// "Firefox Web Browser"
    pub name: String,
    pub generic: Option<String>,
    pub keywords: Vec<String>,
    /// The command line, with field codes removed.
    pub exec: Vec<String>,
    pub terminal: bool,
    /// Lowercase program name: "firefox".
    pub binary: String,
    pub wm_class: Option<String>,
    pub file: PathBuf,
}

/// Every app in the menu.
#[derive(Debug, Default, Clone)]
pub struct Index {
    pub apps: Vec<App>,
}

/// Where desktop entries live, per the XDG base directory spec.
pub fn dirs() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let data_home =
        std::env::var("XDG_DATA_HOME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| format!("{home}/.local/share"));
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut out = vec![PathBuf::from(data_home).join("applications")];
    out.extend(data_dirs.split(':').filter(|d| !d.is_empty()).map(|d| PathBuf::from(d).join("applications")));
    for extra in [
        format!("{home}/.local/share/flatpak/exports/share/applications"),
        "/var/lib/flatpak/exports/share/applications".into(),
        "/var/lib/snapd/desktop/applications".into(),
    ] {
        let p = PathBuf::from(extra);
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

impl Index {
    pub fn load(dirs: &[PathBuf]) -> Self {
        let mut apps: Vec<App> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for dir in dirs {
            let mut files = Vec::new();
            collect(dir, &mut files, 0);
            files.sort();
            for f in files {
                // The first directory wins for a given desktop file id.
                let id = f.strip_prefix(dir).unwrap_or(&f).to_string_lossy().replace('/', "-");
                if !seen.insert(id) {
                    continue;
                }
                if let Some(app) = std::fs::read_to_string(&f).ok().and_then(|t| parse(&t, &f)) {
                    apps.push(app);
                }
            }
        }
        apps.sort_by(|a, b| a.name.cmp(&b.name));
        Self { apps }
    }

    /// The app best matching spoken words, with a 0–1 score.
    pub fn find(&self, words: &str) -> Option<(&App, f32)> {
        let w = words.trim().to_lowercase();
        let w = w.trim_start_matches("the ").trim_end_matches(" app").trim_end_matches(" application");
        if w.is_empty() {
            return None;
        }
        let mut best: Option<(&App, f32)> = None;
        for app in &self.apps {
            let name = app.name.to_lowercase();
            let mut score: f32 = if name == w || app.binary == w {
                1.0
            } else if app.generic.as_deref().is_some_and(|g| g.to_lowercase() == w)
                || name.split_whitespace().next() == Some(w)
                || name.starts_with(&format!("{w} "))
            {
                0.95
            } else if app.keywords.iter().any(|k| k.to_lowercase() == w) {
                0.85
            } else if name.contains(w) && w.len() >= 4 {
                0.8
            } else {
                0.0
            };
            if score < 0.8 {
                let s = similarity(&name, w).max(similarity(&app.binary, w));
                if s >= 0.8 {
                    score = score.max(s * 0.9);
                }
            }
            if score > 0.0 && best.is_none_or(|(_, b)| score > b) {
                best = Some((app, score));
            }
        }
        best
    }
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for e in read.flatten() {
        let p = e.path();
        if p.is_dir() && depth < 3 {
            collect(&p, out, depth + 1);
        } else if p.extension().is_some_and(|x| x == "desktop") {
            out.push(p);
        }
    }
}

/// Parse a desktop entry; `None` for hidden entries and non-applications.
pub fn parse(text: &str, file: &Path) -> Option<App> {
    let mut in_main = false;
    let mut get = std::collections::HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            // Plain keys only; localised ones ("Name[fr]") are skipped.
            get.entry(k.trim().to_string()).or_insert_with(|| v.trim().to_string());
        }
    }
    let yes = |k: &str| get.get(k).is_some_and(|v| v == "true");
    if get.get("Type").map(String::as_str) != Some("Application") || yes("NoDisplay") || yes("Hidden") {
        return None;
    }
    let exec = split_exec(get.get("Exec")?);
    let binary = Path::new(exec.first()?).file_name()?.to_string_lossy().to_lowercase();
    // `env FOO=1 prog`, `flatpak run org.x.Y`: the real program is later.
    let binary = if binary == "env" {
        exec.iter()
            .skip(1)
            .find(|a| !a.contains('='))
            .map(|a| a.rsplit('/').next().unwrap_or(a).to_lowercase())
            .unwrap_or(binary)
    } else {
        binary
    };
    Some(App {
        name: get.get("Name")?.clone(),
        generic: get.get("GenericName").cloned(),
        keywords: get
            .get("Keywords")
            .map(|k| k.split(';').filter(|s| !s.is_empty()).map(String::from).collect())
            .unwrap_or_default(),
        exec,
        terminal: yes("Terminal"),
        binary,
        wm_class: get.get("StartupWMClass").cloned(),
        file: file.to_path_buf(),
    })
}

/// Split an Exec line into arguments and drop field codes (%f, %U, …).
pub fn split_exec(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = exec.chars().peekable();
    let mut has = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            '\\' if quoted => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            c if c.is_whitespace() && !quoted => {
                if has || !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            _ => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        args.push(cur);
    }
    args.into_iter()
        .filter(|a| !(a.len() == 2 && a.starts_with('%')))
        .map(|a| a.replace("%%", "%"))
        .filter(|a| !a.is_empty())
        .collect()
}

/// Start an app, in a terminal if it needs one.
pub fn launch(app: &App) -> Result<(), String> {
    let mut argv = app.exec.clone();
    if app.terminal {
        let term = terminal().ok_or("it needs a terminal, and I couldn't find one")?;
        let mut t = term;
        t.extend(argv);
        argv = t;
    }
    let (prog, args) = argv.split_first().ok_or("its launcher has no command")?;
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    spawn_detached(prog, args, home.as_deref()).map_err(|e| format!("could not start it: {e}"))
}

/// The user's terminal and the argument that runs a command in it.
fn terminal() -> Option<Vec<String>> {
    if let Ok(t) = std::env::var("TERMINAL")
        && which(&t).is_some()
    {
        return Some(vec![t, "-e".into()]);
    }
    let known: &[(&str, &[&str])] = &[
        ("x-terminal-emulator", &["-e"]),
        ("gnome-terminal", &["--"]),
        ("gnome-console", &["--"]),
        ("kgx", &["--"]),
        ("konsole", &["-e"]),
        ("xfce4-terminal", &["-x"]),
        ("mate-terminal", &["-x"]),
        ("tilix", &["-e"]),
        ("kitty", &[]),
        ("alacritty", &["-e"]),
        ("wezterm", &["start", "--"]),
        ("foot", &[]),
        ("xterm", &["-e"]),
    ];
    known.iter().find(|(t, _)| which(t).is_some()).map(|(t, a)| {
        let mut v = vec![t.to_string()];
        v.extend(a.iter().map(std::string::ToString::to_string));
        v
    })
}

pub mod windows {
    //! Window actions on X11 through EWMH.

    use super::App;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, MapState, Window};
    use x11rb::rust_connection::RustConnection;

    x11rb::atom_manager! {
        Atoms: AtomsCookie {
            _NET_CLIENT_LIST,
            _NET_CLOSE_WINDOW,
            _NET_ACTIVE_WINDOW,
            _NET_WM_PID,
            _NET_WM_NAME,
            WM_CHANGE_STATE,
            WM_CLASS,
            UTF8_STRING,
        }
    }

    pub struct Win {
        pub id: Window,
        pub class: String,
        pub title: String,
        pub pid: Option<u32>,
    }

    fn connect() -> Result<(RustConnection, Window, Atoms), String> {
        if std::env::var_os("DISPLAY").is_none() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Err("window control needs an X11 session".into());
        }
        let (conn, n) = RustConnection::connect(None).map_err(|e| format!("cannot open the display: {e}"))?;
        let root = conn.setup().roots[n].root;
        let atoms = Atoms::new(&conn).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
        Ok((conn, root, atoms))
    }

    pub fn list() -> Result<Vec<Win>, String> {
        let (conn, root, a) = connect()?;
        let ids: Vec<u32> = conn
            .get_property(false, root, a._NET_CLIENT_LIST, AtomEnum::WINDOW, 0, 4096)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?
            .value32()
            .map(std::iter::Iterator::collect)
            .unwrap_or_default();
        let mut out = Vec::new();
        for id in ids {
            let prop =
                |atom: u32, ty: u32| conn.get_property(false, id, atom, ty, 0, 1024).ok().and_then(|c| c.reply().ok());
            let class = prop(a.WM_CLASS, AtomEnum::STRING.into())
                .map(|r| {
                    let parts: Vec<String> =
                        r.value.split(|b| *b == 0).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
                    parts.get(1).or(parts.first()).cloned().unwrap_or_default()
                })
                .unwrap_or_default();
            let title = prop(a._NET_WM_NAME, a.UTF8_STRING)
                .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                .unwrap_or_default();
            let pid =
                prop(a._NET_WM_PID, AtomEnum::CARDINAL.into()).and_then(|r| r.value32().and_then(|mut v| v.next()));
            out.push(Win { id, class, title, pid });
        }
        Ok(out)
    }

    /// The file name of a process's program, lowercased.
    pub fn exe_name(pid: u32) -> Option<String> {
        let p = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        Some(p.file_name()?.to_string_lossy().to_lowercase())
    }

    /// Whether a window belongs to `app`.
    pub fn belongs(w: &Win, app: &App) -> bool {
        let class = w.class.to_lowercase();
        if app.wm_class.as_deref().is_some_and(|c| c.to_lowercase() == class) {
            return true;
        }
        if class == app.binary || class.replace(' ', "-") == app.binary {
            return true;
        }
        let first = app.name.split_whitespace().next().unwrap_or("").to_lowercase();
        if !first.is_empty() && class == first {
            return true;
        }
        w.pid.and_then(exe_name).is_some_and(|e| e == app.binary)
    }

    fn send(conn: &RustConnection, root: Window, win: Window, atom: u32, data: [u32; 5]) -> Result<(), String> {
        let ev = ClientMessageEvent::new(32, win, atom, data);
        conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev)
            .map_err(|e| e.to_string())?;
        conn.flush().map_err(|e| e.to_string())
    }

    /// Ask every window of `app` to close; returns how many were asked.
    pub fn close(app: &App) -> Result<usize, String> {
        let wins: Vec<Win> = list()?.into_iter().filter(|w| belongs(w, app)).collect();
        let (conn, root, a) = connect()?;
        for w in &wins {
            send(&conn, root, w.id, a._NET_CLOSE_WINDOW, [0, 2, 0, 0, 0])?;
        }
        Ok(wins.len())
    }

    /// Minimise every window on screen that `pick` chooses; returns how many.
    pub fn minimize(pick: impl Fn(&Win) -> bool) -> Result<usize, String> {
        let wins: Vec<Win> = list()?.into_iter().filter(|w| pick(w)).collect();
        if wins.is_empty() {
            return Ok(0);
        }
        let (conn, root, a) = connect()?;
        let mut n = 0;
        for w in &wins {
            let shown = conn
                .get_window_attributes(w.id)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|r| r.map_state == MapState::VIEWABLE);
            if shown {
                // ICCCM: ask the window manager to iconify it (IconicState).
                send(&conn, root, w.id, a.WM_CHANGE_STATE, [3, 0, 0, 0, 0])?;
                n += 1;
            }
        }
        Ok(n)
    }

    /// Bring the first window of `app` to the front; false if it has none.
    pub fn focus(app: &App) -> Result<bool, String> {
        let Some(w) = list()?.into_iter().find(|w| belongs(w, app)) else { return Ok(false) };
        let (conn, root, a) = connect()?;
        send(&conn, root, w.id, a._NET_ACTIVE_WINDOW, [2, 0, 0, 0, 0])?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIREFOX: &str = "[Desktop Entry]\nName=Firefox Web Browser\nName[fr]=Navigateur Firefox\nGenericName=Web Browser\nKeywords=Internet;WWW;Browser;\nExec=firefox %u\nTerminal=false\nType=Application\nStartupWMClass=firefox\n\n[Desktop Action new-window]\nName=New Window\nExec=firefox --new-window\n";

    #[test]
    fn parses_entries() {
        let app = parse(FIREFOX, Path::new("firefox.desktop")).unwrap();
        assert_eq!(app.name, "Firefox Web Browser");
        assert_eq!(app.exec, ["firefox"]);
        assert_eq!(app.binary, "firefox");
        assert_eq!(app.generic.as_deref(), Some("Web Browser"));
        assert!(parse("[Desktop Entry]\nName=X\nExec=x\nType=Application\nNoDisplay=true\n", Path::new("x")).is_none());
        assert!(parse("[Desktop Entry]\nName=X\nType=Link\nURL=x\n", Path::new("x")).is_none());
    }

    #[test]
    fn exec_lines() {
        assert_eq!(
            split_exec("env FOO=1 \"/opt/My App/app\" --flag %F"),
            ["env", "FOO=1", "/opt/My App/app", "--flag"]
        );
        assert_eq!(split_exec("sh -c \"echo \\\"hi\\\"\""), ["sh", "-c", "echo \"hi\""]);
        assert_eq!(split_exec("app 100%%"), ["app", "100%"]);
    }

    #[test]
    fn finds_by_spoken_name() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("firefox.desktop"), FIREFOX).unwrap();
        std::fs::write(
            d.path().join("org.gnome.Terminal.desktop"),
            "[Desktop Entry]\nName=Terminal\nExec=gnome-terminal\nType=Application\n",
        )
        .unwrap();
        std::fs::write(
            d.path().join("org.gnome.Calculator.desktop"),
            "[Desktop Entry]\nName=Calculator\nExec=gnome-calculator\nType=Application\n",
        )
        .unwrap();
        let idx = Index::load(&[d.path().to_path_buf()]);
        assert_eq!(idx.apps.len(), 3);
        assert_eq!(idx.find("firefox").unwrap().0.binary, "firefox");
        assert_eq!(idx.find("web browser").unwrap().0.binary, "firefox");
        assert_eq!(idx.find("the terminal").unwrap().0.binary, "gnome-terminal");
        assert_eq!(idx.find("calculater").unwrap().0.binary, "gnome-calculator");
        assert!(idx.find("photoshop").is_none());
    }
}
