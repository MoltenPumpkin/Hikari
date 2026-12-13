//! `hikari monitors` and `hikari dashboards`.

use crate::control::{finish, running, send};
use crate::style::{dim, heading, ok, warn};
use anyhow::{Result, bail};
use clap::Subcommand;
use hikari_core::dashboard::Dashboards;
use hikari_core::ipc::{MonitorAction, MonitorsReport, Reply, Request};
use hikari_core::paths::Paths;

#[derive(Subcommand)]
pub enum MonitorsCommand {
    /// Each monitor, the names it answers to, and what is on it (the default).
    List,
    /// Show each monitor's number and name on it for a few seconds.
    Identify,
    /// Put a dashboard on a monitor: `hikari monitors assign minimal clock on left`.
    /// The monitor is a number, left/right, laptop/external, a name you gave
    /// it, or its connector.
    Assign {
        #[arg(trailing_var_arg = true, required = true, num_args = 2..)]
        words: Vec<String>,
    },
    /// Take every dashboard off a monitor, or only `--dashboard`.
    Clear {
        #[arg(trailing_var_arg = true, required = true)]
        monitor: Vec<String>,
        #[arg(long)]
        dashboard: Option<String>,
    },
    /// Take a dashboard off whichever monitor it is on.
    Remove { dashboard: String },
    /// Use a saved profile until the monitors change; `auto` goes back to choosing.
    Profile {
        #[arg(trailing_var_arg = true, required = true)]
        name: Vec<String>,
    },
    /// Save the current layout as a profile for the monitors connected now.
    Save {
        #[arg(trailing_var_arg = true, required = true)]
        name: Vec<String>,
    },
    /// Give a monitor a name to call it by: `hikari monitors name 2 big`.
    Name {
        monitor: String,
        /// Leave out to remove the name.
        #[arg(trailing_var_arg = true)]
        name: Vec<String>,
    },
}

pub async fn run(paths: &Paths, cmd: Option<MonitorsCommand>) -> Result<()> {
    if !running(paths).await {
        bail!("Hikari is not running, so it can't see the monitors. Start it with `hikari start`.");
    }
    let action = match cmd.unwrap_or(MonitorsCommand::List) {
        MonitorsCommand::List => MonitorAction::List,
        MonitorsCommand::Identify => MonitorAction::Identify,
        MonitorsCommand::Assign { words } => {
            let (dashboard, monitor) = split_assign(&words, &Dashboards::load(&paths.dashboards()));
            MonitorAction::Assign { dashboard, monitor }
        }
        MonitorsCommand::Clear { monitor, dashboard } => MonitorAction::Clear { monitor: monitor.join(" "), dashboard },
        MonitorsCommand::Remove { dashboard } => {
            MonitorAction::Clear { monitor: String::new(), dashboard: Some(dashboard) }
        }
        MonitorsCommand::Profile { name } => MonitorAction::UseProfile { name: name.join(" ") },
        MonitorsCommand::Save { name } => MonitorAction::SaveProfile { name: name.join(" ") },
        MonitorsCommand::Name { monitor, name } => MonitorAction::Name { monitor, name: name.join(" ") },
    };
    match send(paths, Request::Monitors(action)).await? {
        Reply::Monitors(r) => {
            print!("{}", render(&r, paths));
            Ok(())
        }
        other => finish(other),
    }
}

/// "desk clock on 2" → ("desk clock", "2"): the longest start that names a
/// dashboard, or else the first word; an "on" or "to" between is dropped.
fn split_assign(words: &[String], dashboards: &Dashboards) -> (String, String) {
    let at = (1..words.len()).rev().find(|&k| dashboards.find(&words[..k].join(" ")).is_some()).unwrap_or(1);
    let mut rest = &words[at..];
    if rest.len() > 1 && matches!(rest[0].as_str(), "on" | "to" | "onto") {
        rest = &rest[1..];
    }
    (words[..at].join(" "), rest.join(" "))
}

pub fn render(r: &MonitorsReport, paths: &Paths) -> String {
    let mut out = String::new();
    out.push_str(&format!("{}\n", heading("MONITORS")));
    if r.monitors.is_empty() {
        out.push_str(&format!("  {}\n", dim("none detected")));
    }
    for m in &r.monitors {
        let s = &m.screen;
        out.push_str(&format!(
            "  {}  {}  {}\n",
            ok(&m.number.to_string()),
            s.label,
            dim(&format!("{} · {}×{} at {},{} · id {}", s.connector, s.width_px, s.height_px, s.x, s.y, s.id))
        ));
        if !m.aliases.is_empty() {
            out.push_str(&format!("     {} {}\n", dim("called"), m.aliases.join(", ")));
        }
        let on = if m.dashboards.is_empty() { dim("nothing") } else { m.dashboards.join(", ") };
        let voice = if m.voice { format!(" {}", dim("(voice)")) } else { String::new() };
        out.push_str(&format!("     {} {on}{voice}\n", dim("shows ")));
    }
    let profile = match (&r.profile, r.manual) {
        (Some(p), true) => format!("{p} {}", dim("(chosen by hand until the monitors change)")),
        (Some(p), false) => format!("{p} {}", dim("(matches these monitors)")),
        (None, _) => dim("none: the main HUD goes on the primary monitor"),
    };
    out.push_str(&format!("{}\n  {profile}\n", heading("PROFILE")));
    if r.profiles.len() > 1 || (r.profiles.len() == 1 && r.profile.is_none()) {
        out.push_str(&format!("  {} {}\n", dim("saved:"), r.profiles.join(", ")));
    }
    if !r.warnings.is_empty() {
        out.push_str(&format!("{}\n", heading("WARNINGS")));
        for w in &r.warnings {
            out.push_str(&format!("  {} {w}\n", warn("!")));
        }
    }
    out.push_str(&format!(
        "{}\n",
        dim(&format!("Layouts are saved in {}. Try `hikari monitors identify`.", paths.monitors_file().display()))
    ));
    out
}

#[derive(Debug, clap::Subcommand)]
pub enum DashboardsCommand {
    /// Show a dashboard in the HUD's place on the voice's monitor.
    Show {
        #[arg(required = true, num_args = 1..)]
        name: Vec<String>,
    },
    /// Go back to the HUD.
    Back,
}

/// List the dashboards or the widgets (needing no daemon), or show one.
pub async fn dashboards(paths: &Paths, command: Option<DashboardsCommand>, widgets: bool) -> anyhow::Result<()> {
    let dashboard = match command {
        Some(DashboardsCommand::Show { name }) => Some(name.join(" ")),
        Some(DashboardsCommand::Back) => None,
        None => {
            if widgets {
                list_widgets();
            } else {
                list_dashboards(paths);
            }
            return Ok(());
        }
    };
    crate::control::simple(paths, Request::Monitors(MonitorAction::Focus { dashboard })).await
}

fn list_widgets() {
    use hikari_core::widgets::{CATALOG, Data};
    for w in CATALOG {
        let needs = match w.data {
            Data::None => "",
            Data::Voice => " (the voice)",
            Data::System => " (live readings)",
            Data::Sky => " (the sky)",
            Data::Today => " (Wikipedia, your day)",
        };
        println!("  {:<16} {}{}", w.name, w.summary, dim(needs));
    }
    println!("{}", dim("Place them in a dashboard file with [[widgets]] kind = \"name\" (see docs/dashboards.md)"));
}

fn list_dashboards(paths: &Paths) {
    let all = Dashboards::load(&paths.dashboards());
    for d in all.all() {
        let what = if d.description.is_empty() {
            match d.layout {
                hikari_core::dashboard::Layout::Core => "the full HUD".to_string(),
                _ => d.widgets.iter().map(|w| w.kind.as_str()).collect::<Vec<_>>().join(", "),
            }
        } else {
            d.description.clone()
        };
        let mode = format!("{:?}", d.mode).to_lowercase();
        println!("  {:<16} {:<18} {}", d.id, d.name, dim(&format!("{mode} · {what}")));
    }
    for w in &all.warnings {
        println!("  {} {w}", warn("!"));
    }
    println!("{}", dim(&format!("Add your own in {} (see docs/dashboards.md)", paths.dashboards().display())));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assign_splits_where_the_dashboard_name_ends() {
        let d = Dashboards::from_sources(&[]);
        let w = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!(split_assign(&w("minimal clock on 2"), &d), ("minimal clock".into(), "2".into()));
        assert_eq!(split_assign(&w("sidebar the left screen"), &d), ("sidebar".into(), "the left screen".into()));
        assert_eq!(split_assign(&w("voice-panel external"), &d), ("voice-panel".into(), "external".into()));
        assert_eq!(split_assign(&w("nope 2"), &d), ("nope".into(), "2".into()));
    }
}
