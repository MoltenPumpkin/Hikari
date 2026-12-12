//! Live system readings from /proc and /sys.

use crate::util::{read, read_num};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Root of the filesystem to read (tests point this at a fixture).
#[derive(Clone)]
pub struct Sys {
    pub root: PathBuf,
}

impl Default for Sys {
    fn default() -> Self {
        Self { root: PathBuf::from("/") }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Battery {
    pub percent: f64,
    /// "Charging", "Discharging", "Full", "Not charging".
    pub status: String,
    /// Estimated seconds to empty (discharging) or full (charging).
    pub time_s: Option<u64>,
}

impl Sys {
    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel.trim_start_matches('/'))
    }

    fn dir(&self, rel: &str) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> =
            std::fs::read_dir(self.p(rel)).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        v.sort();
        v
    }

    /// The main battery (not a mouse or headset).
    pub fn battery(&self) -> Option<Battery> {
        let bats: Vec<PathBuf> = self
            .dir("sys/class/power_supply")
            .into_iter()
            .filter(|p| read(p.join("type")).as_deref() == Some("Battery"))
            .filter(|p| read(p.join("scope")).as_deref() != Some("Device"))
            .collect();
        let b = bats.first()?;
        let percent = read_num(b.join("capacity")).or_else(|| {
            let now = read_num(b.join("energy_now")).or_else(|| read_num(b.join("charge_now")))?;
            let full = read_num(b.join("energy_full")).or_else(|| read_num(b.join("charge_full")))?;
            (full > 0.0).then(|| now / full * 100.0)
        })?;
        let status = read(b.join("status")).unwrap_or_else(|| "Unknown".into());
        let rate = read_num(b.join("power_now")).or_else(|| read_num(b.join("current_now"))).filter(|r| *r > 0.0);
        let now = read_num(b.join("energy_now")).or_else(|| read_num(b.join("charge_now")));
        let full = read_num(b.join("energy_full")).or_else(|| read_num(b.join("charge_full")));
        let time_s = match (status.as_str(), rate, now, full) {
            ("Discharging", Some(r), Some(n), _) => Some((n / r * 3600.0) as u64),
            ("Charging", Some(r), Some(n), Some(f)) if f > n => Some(((f - n) / r * 3600.0) as u64),
            _ => None,
        };
        Some(Battery { percent: percent.clamp(0.0, 100.0), status, time_s })
    }

    pub fn on_ac(&self) -> Option<bool> {
        self.dir("sys/class/power_supply")
            .into_iter()
            .filter(|p| matches!(read(p.join("type")).as_deref(), Some("Mains" | "USB")))
            .filter_map(|p| read_num(p.join("online")))
            .map(|v| v > 0.0)
            .reduce(|a, b| a || b)
    }

    fn cpu_times(&self) -> Option<(u64, u64)> {
        let stat = read(self.p("proc/stat"))?;
        let line = stat.lines().next()?;
        let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
        let idle = v.get(3)? + v.get(4).unwrap_or(&0);
        Some((v.iter().sum(), idle))
    }

    /// CPU use in percent, sampled over `window`.
    pub async fn cpu_percent(&self, window: Duration) -> Option<f64> {
        let (t1, i1) = self.cpu_times()?;
        tokio::time::sleep(window).await;
        let (t2, i2) = self.cpu_times()?;
        let total = t2.saturating_sub(t1) as f64;
        (total > 0.0).then(|| (1.0 - i2.saturating_sub(i1) as f64 / total) * 100.0)
    }

    pub fn load(&self) -> Option<f64> {
        read(self.p("proc/loadavg"))?.split_whitespace().next()?.parse().ok()
    }

    /// (used, total) memory in bytes; "used" excludes reclaimable cache.
    pub fn memory(&self) -> Option<(u64, u64)> {
        let info = read(self.p("proc/meminfo"))?;
        let get = |k: &str| {
            info.lines()
                .find(|l| l.starts_with(k))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
                .map(|kb| kb * 1024)
        };
        let total = get("MemTotal:")?;
        let avail = get("MemAvailable:").or_else(|| Some(get("MemFree:")? + get("Cached:").unwrap_or(0)))?;
        Some((total.saturating_sub(avail), total))
    }

    pub fn uptime_s(&self) -> Option<u64> {
        read(self.p("proc/uptime"))?.split_whitespace().next()?.parse::<f64>().ok().map(|s| s as u64)
    }

    /// The hottest CPU package or core sensor, in °C.
    pub fn cpu_temperature(&self) -> Option<f64> {
        let mut best: Option<(u8, f64)> = None;
        for hw in self.dir("sys/class/hwmon") {
            let name = read(hw.join("name")).unwrap_or_default();
            let rank = match name.as_str() {
                "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" => 0,
                "acpitz" | "thinkpad" | "dell_smm" => 2,
                _ => 3,
            };
            for i in 1..=32 {
                let Some(mc) = read_num(hw.join(format!("temp{i}_input"))) else { continue };
                let label = read(hw.join(format!("temp{i}_label"))).unwrap_or_default();
                let r =
                    if label.starts_with("Package") || label == "Tctl" || label == "Tdie" { rank } else { rank + 1 };
                let c = mc / 1000.0;
                if (1.0..130.0).contains(&c) && best.is_none_or(|(br, bc)| r < br || (r == br && c > bc)) {
                    best = Some((r, c));
                }
            }
        }
        if best.is_none() {
            for z in self
                .dir("sys/class/thermal")
                .into_iter()
                .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("thermal_zone")))
            {
                if let Some(mc) = read_num(z.join("temp")) {
                    let c = mc / 1000.0;
                    if (1.0..130.0).contains(&c) && best.is_none_or(|(_, bc)| c > bc) {
                        best = Some((4, c));
                    }
                }
            }
        }
        best.map(|(_, c)| c)
    }

    /// The processes using the most CPU over `window`: (name, cpu %, rss bytes).
    pub async fn top(&self, window: Duration, n: usize) -> Vec<(String, f64, u64)> {
        let sample = || -> Vec<(u32, String, u64, u64)> {
            self.dir("proc")
                .into_iter()
                .filter_map(|p| {
                    let pid: u32 = p.file_name()?.to_str()?.parse().ok()?;
                    let stat = std::fs::read_to_string(p.join("stat")).ok()?;
                    let open = stat.find('(')?;
                    let close = stat.rfind(')')?;
                    let name = stat[open + 1..close].to_string();
                    let f: Vec<&str> = stat[close + 2..].split_whitespace().collect();
                    let ticks = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
                    let rss_pages: u64 = f.get(21)?.parse().ok()?;
                    Some((pid, name, ticks, rss_pages * 4096))
                })
                .collect()
        };
        let before = sample();
        tokio::time::sleep(window).await;
        let after = sample();
        let hz = 100.0;
        let secs = window.as_secs_f64().max(0.01);
        let mut by_name: std::collections::HashMap<String, (f64, u64)> = std::collections::HashMap::new();
        for (pid, name, ticks, rss) in after {
            let prev = before.iter().find(|b| b.0 == pid).map_or(ticks, |b| b.2);
            let cpu = ticks.saturating_sub(prev) as f64 / hz / secs * 100.0;
            let e = by_name.entry(name).or_default();
            e.0 += cpu;
            e.1 += rss;
        }
        let mut v: Vec<(String, f64, u64)> = by_name.into_iter().map(|(n, (c, r))| (n, c, r)).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.2.cmp(&a.2)));
        v.truncate(n);
        v
    }

    /// The default route's interface, from the kernel routing table.
    pub fn default_route(&self) -> Option<String> {
        let table = read(self.p("proc/net/route"))?;
        table.lines().skip(1).find_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.get(1) == Some(&"00000000") && f.get(7) == Some(&"00000000")).then(|| f[0].to_string())
        })
    }

    pub fn os_name(&self) -> Option<String> {
        let text = read(self.p("etc/os-release")).or_else(|| read(self.p("usr/lib/os-release")))?;
        text.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"').to_string())
    }

    pub fn kernel(&self) -> Option<String> {
        read(self.p("proc/sys/kernel/osrelease"))
    }

    /// The laptop panel's backlight: (device name, current, max).
    pub fn backlight(&self) -> Option<(String, u32, u32)> {
        let devs = self.dir("sys/class/backlight");
        let rank = |p: &Path| match read(p.join("type")).as_deref() {
            Some("firmware") => 0,
            Some("platform") => 1,
            _ => 2,
        };
        let dev = devs.iter().min_by_key(|p| rank(p))?;
        let max = read_num(dev.join("max_brightness"))? as u32;
        let cur = read_num(dev.join("actual_brightness")).or_else(|| read_num(dev.join("brightness")))? as u32;
        Some((dev.file_name()?.to_string_lossy().into_owned(), cur, max.max(1)))
    }
}

/// Free and total bytes on the filesystem holding `path`.
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid C string and `st` a valid out-pointer.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let bs = st.f_frsize as u64;
    Some((st.f_bavail as u64 * bs, st.f_blocks as u64 * bs))
}

/// "4.2 GB"
pub fn bytes(n: u64) -> String {
    let units = ["bytes", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < units.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} bytes")
    } else if v < 10.0 {
        format!("{v:.1} {}", units[i])
    } else {
        format!("{v:.0} {}", units[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn readings_from_a_fake_system() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(r, "sys/class/power_supply/BAT1/type", "Battery\n");
        write(r, "sys/class/power_supply/BAT1/capacity", "57\n");
        write(r, "sys/class/power_supply/BAT1/status", "Discharging\n");
        write(r, "sys/class/power_supply/BAT1/energy_now", "30000000\n");
        write(r, "sys/class/power_supply/BAT1/power_now", "10000000\n");
        write(r, "sys/class/power_supply/hidpp_battery_0/type", "Battery\n");
        write(r, "sys/class/power_supply/hidpp_battery_0/scope", "Device\n");
        write(r, "sys/class/power_supply/ACAD/type", "Mains\n");
        write(r, "sys/class/power_supply/ACAD/online", "0\n");
        write(r, "proc/meminfo", "MemTotal:       16000000 kB\nMemFree: 1000 kB\nMemAvailable:    6000000 kB\n");
        write(r, "proc/uptime", "3725.12 1000.0\n");
        write(r, "sys/class/hwmon/hwmon3/name", "coretemp\n");
        write(r, "sys/class/hwmon/hwmon3/temp1_input", "61000\n");
        write(r, "sys/class/hwmon/hwmon3/temp1_label", "Package id 0\n");
        write(r, "sys/class/hwmon/hwmon3/temp2_input", "70000\n");
        write(r, "sys/class/hwmon/hwmon3/temp2_label", "Core 0\n");
        write(
            r,
            "proc/net/route",
            "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\nwlp1s0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\n",
        );
        write(r, "sys/class/backlight/intel_backlight/type", "raw\n");
        write(r, "sys/class/backlight/intel_backlight/max_brightness", "96000\n");
        write(r, "sys/class/backlight/intel_backlight/actual_brightness", "48000\n");
        let s = Sys { root: r.to_path_buf() };
        let b = s.battery().unwrap();
        assert_eq!(b.percent, 57.0);
        assert_eq!(b.time_s, Some(10_800));
        assert_eq!(s.on_ac(), Some(false));
        assert_eq!(s.memory(), Some((10_000_000 * 1024, 16_000_000 * 1024)));
        assert_eq!(s.uptime_s(), Some(3725));
        assert_eq!(s.cpu_temperature(), Some(61.0), "package sensor preferred over cores");
        assert_eq!(s.default_route().as_deref(), Some("wlp1s0"));
        assert_eq!(s.backlight(), Some(("intel_backlight".into(), 48000, 96000)));
    }

    #[test]
    fn byte_sizes() {
        assert_eq!(bytes(512), "512 bytes");
        assert_eq!(bytes(4_200_000_000), "4.2 GB");
        assert_eq!(bytes(256_000_000_000), "256 GB");
    }
}
