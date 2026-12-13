//! Which dashboards go on which monitor: monitor names ("the left screen"),
//! profiles, the dashboard that has the voice, and moving between monitors.
//!
//! Everything here is pure, so the rules are tested without a display.

use hikari_core::dashboard::{self, Dashboard, Dashboards, Mode, Show};
use hikari_core::ipc::{MoveTarget, Screen, Surface};
use hikari_core::monitors::{MonitorsConfig, Profile};
use std::collections::BTreeMap;

/// Monitors left to right, then top to bottom: the order they are numbered in.
pub fn ordered(screens: &[Screen]) -> Vec<&Screen> {
    let mut v: Vec<&Screen> = screens.iter().collect();
    v.sort_by_key(|s| (s.x, s.y));
    v
}

/// The names each monitor answers to besides its id: its number, where it is
/// (`left`, `right`, `middle`, `top`, `bottom`), `laptop`, `external`,
/// `primary`, and a name given in monitors.toml.
pub fn aliases(screens: &[Screen], names: &BTreeMap<String, String>) -> Vec<(Screen, u32, Vec<String>)> {
    if screens.is_empty() {
        return Vec::new();
    }
    let order = ordered(screens);
    let centre = |s: &Screen| (s.x as i64 * 2 + s.width_px as i64, s.y as i64 * 2 + s.height_px as i64);
    let (min_x, max_x) = order.iter().map(|s| centre(s).0).fold((i64::MAX, i64::MIN), |(a, b), x| (a.min(x), b.max(x)));
    let (min_y, max_y) = order.iter().map(|s| centre(s).1).fold((i64::MAX, i64::MIN), |(a, b), y| (a.min(y), b.max(y)));
    let wide = max_x - min_x > max_y - min_y;
    let externals: Vec<&&Screen> = order.iter().filter(|s| !s.internal).collect();
    let main_external = externals
        .iter()
        .copied()
        .find(|s| s.primary)
        .or_else(|| externals.iter().copied().max_by_key(|s| u64::from(s.width_px) * u64::from(s.height_px)))
        .map(|s| s.id.clone());
    let only_one_at =
        |pick: &dyn Fn(&Screen) -> i64, value: i64| order.iter().filter(|s| pick(s) == value).count() == 1;
    order
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut a = vec![(i + 1).to_string()];
            if let Some(n) = names.get(&s.id) {
                a.push(n.to_lowercase());
            }
            let (cx, cy) = centre(s);
            if order.len() > 1 {
                if wide {
                    if cx == min_x && only_one_at(&|s| centre(s).0, min_x) {
                        a.push("left".into());
                    } else if cx == max_x && only_one_at(&|s| centre(s).0, max_x) {
                        a.push("right".into());
                    } else if order.len() == 3 {
                        a.extend(["middle".into(), "center".into(), "centre".into()]);
                    }
                } else if cy == min_y && only_one_at(&|s| centre(s).1, min_y) {
                    a.extend(["top".into(), "upper".into()]);
                } else if cy == max_y && only_one_at(&|s| centre(s).1, max_y) {
                    a.extend(["bottom".into(), "lower".into()]);
                }
            }
            if s.internal {
                a.extend(["laptop".into(), "internal".into(), "built in".into()]);
            } else if main_external.as_deref() == Some(s.id.as_str()) {
                a.push("external".into());
            }
            if s.primary {
                a.push("primary".into());
            }
            ((*s).clone(), (i + 1) as u32, a)
        })
        .collect()
}

/// Reduce "the left screen", "monitor 2", "my laptop display" to "left", "2", "laptop".
fn plain(words: &str) -> String {
    const NOISE: &[&str] = &["the", "my", "a", "screen", "monitor", "display", "one", "number", "on", "to"];
    words
        .to_lowercase()
        .replace(['-', '_'], " ")
        .split_whitespace()
        .filter(|w| !NOISE.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The monitor `words` names: an id, a connector, a name from monitors.toml,
/// one of [`aliases`], or part of its make and model.
pub fn resolve<'a>(screens: &'a [Screen], names: &BTreeMap<String, String>, words: &str) -> Option<&'a Screen> {
    let raw = words.trim();
    if let Some(s) = screens.iter().find(|s| s.id.eq_ignore_ascii_case(raw) || s.connector.eq_ignore_ascii_case(raw)) {
        return Some(s);
    }
    let wanted = plain(raw);
    if wanted.is_empty() {
        return None;
    }
    let by_alias = aliases(screens, names)
        .into_iter()
        .find(|(_, _, a)| a.iter().any(|x| plain(x) == wanted))
        .and_then(|(s, _, _)| screens.iter().find(|x| x.id == s.id));
    by_alias.or_else(|| screens.iter().find(|s| wanted.len() >= 3 && s.label.to_lowercase().contains(&wanted)))
}

/// The profile to use with the monitors connected now: the first whose
/// `monitors` are exactly these.
pub fn auto_profile<'a>(config: &'a MonitorsConfig, screens: &[Screen]) -> Option<&'a Profile> {
    let mut connected: Vec<&str> = screens.iter().map(|s| s.id.as_str()).collect();
    connected.sort_unstable();
    config.profiles.iter().find(|p| {
        if p.monitors.is_empty() {
            return false;
        }
        let mut wanted: Vec<&str> =
            p.monitors.iter().filter_map(|m| resolve(screens, &config.names, m).map(|s| s.id.as_str())).collect();
        wanted.sort_unstable();
        wanted.dedup();
        wanted.len() == p.monitors.len() && wanted == connected
    })
}

/// When no profile is made for the monitors connected now, the profile for
/// a bigger set that includes them all (the desk profile, with the external
/// monitor unplugged): its dashboards move to the monitors that are left.
pub fn fallback_profile<'a>(config: &'a MonitorsConfig, screens: &[Screen]) -> Option<&'a Profile> {
    if screens.is_empty() {
        return None;
    }
    config
        .profiles
        .iter()
        .filter(|p| screens.iter().all(|s| p.monitors.iter().any(|m| resolve(screens, &config.names, m) == Some(s))))
        .min_by_key(|p| p.monitors.len())
}

/// The profile to use: an exact match, or else a fallback.
pub fn choose_profile<'a>(config: &'a MonitorsConfig, screens: &[Screen]) -> Option<&'a Profile> {
    auto_profile(config, screens).or_else(|| fallback_profile(config, screens))
}

/// Two dashboards that cannot share a monitor: both full screen, or docked
/// to the same edge. Windows can overlap anything.
pub fn clash(a: &Dashboard, b: &Dashboard) -> bool {
    match (a.mode, b.mode) {
        (Mode::Fullscreen, Mode::Fullscreen) => true,
        (Mode::Sidebar | Mode::Panel, Mode::Sidebar | Mode::Panel) => a.edge == b.edge,
        _ => false,
    }
}

/// Whether monitors.toml mentions monitor `id` anywhere.
pub fn mentioned(config: &MonitorsConfig, id: &str) -> bool {
    config.names.contains_key(id)
        || config.profiles.iter().any(|p| p.monitors.iter().chain(p.dashboards.keys()).any(|m| m == id))
}

/// What decides the layout.
pub struct Inputs<'a> {
    pub screens: &'a [Screen],
    pub config: &'a MonitorsConfig,
    /// The active profile; `None` puts the default dashboard on `voice_screen`.
    pub profile: Option<&'a Profile>,
    pub dashboards: &'a Dashboards,
    /// The HUD is shown.
    pub visible: bool,
    /// Where the voice should go when it can: the monitor under the pointer,
    /// or the one `ui.monitor` names.
    pub voice_screen: Option<&'a str>,
    /// For this session the dashboard with the voice was moved here.
    pub moved_to: Option<&'a str>,
}

/// The surfaces to show, and problems with the profile.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub surfaces: Vec<Surface>,
    pub warnings: Vec<String>,
}

/// Lay out the dashboards.
pub fn plan(i: &Inputs<'_>) -> Layout {
    let mut warnings = Vec::new();
    let order = ordered(i.screens);
    // (monitor id, dashboard id), in monitor order.
    let mut placed: Vec<(String, String)> = Vec::new();
    // Dashboards whose monitor is not connected: they move to the others.
    let mut orphans: Vec<String> = Vec::new();
    let home = i
        .voice_screen
        .and_then(|id| order.iter().find(|s| s.id == id))
        .or_else(|| order.iter().find(|s| s.primary))
        .or(order.first())
        .map(|s| s.id.clone());
    if let Some(p) = i.profile {
        for (monitor, ids) in &p.dashboards {
            let screen = resolve(i.screens, &i.config.names, monitor);
            for id in ids {
                if i.dashboards.get(id).is_none() {
                    warnings.push(format!("profile \"{}\": there is no dashboard \"{id}\"", p.name));
                } else if let Some(s) = screen {
                    if !placed.contains(&(s.id.clone(), id.clone())) {
                        placed.push((s.id.clone(), id.clone()));
                    }
                } else if !orphans.contains(id) {
                    orphans.push(id.clone());
                }
            }
        }
        if let Some(home) = &home {
            // The voice matters most: a dashboard that can have it takes the
            // place of one that can't; the others go where there's room.
            orphans
                .sort_by_key(|d| !i.dashboards.get(d).is_some_and(hikari_core::dashboard::Dashboard::can_have_voice));
            for id in orphans {
                if placed.iter().any(|(_, d)| *d == id) {
                    continue;
                }
                let dash = i.dashboards.get(&id).expect("checked");
                let get = |d: &str| i.dashboards.get(d).expect("checked");
                let clashes = |m: &str| -> Vec<&Dashboard> {
                    placed.iter().filter(|(pm, pd)| pm == m && clash(dash, get(pd))).map(|(_, pd)| get(pd)).collect()
                };
                let at_home = clashes(home);
                let target =
                    if at_home.is_empty() || (dash.can_have_voice() && at_home.iter().all(|d| !d.can_have_voice())) {
                        Some(home.clone())
                    } else {
                        order.iter().map(|s| s.id.clone()).find(|m| clashes(m).is_empty())
                    };
                if let Some(m) = target {
                    placed.retain(|(pm, pd)| pm != &m || !clash(dash, i.dashboards.get(pd).expect("checked")));
                    placed.push((m, id));
                }
            }
        }
    }
    // Something must be able to show the conversation.
    if !placed.iter().any(|(_, d)| i.dashboards.get(d).is_some_and(hikari_core::dashboard::Dashboard::can_have_voice))
        && let Some(home) = &home
        && let Some(default) = i.dashboards.get(dashboard::DEFAULT)
    {
        placed.retain(|(m, d)| m != home || !clash(default, i.dashboards.get(d).expect("checked")));
        placed.push((home.clone(), dashboard::DEFAULT.into()));
    }
    let rank = |id: &str| order.iter().position(|s| s.id == id).unwrap_or(usize::MAX);
    placed.sort_by_key(|(m, _)| rank(m));

    let shown = |d: &str| {
        let d = i.dashboards.get(d).expect("checked");
        d.show == Show::Always || i.visible
    };
    let voiced = |d: &str| i.dashboards.get(d).is_some_and(hikari_core::dashboard::Dashboard::can_have_voice);
    let owner = |placed: &[(String, String)]| -> Option<usize> {
        let candidates: Vec<usize> =
            (0..placed.len()).filter(|&k| voiced(&placed[k].1) && shown(&placed[k].1)).collect();
        // Full screen before docked (the open HUD is what you look at), then
        // the voice monitor (under the pointer, or the primary one).
        candidates.into_iter().min_by_key(|&k| {
            let away = !i.voice_screen.is_some_and(|v| placed[k].0 == v);
            let docked = i.dashboards.get(&placed[k].1).is_none_or(|d| d.mode != Mode::Fullscreen);
            (docked, away, k)
        })
    };

    // "Switch monitors": the dashboard with the voice moves, keeping the
    // voice; what was full screen on the target takes its place.
    let mut moved: Option<String> = None;
    if let Some(target) = i.moved_to.filter(|t| order.iter().any(|s| s.id == *t)) {
        let from = owner(&placed).or_else(|| placed.iter().position(|(_, d)| voiced(d)));
        if let Some(k) = from
            && placed[k].0 != target
        {
            let origin = placed[k].0.clone();
            let mode = i.dashboards.get(&placed[k].1).map(|d| d.mode);
            for (m, d) in &mut placed {
                if m == target && i.dashboards.get(d).map(|d| d.mode) == mode {
                    *m = origin.clone();
                }
            }
            placed[k].0 = target.to_string();
            moved = Some(placed[k].1.clone());
            placed.sort_by_key(|(m, _)| rank(m));
        }
    }

    let voice = moved
        .and_then(|d| placed.iter().position(|(m, x)| *x == d && i.moved_to == Some(m.as_str())))
        .filter(|&k| shown(&placed[k].1))
        .or_else(|| owner(&placed));
    let surfaces = placed
        .iter()
        .enumerate()
        .map(|(k, (m, d))| Surface {
            key: Surface::key_for(m, d),
            screen: order.iter().find(|s| s.id == *m).map(|s| (*s).clone()).expect("connected"),
            dashboard: i.dashboards.get(d).expect("checked").clone(),
            theme: None,
            voice: voice == Some(k),
        })
        .collect();
    Layout { surfaces, warnings }
}

/// The monitor `target` names, seen from `current` (where the HUD is, or
/// would open). `Here` is not handled: it needs the pointer.
pub fn pick(screens: &[Screen], current: Option<&Screen>, target: MoveTarget) -> Result<Screen, String> {
    let order = ordered(screens);
    if order.is_empty() {
        return Err("I can't see any monitors.".into());
    }
    let centre = |s: &Screen| s.x as i64 + s.width_px as i64 / 2;
    let at = current.and_then(|c| order.iter().position(|s| s.id == c.id));
    let only_one = order.len() == 1;
    let found = match target {
        MoveTarget::Next | MoveTarget::Here => {
            if only_one {
                return Err("There's only one monitor.".into());
            }
            Some(order[at.map_or(0, |i| (i + 1) % order.len())])
        }
        MoveTarget::Left | MoveTarget::Right => {
            if only_one {
                return Err("There's only one monitor.".into());
            }
            let from = current.map_or(i64::MIN / 2, centre);
            let side = |s: &&&Screen| if target == MoveTarget::Left { centre(s) < from } else { centre(s) > from };
            let nearest = order.iter().filter(side).min_by_key(|s| (centre(s) - from).abs()).copied();
            if nearest.is_none() {
                let side = if target == MoveTarget::Left { "left" } else { "right" };
                return Err(format!("There's no monitor to the {side}."));
            }
            nearest
        }
        MoveTarget::Number(n) => match (n as usize).checked_sub(1).and_then(|i| order.get(i)) {
            Some(s) => Some(*s),
            _ if only_one => return Err("There's only one monitor.".into()),
            _ => return Err(format!("There are only {} monitors.", order.len())),
        },
        MoveTarget::Internal => order.iter().find(|s| s.internal).copied(),
        MoveTarget::External => {
            // Prefer one the HUD is not already on.
            let external = || order.iter().filter(|s| !s.internal);
            external().find(|s| Some(s.id.as_str()) != current.map(|c| c.id.as_str())).or(external().next()).copied()
        }
    };
    found.cloned().ok_or_else(|| match target {
        MoveTarget::Internal => "I can't find a laptop screen.".into(),
        _ => "There's no external monitor.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(id: &str, x: i32, width: u32, internal: bool) -> Screen {
        Screen {
            id: id.into(),
            connector: id.into(),
            label: if internal { "BOE NV122WUM-N42".into() } else { "Gigabyte M27UP".into() },
            internal,
            primary: !internal,
            x,
            y: 0,
            width_px: width,
            height_px: 1080,
            scale: 1.0,
            refresh_mhz: 60_000,
        }
    }

    /// The laptop on the left, a 4K monitor on the right, listed out of order.
    fn desk() -> Vec<Screen> {
        vec![screen("GBT-1", 1920, 3840, false), screen("BOE-2", 0, 1920, true)]
    }

    fn names() -> BTreeMap<String, String> {
        BTreeMap::from([("GBT-1".to_string(), "Big".to_string())])
    }

    #[test]
    fn no_monitors_no_names() {
        assert!(aliases(&[], &names()).is_empty());
        assert!(resolve(&[], &names(), "left").is_none());
    }

    #[test]
    fn monitors_answer_to_where_they_are() {
        let s = desk();
        let n = names();
        let id = |w: &str| resolve(&s, &n, w).map(|s| s.id.clone());
        assert_eq!(id("the left screen").as_deref(), Some("BOE-2"));
        assert_eq!(id("right monitor").as_deref(), Some("GBT-1"));
        assert_eq!(id("monitor 1").as_deref(), Some("BOE-2"));
        assert_eq!(id("2").as_deref(), Some("GBT-1"));
        assert_eq!(id("my laptop display").as_deref(), Some("BOE-2"));
        assert_eq!(id("external").as_deref(), Some("GBT-1"));
        assert_eq!(id("the big screen").as_deref(), Some("GBT-1"));
        assert_eq!(id("gigabyte").as_deref(), Some("GBT-1"));
        assert_eq!(id("DP-9"), None);
        assert_eq!(id("middle"), None);
        // One monitor is neither left nor right.
        let one = vec![screen("BOE-2", 0, 1920, true)];
        assert_eq!(resolve(&one, &n, "left"), None);
        // Three in a row have a middle.
        let three = vec![screen("A", 0, 1920, false), screen("B", 1920, 1920, false), screen("C", 3840, 1920, false)];
        assert_eq!(resolve(&three, &n, "the middle screen").map(|s| s.id.as_str()), Some("B"));
    }

    fn config() -> MonitorsConfig {
        MonitorsConfig::parse(
            r#"
[names]
"GBT-1" = "big"
[[profile]]
name = "desk"
monitors = ["big", "BOE-2"]
[profile.dashboards]
big = "main-hud"
laptop = ["minimal-clock", "sidebar"]
[[profile]]
name = "laptop only"
monitors = ["BOE-2"]
[profile.dashboards]
laptop = "main-hud"
"#,
            "test",
        )
        .0
    }

    #[test]
    fn profiles_follow_the_connected_monitors() {
        let c = config();
        assert_eq!(auto_profile(&c, &desk()).unwrap().name, "desk");
        assert_eq!(auto_profile(&c, &desk()[1..]).unwrap().name, "laptop only");
        let other = vec![screen("DELL-9", 0, 2560, false)];
        assert!(auto_profile(&c, &other).is_none());
        assert!(mentioned(&c, "GBT-1") && !mentioned(&c, "DELL-9"));
    }

    fn layout(profile: Option<&str>, visible: bool, voice: Option<&str>, moved: Option<&str>) -> Vec<(String, bool)> {
        let s = desk();
        let c = config();
        let d = Dashboards::from_sources(&hikari_core::dashboard::examples());
        let p = profile.and_then(|n| c.profile(n));
        let out = plan(&Inputs {
            screens: &s,
            config: &c,
            profile: p,
            dashboards: &d,
            visible,
            voice_screen: voice,
            moved_to: moved,
        });
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let mut v: Vec<(String, bool)> = out.surfaces.into_iter().map(|s| (s.key, s.voice)).collect();
        v.sort();
        v
    }

    #[test]
    fn without_a_profile_the_hud_goes_where_the_voice_is() {
        assert_eq!(layout(None, true, Some("BOE-2"), None), [("BOE-2/main-hud".into(), true)]);
        // No pointer: the primary monitor.
        assert_eq!(layout(None, true, None, None), [("GBT-1/main-hud".into(), true)]);
        assert_eq!(layout(None, true, Some("BOE-2"), Some("GBT-1")), [("GBT-1/main-hud".into(), true)]);
    }

    #[test]
    fn a_profile_places_each_dashboard_and_one_gets_the_voice() {
        // The open HUD has the voice, even with the pointer by the sidebar.
        let shown = layout(Some("desk"), true, Some("BOE-2"), None);
        assert_eq!(
            shown,
            [("BOE-2/minimal-clock".into(), false), ("BOE-2/sidebar".into(), false), ("GBT-1/main-hud".into(), true)]
        );
        // Pointer on the big screen: the main HUD has it.
        let shown = layout(Some("desk"), true, Some("GBT-1"), None);
        assert!(shown.contains(&("GBT-1/main-hud".into(), true)));
        // HUD hidden: only the always-on sidebar is up, so it has the voice.
        let hidden = layout(Some("desk"), false, Some("GBT-1"), None);
        assert!(hidden.contains(&("BOE-2/sidebar".into(), true)));
        assert!(hidden.contains(&("GBT-1/main-hud".into(), false)));
    }

    #[test]
    fn switching_monitors_swaps_fullscreen_dashboards() {
        let moved = layout(Some("desk"), true, Some("GBT-1"), Some("BOE-2"));
        assert_eq!(
            moved,
            [("BOE-2/main-hud".into(), true), ("BOE-2/sidebar".into(), false), ("GBT-1/minimal-clock".into(), false)]
        );
    }

    #[test]
    fn profile_mistakes_are_warnings() {
        let s = desk();
        let (c, _) = MonitorsConfig::parse(
            "[[profile]]\nname = \"x\"\n[profile.dashboards]\nleft = \"nope\"\nhallway = \"main-hud\"\n",
            "t",
        );
        let d = Dashboards::from_sources(&hikari_core::dashboard::examples());
        let out = plan(&Inputs {
            screens: &s,
            config: &c,
            profile: c.profile("x"),
            dashboards: &d,
            visible: true,
            voice_screen: None,
            moved_to: None,
        });
        // The unknown dashboard is a warning; the monitor that isn't
        // connected is not (it may be unplugged), and its dashboard moves.
        assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
        let keys: Vec<&str> = out.surfaces.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["GBT-1/main-hud"]);
    }

    #[test]
    fn unplugging_a_monitor_moves_its_dashboards() {
        let c = config();
        let laptop = vec![screen("BOE-2", 0, 1920, true)];
        // Only the desk profile mentions the big screen with the laptop.
        let (c2, _) = MonitorsConfig::parse(
            "[[profile]]\nname = \"desk\"\nmonitors = [\"GBT-1\", \"BOE-2\"]\n[profile.dashboards]\n\"GBT-1\" = \"main-hud\"\n\"BOE-2\" = [\"minimal-clock\", \"sidebar\"]\n",
            "t",
        );
        assert_eq!(choose_profile(&c, &laptop).unwrap().name, "laptop only");
        let p = choose_profile(&c2, &laptop).unwrap();
        assert_eq!(p.name, "desk");
        let d = Dashboards::from_sources(&hikari_core::dashboard::examples());
        let out = plan(&Inputs {
            screens: &laptop,
            config: &c2,
            profile: Some(p),
            dashboards: &d,
            visible: true,
            voice_screen: None,
            moved_to: None,
        });
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let mut keys: Vec<(&str, bool)> = out.surfaces.iter().map(|s| (s.key.as_str(), s.voice)).collect();
        keys.sort();
        // The HUD replaces the clock (both full screen); the sidebar stays.
        assert_eq!(keys, [("BOE-2/main-hud", true), ("BOE-2/sidebar", false)]);
    }

    #[test]
    fn a_layout_without_a_voice_gets_the_hud() {
        let s = desk();
        let (c, _) =
            MonitorsConfig::parse("[[profile]]\nname = \"x\"\n[profile.dashboards]\nleft = \"minimal-clock\"\n", "t");
        let d = Dashboards::from_sources(&hikari_core::dashboard::examples());
        let out = plan(&Inputs {
            screens: &s,
            config: &c,
            profile: c.profile("x"),
            dashboards: &d,
            visible: true,
            voice_screen: Some("BOE-2"),
            moved_to: None,
        });
        let keys: Vec<(&str, bool)> = out.surfaces.iter().map(|s| (s.key.as_str(), s.voice)).collect();
        assert_eq!(keys, [("BOE-2/main-hud", true)]);
    }

    #[test]
    fn next_goes_round() {
        let s = desk();
        assert_eq!(pick(&s, Some(&s[1]), MoveTarget::Next).unwrap().id, "GBT-1");
        assert_eq!(pick(&s, Some(&s[0]), MoveTarget::Next).unwrap().id, "BOE-2");
        // Not knowing where it is, start from the left.
        assert_eq!(pick(&s, None, MoveTarget::Next).unwrap().id, "BOE-2");
    }

    #[test]
    fn sides_numbers_and_kinds() {
        let s = desk();
        assert_eq!(pick(&s, Some(&s[1]), MoveTarget::Right).unwrap().id, "GBT-1");
        assert_eq!(pick(&s, Some(&s[0]), MoveTarget::Left).unwrap().id, "BOE-2");
        assert_eq!(pick(&s, Some(&s[1]), MoveTarget::Left).unwrap_err(), "There's no monitor to the left.");
        assert_eq!(pick(&s, None, MoveTarget::Number(1)).unwrap().id, "BOE-2");
        assert_eq!(pick(&s, None, MoveTarget::Number(3)).unwrap_err(), "There are only 2 monitors.");
        assert_eq!(pick(&s, None, MoveTarget::Internal).unwrap().id, "BOE-2");
        assert_eq!(pick(&s, Some(&s[0]), MoveTarget::External).unwrap().id, "GBT-1");
    }

    #[test]
    fn one_monitor_says_so() {
        let s = vec![screen("BOE-2", 0, 1920, true)];
        assert_eq!(pick(&s, Some(&s[0]), MoveTarget::Next).unwrap_err(), "There's only one monitor.");
        assert_eq!(pick(&s, None, MoveTarget::External).unwrap_err(), "There's no external monitor.");
    }
}
