//! Dashboards on monitors: assigning, profiles, names, and monitors coming and going.

use hikari_core::ipc::{MonitorAction, Reply, Request, ShellSetup, ToShell};
use hikari_core::paths::Paths;
use hikari_core::profile::{DisplayServer, Monitor, SystemProfile};
use hikari_daemon::state::Daemon;
use std::path::Path;
use std::sync::Arc;

fn laptop() -> Monitor {
    Monitor {
        id: "BOE-1".into(),
        connector: "eDP-1".into(),
        internal: true,
        enabled: true,
        width_px: 1920,
        height_px: 1200,
        ..Default::default()
    }
}

fn big() -> Monitor {
    Monitor {
        id: "GBT-2".into(),
        connector: "DP-1".into(),
        make: "Gigabyte".into(),
        model: "M27UP".into(),
        enabled: true,
        primary: true,
        x: 1920,
        width_px: 3840,
        height_px: 2160,
        ..Default::default()
    }
}

fn profile(monitors: Vec<Monitor>) -> SystemProfile {
    let mut p = SystemProfile::default();
    p.session.display_server = DisplayServer::X11;
    p.monitors = monitors;
    p
}

fn paths(dir: &Path) -> Paths {
    let home = dir.display().to_string();
    Paths::from_env(|k| (k == "HOME").then(|| home.clone()))
}

fn daemon(dir: &Path, monitors: Vec<Monitor>) -> Arc<Daemon> {
    // The docked example dashboards, as if the user had copied them in.
    let p = paths(dir);
    std::fs::create_dir_all(p.dashboards()).unwrap();
    for (id, text) in hikari_core::dashboard::EXAMPLES {
        std::fs::write(p.dashboards().join(format!("{id}.toml")), text).unwrap();
    }
    Arc::new(Daemon::new(p, profile(monitors), Some(true)))
}

fn act(d: &Arc<Daemon>, action: MonitorAction) -> Result<String, String> {
    match d.handle_now(Request::Monitors(action)) {
        Reply::Done(s) => Ok(s),
        Reply::Failed(e) => Err(e),
        other => panic!("{other:?}"),
    }
}

/// (surface key, has the voice), sorted.
fn layout(setup: &ShellSetup) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = setup.surfaces.iter().map(|s| (s.key.clone(), s.voice)).collect();
    v.sort();
    v
}

fn current(d: &Daemon) -> Vec<(String, bool)> {
    layout(&d.lock().setup)
}

fn keys(v: &[(&str, bool)]) -> Vec<(String, bool)> {
    v.iter().map(|(k, b)| (k.to_string(), *b)).collect()
}

#[tokio::test]
async fn assigning_saves_a_profile_for_these_monitors() {
    let dir = tempfile::tempdir().unwrap();
    let d = daemon(dir.path(), vec![laptop(), big()]);
    // No profile: the main HUD on the primary monitor.
    assert_eq!(current(&d), keys(&[("GBT-2/main-hud", true)]));

    let said = act(&d, MonitorAction::Assign { dashboard: "minimal clock".into(), monitor: "the left screen".into() });
    assert_eq!(said.unwrap(), "Put the Minimal clock on monitor 1, the laptop screen.");
    assert_eq!(current(&d), keys(&[("BOE-1/minimal-clock", false), ("GBT-2/main-hud", true)]));
    let saved = std::fs::read_to_string(paths(dir.path()).monitors_file()).unwrap();
    assert!(saved.contains("name = \"desk\""), "{saved}");

    // Full screen replaces full screen; docked dashboards sit alongside.
    let said = act(&d, MonitorAction::Assign { dashboard: "main-hud".into(), monitor: "1".into() }).unwrap();
    assert!(said.ends_with("in place of the Minimal clock."), "{said}");
    act(&d, MonitorAction::Assign { dashboard: "sidebar".into(), monitor: "external".into() }).unwrap();
    // The open HUD has the voice, wherever the sidebar is.
    assert_eq!(current(&d), keys(&[("BOE-1/main-hud", true), ("GBT-2/sidebar", false)]));

    // Names stick, and are understood.
    act(&d, MonitorAction::Name { monitor: "right".into(), name: "the big one".into() }).unwrap();
    act(&d, MonitorAction::Clear { monitor: "big one".into(), dashboard: None }).unwrap();
    assert_eq!(current(&d), keys(&[("BOE-1/main-hud", true)]));
    assert!(act(&d, MonitorAction::Clear { monitor: "big one".into(), dashboard: None }).is_err());
    assert!(
        act(&d, MonitorAction::Assign { dashboard: "nope".into(), monitor: "1".into() })
            .unwrap_err()
            .contains("Sidebar")
    );
    assert!(act(&d, MonitorAction::Assign { dashboard: "sidebar".into(), monitor: "9".into() }).is_err());

    // A fresh daemon reads it all back.
    let again = daemon(dir.path(), vec![laptop(), big()]);
    assert_eq!(current(&again), keys(&[("BOE-1/main-hud", true)]));
    let Reply::Monitors(r) = again.handle_now(Request::Monitors(MonitorAction::List)) else { panic!() };
    assert_eq!(r.profile.as_deref(), Some("desk"));
    assert!(r.monitors[1].aliases.contains(&"big one".to_string()), "{:?}", r.monitors[1].aliases);
}

#[tokio::test]
async fn profiles_are_saved_and_chosen_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let d = daemon(dir.path(), vec![laptop(), big()]);
    act(&d, MonitorAction::Assign { dashboard: "minimal-clock".into(), monitor: "laptop".into() }).unwrap();
    let said = act(&d, MonitorAction::SaveProfile { name: "Working".into() }).unwrap();
    assert!(said.starts_with("Saved this layout as Working."), "{said}");
    act(&d, MonitorAction::Clear { monitor: "laptop".into(), dashboard: None }).unwrap();
    // "working" was saved first, so it is the one these monitors use now.
    assert_eq!(current(&d), keys(&[("GBT-2/main-hud", true)]));

    assert_eq!(act(&d, MonitorAction::UseProfile { name: "desk".into() }).unwrap(), "Using the desk profile.");
    assert_eq!(current(&d), keys(&[("BOE-1/minimal-clock", false), ("GBT-2/main-hud", true)]));
    assert!(act(&d, MonitorAction::UseProfile { name: "gaming".into() }).unwrap_err().contains("desk"));
    act(&d, MonitorAction::UseProfile { name: "auto".into() }).unwrap();
    assert_eq!(current(&d), keys(&[("GBT-2/main-hud", true)]));
}

#[tokio::test]
async fn by_voice() {
    let dir = tempfile::tempdir().unwrap();
    let d = daemon(dir.path(), vec![laptop(), big()]);
    let source = hikari_daemon::conversation::Source::Typed { speak: false };
    let say = |text: &'static str| {
        let d = d.clone();
        async move { d.talk.respond(&d, text, source).await.say }
    };
    assert_eq!(
        say("put the minimal clock on the left screen").await,
        "Put the Minimal clock on monitor 1, the laptop screen."
    );
    let what = say("what's on my screens").await;
    assert!(what.contains("Monitor 1, the laptop screen, shows the Minimal clock."), "{what}");
    assert!(what.contains("desk profile"), "{what}");
    assert!(say("save this layout as presenting").await.starts_with("Saved this layout as presenting."));
    // The new profile name is understood straight away.
    assert_eq!(say("switch to the presenting profile").await, "Using the presenting profile.");
    assert_eq!(say("clear the left screen").await, "Cleared monitor 1, the laptop screen.");
}

#[tokio::test]
async fn monitors_coming_and_going() {
    let dir = tempfile::tempdir().unwrap();
    let d = daemon(dir.path(), vec![laptop(), big()]);
    act(&d, MonitorAction::Assign { dashboard: "minimal-clock".into(), monitor: "laptop".into() }).unwrap();
    let (_, mut rx) = d.subscribe();
    let mut toasts = || {
        let mut v = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            if let ToShell::Toast(t) = msg {
                v.push(t);
            }
        }
        v
    };

    // Unplug the big screen: the HUD moves to the laptop, replacing the clock.
    d.set_profile(profile(vec![laptop()]));
    assert_eq!(current(&d), keys(&[("BOE-1/main-hud", true)]));
    let t = toasts();
    assert_eq!(t.len(), 1, "{t:?}");
    assert_eq!(t[0].title, "Gigabyte M27UP disconnected");
    assert_eq!(t[0].body, "Moved the Main HUD to the laptop screen.");

    // Plug it back in: the layout comes back, and nothing new is announced.
    d.set_profile(profile(vec![laptop(), big()]));
    assert_eq!(current(&d), keys(&[("BOE-1/minimal-clock", false), ("GBT-2/main-hud", true)]));
    assert!(toasts().is_empty());

    // A monitor never seen before is welcomed, on that monitor.
    let mut tv = big();
    tv.id = "SAM-3".into();
    tv.connector = "HDMI-1".into();
    tv.make = "Samsung".into();
    tv.model = "TV".into();
    tv.primary = false;
    tv.x = 5760;
    d.set_profile(profile(vec![laptop(), big(), tv]));
    let t = toasts();
    assert_eq!(t.len(), 1, "{t:?}");
    assert_eq!(t[0].title, "New monitor: Samsung TV");
    assert_eq!(t[0].screen.as_ref().unwrap().id, "SAM-3");
    assert!(t[0].body.contains("monitor 3"), "{}", t[0].body);
}

#[tokio::test]
async fn showing_a_dashboard_takes_the_huds_place_until_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let d = daemon(dir.path(), vec![laptop(), big()]);
    let (_, mut rx) = d.subscribe();
    let said = act(&d, MonitorAction::Focus { dashboard: Some("periodic table".into()) }).unwrap();
    assert_eq!(said, "Here's the Periodic table.");
    let mut focus = None;
    while let Ok(msg) = rx.try_recv() {
        if let ToShell::Focus(f) = msg {
            focus = Some(f);
        }
    }
    let shown = focus.expect("a focus message").expect("a dashboard");
    assert_eq!(shown.id, "periodic-table");

    // Unknown names list what there is; the HUD itself means going back.
    let e = act(&d, MonitorAction::Focus { dashboard: Some("weather".into()) }).unwrap_err();
    assert!(e.contains("Periodic table"), "{e}");
    act(&d, MonitorAction::Focus { dashboard: Some("main hud".into()) }).unwrap();
    let mut last = None;
    while let Ok(msg) = rx.try_recv() {
        if let ToShell::Focus(f) = msg {
            last = Some(f);
        }
    }
    assert_eq!(last, Some(None));

    // Hiding the HUD drops the focus, so it opens as the HUD next time.
    act(&d, MonitorAction::Focus { dashboard: Some("system".into()) }).unwrap();
    d.set_visible(false);
    let mut last = None;
    while let Ok(msg) = rx.try_recv() {
        if let ToShell::Focus(f) = msg {
            last = Some(f);
        }
    }
    assert_eq!(last, Some(None));
}
