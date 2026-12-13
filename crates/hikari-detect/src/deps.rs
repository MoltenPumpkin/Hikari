//! Checking native dependencies and building install commands.

use crate::dbus::BusNames;
use crate::host::Host;
use crate::libs;
use hikari_core::profile::{AudioServer, DisplayServer, InitSystem, PackageManager, Privilege, SystemProfile};
use serde::Deserialize;
use std::collections::BTreeMap;

/// The dependency table shipped with Hikari.
pub const DEPS_TOML: &str = include_str!("../data/deps.toml");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Required,
    Recommended,
    Optional,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    #[default]
    Runtime,
    Build,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct When {
    pub display: Option<String>,
    pub gpu: Option<String>,
    #[serde(default)]
    pub desktop: Vec<String>,
    #[serde(default)]
    pub desktop_not: Vec<String>,
    pub init_not: Option<String>,
    pub audio: Option<String>,
    #[serde(default)]
    pub battery: bool,
    #[serde(default)]
    pub bluetooth: bool,
    #[serde(default)]
    pub external_monitor: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    #[serde(default)]
    pub libs: Vec<String>,
    #[serde(default)]
    pub bins: Vec<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    pub session_bus: Option<String>,
    pub system_bus: Option<String>,
    #[serde(default)]
    pub gpu_vulkan: bool,
}

/// One entry of the dependency table.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dep {
    pub id: String,
    pub name: String,
    pub purpose: String,
    pub level: Level,
    #[serde(default)]
    pub stage: Stage,
    #[serde(default)]
    pub when: When,
    pub check: Check,
    #[serde(default)]
    pub packages: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub notes: BTreeMap<String, String>,
    /// Whether `--verify-packages` should check these names (see deps.toml).
    #[serde(default = "yes")]
    pub verify: bool,
}

fn yes() -> bool {
    true
}

impl Dep {
    /// Package names for a package manager (alternatives still unresolved).
    pub fn packages_for(&self, pm: &PackageManager) -> &[String] {
        self.packages.get(pm.as_str()).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The note for a package manager, falling back to the general note.
    pub fn note_for(&self, pm: Option<&PackageManager>) -> Option<&str> {
        pm.and_then(|p| self.notes.get(p.as_str())).or_else(|| self.notes.get("other")).map(String::as_str)
    }
}

#[derive(Deserialize)]
struct Table {
    dep: Vec<Dep>,
}

/// Parse the built-in dependency table.
pub fn table() -> Vec<Dep> {
    toml::from_str::<Table>(DEPS_TOML).expect("data/deps.toml is valid (checked by tests)").dep
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Present,
    Missing,
    /// The check needs a bus that is not reachable from here.
    Unknown,
}

/// A dependency that applies to this machine, and whether it is satisfied.
#[derive(Debug, Clone)]
pub struct DepResult {
    pub dep: Dep,
    pub status: Status,
}

/// Facts about the machine that conditions need beyond the profile.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub bluetooth: bool,
}

impl Facts {
    pub fn gather(host: &Host) -> Self {
        Self { bluetooth: !host.list("/sys/class/bluetooth").is_empty() }
    }
}

fn applies(w: &When, p: &SystemProfile, facts: &Facts) -> bool {
    let display_ok = match w.display.as_deref() {
        Some("x11") => p.session.display_server == DisplayServer::X11,
        Some("wayland") => p.session.display_server == DisplayServer::Wayland,
        Some(_) => false,
        None => true,
    };
    let desktop = p.session.desktop.as_deref().unwrap_or("");
    display_ok
        && w.gpu.as_ref().is_none_or(|v| p.gpus.iter().any(|g| g.vendor.as_str() == v))
        && (w.desktop.is_empty() || w.desktop.iter().any(|d| d == desktop))
        && !w.desktop_not.iter().any(|d| d == desktop)
        && w.init_not.as_ref().is_none_or(|i| p.init.system.as_str() != i && p.init.system != InitSystem::Unknown)
        && w.audio.as_ref().is_none_or(|a| match a.as_str() {
            "pipewire" => p.audio.server == AudioServer::PipeWire,
            other => p.audio.server.as_str() == other,
        })
        && (!w.battery || !p.power.batteries.is_empty())
        && (!w.bluetooth || facts.bluetooth)
        && (!w.external_monitor || p.monitors.iter().any(|m| !m.internal))
}

fn check(dep: &Dep, host: &Host, p: &SystemProfile, buses: &BusNames) -> Status {
    let c = &dep.check;
    let mut unknown = false;
    let mut found = c.libs.iter().any(|l| libs::available(host, l))
        || c.bins.iter().any(|b| host.which(b).is_some())
        || c.paths.iter().any(|f| host.exists(f));
    for (name, names) in [(&c.session_bus, &buses.session), (&c.system_bus, &buses.system)] {
        if let Some(name) = name {
            match names {
                Some(list) => found |= list.iter().any(|n| n == name),
                None => unknown = true,
            }
        }
    }
    if c.gpu_vulkan {
        let vendor = dep.when.gpu.as_deref();
        found |= p.gpus.iter().filter(|g| vendor.is_none_or(|v| g.vendor.as_str() == v)).any(|g| g.vulkan);
    }
    match (found, unknown) {
        (true, _) => Status::Present,
        (false, true) => Status::Unknown,
        (false, false) => Status::Missing,
    }
}

/// Evaluate every dependency that applies to this machine.
pub fn evaluate(
    host: &Host,
    p: &SystemProfile,
    buses: &BusNames,
    facts: &Facts,
    stage: Option<Stage>,
) -> Vec<DepResult> {
    table()
        .into_iter()
        .filter(|d| stage.is_none_or(|s| d.stage == s))
        .filter(|d| applies(&d.when, p, facts))
        .map(|dep| {
            let status = check(&dep, host, p, buses);
            DepResult { dep, status }
        })
        .collect()
}

/// Whether the package manager knows a package; `None` when it cannot be asked.
pub fn package_known(host: &Host, pm: &PackageManager, name: &str) -> Option<bool> {
    let ok = |out: Option<String>| Some(out.is_some_and(|s| !s.trim().is_empty()));
    match pm {
        PackageManager::Apt => {
            let out = host.run("apt-cache", &["policy", name])?;
            Some(out.lines().any(|l| l.trim().starts_with("Candidate:") && !l.contains("(none)")))
        }
        PackageManager::Dnf => host.which("dnf").map(|_| ok(host.run("dnf", &["-q", "repoquery", name])))?,
        PackageManager::Pacman => host.which("pacman").map(|_| ok(host.run("pacman", &["-Si", name])))?,
        PackageManager::Zypper => {
            host.which("zypper").map(|_| ok(host.run("zypper", &["--non-interactive", "-q", "search", "-x", name])))?
        }
        PackageManager::Apk => host.which("apk").map(|_| ok(host.run("apk", &["search", "-e", name])))?,
        PackageManager::Xbps => host.which("xbps-query").map(|_| ok(host.run("xbps-query", &["-R", name])))?,
        PackageManager::Emerge => {
            let (cat, pkg) = name.split_once('/')?;
            let repo = ["/var/db/repos/gentoo", "/usr/portage"].iter().find(|r| host.exists(r))?;
            Some(host.exists(format!("{repo}/{cat}/{pkg}")))
        }
        _ => None,
    }
}

/// Resolve `a|b` alternatives to the first name the package manager knows.
pub fn resolve(host: &Host, pm: &PackageManager, entry: &str) -> String {
    let options: Vec<&str> = entry.split('|').map(str::trim).collect();
    if options.len() > 1 {
        for o in &options {
            if package_known(host, pm, o) == Some(true) {
                return o.to_string();
            }
        }
    }
    options[0].to_string()
}

/// The command that installs `packages`.
pub fn install_command(pm: &PackageManager, privilege: &Privilege, nixos: bool, packages: &[String]) -> Option<String> {
    if packages.is_empty() {
        return None;
    }
    let list = packages.join(" ");
    let root = match privilege {
        Privilege::Sudo => "sudo ",
        Privilege::Doas => "doas ",
        Privilege::Run0 => "run0 ",
        _ => "",
    };
    Some(match pm {
        PackageManager::Apt => format!("{root}apt install {list}"),
        PackageManager::Dnf => format!("{root}dnf install {list}"),
        PackageManager::Pacman => format!("{root}pacman -S --needed {list}"),
        PackageManager::Zypper => format!("{root}zypper install {list}"),
        PackageManager::Apk => format!("{root}apk add {list}"),
        PackageManager::Xbps => format!("{root}xbps-install -S {list}"),
        PackageManager::Emerge => format!("{root}emerge --ask --noreplace {list}"),
        PackageManager::Nix if nixos => {
            let attrs: Vec<String> = packages.iter().map(|p| format!("pkgs.{p}")).collect();
            format!("# add to environment.systemPackages in configuration.nix: {}", attrs.join(" "))
        }
        PackageManager::Nix => {
            let refs: Vec<String> = packages.iter().map(|p| format!("nixpkgs#{p}")).collect();
            format!("nix profile install {}", refs.join(" "))
        }
        PackageManager::Other(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::FakeRunner;
    use crate::host::fixture::Fixture;
    use hikari_core::profile::{Battery, Gpu, GpuVendor, Monitor};

    #[test]
    fn table_parses_and_is_consistent() {
        let deps = table();
        assert!(deps.len() > 20);
        let mut ids: Vec<_> = deps.iter().map(|d| d.id.as_str()).collect();
        ids.sort();
        let before = ids.len();
        ids.dedup();
        assert_eq!(before, ids.len(), "duplicate dependency ids");
        let managers: Vec<&str> = PackageManager::known().iter().map(PackageManager::as_str).collect();
        for d in &deps {
            for pm in d.packages.keys() {
                assert!(managers.contains(&pm.as_str()), "{}: unknown package manager {pm}", d.id);
            }
            for key in d.notes.keys() {
                assert!(key == "other" || managers.contains(&key.as_str()), "{}: unknown notes key {key}", d.id);
            }
            let c = &d.check;
            assert!(
                !(c.libs.is_empty()
                    && c.bins.is_empty()
                    && c.paths.is_empty()
                    && c.session_bus.is_none()
                    && c.system_bus.is_none()
                    && !c.gpu_vulkan),
                "{}: no check",
                d.id
            );
            assert!(!d.packages.is_empty() || !d.notes.is_empty(), "{}: no way to install", d.id);
        }
    }

    fn mint_laptop() -> SystemProfile {
        let mut p = SystemProfile::default();
        p.session.display_server = DisplayServer::X11;
        p.session.desktop = Some("cinnamon".into());
        p.init.system = InitSystem::Systemd;
        p.audio.server = AudioServer::PipeWire;
        p.power.batteries.push(Battery::default());
        p.gpus.push(Gpu { vendor: GpuVendor::Amd, vulkan: false, ..Default::default() });
        p.monitors.push(Monitor { internal: true, ..Default::default() });
        p.monitors.push(Monitor { internal: false, ..Default::default() });
        p
    }

    #[test]
    fn conditions_select_relevant_deps() {
        let fx = Fixture::new();
        let host = fx.host(&[]);
        let results = evaluate(&host, &mint_laptop(), &BusNames::default(), &Facts::default(), Some(Stage::Runtime));
        let ids: Vec<&str> = results.iter().map(|r| r.dep.id.as_str()).collect();
        for expected in ["xkbcommon-x11", "vulkan-amd", "portal-xapp", "pipewire-alsa", "upower", "ddcutil"] {
            assert!(ids.contains(&expected), "missing {expected}");
        }
        for absent in ["wayland-client", "vulkan-nvidia", "portal-kde", "logind", "bluez", "kwallet", "rust"] {
            assert!(!ids.contains(&absent), "unexpected {absent}");
        }
        let upower = results.iter().find(|r| r.dep.id == "upower").unwrap();
        assert_eq!(upower.status, Status::Unknown, "no system bus here");
        let alsa = results.iter().find(|r| r.dep.id == "alsa-lib").unwrap();
        assert_eq!(alsa.status, Status::Missing);
    }

    #[test]
    fn checks_libs_paths_and_bus_names() {
        let fx = Fixture::new()
            .file("usr/lib/x86_64-linux-gnu/libasound.so.2", "")
            .file("usr/share/xdg-desktop-portal/portals/xapp.portal", "");
        let host = fx.host(&[]);
        let buses = BusNames { session: Some(vec!["org.freedesktop.secrets".into()]), system: Some(vec![]) };
        let results = evaluate(&host, &mint_laptop(), &buses, &Facts::default(), None);
        let status = |id: &str| results.iter().find(|r| r.dep.id == id).unwrap().status;
        assert_eq!(status("alsa-lib"), Status::Present);
        assert_eq!(status("portal-xapp"), Status::Present);
        assert_eq!(status("secret-service"), Status::Present);
        assert_eq!(status("upower"), Status::Missing);
        assert_eq!(status("vulkan-amd"), Status::Missing);
    }

    #[test]
    fn alternatives_resolve_with_apt() {
        let fx = Fixture::new().bin("apt-cache");
        let runner = FakeRunner::default()
            .with("apt-cache policy libasound2t64", "libasound2t64:\n  Installed: (none)\n  Candidate: 1.2.11-1\n")
            .with("apt-cache policy libasound2", "libasound2:\n  Installed: (none)\n  Candidate: (none)\n");
        let host = fx.host_with(&[], runner);
        assert_eq!(resolve(&host, &PackageManager::Apt, "libasound2t64|libasound2"), "libasound2t64");
        let fx_old = Fixture::new().bin("apt-cache");
        let runner = FakeRunner::default().with("apt-cache policy libasound2", "libasound2:\n  Candidate: 1.2.6\n");
        assert_eq!(
            resolve(&fx_old.host_with(&[], runner), &PackageManager::Apt, "libasound2t64|libasound2"),
            "libasound2"
        );
    }

    #[test]
    fn install_commands() {
        let pk = |v: &[&str]| v.iter().map(std::string::ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            install_command(&PackageManager::Apt, &Privilege::Sudo, false, &pk(&["a", "b"])).unwrap(),
            "sudo apt install a b"
        );
        assert_eq!(
            install_command(&PackageManager::Pacman, &Privilege::Doas, false, &pk(&["a"])).unwrap(),
            "doas pacman -S --needed a"
        );
        assert_eq!(
            install_command(&PackageManager::Nix, &Privilege::None, false, &pk(&["a"])).unwrap(),
            "nix profile install nixpkgs#a"
        );
        assert!(install_command(&PackageManager::Nix, &Privilege::Sudo, true, &pk(&["a"])).unwrap().contains("pkgs.a"));
        assert_eq!(install_command(&PackageManager::Apt, &Privilege::Sudo, false, &[]), None);
    }
}
