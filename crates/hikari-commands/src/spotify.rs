//! Spotify through its Web API: find a song, artist, album or playlist and
//! play it on one of your devices.
//!
//! Playing by request needs Spotify Premium and a one-time sign-in
//! (`hikari spotify login`), which uses the PKCE flow: no client secret is
//! stored, only the Client ID of an app you create at developer.spotify.com
//! and the tokens Spotify hands back, kept in `~/.local/state/hikari/spotify.json`.
//! Pausing, skipping and "what's playing" work without signing in, through
//! MPRIS (see `media.rs`).

use hikari_core::config::SpotifyConfig;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const API: &str = "https://api.spotify.com";
pub const ACCOUNTS: &str = "https://accounts.spotify.com";
/// The local port Spotify sends the browser back to after signing in.
pub const REDIRECT_PORT: u16 = 8898;
pub const SCOPES: &str = "user-read-playback-state user-modify-playback-state user-read-currently-playing \
                          playlist-read-private playlist-read-collaborative user-library-read user-library-modify";

/// Where Spotify sends the browser after sign-in. Spotify only allows plain
/// http for a loopback address, written as an IP.
pub fn redirect_uri() -> String {
    format!("http://127.0.0.1:{REDIRECT_PORT}/callback")
}

fn now_s() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

// ---------------------------------------------------------------------------
// Tokens

/// What signing in gives: kept between runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub client_id: String,
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds.
    pub expires_at: i64,
}

impl Tokens {
    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }

    /// Write the file readable by you alone.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.new");
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(serde_json::to_string_pretty(self).map_err(std::io::Error::other)?.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    }

    fn from_reply(v: &Value, client_id: &str, old_refresh: Option<&str>) -> Result<Self, String> {
        let access = v["access_token"].as_str().ok_or("Spotify sent no access token")?;
        // A refresh may or may not come with a new refresh token.
        let refresh = v["refresh_token"].as_str().or(old_refresh).ok_or("Spotify sent no refresh token")?.to_string();
        Ok(Self {
            client_id: client_id.to_string(),
            access_token: access.to_string(),
            refresh_token: refresh,
            expires_at: now_s() + v["expires_in"].as_i64().unwrap_or(3600),
        })
    }
}

// ---------------------------------------------------------------------------
// Signing in (PKCE)

/// A random verifier and its S256 challenge.
pub fn pkce() -> (String, String) {
    let verifier = random_text(64);
    let digest = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
    (verifier, base64url(digest.as_ref()))
}

/// `n` random URL-safe characters.
pub fn random_text(n: usize) -> String {
    use ring::rand::SecureRandom;
    let mut bytes = vec![0u8; n];
    ring::rand::SystemRandom::new().fill(&mut bytes).expect("the system's random source works");
    const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    // Six bits per byte picks evenly from the first 64 characters.
    bytes.iter().map(|b| SET[(b & 63) as usize] as char).collect()
}

/// Base64 with the URL alphabet and no padding.
pub fn base64url(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..=chunk.len() {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// Percent-encode a query value.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The page to send the browser to.
pub fn authorize_url(client_id: &str, challenge: &str, state: &str) -> String {
    format!(
        "{ACCOUNTS}/authorize?response_type=code&client_id={}&scope={}&redirect_uri={}\
         &code_challenge_method=S256&code_challenge={}&state={}",
        encode(client_id),
        encode(SCOPES),
        encode(&redirect_uri()),
        encode(challenge),
        encode(state)
    )
}

/// What came back to the redirect address.
#[derive(Debug, PartialEq)]
pub enum Callback {
    Code {
        code: String,
        state: String,
    },
    Refused(String),
    /// Something else (a favicon request, say).
    Other,
}

/// Read the first line of the browser's request, e.g.
/// `GET /callback?code=…&state=… HTTP/1.1`.
pub fn parse_callback(request_line: &str) -> Callback {
    let Some(target) = request_line.split_whitespace().nth(1) else { return Callback::Other };
    let Some(query) = target.strip_prefix("/callback?") else { return Callback::Other };
    let get = |key: &str| {
        query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| decode(v)))
    };
    if let Some(e) = get("error") {
        return Callback::Refused(e);
    }
    match (get("code"), get("state")) {
        (Some(code), Some(state)) => Callback::Code { code, state },
        _ => Callback::Other,
    }
}

/// Trade the sign-in code for tokens.
pub async fn exchange(
    http: &reqwest::Client,
    accounts: &str,
    client_id: &str,
    code: &str,
    verifier: &str,
) -> Result<Tokens, String> {
    let body = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
        encode(code),
        encode(&redirect_uri()),
        encode(client_id),
        encode(verifier)
    );
    let v = token_request(http, accounts, body).await?;
    Tokens::from_reply(&v, client_id, None)
}

async fn token_request(http: &reqwest::Client, accounts: &str, body: String) -> Result<Value, String> {
    let r = http
        .post(format!("{accounts}/api/token"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("couldn't reach Spotify: {}", plain_error(&e)))?;
    let status = r.status();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let why = v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("no reason given");
        return Err(format!("Spotify refused the sign-in ({status}: {why})"));
    }
    Ok(v)
}

fn plain_error(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "it took too long to answer".into()
    } else if e.is_connect() {
        "no connection".into()
    } else {
        e.to_string()
    }
}

// ---------------------------------------------------------------------------
// Choosing what to play

/// What kind of thing was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    /// "play X": a song or an artist, whichever fits.
    Any,
    Track,
    Artist,
    Album,
    Playlist,
}

impl Want {
    fn search_types(self) -> &'static str {
        match self {
            Want::Any => "track,artist",
            Want::Track => "track",
            Want::Artist => "artist",
            Want::Album => "album",
            Want::Playlist => "playlist",
        }
    }
}

/// What kind of thing a phrase asks for, from the words around what to
/// play: "play the album X" is an album, "play songs by X" an artist.
pub fn want_from(phrase: &str, said: &str) -> Want {
    let rest = phrase.replacen(said, " ", 1);
    let words: Vec<&str> = rest.split_whitespace().collect();
    let has = |w: &[&str]| words.iter().any(|x| w.contains(x));
    if has(&["album"]) {
        Want::Album
    } else if has(&["playlist"]) {
        Want::Playlist
    } else if has(&["artist"]) || has(&["by"]) && has(&["songs", "music", "tracks", "stuff", "something", "anything"]) {
        Want::Artist
    } else if has(&["song", "track", "single"]) {
        Want::Track
    } else {
        Want::Any
    }
}

/// A request split into what to look for: "back in black by ac dc" is the
/// title "back in black" and the artist "ac dc".
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub text: String,
    pub by: Option<String>,
    /// A Spotify link or URI given directly.
    pub uri: Option<String>,
}

const TRAILING: &[&str] = &["on spotify", "from spotify", "using spotify", "with spotify", "please", "for me"];

pub fn parse_query(said: &str) -> Query {
    let mut text = said.trim().to_lowercase();
    loop {
        let before = text.len();
        for t in TRAILING {
            if let Some(rest) = text.strip_suffix(t) {
                text = rest.trim_end().to_string();
            }
        }
        if text.len() == before {
            break;
        }
    }
    if let Some(uri) = spotify_uri(said.trim()) {
        return Query { text, by: None, uri: Some(uri) };
    }
    // Words that ask for some, not one: "some", "songs by", "music by".
    for lead in ["some songs by ", "songs by ", "some music by ", "music by ", "something by ", "anything by ", "some "]
    {
        if let Some(rest) = text.strip_prefix(lead) {
            text = rest.to_string();
            break;
        }
    }
    // "title by artist": the last " by " splits them, unless nothing comes before it.
    if let Some(i) = text.rfind(" by ")
        && i > 0
    {
        let (title, artist) = (text[..i].trim().to_string(), text[i + 4..].trim().to_string());
        if !title.is_empty() && !artist.is_empty() {
            return Query { text: title, by: Some(artist), uri: None };
        }
    }
    Query { text: text.trim().to_string(), by: None, uri: None }
}

/// `spotify:track:…` or an open.spotify.com link, as a URI.
pub fn spotify_uri(s: &str) -> Option<String> {
    if s.starts_with("spotify:") && s.split(':').count() == 3 {
        return Some(s.to_string());
    }
    let rest = s.strip_prefix("https://open.spotify.com/")?;
    let rest = rest.split('?').next()?;
    let mut parts = rest.split('/').filter(|p| !p.starts_with("intl-"));
    let (kind, id) = (parts.next()?, parts.next()?);
    matches!(kind, "track" | "album" | "artist" | "playlist").then(|| format!("spotify:{kind}:{id}"))
}

/// Something that can be played.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub kind: Want,
    pub uri: String,
    pub name: String,
    /// The artist, or a playlist's owner.
    pub by: Option<String>,
}

impl Item {
    fn from_json(kind: Want, v: &Value) -> Option<Self> {
        let uri = v["uri"].as_str()?.to_string();
        let name = v["name"].as_str()?.to_string();
        let by = match kind {
            Want::Track | Want::Album => v["artists"].as_array().and_then(|a| {
                let names: Vec<&str> = a.iter().filter_map(|x| x["name"].as_str()).collect();
                (!names.is_empty()).then(|| names.join(" and "))
            }),
            Want::Playlist => v["owner"]["display_name"].as_str().map(str::to_string),
            _ => None,
        };
        Some(Self { kind, uri, name, by })
    }

    /// How to say it: "Back in Black by AC/DC", "the album Thriller by Michael Jackson".
    pub fn describe(&self) -> String {
        let by = self.by.as_deref().map(|b| format!(" by {b}")).unwrap_or_default();
        match self.kind {
            Want::Album => format!("the album {}{by}", self.name),
            Want::Playlist => format!("the playlist {}", self.name),
            Want::Artist => self.name.clone(),
            _ => format!("{}{by}", self.name),
        }
    }
}

/// Lowercase letters and digits only, words single-spaced: for comparing names.
pub fn simple(s: &str) -> String {
    let s: String =
        s.to_lowercase().replace('&', " and ").chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Names that read the same once punctuation and spacing go ("AC/DC", "ac dc", "acdc").
fn same_name(a: &str, b: &str) -> bool {
    let squash = |s: &str| simple(s).replace(' ', "");
    let (a, b) = (squash(a), squash(b));
    !a.is_empty() && a == b
}

/// Items of `kind` in a search reply (some entries can be null).
fn items(results: &Value, kind: Want) -> Vec<Item> {
    let key = match kind {
        Want::Track => "tracks",
        Want::Artist => "artists",
        Want::Album => "albums",
        Want::Playlist => "playlists",
        Want::Any => return Vec::new(),
    };
    results[key]["items"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| Item::from_json(kind, v)).collect())
        .unwrap_or_default()
}

/// The best thing to play for `q` from a search reply.
pub fn choose(q: &Query, want: Want, results: &Value) -> Option<Item> {
    let by_matches = |item: &Item| match (&q.by, &item.by) {
        (Some(want), Some(by)) => simple(by).contains(&simple(want)) || same_name(want, by),
        _ => true,
    };
    let pick = |kind: Want| {
        let all = items(results, kind);
        // An exact name (and artist, when given) first, then Spotify's own order.
        all.iter()
            .find(|i| same_name(&i.name, &q.text) && by_matches(i))
            .or_else(|| all.iter().find(|i| by_matches(i)))
            .or(all.first())
            .cloned()
    };
    match want {
        Want::Any => {
            let artist = items(results, Want::Artist).into_iter().find(|a| same_name(&a.name, &q.text));
            // "play Daft Punk" is the artist; "play one more time" is the song.
            match (artist, q.by.is_none()) {
                (Some(a), true) => Some(a),
                _ => pick(Want::Track).or_else(|| items(results, Want::Artist).into_iter().next()),
            }
        }
        kind => pick(kind),
    }
}

/// A place Spotify can play.
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub active: bool,
    pub restricted: bool,
}

impl Device {
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            id: v["id"].as_str()?.to_string(),
            name: v["name"].as_str().unwrap_or("a device").to_string(),
            kind: v["type"].as_str().unwrap_or("").to_string(),
            active: v["is_active"].as_bool().unwrap_or(false),
            restricted: v["is_restricted"].as_bool().unwrap_or(false),
        })
    }
}

/// Where to play: the device named in the settings, else the one already
/// playing, else this computer, else another computer, else anything.
pub fn pick_device<'a>(devices: &'a [Device], wanted: &str, hostname: &str) -> Option<&'a Device> {
    let usable: Vec<&Device> = devices.iter().filter(|d| !d.restricted).collect();
    let wanted = simple(wanted);
    if !wanted.is_empty() && wanted != "auto" {
        return usable.iter().find(|d| simple(&d.name).contains(&wanted)).copied();
    }
    let host = simple(hostname);
    usable
        .iter()
        .find(|d| d.active)
        .or_else(|| usable.iter().find(|d| !host.is_empty() && simple(&d.name) == host))
        .or_else(|| usable.iter().find(|d| d.kind.eq_ignore_ascii_case("computer")))
        .or(usable.first())
        .copied()
}

// ---------------------------------------------------------------------------
// The client

/// Why a Spotify request failed, in words to say.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    NotConnected,
    Premium,
    NoDevice,
    NotFound(String),
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotConnected => write!(
                f,
                "Spotify isn't connected yet. Run `hikari spotify login` once in a terminal, and then I can play anything"
            ),
            Error::Premium => write!(f, "Spotify only lets apps start music on Premium accounts"),
            Error::NoDevice => {
                write!(f, "there's nowhere to play it: open Spotify on this computer or your phone, then ask again")
            }
            Error::NotFound(what) => write!(f, "I couldn't find {what} on Spotify"),
            Error::Other(e) => write!(f, "{e}"),
        }
    }
}

pub struct Spotify {
    http: Option<reqwest::Client>,
    api: String,
    accounts: String,
    file: PathBuf,
    config: std::sync::RwLock<SpotifyConfig>,
    /// The tokens, and the file's modification time when they were read.
    tokens: tokio::sync::Mutex<Option<(Tokens, Option<SystemTime>)>>,
    /// How long to wait for a device to appear after opening the app.
    pub device_wait: Duration,
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl Spotify {
    pub fn new(file: PathBuf, config: SpotifyConfig) -> Self {
        Self::with_servers(file, config, API, ACCOUNTS)
    }

    /// Talk to other servers (for tests).
    pub fn with_servers(file: PathBuf, config: SpotifyConfig, api: &str, accounts: &str) -> Self {
        Self {
            http: hikari_detect::http::client(Duration::from_secs(10)).ok(),
            api: api.trim_end_matches('/').to_string(),
            accounts: accounts.trim_end_matches('/').to_string(),
            file,
            config: std::sync::RwLock::new(config),
            tokens: tokio::sync::Mutex::new(None),
            device_wait: Duration::from_secs(20),
        }
    }

    pub fn set_config(&self, config: SpotifyConfig) {
        *self.config.write().unwrap_or_else(std::sync::PoisonError::into_inner) = config;
    }

    pub fn config(&self) -> SpotifyConfig {
        self.config.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn token_file(&self) -> &Path {
        &self.file
    }

    pub fn is_connected(&self) -> bool {
        self.file.exists()
    }

    fn http(&self) -> Result<&reqwest::Client, Error> {
        self.http.as_ref().ok_or_else(|| Error::Other("the web client couldn't start".into()))
    }

    /// A current access token, refreshing it when it is about to run out.
    async fn token(&self, force_refresh: bool) -> Result<String, Error> {
        let mut guard = self.tokens.lock().await;
        let on_disk = modified(&self.file);
        if on_disk.is_none() {
            *guard = None;
            return Err(Error::NotConnected);
        }
        // Read the file again if `hikari spotify login` rewrote it.
        if guard.as_ref().is_none_or(|(_, at)| *at != on_disk) {
            *guard = Tokens::load(&self.file).map(|t| (t, on_disk));
        }
        let Some((t, _)) = guard.as_mut() else { return Err(Error::NotConnected) };
        if force_refresh || t.expires_at - 60 <= now_s() {
            let body = format!(
                "grant_type=refresh_token&refresh_token={}&client_id={}",
                encode(&t.refresh_token),
                encode(&t.client_id)
            );
            let v = token_request(self.http()?, &self.accounts, body).await.map_err(|e| {
                if e.contains("invalid_grant") || e.contains("revoked") { Error::NotConnected } else { Error::Other(e) }
            })?;
            let new = Tokens::from_reply(&v, &t.client_id, Some(&t.refresh_token)).map_err(Error::Other)?;
            if let Err(e) = new.save(&self.file) {
                tracing::warn!("couldn't save the Spotify sign-in: {e}");
            }
            *t = new;
            guard.as_mut().expect("present").1 = modified(&self.file);
        }
        Ok(guard.as_ref().expect("present").0.access_token.clone())
    }

    /// One Web API call; `None` for an empty reply.
    pub async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Option<Value>, Error> {
        let mut refreshed = false;
        loop {
            let token = self.token(refreshed).await?;
            let url = format!("{}{path}", self.api);
            let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| Error::Other(e.to_string()))?;
            let mut req = self.http()?.request(method, &url).bearer_auth(&token);
            req = match &body {
                Some(b) => req.json(b),
                // Spotify wants a length on bodiless PUTs and POSTs.
                None => req.header("Content-Length", "0"),
            };
            let r =
                req.send().await.map_err(|e| Error::Other(format!("couldn't reach Spotify: {}", plain_error(&e))))?;
            let status = r.status().as_u16();
            let text = r.text().await.unwrap_or_default();
            let v: Option<Value> = serde_json::from_str(&text).ok();
            match status {
                200..=299 => return Ok(v),
                401 if !refreshed => refreshed = true,
                401 => return Err(Error::NotConnected),
                _ => {
                    let reason = v.as_ref().and_then(|v| v["error"]["reason"].as_str()).unwrap_or("");
                    let message = v.as_ref().and_then(|v| v["error"]["message"].as_str()).unwrap_or("").to_string();
                    return Err(match (status, reason) {
                        (_, "PREMIUM_REQUIRED") => Error::Premium,
                        (404, "NO_ACTIVE_DEVICE") => Error::NoDevice,
                        (403, _) if message.to_lowercase().contains("premium") => Error::Premium,
                        (429, _) => Error::Other("Spotify asked me to slow down; try again in a moment".into()),
                        _ if message.is_empty() => Error::Other(format!("Spotify answered {status}")),
                        _ => Error::Other(format!("Spotify said: {message}")),
                    });
                }
            }
        }
    }

    /// Find what was asked for.
    pub async fn find(&self, said: &str, want: Want) -> Result<Item, Error> {
        let q = parse_query(said);
        if let Some(uri) = &q.uri {
            let kind = match uri.split(':').nth(1) {
                Some("album") => Want::Album,
                Some("artist") => Want::Artist,
                Some("playlist") => Want::Playlist,
                _ => Want::Track,
            };
            return Ok(Item { kind, uri: uri.clone(), name: "that".into(), by: None });
        }
        if q.text.is_empty() {
            return Err(Error::Other("what should I play?".into()));
        }
        // Your own playlists first: "play my running playlist".
        if want == Want::Playlist
            && let Some(item) = self.own_playlist(&q.text).await?
        {
            return Ok(item);
        }
        let search = match (&q.by, want) {
            (Some(by), Want::Track | Want::Any) => format!("track:{} artist:{by}", q.text),
            (Some(by), Want::Album) => format!("album:{} artist:{by}", q.text),
            (Some(by), _) => format!("{} {by}", q.text),
            (None, _) => q.text.clone(),
        };
        let want = if q.by.is_some() && want == Want::Any { Want::Track } else { want };
        let path = format!("/v1/search?q={}&type={}&limit=5", encode(&search), want.search_types());
        let results = self.call("GET", &path, None).await?.unwrap_or(Value::Null);
        let found = choose(&q, want, &results);
        // What was heard has its numbers as digits ("1 more time"); if that
        // found nothing by that exact name, try them as words.
        let spelled = spell_numbers(&q.text);
        if spelled != q.text && !found.as_ref().is_some_and(|i| same_name(&i.name, &q.text)) {
            let q2 = Query { text: spelled.clone(), ..q.clone() };
            let path = format!(
                "/v1/search?q={}&type={}&limit=5",
                encode(&search.replace(&q.text, &spelled)),
                want.search_types()
            );
            let results = self.call("GET", &path, None).await?.unwrap_or(Value::Null);
            if let Some(item) = choose(&q2, want, &results)
                && (found.is_none() || same_name(&item.name, &spelled))
            {
                return Ok(item);
            }
        }
        found.ok_or_else(|| Error::NotFound(describe_request(&q)))
    }

    async fn own_playlist(&self, name: &str) -> Result<Option<Item>, Error> {
        let reply = self.call("GET", "/v1/me/playlists?limit=50", None).await?.unwrap_or(Value::Null);
        let lists = items(&json!({ "playlists": reply }), Want::Playlist);
        let wanted = simple(name.trim_end_matches(" playlist"));
        Ok(lists
            .iter()
            .find(|p| simple(&p.name) == wanted)
            .or_else(|| lists.iter().find(|p| simple(&p.name).contains(&wanted) && wanted.len() >= 3))
            .cloned())
    }

    pub async fn devices(&self) -> Result<Vec<Device>, Error> {
        let v = self.call("GET", "/v1/me/player/devices", None).await?.unwrap_or(Value::Null);
        Ok(v["devices"].as_array().map(|a| a.iter().filter_map(Device::from_json).collect()).unwrap_or_default())
    }

    /// A device to play on, opening the Spotify app if there is none.
    pub async fn device(&self) -> Result<Device, Error> {
        let config = self.config();
        let host = hostname();
        let devices = self.devices().await?;
        if let Some(d) = pick_device(&devices, &config.device, &host) {
            return Ok(d.clone());
        }
        if !config.device.is_empty() && config.device != "auto" && !devices.is_empty() {
            return Err(Error::Other(format!("I can't see the Spotify device \"{}\" right now", config.device)));
        }
        if !config.open_app || !open_app() {
            return Err(Error::NoDevice);
        }
        if config.hide_app {
            keep_hidden(self.device_wait + HIDE_AFTER_PLAY);
        }
        let until = tokio::time::Instant::now() + self.device_wait;
        while tokio::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(1000)).await;
            let devices = self.devices().await?;
            if let Some(d) = pick_device(&devices, &config.device, &host) {
                return Ok(d.clone());
            }
        }
        Err(Error::Other("Spotify opened, but it isn't ready to play yet; ask again in a moment".into()))
    }

    /// Play `item` and return what to say.
    pub async fn play(&self, item: &Item) -> Result<String, Error> {
        let body = match item.kind {
            Want::Track | Want::Any => json!({ "uris": [item.uri] }),
            _ => json!({ "context_uri": item.uri }),
        };
        let device = self.start(body).await?;
        Ok(format!("Playing {}{}.", item.describe(), where_(&device)))
    }

    /// Play your Liked Songs, shuffled.
    pub async fn play_liked(&self) -> Result<String, Error> {
        let v = self.call("GET", "/v1/me/tracks?limit=50", None).await?.unwrap_or(Value::Null);
        let mut uris: Vec<String> = v["items"]
            .as_array()
            .map(|a| a.iter().filter_map(|i| i["track"]["uri"].as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        if uris.is_empty() {
            return Err(Error::Other("you don't have any liked songs yet".into()));
        }
        let mut rng = crate::util::Rng::new();
        for i in (1..uris.len()).rev() {
            uris.swap(i, rng.range(0, i as i64) as usize);
        }
        let device = self.start(json!({ "uris": uris })).await?;
        Ok(format!("Playing your liked songs{}.", where_(&device)))
    }

    async fn start(&self, body: Value) -> Result<Device, Error> {
        let device = self.device().await?;
        if !device.active {
            // Move playback there first; playing on an idle device can fail otherwise.
            self.call("PUT", "/v1/me/player", Some(json!({ "device_ids": [device.id], "play": false }))).await?;
        }
        let path = format!("/v1/me/player/play?device_id={}", encode(&device.id));
        let played = self.call("PUT", &path, Some(body)).await;
        // If the app was started to play this, keep it hidden a moment
        // longer (it can show itself again as it loads), then stop.
        hide_until_at_most(std::time::Instant::now() + HIDE_AFTER_PLAY);
        played?;
        Ok(device)
    }

    /// Add to the queue.
    pub async fn queue(&self, item: &Item) -> Result<String, Error> {
        if item.kind != Want::Track {
            return Err(Error::Other("only songs can go in the queue".into()));
        }
        self.call("POST", &format!("/v1/me/player/queue?uri={}", encode(&item.uri)), None).await?;
        Ok(format!("Added {} to the queue.", item.describe()))
    }

    /// The song playing now.
    pub async fn current(&self) -> Result<Option<Item>, Error> {
        let v = self.call("GET", "/v1/me/player/currently-playing", None).await?;
        Ok(v.and_then(|v| Item::from_json(Want::Track, &v["item"])))
    }

    /// Save the current song to Liked Songs.
    pub async fn like_current(&self) -> Result<String, Error> {
        let item = self.current().await?.ok_or_else(|| Error::Other("nothing is playing on Spotify".into()))?;
        let id = item.uri.rsplit(':').next().unwrap_or_default().to_string();
        self.call("PUT", &format!("/v1/me/tracks?ids={}", encode(&id)), None).await?;
        Ok(format!("Added {} to your liked songs.", item.describe()))
    }

    pub async fn shuffle(&self, on: bool) -> Result<String, Error> {
        self.call("PUT", &format!("/v1/me/player/shuffle?state={on}"), None).await?;
        Ok(if on { "Shuffle on." } else { "Shuffle off." }.into())
    }

    /// Who is signed in: (display name, whether the account has Premium).
    pub async fn me(&self) -> Result<(String, bool), Error> {
        let v = self.call("GET", "/v1/me", None).await?.unwrap_or(Value::Null);
        let name = v["display_name"].as_str().or(v["id"].as_str()).unwrap_or("you").to_string();
        Ok((name, v["product"].as_str() == Some("premium")))
    }
}

/// "1 more time" → "one more time", for whole numbers below a thousand.
pub fn spell_numbers(text: &str) -> String {
    const ONES: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    fn words(n: usize) -> String {
        match n {
            0..=19 => ONES[n].to_string(),
            20..=99 if n.is_multiple_of(10) => TENS[n / 10].to_string(),
            20..=99 => format!("{} {}", TENS[n / 10], ONES[n % 10]),
            _ if n.is_multiple_of(100) => format!("{} hundred", ONES[n / 100]),
            _ => format!("{} hundred {}", ONES[n / 100], words(n % 100)),
        }
    }
    text.split_whitespace()
        .map(|w| match w.parse::<usize>() {
            Ok(n) if n < 1000 && (!w.starts_with('0') || w == "0") => words(n),
            _ => w.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn describe_request(q: &Query) -> String {
    match &q.by {
        Some(by) => format!("\"{}\" by {by}", q.text),
        None => format!("\"{}\"", q.text),
    }
}

/// " on Kitchen speaker", or nothing for this computer.
fn where_(d: &Device) -> String {
    if simple(&d.name) == simple(&hostname()) || d.kind.eq_ignore_ascii_case("computer") && d.active {
        String::new()
    } else {
        format!(" on {}", d.name)
    }
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname").map(|s| s.trim().to_string()).unwrap_or_default()
}

/// How long, after the music starts, a Spotify window that Hikari opened is
/// still minimised as it appears.
const HIDE_AFTER_PLAY: Duration = Duration::from_secs(5);

/// Until when Spotify's windows are minimised as soon as they appear; `None`
/// while nothing is being hidden.
static HIDE_UNTIL: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Whether a window is the Spotify app's. It sets its class late, so a
/// classless window titled "Spotify…" counts too (a browser tab has a class).
pub fn is_spotify_window(w: &crate::apps::windows::Win) -> bool {
    let class = w.class.to_lowercase();
    class == "spotify"
        || (class.is_empty() && w.title.starts_with("Spotify"))
        || w.pid.and_then(crate::apps::windows::exe_name).is_some_and(|e| e == "spotify")
}

/// Minimise Spotify's windows as they appear, for `for_`: Hikari starts the
/// app only to have something to play on, not to show it.
fn keep_hidden(for_: Duration) {
    let until = std::time::Instant::now() + for_;
    let mut slot = HIDE_UNTIL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let running = slot.is_some();
    *slot = Some(until);
    drop(slot);
    if running {
        return;
    }
    std::thread::spawn(|| {
        loop {
            {
                let mut slot = HIDE_UNTIL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if slot.is_none_or(|t| std::time::Instant::now() >= t) {
                    *slot = None;
                    return;
                }
            }
            match crate::apps::windows::minimize(is_spotify_window) {
                Ok(0) => {}
                Ok(n) => tracing::debug!("minimised {n} Spotify window(s)"),
                Err(e) => {
                    // Not X11: nothing to be done about the window.
                    tracing::debug!("can't keep Spotify hidden: {e}");
                    *HIDE_UNTIL.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    });
}

/// Stop hiding by `at` at the latest, if hiding at all.
fn hide_until_at_most(at: std::time::Instant) {
    let mut slot = HIDE_UNTIL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(t) = slot.as_mut() {
        *t = (*t).min(at);
    }
}

/// Start the Spotify desktop app, however it was installed. True if it started.
fn open_app() -> bool {
    if crate::util::which("spotify").is_some() {
        return crate::util::spawn_detached("spotify", &[], None).is_ok();
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let flatpak = [
        "/var/lib/flatpak/app/com.spotify.Client".to_string(),
        format!("{home}/.local/share/flatpak/app/com.spotify.Client"),
    ];
    if flatpak.iter().any(|p| Path::new(p).exists()) && crate::util::which("flatpak").is_some() {
        return crate::util::spawn_detached("flatpak", &["run".into(), "com.spotify.Client".into()], None).is_ok();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotify_windows() {
        use crate::apps::windows::Win;
        let win = |class: &str, title: &str| Win { id: 1, class: class.into(), title: title.into(), pid: None };
        assert!(is_spotify_window(&win("Spotify", "Spotify Premium")));
        assert!(is_spotify_window(&win("spotify", "Queen - Bohemian Rhapsody")));
        // It names its window before it sets its class.
        assert!(is_spotify_window(&win("", "Spotify Free")));
        assert!(!is_spotify_window(&win("firefox", "Spotify - Web Player")));
        assert!(!is_spotify_window(&win("", "Untitled")));
    }

    #[test]
    fn kinds_from_phrases() {
        assert_eq!(want_from("play the album thriller", "thriller"), Want::Album);
        assert_eq!(want_from("play the abbey road album", "abbey road"), Want::Album);
        assert_eq!(want_from("play my workout playlist", "workout"), Want::Playlist);
        assert_eq!(want_from("play some music by queen", "queen"), Want::Artist);
        assert_eq!(want_from("play the song yellow by coldplay", "yellow by coldplay"), Want::Track);
        assert_eq!(want_from("play back in black by ac dc", "back in black by ac dc"), Want::Any);
        // Words inside the name don't count.
        assert_eq!(want_from("play the album song", "song"), Want::Album);
    }

    #[test]
    fn numbers_as_words() {
        assert_eq!(spell_numbers("1 more time"), "one more time");
        assert_eq!(spell_numbers("21 guns"), "twenty one guns");
        assert_eq!(spell_numbers("99 problems"), "ninety nine problems");
        assert_eq!(spell_numbers("blink 182"), "blink one hundred eighty two");
        assert_eq!(spell_numbers("1999"), "1999");
    }

    #[test]
    fn base64url_without_padding() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn pkce_challenge_is_the_sha256_of_the_verifier() {
        // The example from RFC 7636, appendix B.
        let d = ring::digest::digest(&ring::digest::SHA256, b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(base64url(d.as_ref()), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let (v, c) = pkce();
        assert_eq!(v.len(), 64);
        assert_eq!(c.len(), 43);
    }

    #[test]
    fn callback() {
        assert_eq!(
            parse_callback("GET /callback?code=AQ%2Bx_y&state=abc HTTP/1.1"),
            Callback::Code { code: "AQ+x_y".into(), state: "abc".into() }
        );
        assert_eq!(
            parse_callback("GET /callback?error=access_denied&state=abc HTTP/1.1"),
            Callback::Refused("access_denied".into())
        );
        assert_eq!(parse_callback("GET /favicon.ico HTTP/1.1"), Callback::Other);
        let url = authorize_url("id", "ch", "st");
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8898%2Fcallback"), "{url}");
        assert!(url.contains("scope=user-read-playback-state%20user-modify"), "{url}");
    }

    #[test]
    fn queries() {
        let q = parse_query("Back in Black by AC/DC on Spotify");
        assert_eq!((q.text.as_str(), q.by.as_deref()), ("back in black", Some("ac/dc")));
        assert_eq!(parse_query("some daft punk").text, "daft punk");
        assert_eq!(parse_query("songs by the beatles").text, "the beatles");
        // "Stand by Me" has nothing before "by" after trimming? It does: "stand".
        let q = parse_query("stand by me by ben e king");
        assert_eq!((q.text.as_str(), q.by.as_deref()), ("stand by me", Some("ben e king")));
        assert_eq!(
            parse_query("https://open.spotify.com/intl-de/track/4cOdK2wGLETKBW3PvgPWqT?si=x").uri.as_deref(),
            Some("spotify:track:4cOdK2wGLETKBW3PvgPWqT")
        );
        assert_eq!(parse_query("spotify:album:abc").uri.as_deref(), Some("spotify:album:abc"));
    }

    fn results() -> Value {
        json!({
            "tracks": { "items": [
                { "uri": "spotify:track:1", "name": "Around the World", "artists": [{ "name": "Daft Punk" }] },
                { "uri": "spotify:track:2", "name": "One More Time", "artists": [{ "name": "Daft Punk" }] },
                null
            ]},
            "artists": { "items": [
                { "uri": "spotify:artist:dp", "name": "Daft Punk" },
                { "uri": "spotify:artist:acdc", "name": "AC/DC" }
            ]}
        })
    }

    #[test]
    fn choosing() {
        let r = results();
        let artist = choose(&parse_query("daft punk"), Want::Any, &r).unwrap();
        assert_eq!(artist.uri, "spotify:artist:dp");
        let song = choose(&parse_query("one more time"), Want::Any, &r).unwrap();
        assert_eq!(song.uri, "spotify:track:2");
        assert_eq!(song.describe(), "One More Time by Daft Punk");
        // Punctuation and spacing don't matter in names.
        assert_eq!(choose(&parse_query("ac dc"), Want::Any, &r).unwrap().uri, "spotify:artist:acdc");
        // Nothing found.
        assert_eq!(choose(&parse_query("x"), Want::Album, &r), None);
    }

    #[test]
    fn devices() {
        let d = |name: &str, kind: &str, active: bool| Device {
            id: name.into(),
            name: name.into(),
            kind: kind.into(),
            active,
            restricted: false,
        };
        let list =
            vec![d("Phone", "Smartphone", false), d("framework", "Computer", false), d("Kitchen", "Speaker", false)];
        assert_eq!(pick_device(&list, "auto", "framework").unwrap().name, "framework");
        assert_eq!(pick_device(&list, "kitchen", "framework").unwrap().name, "Kitchen");
        assert_eq!(pick_device(&list, "garage", "framework"), None);
        let mut playing = list.clone();
        playing[2].active = true;
        assert_eq!(pick_device(&playing, "auto", "framework").unwrap().name, "Kitchen");
        assert_eq!(pick_device(&[], "auto", "framework"), None);
    }
}
