//! Hardware and environment detection for Hikari.
//!
//! [`detect`] builds a [`SystemProfile`] from `/proc`, `/sys`, the
//! environment, D-Bus and the display server, applies the user's overrides
//! from `~/.config/hikari/system.toml`, and is cheap enough to re-run on
//! hotplug ([`refresh`]).

pub mod audio;
pub mod dbus;
pub mod deps;
pub mod edid;
pub mod gpu;
pub mod hardware;
pub mod host;
pub mod hotplug;
pub mod http;
pub mod libs;
pub mod locale;
pub mod location;
pub mod monitors;
pub mod os;
pub mod session;
pub mod theme;
pub mod wayland;
pub mod x11;

use hikari_core::layered;
use hikari_core::paths::Paths;
use hikari_core::profile::{DisplayServer, Location, LocationSource, SCHEMA_VERSION, SystemProfile};
use host::Host;
use hotplug::Section;
use std::time::Duration;

/// Seconds since the Unix epoch.
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// How long a detected location is reused before asking again.
pub const LOCATION_MAX_AGE: u64 = 24 * 60 * 60;

/// Detection options.
#[derive(Debug, Clone)]
pub struct Options {
    /// Allow network requests (the IP-geolocation fallback).
    pub network: bool,
    pub ip_provider: location::IpProvider,
    pub geoclue_wait: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self { network: true, ip_provider: location::DEFAULT_IP_PROVIDER, geoclue_wait: Duration::from_secs(5) }
    }
}

/// The outcome of a detection run.
#[derive(Debug, Clone)]
pub struct Detection {
    /// The profile with overrides applied.
    pub profile: SystemProfile,
    /// Dotted keys whose values came from `system.toml`.
    pub overridden: Vec<String>,
    /// Keys in `system.toml` that match nothing.
    pub unknown_overrides: Vec<String>,
    /// Bus names, for the dependency check.
    pub bus_names: dbus::BusNames,
}

/// Results of the live display-server probes.
#[derive(Debug, Clone, Default)]
pub struct DisplayProbes {
    pub wayland: Option<wayland::WaylandProbe>,
    pub x11: Option<x11::X11Probe>,
}

impl DisplayProbes {
    pub async fn run(host: &Host) -> Self {
        if !host.is_live() {
            return Self::default();
        }
        let wl = host.env("WAYLAND_DISPLAY").is_some();
        let display = host.env("DISPLAY").map(str::to_string);
        let wayland = if wl { blocking(wayland::probe).await } else { None };
        let x11 = match display {
            Some(d) => blocking(move || x11::probe(Some(&d))).await,
            None => None,
        };
        Self { wayland, x11 }
    }
}

/// Run a blocking probe on a worker thread, giving up after a few seconds.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    let task = tokio::task::spawn_blocking(f);
    tokio::time::timeout(Duration::from_secs(3), task).await.ok()?.ok()?
}

/// Build the monitor list from DRM connectors and the display server.
pub fn detect_monitors(
    host: &Host,
    probes: &DisplayProbes,
    profile: &SystemProfile,
) -> Vec<hikari_core::profile::Monitor> {
    let connectors = monitors::drm_connectors(host);
    let pnp = host.read("/usr/share/hwdata/pnp.ids").or_else(|| host.read("/usr/share/misc/pnp.ids"));
    let x11_session = profile.session.display_server == DisplayServer::X11;
    let x11_scale = probes
        .x11
        .as_ref()
        .filter(|_| x11_session)
        .and_then(|x| monitors::x11_global_scale(host, profile.session.desktop.as_deref(), x.xft_dpi));
    monitors::merge(
        &connectors,
        probes.x11.as_ref().filter(|_| x11_session).map(|x| x.outputs.as_slice()),
        probes.wayland.as_ref().map(|w| w.outputs.as_slice()),
        x11_scale,
        pnp.as_deref(),
    )
}

/// Load `system.toml`, if present.
pub fn load_overrides(paths: &Paths) -> Result<Option<toml::Table>, String> {
    let path = paths.system_overrides();
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map(Some).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// The cached profile from the last run, if it is from this schema version.
pub fn load_cache(paths: &Paths) -> Option<SystemProfile> {
    let text = std::fs::read_to_string(paths.profile_cache()).ok()?;
    let p: SystemProfile = toml::from_str(&text).ok()?;
    (p.schema_version == SCHEMA_VERSION).then_some(p)
}

/// Write the profile cache.
pub fn save_cache(paths: &Paths, profile: &SystemProfile) -> std::io::Result<()> {
    Paths::ensure(&paths.cache)?;
    let body = toml::to_string_pretty(profile).map_err(std::io::Error::other)?;
    let text = format!(
        "# Hikari system profile, written by detection. Do not edit: put overrides in\n# {}\n\n{body}",
        paths.system_overrides().display()
    );
    let tmp = paths.profile_cache().with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, paths.profile_cache())
}

/// Apply overrides to a profile, recording problems as warnings.
fn layer(
    profile: SystemProfile,
    overrides: &Result<Option<toml::Table>, String>,
) -> (SystemProfile, Vec<String>, Vec<String>) {
    match overrides {
        Ok(Some(table)) => match layered::apply(&profile, table) {
            Ok(l) => (l.value, l.overridden, l.unknown),
            Err(e) => {
                let mut p = profile;
                p.warnings.push(format!("system.toml was ignored: {e}"));
                (p, Vec::new(), Vec::new())
            }
        },
        Ok(None) => (profile, Vec::new(), Vec::new()),
        Err(e) => {
            let mut p = profile;
            p.warnings.push(format!("system.toml could not be read: {e}"));
            (p, Vec::new(), Vec::new())
        }
    }
}

async fn detect_location(
    host: &Host,
    buses: &dbus::Buses,
    cached: Option<&SystemProfile>,
    opts: &Options,
    warnings: &mut Vec<String>,
) -> Option<Location> {
    if let Some(loc) = cached
        .and_then(|c| c.location.clone())
        .filter(|l| l.source != LocationSource::Config && now().saturating_sub(l.obtained_at) < LOCATION_MAX_AGE)
    {
        return Some(loc);
    }
    if !host.is_live() {
        return None;
    }
    if let Some(loc) = location::geoclue(buses, opts.geoclue_wait).await {
        return Some(loc);
    }
    if opts.network {
        if let Some(loc) = location::ip_lookup(&opts.ip_provider, Duration::from_secs(4)).await {
            if buses.system.is_some() {
                warnings.push(
                    "GeoClue gave no location, so an approximate one from your IP address was used. \
                     Set [location] in system.toml for an exact one."
                        .into(),
                );
            }
            return Some(loc);
        }
        warnings.push(
            "Location unknown: GeoClue gave no fix and the IP lookup failed. Set [location] in system.toml.".into(),
        );
    } else {
        warnings.push("Location unknown: GeoClue gave no fix and network lookups are off.".into());
    }
    None
}

/// Detect everything and apply the user's overrides.
pub async fn detect(host: &Host, paths: &Paths, opts: &Options) -> Detection {
    let overrides = load_overrides(paths);
    let cached = load_cache(paths);
    let buses = dbus::Buses::connect(host).await;
    let probes = DisplayProbes::run(host).await;

    let mut p = SystemProfile {
        schema_version: SCHEMA_VERSION,
        hikari_version: env!("CARGO_PKG_VERSION").to_string(),
        detected_at: now(),
        ..Default::default()
    };
    p.os = os::detect_os(host);
    p.packages = os::detect_packages(host, &p.os);
    p.init = os::detect_init(host);
    p.user = os::detect_user(host);
    p.session = session::build_session(host, probes.wayland.as_ref(), probes.x11.as_ref());
    p.cpu = hardware::detect_cpu(host);
    p.memory = hardware::detect_memory(host);
    p.disks = hardware::detect_disks(host);
    p.power = hardware::detect_power(host);
    p.network = hardware::detect_network(host);
    p.sensors = hardware::detect_sensors(host);
    p.gpus = gpu::detect_gpus(host);
    p.audio = audio::detect_audio(host, &audio::process_names(host));
    let desktop = p.session.desktop.clone();
    p.locale = locale::detect_locale(host, desktop.as_deref());
    p.speech = gpu::plan_speech(host, &p.gpus, &p.cpu, &p.memory, &p.locale.language);
    p.theme = theme::detect_theme(host, desktop.as_deref(), dbus::portal_appearance(&buses).await);
    p.monitors = detect_monitors(host, &probes, &p);

    let location_overridden = matches!(&overrides, Ok(Some(t)) if t.contains_key("location"));
    if !location_overridden {
        let mut warnings = Vec::new();
        p.location = detect_location(host, &buses, cached.as_ref(), opts, &mut warnings).await;
        p.warnings.extend(warnings);
    }
    if p.session.display_server == DisplayServer::Tty || p.session.display_server == DisplayServer::Unknown {
        p.warnings.push("No graphical session found: monitor positions and scale come from the kernel only.".into());
    }

    let bus_names = dbus::BusNames::query(&buses).await;
    let (profile, overridden, unknown_overrides) = layer(p, &overrides);
    Detection { profile, overridden, unknown_overrides, bus_names }
}

/// Re-detect the sections a hotplug event touched, then re-apply overrides.
pub async fn refresh(host: &Host, paths: &Paths, profile: &mut SystemProfile, sections: &[Section]) {
    for s in sections {
        match s {
            Section::Monitors => {
                let probes = DisplayProbes::run(host).await;
                profile.monitors = detect_monitors(host, &probes, profile);
            }
            Section::Gpus => {
                profile.gpus = gpu::detect_gpus(host);
                profile.speech =
                    gpu::plan_speech(host, &profile.gpus, &profile.cpu, &profile.memory, &profile.locale.language);
            }
            Section::Power => profile.power = hardware::detect_power(host),
            Section::Audio => profile.audio = audio::detect_audio(host, &audio::process_names(host)),
            Section::Network => profile.network = hardware::detect_network(host),
            Section::Disks => profile.disks = hardware::detect_disks(host),
            Section::Sensors => profile.sensors = hardware::detect_sensors(host),
        }
    }
    profile.detected_at = now();
    let (layered, _, _) = layer(std::mem::take(profile), &load_overrides(paths));
    *profile = layered;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fixture::Fixture;

    fn paths(dir: &std::path::Path) -> Paths {
        let home = dir.display().to_string();
        Paths::from_env(|k| (k == "HOME").then(|| home.clone()))
    }

    #[tokio::test]
    async fn detects_a_fake_machine_and_applies_overrides() {
        let fx = Fixture::new()
            .file("etc/os-release", "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\nNAME=\"Linux Mint\"\n")
            .file(
                "proc/cpuinfo",
                "processor\t: 0\nvendor_id\t: GenuineIntel\nmodel name\t: Test CPU\nflags\t: avx avx2\n\n",
            )
            .file("proc/meminfo", "MemTotal: 16000000 kB\n")
            .bin("apt-get");
        let host =
            fx.host(&[("XDG_SESSION_TYPE", "x11"), ("XDG_CURRENT_DESKTOP", "X-Cinnamon"), ("LANG", "en_GB.UTF-8")]);
        let cfg = tempfile::tempdir().unwrap();
        let paths = paths(cfg.path());
        std::fs::create_dir_all(&paths.config).unwrap();
        std::fs::write(
            paths.system_overrides(),
            "[user]\ndisplay_name = \"Boss\"\n\n[location]\nlatitude = 51.5\nlongitude = -0.12\ncity = \"London\"\nsource = \"config\"\n\n[speech]\nmodel = \"small\"\nbogus = 1\n",
        )
        .unwrap();

        let d = detect(&host, &paths, &Options { network: false, ..Default::default() }).await;
        let p = &d.profile;
        assert_eq!(p.os.id, "linuxmint");
        assert_eq!(p.session.desktop.as_deref(), Some("cinnamon"));
        assert_eq!(p.locale.language, "en-GB");
        assert_eq!(p.user.display_name, "Boss");
        assert_eq!(p.location.as_ref().and_then(|l| l.city.as_deref()), Some("London"));
        assert_eq!(p.speech.model, hikari_core::profile::WhisperModel::Small);
        assert!(d.overridden.contains(&"speech.model".to_string()));
        assert_eq!(d.unknown_overrides, vec!["speech.bogus".to_string()]);

        save_cache(&paths, p).unwrap();
        assert_eq!(load_cache(&paths).as_ref(), Some(p));
    }

    #[tokio::test]
    async fn bad_overrides_become_warnings() {
        let fx = Fixture::new();
        let host = fx.host(&[]);
        let cfg = tempfile::tempdir().unwrap();
        let paths = paths(cfg.path());
        std::fs::create_dir_all(&paths.config).unwrap();
        std::fs::write(paths.system_overrides(), "[speech]\nthreads = \"lots\"\n").unwrap();
        let d = detect(&host, &paths, &Options { network: false, ..Default::default() }).await;
        assert!(d.profile.warnings.iter().any(|w| w.contains("system.toml was ignored")));
    }

    #[tokio::test]
    async fn refresh_updates_power() {
        let fx = Fixture::new()
            .file("sys/class/power_supply/BAT0/type", "Battery")
            .file("sys/class/power_supply/BAT0/capacity", "50");
        let host = fx.host(&[]);
        let cfg = tempfile::tempdir().unwrap();
        let paths = paths(cfg.path());
        let mut p = SystemProfile::default();
        refresh(&host, &paths, &mut p, &[Section::Power]).await;
        assert_eq!(p.power.batteries[0].percent, Some(50));
    }
}
