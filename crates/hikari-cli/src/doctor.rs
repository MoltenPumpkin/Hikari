//! `hikari doctor`: the detection report and dependency check.

use crate::style::{self, bold, dim, heading, label};
use anyhow::Result;
use clap::Args;
use hikari_core::paths::Paths;
use hikari_core::profile::{AudioServer, DisplayServer, SystemProfile};
use hikari_detect::deps::{self, DepResult, Level, Stage, Status};
use hikari_detect::host::Host;
use hikari_detect::hotplug::Section;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::time::Duration;

#[derive(Args, Debug, Default)]
pub struct DoctorArgs {
    /// Print the report as JSON.
    #[arg(long)]
    json: bool,
    /// Skip network lookups (the IP-geolocation fallback).
    #[arg(long)]
    offline: bool,
    /// Also check what is needed to build Hikari from source.
    #[arg(long)]
    build: bool,
    /// Keep running and re-detect when devices are plugged in or removed.
    #[arg(long)]
    watch: bool,
    /// Ask the package manager whether every package name in the dependency table exists.
    #[arg(long)]
    verify_packages: bool,
}

const WIDTH: usize = 16;

fn row(out: &mut String, name: &str, value: impl AsRef<str>) {
    let _ = writeln!(out, "  {}{}", label(&format!("{name:<WIDTH$}")), value.as_ref());
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// Run the doctor; returns the process exit code.
pub async fn run(host: &Host, paths: &Paths, args: DoctorArgs) -> Result<i32> {
    if args.verify_packages {
        return Ok(verify_packages(host));
    }
    let opts = hikari_detect::Options { network: !args.offline, ..Default::default() };
    let detection = hikari_detect::detect(host, paths, &opts).await;
    if let Err(e) = hikari_detect::save_cache(paths, &detection.profile) {
        tracing::warn!("could not write the profile cache: {e}");
    }
    let facts = deps::Facts::gather(host);
    let stage = if args.build { None } else { Some(Stage::Runtime) };
    let results = deps::evaluate(host, &detection.profile, &detection.bus_names, &facts, stage);
    let missing_required = results
        .iter()
        .any(|r| r.status == Status::Missing && r.dep.level == Level::Required && r.dep.stage == Stage::Runtime);

    if args.json {
        let deps_json: Vec<_> = results
            .iter()
            .map(|r| {
                serde_json::json!({
                    "id": r.dep.id, "name": r.dep.name, "level": format!("{:?}", r.dep.level).to_lowercase(),
                    "stage": format!("{:?}", r.dep.stage).to_lowercase(),
                    "status": format!("{:?}", r.status).to_lowercase(),
                })
            })
            .collect();
        let report = serde_json::json!({
            "profile": detection.profile,
            "overridden": detection.overridden,
            "unknown_overrides": detection.unknown_overrides,
            "dependencies": deps_json,
            "install": install_plan(host, &detection.profile, &results),
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        let mut out = String::new();
        render(&mut out, host, paths, &detection, &results);
        print!("{out}");
    }

    if args.watch {
        watch(host, paths, detection.profile).await?;
    }
    Ok(i32::from(missing_required))
}

fn render(out: &mut String, host: &Host, paths: &Paths, d: &hikari_detect::Detection, results: &[DepResult]) {
    let p = &d.profile;
    let _ = writeln!(out, "\n{}  {}", heading("H I K A R I   D O C T O R"), dim(&format!("v{}", p.hikari_version)));

    section(out, "SYSTEM");
    let like = if p.os.id_like.is_empty() { String::new() } else { format!(", like {}", p.os.id_like.join(" ")) };
    let name = if p.os.pretty_name.is_empty() { &p.os.name } else { &p.os.pretty_name };
    row(out, "Distribution", format!("{name} {}", dim(&format!("({}{like})", p.os.id))));
    row(out, "Kernel", format!("{}  {}", p.os.kernel, p.os.arch));
    let pm = match &p.packages.primary {
        Some(pm) => {
            let others: Vec<_> =
                p.packages.available.iter().skip(1).map(hikari_core::profile::PackageManager::as_str).collect();
            let extra = if others.is_empty() { String::new() } else { format!(", also {}", others.join(", ")) };
            format!("{pm} {}", dim(&format!("(root via {}{extra})", p.packages.privilege)))
        }
        None => style::warn("none found"),
    };
    row(out, "Packages", pm);
    row(
        out,
        "Init system",
        format!(
            "{} {}",
            p.init.system,
            dim(&format!("(user services: {}, logind: {})", yes_no(p.init.user_services), yes_no(p.init.logind)))
        ),
    );
    row(
        out,
        "User",
        format!("{} {}", p.user.full_name, dim(&format!("(Hikari will call you \"{}\")", p.user.display_name))),
    );

    section(out, "SESSION");
    let s = &p.session;
    row(out, "Display server", s.display_server.to_string());
    let wm =
        s.window_manager.as_ref().map(|w| format!(" {}", dim(&format!("(window manager: {w})")))).unwrap_or_default();
    row(out, "Desktop", format!("{}{wm}", s.desktop.as_deref().unwrap_or("unknown")));
    match s.display_server {
        DisplayServer::Wayland => {
            let w = &s.wayland;
            let flag = |b: bool, n: &str| if b { style::ok(n) } else { dim(&format!("no {n}")) };
            row(
                out,
                "Protocols",
                [
                    flag(w.layer_shell, "layer-shell"),
                    flag(w.foreign_toplevel, "window list"),
                    flag(w.idle_notify, "idle"),
                    flag(w.gamma_control, "gamma"),
                    flag(w.fractional_scale, "fractional scale"),
                    flag(w.blur, "blur"),
                ]
                .join("  "),
            );
            if !w.layer_shell {
                row(out, "", dim("No layer-shell: overlays and panels fall back to normal windows."));
            }
            row(out, "XWayland", yes_no(s.x11_available));
        }
        DisplayServer::X11 => {
            row(out, "Compositing", if s.compositing { "yes".into() } else { style::warn("no (no translucency)") });
        }
        _ => {}
    }
    if (s.text_scale - 1.0).abs() > f64::EPSILON {
        row(out, "Text size", format!("{}× {}", s.text_scale, dim("(accessibility setting; separate from UI scale)")));
    }
    row(out, "D-Bus session", yes_no(s.dbus_session));

    section(out, "HARDWARE");
    let c = &p.cpu;
    let mhz = c.max_mhz.map(|m| format!(" · {m} MHz")).unwrap_or_default();
    row(out, "CPU", format!("{} · {} cores / {} threads{mhz}", c.model, c.physical_cores, c.logical_cpus));
    if !c.features.is_empty() {
        row(out, "", dim(&c.features.join(" ")));
    }
    row(
        out,
        "Memory",
        format!("{} RAM · {} swap", style::bytes(p.memory.total_bytes), style::bytes(p.memory.swap_bytes)),
    );
    if p.gpus.is_empty() {
        row(out, "GPU", dim("none found"));
    }
    for (i, g) in p.gpus.iter().enumerate() {
        let name = g.name.clone().unwrap_or_else(|| g.pci_id.clone());
        let vendor = match g.vendor.as_str() {
            "intel" => "Intel",
            "amd" => "AMD",
            "nvidia" => "NVIDIA",
            other => other,
        };
        let driver = if g.driver.is_empty() { "no driver" } else { &g.driver };
        let mut bits = vec![format!("{vendor} {name} {}", dim(&format!("({driver})")))];
        bits.push(if g.integrated { "integrated".into() } else { "discrete".into() });
        if let Some(v) = g.vram_bytes {
            bits.push(format!("{} VRAM", style::bytes(v)));
        }
        bits.push(if g.vulkan { "Vulkan ✓".into() } else { style::warn("no Vulkan driver") });
        if g.primary {
            bits.push("primary".into());
        }
        row(out, &format!("GPU {i}"), bits.join(" · "));
    }
    for (i, disk) in p.disks.iter().enumerate() {
        let model = disk.model.as_deref().map(|m| format!("{m} · ")).unwrap_or_default();
        let space = if disk.total_bytes > 0 {
            format!(" · {} free of {}", style::bytes(disk.available_bytes), style::bytes(disk.total_bytes))
        } else {
            String::new()
        };
        let kind = if disk.removable { " · removable" } else { "" };
        row(
            out,
            if i == 0 { "Disks" } else { "" },
            format!("{}  {}{}{space}{kind}", disk.mount, model, disk.filesystem),
        );
    }
    if p.power.batteries.is_empty() {
        row(out, "Battery", dim("none (desktop)"));
    }
    for b in &p.power.batteries {
        let mut bits = vec![
            format!("{} {}%", b.name, b.percent.map(|v| v.to_string()).unwrap_or_else(|| "?".into())),
            b.status.clone(),
        ];
        if let Some(h) = b.health_percent {
            bits.push(format!("health {h}%"));
        }
        if let Some(c) = b.cycle_count {
            bits.push(format!("{c} cycles"));
        }
        if let Some(w) = b.power_watts {
            bits.push(format!("{w} W"));
        }
        row(out, "Battery", bits.join(" · "));
    }
    let nets: Vec<_> =
        p.network.iter().filter(|n| n.kind.as_str() != "loopback" && n.kind.as_str() != "virtual").collect();
    for (i, n) in nets.iter().enumerate() {
        let state = if n.up { style::ok("up") } else { dim("down") };
        let addrs = if n.addresses.is_empty() { String::new() } else { format!(" · {}", n.addresses.join(", ")) };
        row(out, if i == 0 { "Network" } else { "" }, format!("{} {} {state}{addrs}", n.name, dim(n.kind.as_str())));
    }
    if !p.sensors.is_empty() {
        let list: Vec<String> = p
            .sensors
            .iter()
            .map(|s| {
                let mut bits = Vec::new();
                if !s.temperatures.is_empty() {
                    bits.push(format!("{} temp", s.temperatures.len()));
                }
                if s.fans > 0 {
                    bits.push(format!("{} fan", s.fans));
                }
                format!("{} {}", s.name, dim(&format!("({})", bits.join(", "))))
            })
            .collect();
        row(out, "Sensors", list.join("  "));
    }

    section(out, "AUDIO");
    let a = &p.audio;
    let server = match a.server {
        AudioServer::PipeWire if a.pulse_compatible => "PipeWire (PulseAudio-compatible)".to_string(),
        AudioServer::None => style::warn("none found"),
        ref other => other.to_string(),
    };
    row(out, "Server", server);
    for (i, card) in a.cards.iter().enumerate() {
        let usb = if card.usb { " [USB]" } else { "" };
        row(
            out,
            if i == 0 { "Cards" } else { "" },
            format!(
                "{} {}{usb} {}",
                card.index,
                card.name,
                dim(&format!("({} out, {} in)", card.playback_devices, card.capture_devices))
            ),
        );
    }
    row(
        out,
        "Microphone",
        a.preferred_mic.clone().unwrap_or_else(|| dim("picked by a level test when voice input starts")),
    );

    section(out, "MONITORS");
    if p.monitors.is_empty() {
        row(out, "", dim("none found"));
    }
    for m in &p.monitors {
        let hz = if m.refresh_mhz > 0 { format!(" @ {:.2} Hz", m.refresh_mhz as f64 / 1000.0) } else { String::new() };
        let size = m.diagonal_inches().map(|d| format!(" · {d:.1}\"")).unwrap_or_default();
        let mut tags = Vec::new();
        if m.primary {
            tags.push("primary");
        }
        if m.internal {
            tags.push("built-in");
        }
        if !m.enabled {
            tags.push("disabled");
        }
        let tags = if tags.is_empty() { String::new() } else { format!(" · {}", tags.join(", ")) };
        let _ = writeln!(
            out,
            "  {} {} {}  {}×{}{hz} · scale {} · at {},{}{size}{tags}",
            style::ok("●"),
            bold(&m.connector),
            format!("{} {}", m.make, m.model).trim(),
            m.width_px,
            m.height_px,
            m.scale,
            m.x,
            m.y
        );
        let _ = writeln!(out, "    {}", dim(&format!("id {}", m.id)));
    }

    section(out, "SPEECH");
    let sp = &p.speech;
    let gpu =
        sp.gpu.and_then(|i| p.gpus.get(i)).and_then(|g| g.name.clone()).map(|n| format!(" on {n}")).unwrap_or_default();
    let backend = match sp.backend.to_string().as_str() {
        "cuda" => "CUDA".to_string(),
        "rocm" => "ROCm".to_string(),
        "vulkan" => "Vulkan".to_string(),
        "cpu" => "CPU".to_string(),
        other => other.to_string(),
    };
    row(out, "Backend", format!("{backend}{gpu}"));
    row(
        out,
        "Whisper model",
        format!("{} {}", sp.model, dim(&format!("({}, {} threads)", sp.model_file(), sp.threads))),
    );
    row(out, "Why", dim(&sp.reason));

    section(out, "LOCALE, PLACE AND THEME");
    let l = &p.locale;
    row(out, "Language", l.language.clone());
    row(out, "Time", format!("{} · {}-hour clock", l.timezone, if l.clock_24h { 24 } else { 12 }));
    row(out, "Units", format!("{} · {}", l.units, l.temperature));
    match &p.location {
        Some(loc) => {
            let place: Vec<&str> = [&loc.city, &loc.region, &loc.country].iter().filter_map(|x| x.as_deref()).collect();
            let place = if place.is_empty() { String::new() } else { format!("{} ", place.join(", ")) };
            let age = if loc.obtained_at > 0 {
                format!(" · {}", style::ago(hikari_detect::now().saturating_sub(loc.obtained_at)))
            } else {
                String::new()
            };
            row(
                out,
                "Location",
                format!(
                    "{place}{} {}",
                    dim(&format!("({:.2}, {:.2})", loc.latitude, loc.longitude)),
                    dim(&format!("from {}{age}", loc.source))
                ),
            );
        }
        None => row(out, "Location", style::warn("unknown")),
    }
    let t = &p.theme;
    let mut theme = vec![format!("{} {}", t.color_scheme, dim(&format!("(from {})", t.source)))];
    if let Some(a) = &t.accent {
        theme.push(format!("accent {a}"));
    }
    if let Some(g) = &t.gtk_theme {
        theme.push(format!("GTK {g}"));
    }
    row(out, "Theme", theme.join(" · "));

    section(out, "OVERRIDES");
    let path = paths.system_overrides();
    if d.overridden.is_empty() && d.unknown_overrides.is_empty() {
        row(out, "", dim(&format!("none (put them in {})", path.display())));
    } else {
        row(out, "File", path.display().to_string());
        if !d.overridden.is_empty() {
            row(out, "Applied", d.overridden.join(", "));
        }
        for k in &d.unknown_overrides {
            row(out, "Ignored", style::warn(&format!("{k} (no such setting)")));
        }
    }

    section(out, "DEPENDENCIES");
    render_deps(out, host, p, results);

    if !p.warnings.is_empty() {
        section(out, "WARNINGS");
        for w in &p.warnings {
            let _ = writeln!(out, "  {} {w}", style::warn("!"));
        }
    }
    let _ = writeln!(out);
}

fn section(out: &mut String, title: &str) {
    let _ = writeln!(out, "\n{}", heading(title));
}

fn render_deps(out: &mut String, host: &Host, p: &SystemProfile, results: &[DepResult]) {
    for stage in [Stage::Runtime, Stage::Build] {
        let group: Vec<&DepResult> = results.iter().filter(|r| r.dep.stage == stage).collect();
        if group.is_empty() {
            continue;
        }
        if stage == Stage::Build {
            let _ = writeln!(out, "  {}", bold("To build from source"));
        }
        for r in group {
            let mark = match r.status {
                Status::Present => style::mark_ok(),
                Status::Missing => style::mark_missing(r.dep.level == Level::Required),
                Status::Unknown => style::mark_unknown(),
            };
            let level = match (r.status, r.dep.level) {
                (Status::Present, _) => String::new(),
                (Status::Unknown, _) => dim("not checked (no D-Bus) · "),
                (_, Level::Required) => format!("{} · ", style::bad("required")),
                (_, Level::Recommended) => format!("{} · ", style::warn("recommended")),
                (_, Level::Optional) => format!("{} · ", dim("optional")),
            };
            let _ = writeln!(out, "  {mark} {:<36}{level}{}", r.dep.name, dim(&r.dep.purpose));
        }
    }

    let plan = install_plan(host, p, results);
    let main = plan["main"].as_str();
    let optional = plan["optional"].as_array().cloned().unwrap_or_default();
    let notes = plan["notes"].as_array().cloned().unwrap_or_default();
    if main.is_none() && optional.is_empty() && notes.is_empty() {
        let _ = writeln!(out, "\n  {}", style::ok("Everything Hikari needs is installed."));
        return;
    }
    if let Some(cmd) = main {
        let _ = writeln!(out, "\n  Install the missing required and recommended packages:");
        let _ = writeln!(out, "    {}", bold(cmd));
    }
    if !optional.is_empty() {
        let _ = writeln!(out, "\n  Optional extras:");
        for o in optional {
            let _ = writeln!(
                out,
                "    {} {}",
                o["name"].as_str().unwrap_or(""),
                dim(&format!("({})", o["purpose"].as_str().unwrap_or("")))
            );
            if let Some(cmd) = o["command"].as_str() {
                let _ = writeln!(out, "      {cmd}");
            }
        }
    }
    if !notes.is_empty() {
        let _ = writeln!(out, "\n  Notes:");
        for n in notes {
            let _ =
                writeln!(out, "    {} {}", bold(n["name"].as_str().unwrap_or("")), n["note"].as_str().unwrap_or(""));
        }
    }
}

/// The commands that fix what is missing, as JSON for both output modes.
fn install_plan(host: &Host, p: &SystemProfile, results: &[DepResult]) -> serde_json::Value {
    let Some(pm) = p.packages.primary.as_ref() else {
        return serde_json::json!({ "main": null, "optional": [], "notes": [] });
    };
    let command = |pkgs: &[String]| deps::install_command(pm, &p.packages.privilege, p.packages.nixos, pkgs);
    let mut main_pkgs: Vec<String> = Vec::new();
    let mut optional = Vec::new();
    let mut notes = Vec::new();
    for r in results.iter().filter(|r| r.status == Status::Missing) {
        let pkgs: Vec<String> = r.dep.packages_for(pm).iter().map(|e| deps::resolve(host, pm, e)).collect();
        if pkgs.is_empty() {
            if let Some(note) = r.dep.note_for(Some(pm)) {
                notes.push(serde_json::json!({ "name": r.dep.name, "note": note }));
            }
            continue;
        }
        if let Some(note) = r.dep.note_for(Some(pm)) {
            notes.push(serde_json::json!({ "name": r.dep.name, "note": note }));
        }
        if r.dep.level == Level::Optional {
            optional
                .push(serde_json::json!({ "name": r.dep.name, "purpose": r.dep.purpose, "command": command(&pkgs) }));
        } else {
            for pkg in pkgs {
                if !main_pkgs.contains(&pkg) {
                    main_pkgs.push(pkg);
                }
            }
        }
    }
    serde_json::json!({ "main": command(&main_pkgs), "optional": optional, "notes": notes })
}

/// Check every package name in the table against the package manager (used in CI).
fn verify_packages(host: &Host) -> i32 {
    let os = hikari_detect::os::detect_os(host);
    let packages = hikari_detect::os::detect_packages(host, &os);
    let Some(pm) = packages.primary else {
        eprintln!("No package manager found.");
        return 2;
    };
    let mut unknown = Vec::new();
    let mut checked = 0;
    for dep in deps::table() {
        if !dep.verify {
            for entry in dep.packages_for(&pm) {
                println!(
                    "{} {entry} {}",
                    style::mark_unknown(),
                    dim(&format!("({}, distribution-specific: skipped)", dep.id))
                );
            }
            continue;
        }
        for entry in dep.packages_for(&pm) {
            // Alternatives pass when any one of them exists.
            let options: Vec<&str> = entry.split('|').collect();
            let results: Vec<Option<bool>> = options.iter().map(|o| deps::package_known(host, &pm, o)).collect();
            if results.iter().all(Option::is_none) {
                println!("{} cannot query {pm} for {entry}", style::mark_unknown());
                continue;
            }
            checked += 1;
            if results.contains(&Some(true)) {
                println!("{} {entry} {}", style::mark_ok(), dim(&format!("({})", dep.id)));
            } else {
                println!("{} {entry} {}", style::mark_missing(true), dim(&format!("({})", dep.id)));
                unknown.push(format!("{entry} ({})", dep.id));
            }
        }
    }
    println!("\nChecked {checked} package names for {pm}.");
    if unknown.is_empty() {
        0
    } else {
        println!("{} unknown to {pm}: {}", unknown.len(), unknown.join(", "));
        1
    }
}

/// Re-detect on hotplug and print what changed.
async fn watch(host: &Host, paths: &Paths, mut profile: SystemProfile) -> Result<()> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    if let Err(e) = hikari_detect::hotplug::spawn_watcher(tx) {
        anyhow::bail!("cannot watch for device changes: {e}");
    }
    println!("{}", dim("Watching for device changes. Press Ctrl+C to stop."));
    while let Some(first) = rx.recv().await {
        // Devices often send bursts of events; gather them for a moment.
        let mut sections = BTreeSet::from([first]);
        let deadline = tokio::time::sleep(Duration::from_millis(500));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                Some(s) = rx.recv() => { sections.insert(s); }
                () = &mut deadline => break,
            }
        }
        let sections: Vec<Section> = sections.into_iter().collect();
        let before = profile.clone();
        hikari_detect::refresh(host, paths, &mut profile, &sections).await;
        let changed: Vec<&str> = sections
            .iter()
            .filter(|s| section_value(&before, **s) != section_value(&profile, **s))
            .map(|s| s.name())
            .collect();
        if changed.is_empty() {
            continue;
        }
        let _ = hikari_detect::save_cache(paths, &profile);
        println!("{} {}", heading("changed:"), changed.join(", "));
        for s in &sections {
            if changed.contains(&s.name()) {
                println!("{}", toml_section(&profile, *s));
            }
        }
    }
    Ok(())
}

fn section_value(p: &SystemProfile, s: Section) -> serde_json::Value {
    let v = match s {
        Section::Monitors => serde_json::to_value(&p.monitors),
        Section::Gpus => serde_json::to_value(&p.gpus),
        Section::Power => serde_json::to_value(&p.power),
        Section::Audio => serde_json::to_value(&p.audio),
        Section::Network => serde_json::to_value(&p.network),
        Section::Disks => serde_json::to_value(&p.disks),
        Section::Sensors => serde_json::to_value(&p.sensors),
    };
    v.unwrap_or_default()
}

fn toml_section(p: &SystemProfile, s: Section) -> String {
    let mut table = toml::Table::new();
    if let Ok(v) = toml::Value::try_from(section_value(p, s)) {
        table.insert(s.name().into(), v);
    }
    toml::to_string_pretty(&table).unwrap_or_default()
}
