//! Monitors, dashboards and profiles: what goes where, changing it by voice
//! or from the command line, and what to say when monitors come and go.

use crate::state::{Daemon, Inner};
use hikari_commands::Context;
use hikari_core::dashboard::{self, Dashboard};
use hikari_core::ipc::{
    IdentifyCard, MonitorAction, MonitorInfo, MonitorsReport, Screen, ShellSetup, ShellStatus, Surface, ToShell, Toast,
};
use hikari_core::monitors::{MonitorsConfig, Profile};
use hikari_core::paths::Paths;
use hikari_display::plan;
use std::collections::BTreeMap;
use std::sync::Arc;

/// How a monitors request went.
pub enum Done {
    Said(String),
    Report(Box<MonitorsReport>),
}

const SEEN: &str = "seen-monitors.txt";

/// Monitors seen before, by `Screen::id`.
pub fn load_seen(paths: &Paths) -> Vec<String> {
    std::fs::read_to_string(paths.state.join(SEEN))
        .map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

/// Add the connected monitors to the seen list, and return those that are
/// new: never seen and not in monitors.toml.
pub fn remember_screens(paths: &Paths, inner: &mut Inner, quietly: bool) -> Vec<Screen> {
    let screens = hikari_display::screens(&inner.profile.monitors);
    let new: Vec<Screen> = screens.into_iter().filter(|s| !inner.seen.contains(&s.id)).collect();
    if new.is_empty() {
        return Vec::new();
    }
    inner.seen.extend(new.iter().map(|s| s.id.clone()));
    let path = paths.state.join(SEEN);
    let saved = Paths::ensure(&paths.state).and_then(|()| std::fs::write(&path, inner.seen.join("\n") + "\n"));
    if let Err(e) = saved {
        tracing::warn!("could not write {}: {e}", path.display());
    }
    if quietly {
        return Vec::new();
    }
    new.into_iter().filter(|s| !plan::mentioned(&inner.monitors, &s.id)).collect()
}

/// Lower case letters and digits only.
fn squash(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn find_profile<'a>(config: &'a MonitorsConfig, name: &str) -> Option<&'a Profile> {
    let w = squash(name);
    config.profiles.iter().find(|p| squash(&p.name) == w)
}

/// The profile in use, and a warning when the chosen one has gone.
pub fn active_profile(inner: &Inner) -> (Option<&Profile>, Option<String>) {
    let screens = hikari_display::screens(&inner.profile.monitors);
    let mut warning = None;
    if let Some(name) = &inner.manual_profile {
        if let Some(p) = find_profile(&inner.monitors, name) {
            return (Some(p), None);
        }
        warning = Some(format!("profile \"{name}\" is no longer in monitors.toml"));
    }
    (plan::choose_profile(&inner.monitors, &screens), warning)
}

/// A stand-in for a monitor nobody could detect: the window system places it.
fn unknown_screen() -> Screen {
    Screen {
        id: String::new(),
        connector: String::new(),
        label: "Display".into(),
        internal: false,
        primary: true,
        x: 0,
        y: 0,
        width_px: 0,
        height_px: 0,
        scale: 1.0,
        refresh_mhz: 0,
    }
}

/// The dashboards to show on `screens`, and problems with them.
pub fn surfaces(inner: &Inner, screens: &[Screen]) -> (Vec<Surface>, Vec<String>) {
    let mut warnings = Vec::new();
    let (profile, gone) = active_profile(inner);
    warnings.extend(gone);
    let choice = hikari_display::choose(&inner.profile.monitors, &inner.config.ui.monitor);
    warnings.extend(choice.warning);
    let chosen = choice.monitor.map(|m| hikari_display::screen(m).id);
    let voice_screen = inner.voice_screen.clone().filter(|id| screens.iter().any(|s| s.id == *id)).or(chosen);
    let layout = plan::plan(&plan::Inputs {
        screens,
        config: &inner.monitors,
        profile,
        dashboards: &inner.dashboards,
        visible: inner.visible,
        voice_screen: voice_screen.as_deref(),
        moved_to: inner.moved_to.as_deref(),
    });
    warnings.extend(layout.warnings);
    let mut surfaces = layout.surfaces;
    if screens.is_empty()
        && let Some(d) = inner.dashboards.get(dashboard::DEFAULT)
    {
        surfaces = vec![Surface {
            key: Surface::key_for("", &d.id),
            screen: unknown_screen(),
            dashboard: d.clone(),
            theme: None,
            voice: true,
        }];
    }
    let server = inner.profile.session.display_server.as_str();
    if server != "x11" && surfaces.len() > 1 {
        let keep = surfaces.iter().position(|s| s.voice).unwrap_or(0);
        let s = surfaces.swap_remove(keep);
        warnings.push(format!(
            "on {server} Hikari can show one dashboard at a time for now; showing \"{}\"",
            s.dashboard.name
        ));
        surfaces = vec![s];
    }
    for s in &mut surfaces {
        let wanted = &s.dashboard.theme;
        if wanted.is_empty() {
            continue;
        }
        match inner.themes.get(wanted) {
            Some(t) => s.theme = Some(t.clone()),
            None => warnings.push(format!("dashboard \"{}\": theme `{wanted}` was not found", s.dashboard.id)),
        }
    }
    (surfaces, warnings)
}

/// What the router needs to know about this machine.
pub fn context(inner: &Inner) -> Context {
    let mut ctx = Context::new(Arc::new(inner.profile.clone()));
    ctx.themes = inner.themes.iter().map(|t| (t.id.clone(), t.name.clone())).collect();
    ctx.dashboards = inner.dashboards.all().map(|d| (d.id.clone(), d.name.clone())).collect();
    ctx.screens = hikari_display::screens(&inner.profile.monitors);
    ctx.monitor_names = inner.monitors.names.clone();
    ctx.profiles = inner.monitors.profiles.iter().map(|p| p.name.clone()).collect();
    ctx.spotify = inner.config.spotify.clone();
    ctx.welcome_home = inner.config.welcome_home.clone();
    ctx
}

/// The monitors changed (or not): what to tell the user once the layout is redone.
#[derive(Default)]
pub struct Changes {
    changed: bool,
    new: Vec<Screen>,
    removed: Vec<Screen>,
    profile_before: Option<String>,
}

fn ids(screens: &[Screen]) -> Vec<String> {
    let mut v: Vec<String> = screens.iter().map(|s| s.id.clone()).collect();
    v.sort();
    v
}

/// Call with the new system profile in place, before the layout is redone.
pub fn monitors_changed(paths: &Paths, inner: &mut Inner, before: &ShellSetup) -> Changes {
    let now = hikari_display::screens(&inner.profile.monitors);
    if ids(&before.screens) == ids(&now) {
        return Changes::default();
    }
    let startup = before.screens.is_empty();
    let new = remember_screens(paths, inner, startup);
    let removed: Vec<Screen> = before.screens.iter().filter(|s| !now.iter().any(|n| n.id == s.id)).cloned().collect();
    for s in &now {
        if !before.screens.iter().any(|b| b.id == s.id) {
            tracing::info!("monitor connected: {} ({})", s.label, s.connector);
        }
    }
    for s in &removed {
        tracing::info!("monitor disconnected: {} ({})", s.label, s.connector);
    }
    // A profile picked by hand was for the monitors that were connected.
    inner.manual_profile = None;
    let connected = |id: &Option<String>| id.as_ref().is_some_and(|id| now.iter().any(|s| s.id == *id));
    if !connected(&inner.moved_to) {
        inner.moved_to = None;
    }
    if !connected(&inner.voice_screen) {
        inner.voice_screen = None;
    }
    Changes { changed: !startup, new, removed, profile_before: inner.layout_profile.clone() }
}

/// "monitor 2, the Gigabyte M27UP"
fn called(screens: &[Screen], names: &BTreeMap<String, String>, s: &Screen) -> String {
    let n = plan::ordered(screens).iter().position(|x| x.id == s.id).map_or(0, |i| i + 1);
    let what = match names.get(&s.id) {
        Some(name) => format!("\"{name}\""),
        None if s.internal => "the laptop screen".into(),
        None => format!("the {}", s.label),
    };
    if screens.len() > 1 { format!("monitor {n}, {what}") } else { what }
}

fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

impl Changes {
    /// Toasts for what happened, with the new layout in place.
    pub fn finish(self, before: &ShellSetup, inner: &Inner) -> Vec<Toast> {
        if !self.changed {
            return Vec::new();
        }
        let mut toasts = Vec::new();
        let screens = &inner.setup.screens;
        let names = &inner.monitors.names;
        for s in &self.new {
            toasts.push(Toast {
                title: format!("New monitor: {}", s.label),
                body: format!(
                    "This is {}. Say \"put the minimal clock on monitor {}\", or \"identify monitors\".",
                    called(screens, names, s),
                    plan::ordered(screens).iter().position(|x| x.id == s.id).map_or(0, |i| i + 1),
                ),
                screen: Some(s.clone()),
                seconds: 10.0,
                warning: false,
            });
        }
        for s in &self.removed {
            let mut moved = Vec::new();
            let mut hidden = Vec::new();
            for gone in before.surfaces.iter().filter(|x| x.screen.id == s.id) {
                match inner.setup.surfaces.iter().find(|x| x.dashboard.id == gone.dashboard.id) {
                    Some(now) => {
                        moved.push(format!("the {} to {}", gone.dashboard.name, called(screens, names, &now.screen)));
                    }
                    None => hidden.push(format!("the {}", gone.dashboard.name)),
                }
            }
            if moved.is_empty() && hidden.is_empty() {
                continue;
            }
            let mut body = Vec::new();
            if !moved.is_empty() {
                body.push(format!("Moved {}.", list(&moved)));
            }
            if !hidden.is_empty() {
                body.push(format!("{} will come back with it.", capitalise(&list(&hidden))));
            }
            toasts.push(Toast {
                title: format!("{} disconnected", s.label),
                body: body.join(" "),
                screen: None,
                seconds: 6.0,
                warning: false,
            });
        }
        if inner.layout_profile != self.profile_before
            && let Some(name) = &inner.layout_profile
        {
            toasts.push(Toast {
                title: format!("Layout: {name}"),
                body: format!("The monitors changed, so I switched to the {name} profile."),
                screen: None,
                seconds: 6.0,
                warning: false,
            });
        }
        toasts
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Each monitor and what is on it.
pub fn report(inner: &Inner) -> MonitorsReport {
    let screens = &inner.setup.screens;
    let monitors = plan::aliases(screens, &inner.monitors.names)
        .into_iter()
        .map(|(screen, number, aliases)| {
            let on: Vec<&Surface> = inner.setup.surfaces.iter().filter(|s| s.screen.id == screen.id).collect();
            MonitorInfo {
                number,
                aliases,
                dashboards: on.iter().map(|s| s.dashboard.name.clone()).collect(),
                voice: on.iter().any(|s| s.voice),
                screen,
            }
        })
        .collect();
    let mut warnings = inner.monitors_warnings.clone();
    warnings.extend(inner.dashboards.warnings.iter().cloned());
    warnings.extend(inner.setup_warnings.iter().filter(|w| w.contains("profile") || w.contains("dashboard")).cloned());
    MonitorsReport {
        monitors,
        profile: inner.layout_profile.clone(),
        manual: inner.manual_profile.is_some(),
        profiles: inner.monitors.profiles.iter().map(|p| p.name.clone()).collect(),
        dashboards: inner
            .dashboards
            .all()
            .map(|d| (d.id.clone(), d.name.clone(), format!("{:?}", d.mode).to_lowercase()))
            .collect(),
        warnings,
    }
}

/// The report, as a sentence or two.
pub fn describe(r: &MonitorsReport) -> String {
    if r.monitors.is_empty() {
        return "I can't see any monitors.".into();
    }
    let mut out = Vec::new();
    if r.monitors.len() > 1 {
        out.push(format!("You have {} monitors.", r.monitors.len()));
    }
    for m in &r.monitors {
        let what = if m.screen.internal { "the laptop screen".to_string() } else { format!("the {}", m.screen.label) };
        let who = if r.monitors.len() > 1 { format!("Monitor {}, {what},", m.number) } else { capitalise(&what) };
        let on: Vec<String> = m.dashboards.iter().map(|d| format!("the {d}")).collect();
        out.push(if on.is_empty() { format!("{who} is empty.") } else { format!("{who} shows {}.", list(&on)) });
    }
    if let Some(p) = &r.profile {
        out.push(format!("This is the {p} profile."));
    }
    out.join(" ")
}

/// A new name like `base`, `base 2`, `base 3` that no profile has.
fn unique(config: &MonitorsConfig, base: &str) -> String {
    (1..)
        .map(|n| if n == 1 { base.to_string() } else { format!("{base} {n}") })
        .find(|name| find_profile(config, name).is_none())
        .expect("some name is free")
}

/// What is on each monitor now, as a profile's `dashboards` table.
fn current_layout(inner: &Inner) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in inner.setup.surfaces.iter().filter(|s| !s.screen.id.is_empty()) {
        out.entry(s.screen.id.clone()).or_default().push(s.dashboard.id.clone());
    }
    out
}

/// The profile to change: the one in use when it was chosen by hand or made
/// for exactly these monitors, otherwise a new one holding the layout as it is.
fn editable_profile(inner: &Inner, config: &mut MonitorsConfig, screens: &[Screen]) -> String {
    if let Some(p) = inner.manual_profile.as_deref().and_then(|m| find_profile(config, m)) {
        return p.name.clone();
    }
    if let Some(p) = plan::auto_profile(config, screens) {
        return p.name.clone();
    }
    let base = if screens.len() >= 2 {
        "desk"
    } else if screens.iter().all(|s| s.internal) {
        "laptop"
    } else {
        "monitor"
    };
    let name = unique(config, base);
    config.profiles.push(Profile {
        name: name.clone(),
        monitors: screens.iter().map(|s| s.id.clone()).collect(),
        dashboards: current_layout(inner),
    });
    name
}

/// The key in `p.dashboards` that means `s`: one already there, or its id.
fn key_in(p: &Profile, screens: &[Screen], names: &BTreeMap<String, String>, s: &Screen) -> String {
    p.dashboards
        .keys()
        .find(|k| plan::resolve(screens, names, k).is_some_and(|x| x.id == s.id))
        .cloned()
        .unwrap_or_else(|| s.id.clone())
}

fn find_dashboard<'a>(inner: &'a Inner, words: &str) -> Result<&'a Dashboard, String> {
    inner.dashboards.get(words).or_else(|| inner.dashboards.find(words)).ok_or_else(|| {
        let names: Vec<String> = inner.dashboards.all().map(|d| d.name.clone()).collect();
        format!("There's no dashboard called \"{words}\". There are {}.", list(&names))
    })
}

impl Daemon {
    /// Carry out a monitors request.
    pub fn monitors(&self, action: MonitorAction) -> Result<Done, String> {
        match action {
            MonitorAction::List => Ok(Done::Report(Box::new(report(&self.lock())))),
            MonitorAction::Identify => {
                let inner = self.lock();
                if let ShellStatus::Off(reason) | ShellStatus::Failed(reason) = &inner.shell {
                    return Err(format!("I can't show anything on screen: {reason}"));
                }
                let r = report(&inner);
                if r.monitors.is_empty() {
                    return Err("I can't see any monitors.".into());
                }
                let cards: Vec<IdentifyCard> = r
                    .monitors
                    .iter()
                    .map(|m| IdentifyCard {
                        screen: m.screen.clone(),
                        number: m.number,
                        aliases: m.aliases.clone(),
                        dashboards: m.dashboards.clone(),
                        seconds: 6.0,
                    })
                    .collect();
                let n = cards.len();
                self.send(ToShell::Identify(cards));
                Ok(Done::Said(if n == 1 {
                    "There's only one monitor; I've labelled it.".into()
                } else {
                    format!("Showing the numbers on all {n} monitors.")
                }))
            }
            MonitorAction::Focus { dashboard } => self.focus(dashboard.as_deref()).map(Done::Said),
            other => self.change_layout(other).map(Done::Said),
        }
    }

    /// Show a dashboard in the HUD's place, or go back to the HUD.
    fn focus(&self, words: Option<&str>) -> Result<String, String> {
        let said = {
            let mut inner = self.lock();
            if let ShellStatus::Off(reason) | ShellStatus::Failed(reason) = &inner.shell {
                return Err(format!("I can't show anything on screen: {reason}"));
            }
            let d = words.map(|w| find_dashboard(&inner, w)).transpose()?.cloned();
            // The HUD itself, or one that brings its own voice, is shown as it is.
            let d = d.filter(|d| d.layout != hikari_core::dashboard::Layout::Core);
            let said = match &d {
                Some(d) if inner.visible && inner.focus.as_ref().is_some_and(|f| f.id == d.id) => {
                    format!("The {} is up.", d.name)
                }
                Some(d) => format!("Here's the {}.", d.name),
                None if inner.focus.is_none() && inner.visible => "This is the HUD.".to_string(),
                None => String::new(),
            };
            let d = d.map(|mut d| {
                // It takes the HUD's place, so it fills the monitor too.
                d.mode = hikari_core::dashboard::Mode::Fullscreen;
                Box::new(d)
            });
            if d != inner.focus {
                inner.focus = d.clone();
                self.broadcast(ToShell::Focus(d));
            }
            said
        };
        self.set_visible(true);
        Ok(said)
    }

    /// The same, for saying out loud.
    pub fn monitors_spoken(&self, action: MonitorAction) -> Result<String, String> {
        self.monitors(action).map(|d| match d {
            Done::Said(s) => s,
            Done::Report(r) => describe(&r),
        })
    }

    fn change_layout(&self, action: MonitorAction) -> Result<String, String> {
        let mut inner = self.lock();
        let screens = inner.setup.screens.clone();
        let names = inner.monitors.names.clone();
        let find_screen = |w: &str| -> Result<Screen, String> {
            plan::resolve(&screens, &names, w).cloned().ok_or_else(|| {
                if screens.is_empty() {
                    "I can't see any monitors.".to_string()
                } else {
                    format!(
                        "I can't find a monitor called \"{w}\". Say left, right, laptop, or a number from 1 to {}.",
                        screens.len()
                    )
                }
            })
        };
        let mut config = inner.monitors.clone();
        let mut manual = inner.manual_profile.clone();
        let said = match action {
            MonitorAction::Assign { dashboard, monitor } => {
                let d = find_dashboard(&inner, &dashboard)?.clone();
                let s = find_screen(&monitor)?;
                let name = editable_profile(&inner, &mut config, &screens);
                let p = config.profile_mut(&name).expect("just found or made");
                // A dashboard is on one monitor at a time: putting it somewhere moves it.
                for ids in p.dashboards.values_mut() {
                    ids.retain(|x| *x != d.id);
                }
                let key = key_in(p, &screens, &names, &s);
                let on = p.dashboards.entry(key).or_default();
                let mut replaced = Vec::new();
                on.retain(|x| match inner.dashboards.get(x) {
                    Some(o) if plan::clash(&d, o) => {
                        replaced.push(format!("the {}", o.name));
                        false
                    }
                    _ => true,
                });
                on.push(d.id.clone());
                p.dashboards.retain(|_, v| !v.is_empty());
                let mut out = format!("Put the {} on {}", d.name, called(&screens, &names, &s));
                if !replaced.is_empty() {
                    out += &format!(", in place of {}", list(&replaced));
                }
                out + "."
            }
            MonitorAction::Clear { monitor, dashboard } => {
                let d = dashboard.as_deref().map(|w| find_dashboard(&inner, w)).transpose()?.cloned();
                let s = if monitor.trim().is_empty() { None } else { Some(find_screen(&monitor)?) };
                let name = editable_profile(&inner, &mut config, &screens);
                let p = config.profile_mut(&name).expect("just found or made");
                let mut removed = 0;
                for (key, ids) in &mut p.dashboards {
                    let here =
                        s.as_ref().is_none_or(|s| plan::resolve(&screens, &names, key).is_some_and(|x| x.id == s.id));
                    if here {
                        let n = ids.len();
                        ids.retain(|x| d.as_ref().is_some_and(|d| *x != d.id));
                        removed += n - ids.len();
                    }
                }
                p.dashboards.retain(|_, v| !v.is_empty());
                let place = s.as_ref().map(|s| called(&screens, &names, s));
                match (&d, &place) {
                    (Some(d), _) if removed == 0 => {
                        return Err(format!("The {} isn't on {}.", d.name, place.as_deref().unwrap_or("any monitor")));
                    }
                    (None, Some(place)) if removed == 0 => return Err(format!("There's nothing on {place}.")),
                    (Some(d), Some(place)) => format!("Took the {} off {place}.", d.name),
                    (Some(d), None) => format!("Put the {} away.", d.name),
                    (None, Some(place)) => format!("Cleared {place}."),
                    (None, None) => return Err("Which monitor?".into()),
                }
            }
            MonitorAction::UseProfile { name } => {
                if matches!(squash(&name).as_str(), "auto" | "automatic" | "default" | "") {
                    inner.manual_profile = None;
                    inner.moved_to = None;
                    self.refresh_setup(&mut inner);
                    inner.layout_profile = active_profile(&inner).0.map(|p| p.name.clone());
                    return Ok(match &inner.layout_profile {
                        Some(p) => format!("I'll choose the layout from the monitors. Using the {p} profile."),
                        None => "I'll choose the layout from the monitors.".into(),
                    });
                }
                let Some(p) = find_profile(&config, &name) else {
                    let known: Vec<String> = config.profiles.iter().map(|p| p.name.clone()).collect();
                    return Err(if known.is_empty() {
                        "You haven't saved any profiles yet. Say \"save this layout as\" and a name.".into()
                    } else {
                        format!("There's no profile called \"{name}\". There's {}.", list(&known))
                    });
                };
                let name = p.name.clone();
                inner.manual_profile = Some(name.clone());
                inner.moved_to = None;
                self.refresh_setup(&mut inner);
                inner.layout_profile = Some(name.clone());
                return Ok(format!("Using the {name} profile."));
            }
            MonitorAction::SaveProfile { name } => {
                let name = name.trim().trim_end_matches(['.', '!']).to_string();
                if name.is_empty() {
                    return Err("What should I call it?".into());
                }
                if screens.is_empty() {
                    return Err("I can't see any monitors to save.".into());
                }
                let old = config.profiles.iter().position(|p| squash(&p.name) == squash(&name));
                let replacing = old.map(|i| config.profiles.remove(i)).is_some();
                // First, so it wins whenever these monitors are connected.
                config.profiles.insert(
                    0,
                    Profile {
                        name: name.clone(),
                        monitors: screens.iter().map(|s| s.id.clone()).collect(),
                        dashboards: current_layout(&inner),
                    },
                );
                manual = None;
                if replacing {
                    format!("Updated the {name} profile.")
                } else {
                    format!("Saved this layout as {name}. I'll use it whenever these monitors are connected.")
                }
            }
            MonitorAction::Name { monitor, name } => {
                let s = find_screen(&monitor)?;
                let name = name.trim().trim_start_matches("the ").trim().to_string();
                let before = called(&screens, &names, &s);
                if name.is_empty() {
                    config.names.remove(&s.id);
                    format!("{} has no name now.", capitalise(&before))
                } else {
                    config.names.insert(s.id.clone(), name.clone());
                    format!("{} is called \"{name}\" now.", capitalise(&before))
                }
            }
            MonitorAction::List | MonitorAction::Identify | MonitorAction::Focus { .. } => {
                unreachable!("handled by monitors()")
            }
        };
        let path = self.paths.monitors_file();
        if let Err(e) = Paths::ensure(&self.paths.config).and_then(|()| config.save(&path)) {
            return Err(format!("I couldn't save {}: {e}", path.display()));
        }
        tracing::info!("monitors.toml: {said}");
        inner.monitors = config;
        inner.manual_profile = manual;
        inner.moved_to = None;
        self.refresh_setup(&mut inner);
        inner.layout_profile = active_profile(&inner).0.map(|p| p.name.clone());
        drop(inner);
        self.talk.refresh_context(self);
        Ok(said)
    }
}
