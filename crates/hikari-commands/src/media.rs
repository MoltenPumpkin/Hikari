//! Media players through MPRIS (Spotify, VLC, mpv, browsers, Rhythmbox, …).

use crate::bus::{self, Buses};
use zbus::{Connection, Variant};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

pub struct Player {
    pub bus_name: String,
    pub identity: String,
    pub status: String,
}

/// The player to act on: one that is playing, else a paused one, else any.
pub async fn current(buses: &Buses) -> Result<Player, String> {
    let conn = buses.session().await?;
    let mut players = Vec::new();
    for name in bus::names(conn, PREFIX).await {
        // playerctld mirrors another player; skip it to avoid acting twice.
        if name.ends_with(".playerctld") {
            continue;
        }
        let status = bus::property(conn, &name, PATH, PLAYER, "PlaybackStatus", bus::as_string)
            .await
            .unwrap_or_else(|| "Stopped".into());
        let identity = bus::property(conn, &name, PATH, "org.mpris.MediaPlayer2", "Identity", bus::as_string)
            .await
            .unwrap_or_else(|| name.trim_start_matches(PREFIX).split('.').next().unwrap_or("player").to_string());
        players.push(Player { bus_name: name, identity, status });
    }
    let rank = |p: &Player| match p.status.as_str() {
        "Playing" => 0,
        "Paused" => 1,
        _ => 2,
    };
    players.sort_by_key(rank);
    players.into_iter().next().ok_or_else(|| "nothing is playing, and no media player is open".into())
}

pub async fn action(buses: &Buses, player: &Player, method: &str) -> Result<(), String> {
    let conn = buses.session().await?;
    bus::call(conn, &player.bus_name, PATH, PLAYER, method, &()).await.map(drop)
}

/// "Title by Artist", from the player's metadata.
pub async fn now_playing(conn: &Connection, player: &Player) -> Option<(String, Option<String>)> {
    let reply =
        bus::call(conn, &player.bus_name, PATH, "org.freedesktop.DBus.Properties", "Get", &(PLAYER, "Metadata"))
            .await
            .ok()?;
    let body = reply.body();
    let v: Variant<'_> = body.deserialize().ok()?;
    let Variant::Dict(d) = bus::unwrap(&v) else { return None };
    let mut title = None;
    let mut artist = None;
    for (k, val) in d.iter() {
        match bus::as_string(k).as_deref() {
            Some("xesam:title") => title = bus::as_string(val).filter(|s| !s.is_empty()),
            Some("xesam:artist") => artist = Some(bus::as_strings(val).join(", ")).filter(|s| !s.is_empty()),
            _ => {}
        }
    }
    Some((title?, artist))
}

/// What a player has loaded, for the now-playing panel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub length_us: Option<u64>,
    pub position_us: Option<u64>,
}

pub async fn details(conn: &Connection, player: &Player) -> Details {
    let mut d = Details::default();
    if let Ok(reply) =
        bus::call(conn, &player.bus_name, PATH, "org.freedesktop.DBus.Properties", "Get", &(PLAYER, "Metadata")).await
    {
        let body = reply.body();
        if let Ok(v) = body.deserialize::<Variant<'_>>()
            && let Variant::Dict(dict) = bus::unwrap(&v)
        {
            for (k, val) in dict.iter() {
                match bus::as_string(k).as_deref() {
                    Some("xesam:title") => d.title = bus::as_string(val).filter(|s| !s.is_empty()),
                    Some("xesam:artist") => d.artist = Some(bus::as_strings(val).join(", ")).filter(|s| !s.is_empty()),
                    Some("xesam:album") => d.album = bus::as_string(val).filter(|s| !s.is_empty()),
                    Some("mpris:length") => d.length_us = as_u64(bus::unwrap(val)),
                    _ => {}
                }
            }
        }
    }
    if let Ok(reply) =
        bus::call(conn, &player.bus_name, PATH, "org.freedesktop.DBus.Properties", "Get", &(PLAYER, "Position")).await
    {
        let body = reply.body();
        if let Ok(v) = body.deserialize::<Variant<'_>>() {
            d.position_us = as_u64(bus::unwrap(&v));
        }
    }
    d
}

fn as_u64(v: &Variant<'_>) -> Option<u64> {
    match v {
        Variant::I64(n) => u64::try_from(*n).ok(),
        Variant::U64(n) => Some(*n),
        Variant::I32(n) => u64::try_from(*n).ok(),
        Variant::U32(n) => Some(u64::from(*n)),
        Variant::F64(n) if *n >= 0.0 => Some(*n as u64),
        _ => None,
    }
}

/// Every player that is playing now, by bus name.
pub async fn playing(buses: &Buses) -> Vec<Player> {
    let Ok(conn) = buses.session().await else { return Vec::new() };
    let mut out = Vec::new();
    for name in bus::names(conn, PREFIX).await {
        if name.ends_with(".playerctld") {
            continue;
        }
        let status = bus::property(conn, &name, PATH, PLAYER, "PlaybackStatus", bus::as_string).await;
        if status.as_deref() == Some("Playing") {
            let identity = bus::property(conn, &name, PATH, "org.mpris.MediaPlayer2", "Identity", bus::as_string)
                .await
                .unwrap_or_else(|| name.trim_start_matches(PREFIX).split('.').next().unwrap_or("player").to_string());
            out.push(Player { bus_name: name, identity, status: "Playing".into() });
        }
    }
    out
}
