//! The system profile: everything Hikari detects about the machine and session.
//!
//! The profile is cached at `~/.cache/hikari/profile.toml`. Any value can be
//! overridden in `~/.config/hikari/system.toml`, which uses the same layout.

use serde::{Deserialize, Serialize};

/// Bumped whenever the layout changes incompatibly; old caches are discarded.
pub const SCHEMA_VERSION: u32 = 1;

/// Everything Hikari knows about the machine and the current session.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SystemProfile {
    pub schema_version: u32,
    pub hikari_version: String,
    /// Unix time of the detection run.
    pub detected_at: u64,
    pub os: OsInfo,
    pub packages: PackageInfo,
    pub init: InitInfo,
    pub session: SessionInfo,
    pub audio: AudioInfo,
    pub cpu: CpuInfo,
    pub memory: MemoryInfo,
    pub disks: Vec<Disk>,
    pub power: PowerInfo,
    pub network: Vec<NetInterface>,
    pub gpus: Vec<Gpu>,
    pub sensors: Vec<SensorChip>,
    pub speech: SpeechPlan,
    pub locale: LocaleInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
    pub user: UserInfo,
    pub theme: ThemeInfo,
    pub monitors: Vec<Monitor>,
    /// Problems met during detection that did not stop it.
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------- OS

/// Distribution identity from `os-release`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OsInfo {
    /// `ID`, e.g. `linuxmint`.
    pub id: String,
    /// `ID_LIKE`, e.g. `["ubuntu", "debian"]`.
    pub id_like: Vec<String>,
    pub name: String,
    pub pretty_name: String,
    pub version_id: String,
    pub codename: String,
    pub kernel: String,
    pub arch: String,
}

string_enum! {
    /// A system package manager.
    pub enum PackageManager {
        Apt = "apt",
        Dnf = "dnf",
        Pacman = "pacman",
        Zypper = "zypper",
        Apk = "apk",
        Xbps = "xbps",
        Emerge = "emerge",
        Nix = "nix",
    }
}

string_enum! {
    /// How to run a command as root.
    pub enum Privilege {
        Sudo = "sudo",
        Doas = "doas",
        Run0 = "run0",
        None = "none",
    }
}

/// Package managers available on the system.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PackageInfo {
    /// The distribution's own package manager.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary: Option<PackageManager>,
    /// Every package manager found, primary first.
    pub available: Vec<PackageManager>,
    /// Whether the system itself is NixOS (configured declaratively).
    pub nixos: bool,
    pub privilege: Privilege,
}

impl Default for PackageInfo {
    fn default() -> Self {
        Self { primary: None, available: Vec::new(), nixos: false, privilege: Privilege::None }
    }
}

// ---------------------------------------------------------------- init

string_enum! {
    /// The init system running as PID 1.
    pub enum InitSystem {
        Systemd = "systemd",
        OpenRc = "openrc",
        Runit = "runit",
        S6 = "s6",
        Dinit = "dinit",
        SysVinit = "sysvinit",
        Unknown = "unknown",
    }
}

/// Init system and service-management capabilities.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct InitInfo {
    pub system: InitSystem,
    /// Whether per-user services are available (`systemctl --user`).
    pub user_services: bool,
    /// Whether logind (systemd-logind or elogind) is available.
    pub logind: bool,
}

impl Default for InitInfo {
    fn default() -> Self {
        Self { system: InitSystem::Unknown, user_services: false, logind: false }
    }
}

// ---------------------------------------------------------------- session

string_enum! {
    /// The display server of the current session.
    pub enum DisplayServer {
        Wayland = "wayland",
        X11 = "x11",
        Tty = "tty",
        Unknown = "unknown",
    }
}

/// Graphical session details.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SessionInfo {
    pub display_server: DisplayServer,
    /// Normalised desktop or compositor name, e.g. `cinnamon`, `kde`, `hyprland`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop: Option<String>,
    /// The window manager or compositor name it reports about itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_manager: Option<String>,
    /// Whether X11 apps can run (native X11, or XWayland under Wayland).
    pub x11_available: bool,
    /// Whether a compositing manager is running (needed for translucency on X11).
    pub compositing: bool,
    /// Whether a D-Bus session bus is reachable.
    pub dbus_session: bool,
    /// The desktop's text-size multiplier (accessibility setting), separate from UI scale.
    pub text_scale: f64,
    /// Wayland protocol support; empty on X11.
    pub wayland: WaylandSupport,
}

impl Default for SessionInfo {
    fn default() -> Self {
        Self {
            display_server: DisplayServer::Unknown,
            desktop: None,
            window_manager: None,
            x11_available: false,
            compositing: false,
            dbus_session: false,
            text_scale: 1.0,
            wayland: WaylandSupport::default(),
        }
    }
}

/// Which optional Wayland protocols the compositor offers.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WaylandSupport {
    /// `zwlr_layer_shell_v1`: panels, overlays and wallpaper-layer surfaces.
    pub layer_shell: bool,
    /// `ext_idle_notifier_v1`: idle detection.
    pub idle_notify: bool,
    /// `ext_foreign_toplevel_list_v1` or `zwlr_foreign_toplevel_manager_v1`.
    pub foreign_toplevel: bool,
    /// `zwlr_gamma_control_manager_v1`: night light.
    pub gamma_control: bool,
    /// `wp_fractional_scale_manager_v1`.
    pub fractional_scale: bool,
    /// `ext_background_effect_manager_v1` or `org_kde_kwin_blur_manager`.
    pub blur: bool,
    /// Every global interface the compositor advertised.
    pub globals: Vec<String>,
}

// ---------------------------------------------------------------- audio

string_enum! {
    /// The sound server in use.
    pub enum AudioServer {
        PipeWire = "pipewire",
        PulseAudio = "pulseaudio",
        Alsa = "alsa",
        None = "none",
    }
}

/// Sound server and devices.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AudioInfo {
    pub server: AudioServer,
    /// Whether PulseAudio clients work (pipewire-pulse or PulseAudio itself).
    pub pulse_compatible: bool,
    pub cards: Vec<SoundCard>,
    /// Microphone chosen for voice input. Empty until a level test has run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_mic: Option<String>,
}

impl Default for AudioInfo {
    fn default() -> Self {
        Self { server: AudioServer::None, pulse_compatible: false, cards: Vec::new(), preferred_mic: None }
    }
}

/// An ALSA sound card.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SoundCard {
    pub index: u32,
    pub id: String,
    pub name: String,
    /// Whether the card is attached over USB (headsets, USB mics).
    pub usb: bool,
    pub capture_devices: u32,
    pub playback_devices: u32,
}

// ---------------------------------------------------------------- CPU and memory

/// Processor details.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CpuInfo {
    pub vendor: String,
    pub model: String,
    pub arch: String,
    pub physical_cores: u32,
    pub logical_cpus: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_mhz: Option<u32>,
    /// SIMD features relevant to local inference: avx, avx2, avx512f, fma, f16c, neon.
    pub features: Vec<String>,
}

impl CpuInfo {
    pub fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|f| f == feature)
    }
}

/// Installed memory.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MemoryInfo {
    pub total_bytes: u64,
    pub swap_bytes: u64,
}

/// A mounted filesystem backed by a real device.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Disk {
    pub mount: String,
    pub device: String,
    pub filesystem: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotational: Option<bool>,
    pub removable: bool,
}

// ---------------------------------------------------------------- power

/// Batteries and mains power.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PowerInfo {
    pub batteries: Vec<Battery>,
    /// Whether mains power is connected; absent on machines without an AC adapter entry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_ac: Option<bool>,
}

/// A system battery (not a peripheral's).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Battery {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    /// `Charging`, `Discharging`, `Full`, `Not charging` or `Unknown`.
    pub status: String,
    /// Remaining full-charge capacity as a share of design capacity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health_percent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power_watts: Option<f64>,
}

// ---------------------------------------------------------------- network

string_enum! {
    /// The kind of a network interface.
    pub enum NetKind {
        Ethernet = "ethernet",
        Wifi = "wifi",
        Wwan = "wwan",
        Loopback = "loopback",
        Bridge = "bridge",
        Vpn = "vpn",
        Virtual = "virtual",
    }
}

/// A network interface.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NetInterface {
    pub name: String,
    pub kind: NetKind,
    pub up: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    pub addresses: Vec<String>,
}

impl Default for NetInterface {
    fn default() -> Self {
        Self { name: String::new(), kind: NetKind::Virtual, up: false, mac: None, addresses: Vec::new() }
    }
}

// ---------------------------------------------------------------- GPU

string_enum! {
    /// A GPU vendor.
    pub enum GpuVendor {
        Nvidia = "nvidia",
        Amd = "amd",
        Intel = "intel",
    }
}

/// A graphics device.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Gpu {
    /// DRM card name, e.g. `card1`.
    pub card: String,
    pub vendor: GpuVendor,
    /// PCI `vendor:device` IDs, e.g. `1002:15bf`.
    pub pci_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Kernel driver, e.g. `amdgpu`, `i915`, `xe`, `nvidia`, `nouveau`.
    pub driver: String,
    /// Whether this GPU drives the boot display.
    pub primary: bool,
    /// Whether the GPU shares system memory (an integrated GPU).
    pub integrated: bool,
    /// Dedicated video memory; absent when unknown or shared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vram_bytes: Option<u64>,
    /// Whether a Vulkan driver is installed for this GPU.
    pub vulkan: bool,
}

impl Default for Gpu {
    fn default() -> Self {
        Self {
            card: String::new(),
            vendor: GpuVendor::Other(String::new()),
            pci_id: String::new(),
            name: None,
            driver: String::new(),
            primary: false,
            integrated: false,
            vram_bytes: None,
            vulkan: false,
        }
    }
}

/// A hardware-monitoring chip and what it can report.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SensorChip {
    /// hwmon name, e.g. `coretemp`, `k10temp`, `amdgpu`, `nvme`.
    pub name: String,
    pub temperatures: Vec<String>,
    pub fans: u32,
}

// ---------------------------------------------------------------- speech

string_enum! {
    /// The compute backend for speech-to-text.
    pub enum SttBackend {
        Cuda = "cuda",
        Rocm = "rocm",
        Vulkan = "vulkan",
        Cpu = "cpu",
    }
}

string_enum! {
    /// Whisper model sizes, smallest first.
    pub enum WhisperModel {
        Tiny = "tiny",
        Base = "base",
        Small = "small",
        Medium = "medium",
        LargeV3Turbo = "large-v3-turbo",
    }
}

/// How speech-to-text will run on this machine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SpeechPlan {
    pub backend: SttBackend,
    /// Index into [`SystemProfile::gpus`] when a GPU backend is used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<usize>,
    pub model: WhisperModel,
    /// Use the English-only model variant (faster and more accurate for English).
    pub english_only: bool,
    /// Threads for CPU inference.
    pub threads: u32,
    /// Why this plan was chosen.
    pub reason: String,
}

impl Default for SpeechPlan {
    fn default() -> Self {
        Self {
            backend: SttBackend::Cpu,
            gpu: None,
            model: WhisperModel::Base,
            english_only: true,
            threads: 4,
            reason: String::new(),
        }
    }
}

impl SpeechPlan {
    /// The ggml model file name, e.g. `ggml-base.en.bin`.
    pub fn model_file(&self) -> String {
        let en = self.english_only && !matches!(self.model, WhisperModel::LargeV3Turbo);
        format!("ggml-{}{}.bin", self.model, if en { ".en" } else { "" })
    }
}

// ---------------------------------------------------------------- locale, location, user, theme

string_enum! {
    /// Measurement system.
    pub enum Units {
        Metric = "metric",
        Imperial = "imperial",
    }
}

string_enum! {
    /// Temperature scale.
    pub enum TemperatureUnit {
        Celsius = "celsius",
        Fahrenheit = "fahrenheit",
    }
}

/// Language, time and measurement preferences.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LocaleInfo {
    /// BCP 47 language tag, e.g. `en-US`.
    pub language: String,
    /// Two-letter region, e.g. `US`; empty when unknown.
    pub region: String,
    /// IANA time zone, e.g. `America/New_York`.
    pub timezone: String,
    pub clock_24h: bool,
    pub units: Units,
    pub temperature: TemperatureUnit,
}

impl Default for LocaleInfo {
    fn default() -> Self {
        Self {
            language: "en".into(),
            region: String::new(),
            timezone: "UTC".into(),
            clock_24h: true,
            units: Units::Metric,
            temperature: TemperatureUnit::Celsius,
        }
    }
}

string_enum! {
    /// Where a location came from.
    pub enum LocationSource {
        Config = "config",
        GeoClue = "geoclue",
        IpLookup = "ip-lookup",
        Cache = "cache",
    }
}

/// The machine's approximate location.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Location {
    pub latitude: f64,
    pub longitude: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accuracy_m: Option<f64>,
    pub source: LocationSource,
    /// Unix time the location was obtained.
    pub obtained_at: u64,
}

impl Default for Location {
    fn default() -> Self {
        Self {
            latitude: 0.0,
            longitude: 0.0,
            city: None,
            region: None,
            country: None,
            accuracy_m: None,
            source: LocationSource::Config,
            obtained_at: 0,
        }
    }
}

/// The person using the session.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UserInfo {
    pub username: String,
    /// Full name from the GECOS field, or the username when that is empty.
    pub full_name: String,
    /// What Hikari calls you: the first word of the full name.
    pub display_name: String,
    pub home: String,
    pub uid: u32,
}

string_enum! {
    /// Light or dark preference.
    pub enum ColorScheme {
        Dark = "dark",
        Light = "light",
        NoPreference = "no-preference",
    }
}

/// The desktop's appearance settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ThemeInfo {
    pub color_scheme: ColorScheme,
    /// Accent colour as `#rrggbb`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gtk_theme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_theme: Option<String>,
    /// Where the values were read from.
    pub source: String,
}

impl Default for ThemeInfo {
    fn default() -> Self {
        Self {
            color_scheme: ColorScheme::NoPreference,
            accent: None,
            gtk_theme: None,
            icon_theme: None,
            source: "default".into(),
        }
    }
}

// ---------------------------------------------------------------- monitors

/// A connected display.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Monitor {
    /// Stable identity from EDID: survives moving the cable to another port.
    pub id: String,
    /// Connector name, e.g. `eDP-1`, `DP-2`, `HDMI-A-1`.
    pub connector: String,
    pub make: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// Built-in laptop panel.
    pub internal: bool,
    pub enabled: bool,
    pub primary: bool,
    /// Current mode in physical pixels.
    pub width_px: u32,
    pub height_px: u32,
    /// Refresh rate in millihertz (59_940 = 59.94 Hz).
    pub refresh_mhz: u32,
    /// Position in the global layout (logical coordinates).
    pub x: i32,
    pub y: i32,
    /// Scale factor (2.0 = HiDPI).
    pub scale: f64,
    pub width_mm: u32,
    pub height_mm: u32,
}

impl Monitor {
    /// Horizontal pixels per inch, when the physical size is known.
    pub fn dpi(&self) -> Option<f64> {
        (self.width_mm > 0 && self.width_px > 0).then(|| self.width_px as f64 / (self.width_mm as f64 / 25.4))
    }

    /// Diagonal size in inches, when known.
    pub fn diagonal_inches(&self) -> Option<f64> {
        (self.width_mm > 0 && self.height_mm > 0)
            .then(|| ((self.width_mm as f64).powi(2) + (self.height_mm as f64).powi(2)).sqrt() / 25.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_enums_round_trip_unknown_values() {
        let v: InitSystem = "shepherd".parse().unwrap();
        assert_eq!(v, InitSystem::Other("shepherd".into()));
        assert_eq!(v.to_string(), "shepherd");
        assert_eq!("SYSTEMD".parse::<InitSystem>().unwrap(), InitSystem::Systemd);
    }

    #[test]
    fn profile_round_trips_through_toml() {
        let mut p = SystemProfile { schema_version: SCHEMA_VERSION, ..Default::default() };
        p.gpus.push(Gpu { vendor: GpuVendor::Amd, vram_bytes: Some(8 << 30), ..Default::default() });
        p.location = Some(Location { latitude: 51.5, longitude: -0.12, ..Default::default() });
        let text = toml::to_string_pretty(&p).unwrap();
        let back: SystemProfile = toml::from_str(&text).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn model_file_names() {
        let mut plan = SpeechPlan::default();
        assert_eq!(plan.model_file(), "ggml-base.en.bin");
        plan.model = WhisperModel::LargeV3Turbo;
        assert_eq!(plan.model_file(), "ggml-large-v3-turbo.bin");
    }
}
