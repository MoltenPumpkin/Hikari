//! CPU, memory, disks, batteries, network interfaces and hwmon sensors, read
//! from `/proc` and `/sys`.

use crate::host::Host;
use hikari_core::profile::{Battery, CpuInfo, Disk, MemoryInfo, NetInterface, NetKind, PowerInfo, SensorChip};
use std::collections::BTreeSet;

// ---------------------------------------------------------------- CPU

pub fn detect_cpu(host: &Host) -> CpuInfo {
    let text = host.read("/proc/cpuinfo").unwrap_or_default();
    let field = |key: &str| -> Option<String> {
        text.lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };

    let processors = text.lines().filter(|l| l.split(':').next().map(str::trim) == Some("processor")).count();
    let logical_cpus = online_cpus(host).unwrap_or(processors as u32).max(1);
    let physical_cores = physical_cores(host, &text).unwrap_or(logical_cpus);

    let raw_flags = field("flags").or_else(|| field("Features")).unwrap_or_default();
    let flags: BTreeSet<&str> = raw_flags.split_whitespace().collect();
    let mut features = Vec::new();
    for (flag, name) in [
        ("avx", "avx"),
        ("avx2", "avx2"),
        ("avx512f", "avx512f"),
        ("fma", "fma"),
        ("f16c", "f16c"),
        ("asimd", "neon"),
        ("asimdhp", "fp16"),
        ("asimddp", "dotprod"),
        ("sve", "sve"),
    ] {
        if flags.contains(flag) {
            features.push(name.to_string());
        }
    }

    let model = field("model name")
        .or_else(|| field("Model"))
        .or_else(|| field("Hardware"))
        .or_else(|| host.read_trim("/sys/firmware/devicetree/base/model").map(|s| s.trim_end_matches('\0').to_string()))
        .unwrap_or_else(|| "Unknown CPU".into());
    let vendor = match field("vendor_id").as_deref() {
        Some("GenuineIntel") => "Intel".to_string(),
        Some("AuthenticAMD") => "AMD".to_string(),
        Some(other) => other.to_string(),
        None => match field("CPU implementer").as_deref() {
            Some("0x41") => "ARM".into(),
            Some("0x61") => "Apple".into(),
            Some("0x51") => "Qualcomm".into(),
            _ => String::new(),
        },
    };
    let max_mhz = host.read_u64("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq").map(|khz| (khz / 1000) as u32);

    CpuInfo {
        vendor,
        model: collapse_spaces(&model),
        arch: std::env::consts::ARCH.to_string(),
        physical_cores,
        logical_cpus,
        max_mhz,
        features,
    }
}

/// Count CPUs in `/sys/devices/system/cpu/online` (e.g. `0-7,16-23`).
fn online_cpus(host: &Host) -> Option<u32> {
    let ranges = host.read_trim("/sys/devices/system/cpu/online")?;
    let mut n = 0;
    for part in ranges.split(',') {
        match part.split_once('-') {
            Some((a, b)) => n += b.trim().parse::<u32>().ok()? - a.trim().parse::<u32>().ok()? + 1,
            None => {
                part.trim().parse::<u32>().ok()?;
                n += 1
            }
        }
    }
    Some(n)
}

/// Distinct physical cores, from sysfs topology or `/proc/cpuinfo`.
fn physical_cores(host: &Host, cpuinfo: &str) -> Option<u32> {
    let mut siblings = BTreeSet::new();
    for cpu in host.list("/sys/devices/system/cpu") {
        if !cpu.strip_prefix("cpu").is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty()) {
            continue;
        }
        let base = format!("/sys/devices/system/cpu/{cpu}/topology");
        if let Some(s) = host
            .read_trim(format!("{base}/core_cpus_list"))
            .or_else(|| host.read_trim(format!("{base}/thread_siblings_list")))
        {
            siblings.insert(s);
        }
    }
    if !siblings.is_empty() {
        return Some(siblings.len() as u32);
    }
    let mut cores = BTreeSet::new();
    let (mut phys, mut core) = (None, None);
    for line in cpuinfo.lines().chain(std::iter::once("")) {
        match line.split_once(':').map(|(k, v)| (k.trim(), v.trim())) {
            Some(("physical id", v)) => phys = Some(v.to_string()),
            Some(("core id", v)) => core = Some(v.to_string()),
            None if line.trim().is_empty() => {
                if let (Some(p), Some(c)) = (phys.take(), core.take()) {
                    cores.insert((p, c));
                }
            }
            _ => {}
        }
    }
    (!cores.is_empty()).then_some(cores.len() as u32)
}

fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------- memory

pub fn detect_memory(host: &Host) -> MemoryInfo {
    let text = host.read("/proc/meminfo").unwrap_or_default();
    let kb = |key: &str| -> u64 {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    MemoryInfo { total_bytes: kb("MemTotal"), swap_bytes: kb("SwapTotal") }
}

// ---------------------------------------------------------------- disks

const SKIP_FS: &[&str] = &["squashfs", "iso9660", "udf", "overlay", "tmpfs", "devtmpfs"];

pub fn detect_disks(host: &Host) -> Vec<Disk> {
    let mounts = host.read("/proc/self/mounts").or_else(|| host.read("/proc/mounts")).unwrap_or_default();
    let mut disks: Vec<Disk> = Vec::new();
    for line in mounts.lines() {
        let mut f = line.split_whitespace();
        let (Some(device), Some(mount), Some(fs)) = (f.next(), f.next(), f.next()) else { continue };
        let mount = unescape_mount(mount);
        if !device.starts_with("/dev/")
            || SKIP_FS.contains(&fs)
            || mount.starts_with("/snap/")
            || mount.starts_with("/var/lib/snapd")
            || mount.starts_with("/boot")
            || mount.starts_with("/efi")
        {
            continue;
        }
        // Btrfs subvolumes mount the same device repeatedly; keep the shortest path.
        if let Some(existing) = disks.iter_mut().find(|d| d.device == device) {
            if mount.len() < existing.mount.len() {
                existing.mount = mount;
            }
            continue;
        }
        let block = parent_block(host, device);
        let sys = block.as_ref().map(|b| format!("/sys/class/block/{b}"));
        let model = sys.as_ref().and_then(|s| host.read_trim(format!("{s}/device/model"))).map(|m| collapse_spaces(&m));
        let rotational = sys.as_ref().and_then(|s| host.read_u64(format!("{s}/queue/rotational"))).map(|r| r == 1);
        let removable = sys.as_ref().and_then(|s| host.read_u64(format!("{s}/removable"))) == Some(1);
        let (total_bytes, available_bytes) = if host.is_live() { statvfs(&mount).unwrap_or((0, 0)) } else { (0, 0) };
        disks.push(Disk {
            mount,
            device: device.to_string(),
            filesystem: fs.to_string(),
            total_bytes,
            available_bytes,
            model,
            rotational,
            removable,
        });
    }
    disks.sort_by(|a, b| a.mount.cmp(&b.mount));
    disks
}

/// `/proc/mounts` escapes spaces and other bytes as `\040` octal.
fn unescape_mount(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() && bytes[i + 1..=i + 3].iter().all(|b| (b'0'..=b'7').contains(b)) {
            let v = (bytes[i + 1] - b'0') * 64 + (bytes[i + 2] - b'0') * 8 + (bytes[i + 3] - b'0');
            out.push(v);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The whole-disk block device behind a partition, mapper or dm device.
fn parent_block(host: &Host, device: &str) -> Option<String> {
    let mut name = device.strip_prefix("/dev/")?.to_string();
    if let Some(mapped) = name.strip_prefix("mapper/") {
        name = host.link_name(format!("/dev/mapper/{mapped}"))?;
    }
    for _ in 0..4 {
        let sys = format!("/sys/class/block/{name}");
        if let Some(slave) = host.list(format!("{sys}/slaves")).into_iter().next() {
            name = slave;
            continue;
        }
        if host.exists(format!("{sys}/partition")) {
            let target = host.link_target(&sys)?;
            name = target.parent()?.file_name()?.to_string_lossy().into_owned();
            continue;
        }
        return Some(name);
    }
    Some(name)
}

fn statvfs(path: &str) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(path).ok()?;
    // SAFETY: statvfs is plain data; zeroed is a valid initial value.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: c is a valid NUL-terminated path and st is a valid out pointer.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let frag = st.f_frsize as u64;
    Some((st.f_blocks as u64 * frag, st.f_bavail as u64 * frag))
}

// ---------------------------------------------------------------- power

pub fn detect_power(host: &Host) -> PowerInfo {
    let mut info = PowerInfo::default();
    for name in host.list("/sys/class/power_supply") {
        let base = format!("/sys/class/power_supply/{name}");
        let read = |f: &str| host.read_trim(format!("{base}/{f}"));
        let num = |f: &str| host.read_u64(format!("{base}/{f}"));
        match read("type").as_deref() {
            Some("Mains") => {
                let online = num("online") == Some(1);
                info.on_ac = Some(info.on_ac.unwrap_or(false) || online);
            }
            // Peripheral batteries (mice, headsets) report scope=Device.
            Some("Battery") if read("scope").as_deref() != Some("Device") => {
                let (full, design) = match (num("energy_full"), num("energy_full_design")) {
                    (Some(f), Some(d)) => (Some(f), Some(d)),
                    _ => (num("charge_full"), num("charge_full_design")),
                };
                let health_percent = match (full, design) {
                    (Some(f), Some(d)) if d > 0 => Some(((f as f64 / d as f64) * 100.0).round().min(255.0) as u8),
                    _ => None,
                };
                let power_watts = num("power_now")
                    .map(|uw| uw as f64 / 1e6)
                    .or_else(|| Some(num("current_now")? as f64 * num("voltage_now")? as f64 / 1e12))
                    .filter(|w| *w > 0.0)
                    .map(|w| (w * 10.0).round() / 10.0);
                info.batteries.push(Battery {
                    name: name.clone(),
                    manufacturer: read("manufacturer"),
                    model: read("model_name"),
                    percent: num("capacity").map(|c| c.min(100) as u8),
                    status: read("status").unwrap_or_else(|| "Unknown".into()),
                    health_percent,
                    cycle_count: num("cycle_count").filter(|c| *c > 0).map(|c| c as u32),
                    power_watts,
                });
            }
            _ => {}
        }
    }
    info
}

// ---------------------------------------------------------------- network

pub fn detect_network(host: &Host) -> Vec<NetInterface> {
    let addresses: Vec<(String, String)> = if host.is_live() {
        if_addrs::get_if_addrs()
            .map(|v| v.into_iter().map(|i| (i.name.clone(), i.ip().to_string())).collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    host.list("/sys/class/net")
        .into_iter()
        .filter(|n| n != "bonding_masters")
        .map(|name| {
            let base = format!("/sys/class/net/{name}");
            let dev_type = host.read_u64(format!("{base}/type")).unwrap_or(1);
            let uevent = host.read(format!("{base}/uevent")).unwrap_or_default();
            let kind = if dev_type == 772 || name == "lo" {
                NetKind::Loopback
            } else if host.exists(format!("{base}/wireless")) || host.exists(format!("{base}/phy80211")) {
                NetKind::Wifi
            } else if uevent.contains("DEVTYPE=wwan") || name.starts_with("wwan") {
                NetKind::Wwan
            } else if host.exists(format!("{base}/bridge")) {
                NetKind::Bridge
            } else if host.exists(format!("{base}/tun_flags"))
                || dev_type == 65534
                || ["wg", "tun", "tap", "tailscale", "ppp", "vpn", "proton", "nordlynx", "zt"]
                    .iter()
                    .any(|p| name.starts_with(p))
            {
                NetKind::Vpn
            } else if host.exists(format!("/sys/devices/virtual/net/{name}")) {
                NetKind::Virtual
            } else {
                NetKind::Ethernet
            };
            let operstate = host.read_trim(format!("{base}/operstate")).unwrap_or_default();
            let up =
                operstate == "up" || (operstate == "unknown" && host.read_u64(format!("{base}/carrier")) == Some(1));
            let mac = host.read_trim(format!("{base}/address")).filter(|m| m.chars().any(|c| c != '0' && c != ':'));
            let addresses = addresses.iter().filter(|(n, _)| *n == name).map(|(_, a)| a.clone()).collect();
            NetInterface { name, kind, up, mac, addresses }
        })
        .collect()
}

// ---------------------------------------------------------------- sensors

pub fn detect_sensors(host: &Host) -> Vec<SensorChip> {
    host.list("/sys/class/hwmon")
        .into_iter()
        .filter_map(|hw| {
            let base = format!("/sys/class/hwmon/{hw}");
            let name = host.read_trim(format!("{base}/name"))?;
            let files = host.list(&base);
            let temperatures: Vec<_> = files
                .iter()
                .filter_map(|f| f.strip_suffix("_input").filter(|p| p.starts_with("temp")))
                .map(|p| host.read_trim(format!("{base}/{p}_label")).unwrap_or_else(|| p.to_string()))
                .collect();
            let fans = files.iter().filter(|f| f.starts_with("fan") && f.ends_with("_input")).count() as u32;
            // Batteries and USB-C ports register hwmon devices with no sensors.
            (!temperatures.is_empty() || fans > 0).then_some(SensorChip { name, temperatures, fans })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fixture::Fixture;

    const CPUINFO: &str = "processor\t: 0\nvendor_id\t: AuthenticAMD\nmodel name\t: AMD Ryzen 7 7840U w/ Radeon  780M Graphics\nphysical id\t: 0\ncore id\t\t: 0\nflags\t\t: fpu sse avx avx2 fma f16c avx512f\n\nprocessor\t: 1\nvendor_id\t: AuthenticAMD\nphysical id\t: 0\ncore id\t\t: 0\n\nprocessor\t: 2\nphysical id\t: 0\ncore id\t\t: 1\n\nprocessor\t: 3\nphysical id\t: 0\ncore id\t\t: 1\n\n";

    #[test]
    fn cpu_from_cpuinfo() {
        let fx = Fixture::new()
            .file("proc/cpuinfo", CPUINFO)
            .file("sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq", "5137000\n");
        let cpu = detect_cpu(&fx.host(&[]));
        assert_eq!(cpu.vendor, "AMD");
        assert_eq!(cpu.model, "AMD Ryzen 7 7840U w/ Radeon 780M Graphics");
        assert_eq!((cpu.physical_cores, cpu.logical_cpus), (2, 4));
        assert_eq!(cpu.max_mhz, Some(5137));
        assert_eq!(cpu.features, ["avx", "avx2", "avx512f", "fma", "f16c"]);
    }

    #[test]
    fn cpu_topology_from_sysfs_wins() {
        let mut fx = Fixture::new().file("proc/cpuinfo", CPUINFO).file("sys/devices/system/cpu/online", "0-5\n");
        for (cpu, sib) in [(0, "0-1"), (1, "0-1"), (2, "2"), (3, "3"), (4, "4"), (5, "5")] {
            fx = fx.file(&format!("sys/devices/system/cpu/cpu{cpu}/topology/core_cpus_list"), sib);
        }
        let cpu = detect_cpu(&fx.host(&[]));
        assert_eq!((cpu.physical_cores, cpu.logical_cpus), (5, 6));
    }

    #[test]
    fn arm_cpu() {
        let fx = Fixture::new()
            .file("proc/cpuinfo", "processor\t: 0\nFeatures\t: fp asimd asimdhp asimddp\nCPU implementer\t: 0x41\n\n");
        let cpu = detect_cpu(&fx.host(&[]));
        assert_eq!(cpu.vendor, "ARM");
        assert_eq!(cpu.features, ["neon", "fp16", "dotprod"]);
    }

    #[test]
    fn memory() {
        let fx = Fixture::new()
            .file("proc/meminfo", "MemTotal:       32562104 kB\nMemFree: 1 kB\nSwapTotal:       2097148 kB\n");
        let m = detect_memory(&fx.host(&[]));
        assert_eq!(m.total_bytes, 32562104 * 1024);
        assert_eq!(m.swap_bytes, 2097148 * 1024);
    }

    #[test]
    fn disks_skip_snaps_and_dedupe_btrfs() {
        let fx = Fixture::new()
            .file(
                "proc/self/mounts",
                "/dev/nvme0n1p2 / btrfs rw 0 0\n/dev/nvme0n1p2 /home btrfs rw 0 0\n/dev/loop3 /snap/core/1 squashfs ro 0 0\n/dev/nvme0n1p1 /boot/efi vfat rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n/dev/sda1 /media/ada/My\\040Disk exfat rw 0 0\n",
            )
            .file("sys/devices/pci0000:00/nvme/nvme0/nvme0n1/nvme0n1p2/partition", "2")
            .symlink("sys/class/block/nvme0n1p2", "../../devices/pci0000:00/nvme/nvme0/nvme0n1/nvme0n1p2")
            .file("sys/class/block/nvme0n1/device/model", "WD_BLACK SN850X  2000GB \n")
            .file("sys/class/block/nvme0n1/queue/rotational", "0\n")
            .file("sys/class/block/nvme0n1/removable", "0\n")
            .file("sys/class/block/sda1/removable", "1\n");
        let disks = detect_disks(&fx.host(&[]));
        let mounts: Vec<_> = disks.iter().map(|d| d.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/media/ada/My Disk"]);
        assert_eq!(disks[0].model.as_deref(), Some("WD_BLACK SN850X 2000GB"));
        assert_eq!(disks[0].rotational, Some(false));
    }

    #[test]
    fn laptop_battery_ignores_peripherals() {
        let fx = Fixture::new()
            .file("sys/class/power_supply/AC/type", "Mains")
            .file("sys/class/power_supply/AC/online", "0")
            .file("sys/class/power_supply/BAT1/type", "Battery")
            .file("sys/class/power_supply/BAT1/capacity", "83")
            .file("sys/class/power_supply/BAT1/status", "Discharging")
            .file("sys/class/power_supply/BAT1/energy_full", "50000000")
            .file("sys/class/power_supply/BAT1/energy_full_design", "55000000")
            .file("sys/class/power_supply/BAT1/cycle_count", "112")
            .file("sys/class/power_supply/BAT1/power_now", "7340000")
            .file("sys/class/power_supply/hidpp_battery_0/type", "Battery")
            .file("sys/class/power_supply/hidpp_battery_0/scope", "Device");
        let p = detect_power(&fx.host(&[]));
        assert_eq!(p.on_ac, Some(false));
        assert_eq!(p.batteries.len(), 1);
        let b = &p.batteries[0];
        assert_eq!((b.percent, b.health_percent, b.cycle_count), (Some(83), Some(91), Some(112)));
        assert_eq!(b.power_watts, Some(7.3));
    }

    #[test]
    fn network_kinds() {
        let fx = Fixture::new()
            .file("sys/class/net/lo/type", "772")
            .file("sys/class/net/wlp1s0/type", "1")
            .dir("sys/class/net/wlp1s0/wireless")
            .file("sys/class/net/wlp1s0/operstate", "up")
            .file("sys/class/net/wlp1s0/address", "aa:bb:cc:dd:ee:ff")
            .file("sys/class/net/wg0/type", "65534")
            .file("sys/class/net/wg0/operstate", "unknown")
            .file("sys/class/net/wg0/carrier", "1")
            .file("sys/class/net/docker0/type", "1")
            .dir("sys/class/net/docker0/bridge")
            .file("sys/class/net/veth1/type", "1")
            .dir("sys/devices/virtual/net/veth1");
        let n = detect_network(&fx.host(&[]));
        let kinds: Vec<_> = n.iter().map(|i| (i.name.as_str(), i.kind.as_str(), i.up)).collect();
        assert_eq!(
            kinds,
            [
                ("docker0", "bridge", false),
                ("lo", "loopback", false),
                ("veth1", "virtual", false),
                ("wg0", "vpn", true),
                ("wlp1s0", "wifi", true),
            ]
        );
    }

    #[test]
    fn hwmon_chips() {
        let fx = Fixture::new()
            .file("sys/class/hwmon/hwmon0/name", "k10temp")
            .file("sys/class/hwmon/hwmon0/temp1_input", "45000")
            .file("sys/class/hwmon/hwmon0/temp1_label", "Tctl")
            .file("sys/class/hwmon/hwmon1/name", "cros_ec")
            .file("sys/class/hwmon/hwmon1/fan1_input", "2100")
            .file("sys/class/hwmon/hwmon2/name", "ucsi_source_psy_USBC000:001")
            .file("sys/class/hwmon/hwmon2/in0_input", "5000");
        let s = detect_sensors(&fx.host(&[]));
        assert_eq!(s.len(), 2, "chips without temperatures or fans are dropped");
        assert_eq!(s[0].temperatures, ["Tctl"]);
        assert_eq!(s[1].fans, 1);
    }
}
