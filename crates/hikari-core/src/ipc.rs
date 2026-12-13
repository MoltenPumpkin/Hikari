//! The protocol between `hikarid`, the `hikari-shell` UI and the `hikari` CLI.
//!
//! Everything goes over one Unix socket, `$XDG_RUNTIME_DIR/hikari/hikari.sock`,
//! which only the user's own processes may use. Each message is a frame: a
//! little-endian `u32` length followed by a postcard-encoded value.
//!
//! A connection starts with the client's [`Hello`] and the daemon's
//! [`Welcome`]. After that:
//! * a **CLI** client sends one [`Request`] and reads one [`Reply`];
//! * a **shell** client receives [`ToShell`] messages and sends [`FromShell`].

use crate::config::UiConfig;
use crate::theme::Theme;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io;
use std::path::Path;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;

/// Bumped whenever a message changes shape. Both sides must match.
pub const PROTOCOL: u32 = 11;

/// Largest frame accepted, to bound memory if a peer misbehaves.
pub const MAX_FRAME: usize = 4 << 20;

// ------------------------------------------------------------------ handshake

/// What kind of client is connecting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Cli,
    Shell,
}

/// The first message a client sends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub role: Role,
    /// The client's package version, for diagnostics.
    pub version: String,
}

impl Hello {
    pub fn new(role: Role) -> Self {
        Self { protocol: PROTOCOL, role, version: env!("CARGO_PKG_VERSION").into() }
    }
}

/// The daemon's answer to [`Hello`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Welcome {
    Accepted { version: String },
    Rejected { reason: String },
}

// ------------------------------------------------------------------ voice

/// What the voice pipeline is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoicePhase {
    #[default]
    Idle,
    Listening,
    Thinking,
    Speaking,
}

impl VoicePhase {
    pub const ALL: [VoicePhase; 4] = [Self::Idle, Self::Listening, Self::Thinking, Self::Speaking];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Listening => "listening",
            Self::Thinking => "thinking",
            Self::Speaking => "speaking",
        }
    }
}

impl std::str::FromStr for VoicePhase {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|p| p.as_str().eq_ignore_ascii_case(s.trim()))
            .ok_or_else(|| format!("`{s}` is not one of idle, listening, thinking, speaking"))
    }
}

/// Who a response comes from. Claude is always shown in its own colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Speaker {
    #[default]
    Hikari,
    Claude,
}

/// The orb's input: phase, speaker and the current audio level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct VoiceState {
    pub phase: VoicePhase,
    pub speaker: Speaker,
    /// Microphone level while listening, or output level while speaking (0 to 1).
    pub level: f32,
}

/// Text under the orb: what Hikari heard, or what it is saying.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Caption {
    pub text: String,
    pub kind: CaptionKind,
    pub speaker: Speaker,
}

/// One line of the conversation, for the transcript beside the orb.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptLine {
    /// Said by the user (else by `speaker`).
    pub you: bool,
    pub speaker: Speaker,
    pub text: String,
    /// Local time, `HH:MM`.
    pub time: String,
}

/// Words being spoken right now, with commands they might be heading for.
/// After speech ends the text is empty while the suggestions stay a few seconds.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Live {
    pub text: String,
    pub suggestions: Vec<Suggestion>,
}

/// A command that matches what is being said.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    /// An example phrase for the command.
    pub phrase: String,
    /// How many of its leading words have already been said.
    pub matched: usize,
    /// What the command does.
    pub summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptionKind {
    /// A transcript of what the user said.
    Heard,
    /// What Hikari (or Claude) is saying.
    Said,
}

// ------------------------------------------------------------------ CLI

/// A one-shot command from the CLI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Status,
    Show,
    Hide,
    Toggle,
    /// Set the orb state by hand (for testing until the voice loop exists).
    Voice(VoiceState),
    /// Show or clear the caption.
    Caption(Option<Caption>),
    /// Play a short sequence of every orb state.
    Demo,
    /// Switch theme; `persist` also writes it to hikari.toml.
    SetTheme {
        id: String,
        persist: bool,
    },
    ListThemes,
    /// Re-read the config and theme files now.
    Reload,
    Shutdown,
    /// Handle `text` as if it had been spoken after the wake word. `speak` also
    /// says the answer aloud.
    Say {
        text: String,
        speak: bool,
    },
    /// Say `text` aloud, as is.
    Speak {
        text: String,
    },
    /// Listen for a request now, without the wake word.
    Listen,
    /// Stop talking and silence any alarm.
    Hush,
    /// The commands Hikari knows, optionally only those matching `query`.
    Commands {
        query: Option<String>,
    },
    /// Show the HUD on another monitor.
    MoveHud(MoveTarget),
    /// Monitors, dashboards and profiles.
    Monitors(MonitorAction),
    /// The boot sequence.
    Boot(BootAction),
}

/// Something to do with the boot sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BootAction {
    /// Whether one is playing, and the last run's problems.
    Status,
    /// Play it now: boot.toml, or the built-in example of this name.
    Play { example: Option<String> },
    /// End the one playing.
    Skip,
}

/// What `hikari boot` reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BootReport {
    /// The sequence playing now, by name.
    pub playing: Option<String>,
    /// Where the sequence comes from: a path, or "built in".
    pub source: String,
    /// boot.when
    pub when: String,
    /// The last run: name, when it started (ms since the Unix epoch), how it ended.
    pub last: Option<(String, u64, String)>,
    /// Problems from checking the file, and from the last run.
    pub problems: Vec<String>,
}

/// Something to do with monitors, dashboards or profiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorAction {
    /// Report each monitor and what is on it.
    List,
    /// Show each monitor's number and name on it.
    Identify,
    /// Put a dashboard on a monitor (in the active profile, which is saved).
    Assign { dashboard: String, monitor: String },
    /// Take a dashboard off a monitor; every dashboard when `None`.
    Clear { monitor: String, dashboard: Option<String> },
    /// Use a profile by name; `auto` goes back to choosing by itself.
    UseProfile { name: String },
    /// Save the current layout as a profile for the monitors connected now.
    SaveProfile { name: String },
    /// Give a monitor a name to call it by.
    Name { monitor: String, name: String },
    /// Show a dashboard in the HUD's place on the voice's monitor (opening
    /// the HUD); `None` goes back to the HUD.
    Focus { dashboard: Option<String> },
}

/// What `hikari monitors` prints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorsReport {
    pub monitors: Vec<MonitorInfo>,
    /// The profile in use, and whether it was chosen by hand.
    pub profile: Option<String>,
    pub manual: bool,
    pub profiles: Vec<String>,
    /// (id, name, mode) of every dashboard.
    pub dashboards: Vec<(String, String, String)>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub number: u32,
    pub screen: Screen,
    pub aliases: Vec<String>,
    /// Names of the dashboards on it.
    pub dashboards: Vec<String>,
    /// One of them has the voice.
    pub voice: bool,
}

/// Which monitor to move the HUD to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveTarget {
    /// The next monitor, left to right, wrapping round.
    Next,
    Left,
    Right,
    /// The monitor under the mouse pointer.
    Here,
    /// Monitor `n`, counting from 1 left to right.
    Number(u32),
    /// The laptop's own screen.
    Internal,
    /// A monitor plugged in, not the laptop's own screen.
    External,
}

impl std::str::FromStr for MoveTarget {
    type Err = String;

    /// `next`, `left`, `right`, `here`, `laptop`, `external` or a number.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim().to_lowercase().as_str() {
            "" | "next" | "other" => Self::Next,
            "left" => Self::Left,
            "right" => Self::Right,
            "here" | "pointer" | "cursor" | "mouse" => Self::Here,
            "laptop" | "internal" | "builtin" | "built-in" => Self::Internal,
            "external" => Self::External,
            n => match n.parse::<u32>() {
                Ok(n) if n > 0 => Self::Number(n),
                _ => {
                    return Err(format!(
                        "`{s}` is not a monitor: use next, left, right, here, laptop, external or a number"
                    ));
                }
            },
        })
    }
}

/// Hikari's answer to something said or typed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    /// What Hikari says (empty when it just acted).
    pub say: String,
    /// Extra lines: lists and details.
    pub detail: Vec<String>,
    /// Hikari asked a question and is waiting for yes or no.
    pub question: bool,
    pub ok: bool,
}

/// A command, for `hikari commands`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandInfo {
    pub id: String,
    pub category: String,
    pub summary: String,
    pub examples: Vec<String>,
    pub confirm: bool,
}

/// The daemon's answer to a [`Request`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Done(String),
    Status(Box<Status>),
    Themes { current: String, themes: Vec<ThemeSummary> },
    Failed(String),
    Answer(Answer),
    Commands(Vec<CommandInfo>),
    Monitors(Box<MonitorsReport>),
    Boot(Box<BootReport>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeSummary {
    pub id: String,
    pub name: String,
    pub description: String,
}

/// A snapshot for `hikari status`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub pid: u32,
    pub uptime_secs: u64,
    pub hud_visible: bool,
    pub shell: ShellStatus,
    pub theme: String,
    /// The monitor with the voice, described for people.
    pub screen: Option<String>,
    /// Each dashboard and the monitor it is on.
    pub layout: Vec<String>,
    /// The monitor profile in use.
    pub monitor_profile: Option<String>,
    pub voice: VoiceState,
    /// The speech worker: running, off, or why not.
    pub voice_engine: String,
    /// What's playing and how Hikari keeps from hearing it.
    #[serde(default)]
    pub music: String,
    /// Commands loaded, built in and from `~/.config/hikari/commands`.
    pub commands: usize,
    /// Config and theme problems.
    pub warnings: Vec<String>,
}

/// The UI process, as the daemon sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ShellStatus {
    /// Not started, with the reason (no display, or `--no-shell`).
    Off(String),
    Starting,
    Running {
        pid: u32,
    },
    /// Crashed and will be restarted.
    Restarting {
        attempt: u32,
    },
    /// Crashed too often; the daemon stopped restarting it.
    Failed(String),
}

// ------------------------------------------------------------------ shell

/// Daemon → shell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToShell {
    /// Everything the UI needs to draw. Sent on connect and whenever it changes.
    Setup(Box<ShellSetup>),
    Visible(bool),
    Voice(VoiceState),
    Caption(Option<Caption>),
    /// The recent conversation, oldest first.
    Transcript(Vec<TranscriptLine>),
    /// What is being said right now; `None` when nobody is speaking.
    Live(Option<Live>),
    /// Show each monitor's number and name for a few seconds.
    Identify(Vec<IdentifyCard>),
    /// A short notice in the corner of a monitor.
    Toast(Toast),
    /// What's playing, for the now-playing panel; `None` when nothing is.
    Media(Option<Media>),
    /// What the speakers are playing right now, about 15 times a second
    /// while the HUD is shown and music plays.
    MediaLevels(MediaLevels),
    /// Show this dashboard in place of the HUD on the monitor with the
    /// voice ("show the periodic table"); `None` goes back to the HUD.
    Focus(Option<Box<crate::dashboard::Dashboard>>),
    /// The news, history and your day, for the Today widgets.
    Today(Box<crate::today::Today>),
    /// The boot sequence as it plays; `None` when it has finished.
    Boot(Option<Box<BootScene>>),
    /// Exit cleanly (the daemon is stopping).
    Quit,
}

/// How Hikari keeps music out of what it hears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MusicGuard {
    /// Nothing is playing through the speakers.
    #[default]
    Off,
    /// Playing on the speakers: only requests that start with "Hikari" count.
    WakeWordOnly,
}

/// The song or video playing (or paused) in a media player.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Media {
    /// The player's name: "Spotify", "Firefox".
    pub player: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub playing: bool,
    /// Where it was, and when that was read (ms since the Unix epoch), so the
    /// UI can move the progress bar on by itself.
    pub position_ms: Option<u64>,
    pub read_at_ms: u64,
    pub length_ms: Option<u64>,
    pub guard: MusicGuard,
    /// Turned down while Hikari listens or speaks.
    pub ducked: bool,
}

/// What the speakers are playing and how much of it Hikari hears.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MediaLevels {
    /// Loudness by frequency band, low to high, each 0 to 1.
    pub bands: Vec<f32>,
    /// The speakers' level, 0 to 1.
    pub level: f32,
    /// The microphone's level, 0 to 1.
    pub heard: f32,
}

/// Shell → daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FromShell {
    /// The user closed the HUD from the UI (Esc).
    Dismissed,
    /// Something went wrong that the daemon should log.
    Problem(String),
    /// Esc during the boot sequence.
    SkipBoot,
}

/// The boot sequence on screen. The daemon adds to it as the steps run and
/// sends it whole each time; the shell draws it from the clock, so it moves
/// smoothly between messages. Times are ms since the Unix epoch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BootScene {
    pub name: String,
    pub started_ms: u64,
    /// The monitors it plays on (`Screen::id`); every monitor, normally.
    pub screens: Vec<String>,
    /// The monitor with the voice, where steps without `monitors` show.
    pub voice_screen: String,
    pub items: Vec<BootItem>,
    /// When it finished or was skipped; the windows fade out from here.
    pub ending_ms: Option<u64>,
    /// Esc and "skip" end it.
    pub skippable: bool,
}

/// One thing on screen during the boot sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BootItem {
    pub at_ms: u64,
    /// When it goes; `None` stays until the end.
    pub until_ms: Option<u64>,
    /// The monitors it shows on (`Screen::id`).
    pub screens: Vec<String>,
    pub show: BootShow,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BootShow {
    /// "orb", "rings", "scan", "grid", "glitch", "logo".
    Animation { name: String, seconds: f32 },
    /// `style` is "title", "subtitle", "line" or "caption"; letters a second
    /// when typed out.
    Text { text: String, style: String, typewriter: Option<f32> },
    /// A dashboard widget; `place` is "center", "left", "right", "top",
    /// "bottom" or "full"; `transition` "fade", "slide", "flicker" or "expand".
    Widget { kind: String, place: String, transition: String },
    /// A diagnostics line.
    Check { label: String, state: CheckState, detail: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckState {
    Running,
    Passed,
    Warning,
    Failed,
}

/// What the UI draws with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellSetup {
    pub theme: Theme,
    pub ui: UiConfig,
    /// The dashboards to show and where. Those that show with the HUD open
    /// on `ToShell::Visible(true)`; the rest whenever they are listed.
    pub surfaces: Vec<Surface>,
    /// Every enabled monitor.
    pub screens: Vec<Screen>,
    pub session: SessionFacts,
    pub clock: ClockFacts,
    /// What Hikari calls the user.
    pub user_name: String,
    pub on_battery: bool,
    /// About this computer, for the system widgets.
    pub machine: Machine,
    /// Where you are, for daylight and the globe.
    pub place: Option<Place>,
}

/// About this computer, from detection.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    pub hostname: String,
    /// "Linux Mint 22.3"
    pub os: String,
    pub kernel: String,
    pub desktop: String,
    /// "13th Gen Intel Core i5-1334U"
    pub cpu: String,
    pub cores: u32,
    pub threads: u32,
    pub max_mhz: u32,
    pub memory_bytes: u64,
    pub gpus: Vec<String>,
    /// Model and size of each disk.
    pub disks: Vec<String>,
}

impl Machine {
    pub fn from_profile(p: &crate::profile::SystemProfile) -> Self {
        let hostname =
            std::fs::read_to_string("/proc/sys/kernel/hostname").map(|h| h.trim().to_string()).unwrap_or_default();
        let gib = |b: u64| b as f64 / (1u64 << 30) as f64;
        Machine {
            hostname,
            os: if p.os.pretty_name.is_empty() { p.os.name.clone() } else { p.os.pretty_name.clone() },
            kernel: p.os.kernel.clone(),
            desktop: p.session.desktop.clone().unwrap_or_default(),
            cpu: p.cpu.model.clone(),
            cores: p.cpu.physical_cores,
            threads: p.cpu.logical_cpus,
            max_mhz: p.cpu.max_mhz.unwrap_or(0),
            memory_bytes: p.memory.total_bytes,
            gpus: p.gpus.iter().map(|g| g.name.clone().unwrap_or_else(|| g.driver.clone())).collect(),
            disks: p
                .disks
                .iter()
                .filter(|d| !d.removable)
                .map(|d| match &d.model {
                    Some(m) => format!("{m} · {:.0} GB", gib(d.total_bytes) * 1.073_741_824),
                    None => format!("{} · {:.0} GB", d.mount, gib(d.total_bytes) * 1.073_741_824),
                })
                .collect(),
        }
    }
}

impl Place {
    pub fn from_profile(p: &crate::profile::SystemProfile) -> Option<Self> {
        let l = p.location.as_ref()?;
        let name = [l.city.as_deref(), l.country.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(", ");
        Some(Place { lat: l.latitude, lon: l.longitude, name })
    }
}

/// A place on the Earth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub lat: f64,
    pub lon: f64,
    /// "Bristol, United Kingdom", or empty.
    pub name: String,
}

/// One dashboard on one monitor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    /// Stable while the same dashboard stays on the same monitor.
    pub key: String,
    pub screen: Screen,
    pub dashboard: crate::dashboard::Dashboard,
    /// The dashboard's own theme, when it sets one.
    pub theme: Option<Theme>,
    /// This one shows the voice orb and the conversation.
    pub voice: bool,
}

impl Surface {
    pub fn key_for(screen_id: &str, dashboard_id: &str) -> String {
        format!("{screen_id}/{dashboard_id}")
    }
}

/// What `hikari monitors identify` shows on one monitor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IdentifyCard {
    pub screen: Screen,
    /// Counting from 1, left to right.
    pub number: u32,
    /// The other names it answers to: "left", "laptop", "big".
    pub aliases: Vec<String>,
    /// The dashboards on it now.
    pub dashboards: Vec<String>,
    pub seconds: f32,
}

/// A short notice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Toast {
    pub title: String,
    pub body: String,
    /// Where to show it; `None` for the monitor with the voice.
    pub screen: Option<Screen>,
    pub seconds: f32,
    pub warning: bool,
}

/// A monitor, in the form the UI needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub id: String,
    pub connector: String,
    /// "Gigabyte M27UP", or the connector when unknown.
    pub label: String,
    pub internal: bool,
    #[serde(default)]
    pub primary: bool,
    /// Geometry in the window system's coordinates (physical pixels on X11).
    pub x: i32,
    pub y: i32,
    pub width_px: u32,
    pub height_px: u32,
    pub scale: f64,
    pub refresh_mhz: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionFacts {
    /// `x11`, `wayland`, …
    pub display_server: String,
    pub desktop: Option<String>,
    /// Translucency works (a compositor is running).
    pub compositing: bool,
    /// Desktop text-size multiplier.
    pub text_scale: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClockFacts {
    pub clock_24h: bool,
    /// IANA zone, e.g. `America/Denver`.
    pub timezone: String,
    /// BCP 47 tag, e.g. `en-US`.
    pub language: String,
}

// ------------------------------------------------------------------ framing

/// Write one frame.
pub async fn write_frame<W, T>(w: &mut W, msg: &T) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let body = postcard::to_stdvec(msg).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if body.len() > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large"));
    }
    let mut buf = Vec::with_capacity(4 + body.len());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    w.write_all(&buf).await?;
    w.flush().await
}

/// Read one frame. `Ok(None)` means the peer closed the connection cleanly.
///
/// Not cancellation-safe: read from a dedicated task, not inside `select!`.
pub async fn read_frame<R, T>(r: &mut R) -> io::Result<Option<T>>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("frame of {len} bytes is too large")));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    postcard::from_bytes(&body).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Connect and complete the handshake.
/// The daemon refused the handshake, usually because it is from another build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected(pub String);

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Rejected {}

/// The daemon's reason when `e` came from a refused handshake.
pub fn rejection(e: &io::Error) -> Option<&str> {
    e.get_ref()?.downcast_ref::<Rejected>().map(|r| r.0.as_str())
}

/// Connect and say hello. A refused handshake is an error whose
/// [`rejection`] gives the daemon's reason.
pub async fn connect(socket: &Path, role: Role) -> io::Result<UnixStream> {
    let mut stream = UnixStream::connect(socket).await?;
    write_frame(&mut stream, &Hello::new(role)).await?;
    match read_frame::<_, Welcome>(&mut stream).await? {
        Some(Welcome::Accepted { .. }) => Ok(stream),
        Some(Welcome::Rejected { reason }) => Err(io::Error::new(io::ErrorKind::ConnectionRefused, Rejected(reason))),
        None => Err(io::Error::new(io::ErrorKind::ConnectionAborted, "the daemon closed the connection")),
    }
}

/// Send one request and wait for its reply.
pub async fn request(socket: &Path, req: &Request) -> io::Result<Reply> {
    let mut stream = connect(socket, Role::Cli).await?;
    write_frame(&mut stream, req).await?;
    read_frame(&mut stream)
        .await?
        .ok_or_else(|| io::Error::new(io::ErrorKind::ConnectionAborted, "the daemon closed the connection"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Themes;

    fn big() -> Screen {
        Screen {
            id: "GBT-273E-h93c1f187".into(),
            connector: "DP-1".into(),
            label: "Gigabyte M27UP".into(),
            internal: false,
            primary: true,
            x: 1920,
            y: 0,
            width_px: 3840,
            height_px: 2160,
            scale: 1.0,
            refresh_mhz: 60_000,
        }
    }

    fn setup() -> ShellSetup {
        ShellSetup {
            theme: Themes::built_in().get_or_default("arctic").clone(),
            ui: UiConfig { opacity: Some(0.5), ..Default::default() },
            surfaces: vec![Surface {
                key: Surface::key_for("GBT-273E-h93c1f187", "main-hud"),
                screen: big(),
                dashboard: crate::dashboard::Dashboards::from_sources(&[]).get("main-hud").unwrap().clone(),
                theme: None,
                voice: true,
            }],
            screens: Vec::new(),
            session: SessionFacts {
                display_server: "x11".into(),
                desktop: Some("cinnamon".into()),
                compositing: true,
                text_scale: 1.25,
            },
            clock: ClockFacts { clock_24h: false, timezone: "America/Denver".into(), language: "en-US".into() },
            user_name: "Liam".into(),
            on_battery: false,
            machine: Machine { hostname: "satori".into(), cores: 10, threads: 12, ..Default::default() },
            place: Some(Place { lat: 39.7, lon: -105.0, name: "Denver".into() }),
        }
    }

    #[tokio::test]
    async fn every_shell_message_round_trips() {
        let msgs = vec![
            ToShell::Setup(Box::new(setup())),
            ToShell::Visible(true),
            ToShell::Voice(VoiceState { phase: VoicePhase::Speaking, speaker: Speaker::Claude, level: 0.4 }),
            ToShell::Caption(Some(Caption { text: "hi".into(), kind: CaptionKind::Said, speaker: Speaker::Hikari })),
            ToShell::Caption(None),
            ToShell::Identify(vec![IdentifyCard {
                screen: big(),
                number: 2,
                aliases: vec!["right".into(), "external".into()],
                dashboards: vec!["Main HUD".into()],
                seconds: 5.0,
            }]),
            ToShell::Toast(Toast {
                title: "New monitor".into(),
                body: "Gigabyte M27UP".into(),
                screen: None,
                seconds: 8.0,
                warning: false,
            }),
            ToShell::Quit,
        ];
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        for m in &msgs {
            write_frame(&mut a, m).await.unwrap();
        }
        drop(a);
        for m in &msgs {
            assert_eq!(&read_frame::<_, ToShell>(&mut b).await.unwrap().unwrap(), m);
        }
        assert!(read_frame::<_, ToShell>(&mut b).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn oversized_frames_are_refused() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&(u32::MAX).to_le_bytes()).await.unwrap();
        let err = read_frame::<_, Request>(&mut b).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn phases_parse() {
        assert_eq!("Listening".parse::<VoicePhase>(), Ok(VoicePhase::Listening));
        assert!("singing".parse::<VoicePhase>().is_err());
    }
}
