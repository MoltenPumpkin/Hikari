//! Live readings of this computer from `/proc` and `/sys`: processor,
//! memory, disks, network, temperatures, fans, batteries, graphics and the
//! busiest processes. Rates come from the difference between two samples, so
//! the first sample reports none.
//!
//! Everything is read relative to a root directory, so tests can supply a
//! fake one.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// How many samples the history keeps (two minutes at one a second).
pub const HISTORY: usize = 120;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    /// Page cache and buffers: in use, but given back when needed.
    pub cached: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl Memory {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }
    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filesystem {
    pub mount: String,
    pub device: String,
    pub kind: String,
    pub total: u64,
    pub free: u64,
}

impl Filesystem {
    pub fn used_fraction(&self) -> f32 {
        if self.total == 0 { 0.0 } else { 1.0 - self.free as f32 / self.total as f32 }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiskIo {
    pub name: String,
    pub read_bps: f64,
    pub write_bps: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Interface {
    pub name: String,
    pub up: bool,
    pub wireless: bool,
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub rx_total: u64,
    pub tx_total: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Temperature {
    /// The driver: `coretemp`, `k10temp`, `nvme`, `amdgpu`…
    pub chip: String,
    pub label: String,
    pub celsius: f32,
    pub high: Option<f32>,
    pub critical: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fan {
    pub label: String,
    pub rpm: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Battery {
    pub name: String,
    pub percent: Option<f32>,
    /// `Charging`, `Discharging`, `Full`, `Not charging`…
    pub status: String,
    /// Power flowing in or out, watts.
    pub watts: Option<f32>,
    /// Capacity left compared with new, 0–1.
    pub health: Option<f32>,
    pub cycles: Option<u32>,
    /// Seconds until empty (discharging) or full (charging), at the present rate.
    pub time_left_s: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Graphics {
    pub card: String,
    pub driver: String,
    /// Busy share 0–1, where the driver reports it (amdgpu).
    pub busy: Option<f32>,
    pub freq_mhz: Option<u32>,
    pub max_mhz: Option<u32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    /// Share of the whole processor, 0–1.
    pub cpu: f32,
    pub memory: u64,
}

/// One set of readings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    /// Busy share of the whole processor, 0–1.
    pub cpu: f32,
    /// Busy share of each logical CPU.
    pub cores: Vec<f32>,
    /// Current clock of each logical CPU, MHz.
    pub freq_mhz: Vec<u32>,
    pub load: [f32; 3],
    pub uptime_s: u64,
    pub processes: u32,
    pub threads_running: u32,
    pub memory: Memory,
    pub filesystems: Vec<Filesystem>,
    pub disks: Vec<DiskIo>,
    pub interfaces: Vec<Interface>,
    pub temperatures: Vec<Temperature>,
    pub fans: Vec<Fan>,
    pub batteries: Vec<Battery>,
    pub graphics: Vec<Graphics>,
    /// The busiest processes, busiest first.
    pub top: Vec<Process>,
}

impl Snapshot {
    /// The processor's temperature: the package sensor if there is one.
    pub fn cpu_temperature(&self) -> Option<&Temperature> {
        let t = &self.temperatures;
        t.iter()
            .find(|t| t.chip == "coretemp" && t.label.starts_with("Package"))
            .or_else(|| t.iter().find(|t| t.chip == "k10temp" && matches!(t.label.as_str(), "Tctl" | "Tdie")))
            .or_else(|| t.iter().find(|t| matches!(t.chip.as_str(), "x86_pkg_temp" | "cpu_thermal" | "zenpower")))
            .or_else(|| t.iter().find(|t| matches!(t.chip.as_str(), "coretemp" | "k10temp" | "acpitz")))
    }

    pub fn net_rx(&self) -> f64 {
        self.interfaces.iter().map(|i| i.rx_bps).sum()
    }
    pub fn net_tx(&self) -> f64 {
        self.interfaces.iter().map(|i| i.tx_bps).sum()
    }
    pub fn disk_read(&self) -> f64 {
        self.disks.iter().map(|d| d.read_bps).sum()
    }
    pub fn disk_write(&self) -> f64 {
        self.disks.iter().map(|d| d.write_bps).sum()
    }
}

/// Recent values, oldest first, for the graphs.
#[derive(Debug, Clone, Default)]
pub struct History {
    pub cpu: VecDeque<f32>,
    pub cores: Vec<VecDeque<f32>>,
    pub memory: VecDeque<f32>,
    pub net_rx: VecDeque<f64>,
    pub net_tx: VecDeque<f64>,
    pub disk_read: VecDeque<f64>,
    pub disk_write: VecDeque<f64>,
    pub cpu_temp: VecDeque<f32>,
}

fn push<T>(q: &mut VecDeque<T>, v: T) {
    if q.len() == HISTORY {
        q.pop_front();
    }
    q.push_back(v);
}

#[derive(Debug, Clone, Copy, Default)]
struct CpuTimes {
    busy: u64,
    total: u64,
}

/// Takes readings and keeps what it needs to turn counters into rates.
pub struct Sampler {
    root: PathBuf,
    last_at: Option<Instant>,
    cpus: Vec<CpuTimes>,
    cpu_all: CpuTimes,
    disk_sectors: HashMap<String, (u64, u64)>,
    net_bytes: HashMap<String, (u64, u64)>,
    proc_ticks: HashMap<u32, u64>,
    /// Filesystems change rarely; refreshed every few samples.
    fs_every: u32,
    fs_cache: Vec<Filesystem>,
    pub history: History,
    pub latest: Snapshot,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new("/")
    }
}

impl Sampler {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            last_at: None,
            cpus: Vec::new(),
            cpu_all: CpuTimes::default(),
            disk_sectors: HashMap::new(),
            net_bytes: HashMap::new(),
            proc_ticks: HashMap::new(),
            fs_every: 0,
            fs_cache: Vec::new(),
            history: History::default(),
            latest: Snapshot::default(),
        }
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel.trim_start_matches('/'))
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.p(rel)).unwrap_or_default()
    }

    /// Take a reading now.
    /// Whether a sample has been taken yet.
    pub fn has_readings(&self) -> bool {
        self.last_at.is_some()
    }

    pub fn sample(&mut self) -> &Snapshot {
        self.sample_at(Instant::now())
    }

    pub fn sample_at(&mut self, now: Instant) -> &Snapshot {
        let dt = self.last_at.map(|t| now.duration_since(t).as_secs_f64()).filter(|d| *d > 0.05);
        self.last_at = Some(now);
        let mut s = Snapshot::default();
        let all_delta = self.read_cpu(&mut s);
        s.freq_mhz = (0..s.cores.len())
            .map(|i| {
                num::<u64>(&self.read(&format!("sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq")))
                    .map_or(0, |k| (k / 1000) as u32)
            })
            .collect();
        let load = self.read("proc/loadavg");
        let mut f = load.split_whitespace();
        for v in &mut s.load {
            *v = f.next().and_then(|x| x.parse().ok()).unwrap_or(0.0);
        }
        if let Some((run, total)) = f.next().and_then(|x| x.split_once('/')) {
            s.threads_running = run.parse().unwrap_or(0);
            s.processes = total.parse().unwrap_or(0);
        }
        s.uptime_s =
            self.read("proc/uptime").split_whitespace().next().and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0)
                as u64;
        s.memory = self.read_memory();
        if self.fs_every == 0 {
            self.fs_cache = self.read_filesystems();
        }
        self.fs_every = (self.fs_every + 1) % 10;
        s.filesystems = self.fs_cache.clone();
        s.disks = self.read_disks(dt);
        s.interfaces = self.read_net(dt);
        (s.temperatures, s.fans) = self.read_hwmon();
        s.batteries = self.read_batteries();
        s.graphics = self.read_graphics();
        s.top = self.read_processes(all_delta);

        let h = &mut self.history;
        push(&mut h.cpu, s.cpu);
        h.cores.resize_with(s.cores.len(), VecDeque::new);
        for (q, v) in h.cores.iter_mut().zip(&s.cores) {
            push(q, *v);
        }
        let mem = if s.memory.total == 0 { 0.0 } else { s.memory.used() as f32 / s.memory.total as f32 };
        push(&mut h.memory, mem);
        push(&mut h.net_rx, s.net_rx());
        push(&mut h.net_tx, s.net_tx());
        push(&mut h.disk_read, s.disk_read());
        push(&mut h.disk_write, s.disk_write());
        if let Some(t) = s.cpu_temperature() {
            push(&mut h.cpu_temp, t.celsius);
        }
        self.latest = s;
        &self.latest
    }

    /// Fills the busy shares; returns the whole processor's elapsed jiffies.
    fn read_cpu(&mut self, s: &mut Snapshot) -> u64 {
        let stat = self.read("proc/stat");
        let mut cpus = Vec::new();
        let mut all = CpuTimes::default();
        for line in stat.lines().filter(|l| l.starts_with("cpu")) {
            let mut f = line.split_whitespace();
            let name = f.next().unwrap_or_default();
            let v: Vec<u64> = f.filter_map(|x| x.parse().ok()).collect();
            if v.len() < 4 {
                continue;
            }
            // user nice system idle iowait irq softirq steal (guest is in user).
            let idle = v[3] + v.get(4).copied().unwrap_or(0);
            let total: u64 = v.iter().take(8).sum();
            let t = CpuTimes { busy: total - idle, total };
            if name == "cpu" {
                all = t;
            } else {
                cpus.push(t);
            }
        }
        let share = |new: CpuTimes, old: CpuTimes| {
            let dt = new.total.saturating_sub(old.total);
            if dt == 0 { 0.0 } else { new.busy.saturating_sub(old.busy) as f32 / dt as f32 }
        };
        let first = self.cpus.is_empty();
        s.cpu = if first { 0.0 } else { share(all, self.cpu_all) };
        s.cores = cpus.iter().enumerate().map(|(i, c)| self.cpus.get(i).map_or(0.0, |old| share(*c, *old))).collect();
        let delta = all.total.saturating_sub(self.cpu_all.total);
        self.cpus = cpus;
        self.cpu_all = all;
        if first { 0 } else { delta }
    }

    fn read_memory(&self) -> Memory {
        let mut kb: BTreeMap<&str, u64> = BTreeMap::new();
        let text = self.read("proc/meminfo");
        for line in text.lines() {
            if let Some((k, v)) = line.split_once(':') {
                kb.insert(k, v.split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0));
            }
        }
        let g = |k: &str| kb.get(k).copied().unwrap_or(0) * 1024;
        Memory {
            total: g("MemTotal"),
            available: g("MemAvailable"),
            cached: g("Cached") + g("Buffers") + g("SReclaimable"),
            swap_total: g("SwapTotal"),
            swap_free: g("SwapFree"),
        }
    }

    fn read_filesystems(&self) -> Vec<Filesystem> {
        const REAL: &[&str] =
            &["ext4", "ext3", "ext2", "btrfs", "xfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3", "zfs", "bcachefs"];
        let mut out: Vec<Filesystem> = Vec::new();
        for line in self.read("proc/mounts").lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 3 || !REAL.contains(&f[2]) {
                continue;
            }
            let mount = f[1].replace("\\040", " ");
            // A Btrfs volume mounted several times (subvolumes) counts once.
            if out.iter().any(|o| o.device == f[0]) {
                continue;
            }
            let (total, free) = statvfs(&self.p(&mount)).unwrap_or((0, 0));
            if total == 0 {
                continue;
            }
            out.push(Filesystem { mount, device: f[0].to_string(), kind: f[2].to_string(), total, free });
        }
        out
    }

    fn read_disks(&mut self, dt: Option<f64>) -> Vec<DiskIo> {
        let text = self.read("proc/diskstats");
        let mut out = Vec::new();
        let mut seen = HashMap::new();
        for line in text.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 10 {
                continue;
            }
            let name = f[2];
            // Whole disks only: those with a queue in /sys/block that are not loop or RAM devices.
            if name.starts_with("loop") || name.starts_with("ram") || name.starts_with("zram") {
                continue;
            }
            if !self.p(&format!("sys/block/{name}")).exists() {
                continue;
            }
            let read: u64 = f[5].parse().unwrap_or(0);
            let written: u64 = f[9].parse().unwrap_or(0);
            let (rb, wb) = match (dt, self.disk_sectors.get(name)) {
                (Some(dt), Some(&(r0, w0))) => {
                    (read.saturating_sub(r0) as f64 * 512.0 / dt, written.saturating_sub(w0) as f64 * 512.0 / dt)
                }
                _ => (0.0, 0.0),
            };
            seen.insert(name.to_string(), (read, written));
            out.push(DiskIo { name: name.to_string(), read_bps: rb, write_bps: wb });
        }
        self.disk_sectors = seen;
        out
    }

    fn read_net(&mut self, dt: Option<f64>) -> Vec<Interface> {
        let text = self.read("proc/net/dev");
        let mut out = Vec::new();
        let mut seen = HashMap::new();
        for line in text.lines().skip(2) {
            let Some((name, rest)) = line.split_once(':') else { continue };
            let name = name.trim();
            if name == "lo" {
                continue;
            }
            let v: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() < 9 {
                continue;
            }
            let (rx, tx) = (v[0], v[8]);
            let (rb, tb) = match (dt, self.net_bytes.get(name)) {
                (Some(dt), Some(&(r0, t0))) => (rx.saturating_sub(r0) as f64 / dt, tx.saturating_sub(t0) as f64 / dt),
                _ => (0.0, 0.0),
            };
            seen.insert(name.to_string(), (rx, tx));
            let base = format!("sys/class/net/{name}");
            let up = self.read(&format!("{base}/operstate")).trim() == "up";
            let wireless = self.p(&format!("{base}/wireless")).exists();
            // Virtual interfaces (bridges, containers, VPN tunnels) have no device link; keep them only if up.
            if !self.p(&format!("{base}/device")).exists() && !up {
                continue;
            }
            out.push(Interface {
                name: name.to_string(),
                up,
                wireless,
                rx_bps: rb,
                tx_bps: tb,
                rx_total: rx,
                tx_total: tx,
            });
        }
        self.net_bytes = seen;
        out.sort_by_key(|i| (!i.up, i.name.clone()));
        out
    }

    fn read_hwmon(&self) -> (Vec<Temperature>, Vec<Fan>) {
        let mut temps = Vec::new();
        let mut fans = Vec::new();
        for dir in sorted_dir(&self.p("sys/class/hwmon")) {
            let chip = read_trim(&dir.join("name"));
            for file in sorted_dir(&dir) {
                let Some(fname) = file.file_name().and_then(|f| f.to_str()).map(str::to_string) else { continue };
                if let Some(n) = fname.strip_prefix("temp").and_then(|r| r.strip_suffix("_input")) {
                    let Some(milli) = num::<i64>(&read_trim(&file)) else { continue };
                    let label = read_trim(&dir.join(format!("temp{n}_label")));
                    let limit =
                        |k: &str| num::<i64>(&read_trim(&dir.join(format!("temp{n}_{k}")))).map(|v| v as f32 / 1000.0);
                    temps.push(Temperature {
                        chip: chip.clone(),
                        label: if label.is_empty() { chip.clone() } else { label },
                        celsius: milli as f32 / 1000.0,
                        high: limit("max").filter(|v| *v > 0.0),
                        critical: limit("crit").filter(|v| *v > 0.0),
                    });
                } else if let Some(n) = fname.strip_prefix("fan").and_then(|r| r.strip_suffix("_input")) {
                    let Some(rpm) = num::<u32>(&read_trim(&file)) else { continue };
                    let label = read_trim(&dir.join(format!("fan{n}_label")));
                    fans.push(Fan { label: if label.is_empty() { format!("Fan {n}") } else { label }, rpm });
                }
            }
        }
        // Without hwmon, thermal zones still give the processor's temperature.
        if temps.is_empty() {
            for dir in sorted_dir(&self.p("sys/class/thermal")) {
                let kind = read_trim(&dir.join("type"));
                if let Some(milli) = num::<i64>(&read_trim(&dir.join("temp"))) {
                    temps.push(Temperature {
                        chip: kind.clone(),
                        label: kind,
                        celsius: milli as f32 / 1000.0,
                        ..Default::default()
                    });
                }
            }
        }
        (temps, fans)
    }

    fn read_batteries(&self) -> Vec<Battery> {
        let mut out = Vec::new();
        for dir in sorted_dir(&self.p("sys/class/power_supply")) {
            if read_trim(&dir.join("type")) != "Battery" || read_trim(&dir.join("scope")) == "Device" {
                continue;
            }
            let n = |k: &str| num::<f64>(&read_trim(&dir.join(k)));
            let status = read_trim(&dir.join("status"));
            // Energy in µWh with power in µW, or charge in µAh with current in µA.
            let volts = n("voltage_now").map(|v| v / 1e6);
            let watts = n("power_now").map(|p| p / 1e6).or_else(|| Some(n("current_now")? / 1e6 * volts?));
            let (now, full, design) = match n("energy_now") {
                Some(e) => (Some(e / 1e6), n("energy_full").map(|e| e / 1e6), n("energy_full_design").map(|e| e / 1e6)),
                None => {
                    let v = volts.unwrap_or(0.0);
                    (
                        n("charge_now").map(|c| c / 1e6 * v),
                        n("charge_full").map(|c| c / 1e6 * v),
                        n("charge_full_design").map(|c| c / 1e6 * v),
                    )
                }
            };
            let time_left_s = match (watts.filter(|w| *w > 0.5), now, full, status.as_str()) {
                (Some(w), Some(now), _, "Discharging") => Some((now / w * 3600.0) as u64),
                (Some(w), Some(now), Some(full), "Charging") => Some(((full - now).max(0.0) / w * 3600.0) as u64),
                _ => None,
            };
            out.push(Battery {
                name: dir.file_name().and_then(|f| f.to_str()).unwrap_or("BAT").to_string(),
                percent: n("capacity").map(|c| c as f32),
                status,
                watts: watts.map(|w| w.abs() as f32),
                health: match (full, design) {
                    (Some(f), Some(d)) if d > 0.0 => Some((f / d).min(1.0) as f32),
                    _ => None,
                },
                cycles: n("cycle_count").map(|c| c as u32).filter(|c| *c > 0),
                time_left_s,
            });
        }
        out
    }

    fn read_graphics(&self) -> Vec<Graphics> {
        let mut out = Vec::new();
        for dir in sorted_dir(&self.p("sys/class/drm")) {
            let Some(card) = dir.file_name().and_then(|f| f.to_str()).map(str::to_string) else { continue };
            if !card.starts_with("card") || card.contains('-') {
                continue;
            }
            let dev = dir.join("device");
            let driver = std::fs::read_link(dev.join("driver"))
                .ok()
                .and_then(|p| p.file_name().and_then(|f| f.to_str()).map(str::to_string))
                .unwrap_or_default();
            let n = |p: PathBuf| num::<u64>(&read_trim(&p));
            // Intel exposes clocks on the card; newer kernels per GT.
            let freq = n(dir.join("gt_act_freq_mhz"))
                .or_else(|| n(dir.join("gt_cur_freq_mhz")))
                .or_else(|| n(dir.join("gt/gt0/rps_act_freq_mhz")));
            let max = n(dir.join("gt_max_freq_mhz")).or_else(|| n(dir.join("gt_RP0_freq_mhz")));
            out.push(Graphics {
                card,
                driver,
                busy: n(dev.join("gpu_busy_percent")).map(|p| p as f32 / 100.0),
                freq_mhz: freq.map(|f| f as u32),
                max_mhz: max.map(|f| f as u32),
                vram_used: n(dev.join("mem_info_vram_used")),
                vram_total: n(dev.join("mem_info_vram_total")),
            });
        }
        out
    }

    fn read_processes(&mut self, all_delta: u64) -> Vec<Process> {
        let page = 4096u64;
        let mut ticks = HashMap::new();
        let mut list = Vec::new();
        for dir in std::fs::read_dir(self.p("proc")).into_iter().flatten().flatten() {
            let Some(pid) = dir.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            let Ok(stat) = std::fs::read_to_string(dir.path().join("stat")) else { continue };
            // The name is in brackets and may contain spaces.
            let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else { continue };
            let name = stat[open + 1..close].to_string();
            let f: Vec<&str> = stat[close + 1..].split_whitespace().collect();
            if f.len() < 22 {
                continue;
            }
            let t = f[11].parse::<u64>().unwrap_or(0) + f[12].parse::<u64>().unwrap_or(0);
            let rss = f[21].parse::<u64>().unwrap_or(0) * page;
            let used = self.proc_ticks.get(&pid).map_or(0, |old| t.saturating_sub(*old));
            ticks.insert(pid, t);
            // /proc/stat's total counts every CPU; a process's ticks are per CPU too.
            let cpu = if all_delta == 0 { 0.0 } else { used as f32 / all_delta as f32 };
            list.push(Process { pid, name, cpu, memory: rss });
        }
        self.proc_ticks = ticks;
        list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)));
        list.truncate(12);
        list
    }
}

fn num<T: std::str::FromStr>(s: &str) -> Option<T> {
    s.trim().parse().ok()
}

fn read_trim(p: &Path) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn sorted_dir(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

/// Total and free bytes of the filesystem holding `path`.
fn statvfs(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated path and `st` is a valid out pointer.
    if unsafe { libc::statvfs(c.as_ptr(), &raw mut st) } != 0 {
        return None;
    }
    let block = st.f_frsize as u64;
    Some((st.f_blocks as u64 * block, st.f_bavail as u64 * block))
}

/// "1.4 GB", "512 MB", in powers of 1024 with the usual short names.
pub fn bytes(n: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < units.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 || v >= 100.0 { format!("{v:.0} {}", units[u]) } else { format!("{v:.1} {}", units[u]) }
}

/// A rate in bytes per second, like "3.2 MB/s".
pub fn rate(bps: f64) -> String {
    format!("{}/s", bytes(bps.max(0.0) as u64))
}

/// "3d 4h", "5h 12m", "14m".
pub fn duration(s: u64) -> String {
    let (d, h, m) = (s / 86_400, s / 3600 % 24, s / 60 % 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn fake(root: &Path, user: u64, rx: u64, read: u64) {
        write(
            root,
            "proc/stat",
            &format!("cpu  {user} 0 0 {idle} 0 0 0 0 0 0\ncpu0 {user} 0 0 {idle} 0 0 0 0 0 0\n", idle = 1000),
        );
        write(
            root,
            "proc/net/dev",
            &format!(
                "Inter-|\n face |\n  lo: 5 0 0 0 0 0 0 0 5 0 0 0 0 0 0 0\nwlan0: {rx} 0 0 0 0 0 0 0 100 0 0 0 0 0 0 0\n"
            ),
        );
        write(
            root,
            "proc/diskstats",
            &format!(" 259 0 nvme0n1 0 0 {read} 0 0 0 0 0 0 0 0\n 7 0 loop0 0 0 9 0 0 0 0 0 0 0 0\n"),
        );
    }

    #[test]
    fn readings_from_a_fake_machine() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(
            r,
            "proc/meminfo",
            "MemTotal: 16000000 kB\nMemAvailable: 6000000 kB\nCached: 3000000 kB\nBuffers: 100 kB\nSwapTotal: 2000 kB\nSwapFree: 500 kB\n",
        );
        write(r, "proc/loadavg", "0.52 0.40 0.30 3/812 4242\n");
        write(r, "proc/uptime", "93784.12 10000.00\n");
        write(r, "sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq", "2400000\n");
        write(r, "sys/class/net/wlan0/operstate", "up\n");
        write(r, "sys/class/net/wlan0/device/x", "");
        write(r, "sys/class/net/wlan0/wireless/x", "");
        write(r, "sys/block/nvme0n1/size", "1\n");
        write(r, "sys/class/hwmon/hwmon0/name", "coretemp\n");
        write(r, "sys/class/hwmon/hwmon0/temp1_input", "52000\n");
        write(r, "sys/class/hwmon/hwmon0/temp1_label", "Package id 0\n");
        write(r, "sys/class/hwmon/hwmon0/temp1_crit", "100000\n");
        write(r, "sys/class/hwmon/hwmon1/name", "nvme\n");
        write(r, "sys/class/hwmon/hwmon1/temp1_input", "41850\n");
        write(r, "sys/class/power_supply/BAT1/type", "Battery\n");
        write(r, "sys/class/power_supply/BAT1/status", "Discharging\n");
        write(r, "sys/class/power_supply/BAT1/capacity", "76\n");
        write(r, "sys/class/power_supply/BAT1/power_now", "8000000\n");
        write(r, "sys/class/power_supply/BAT1/energy_now", "40000000\n");
        write(r, "sys/class/power_supply/BAT1/energy_full", "50000000\n");
        write(r, "sys/class/power_supply/BAT1/energy_full_design", "55000000\n");
        write(r, "sys/class/power_supply/AC/type", "Mains\n");
        write(r, "proc/1/stat", "1 (systemd) S 0 1 1 0 -1 4194560 1 1 1 1 100 50 0 0 20 0 1 0 1 1 300 1\n");
        fake(r, 1000, 1000, 0);

        let mut s = Sampler::new(r);
        let t0 = Instant::now();
        s.sample_at(t0);
        fake(r, 1500, 3_000_000, 4096);
        write(r, "proc/1/stat", "1 (systemd) S 0 1 1 0 -1 4194560 1 1 1 1 300 50 0 0 20 0 1 0 1 1 300 1\n");
        let snap = s.sample_at(t0 + Duration::from_secs(2)).clone();

        // 500 busy jiffies out of 500 elapsed: fully busy.
        assert!((snap.cpu - 1.0).abs() < 1e-6, "{}", snap.cpu);
        assert_eq!(snap.freq_mhz, [2400]);
        assert_eq!(snap.load, [0.52, 0.40, 0.30]);
        assert_eq!((snap.threads_running, snap.processes), (3, 812));
        assert_eq!(duration(snap.uptime_s), "1d 2h");
        assert_eq!(snap.memory.used(), 10_000_000 * 1024);
        assert_eq!(snap.memory.swap_used(), 1500 * 1024);
        let wlan = &snap.interfaces[0];
        assert!(wlan.up && wlan.wireless && wlan.name == "wlan0");
        assert!((wlan.rx_bps - 1_499_500.0).abs() < 1.0, "{}", wlan.rx_bps);
        assert_eq!(snap.disks.len(), 1);
        assert!((snap.disks[0].read_bps - 4096.0 * 512.0 / 2.0).abs() < 1.0);
        assert_eq!(snap.cpu_temperature().unwrap().celsius, 52.0);
        assert_eq!(snap.temperatures.len(), 2);
        let b = &snap.batteries[0];
        assert_eq!((b.percent, b.watts, b.time_left_s), (Some(76.0), Some(8.0), Some(18_000)));
        assert!((b.health.unwrap() - 50.0 / 55.0).abs() < 1e-6);
        // 200 of 500 jiffies on the one CPU.
        assert_eq!(snap.top[0].name, "systemd");
        assert!((snap.top[0].cpu - 0.4).abs() < 1e-6);
        assert_eq!(s.history.cpu.len(), 2);
    }

    #[test]
    fn this_machine() {
        let mut s = Sampler::default();
        s.sample();
        let snap = s.sample().clone();
        assert!(snap.memory.total > 0 && !snap.cores.is_empty());
        assert!(!snap.filesystems.is_empty());
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(16 * 1024 * 1024 * 1024), "16.0 GB");
        assert_eq!(rate(3_355_443.2), "3.2 MB/s");
        assert_eq!(duration(65), "1m");
        assert_eq!(duration(3 * 3600 + 120), "3h 02m");
    }
}
