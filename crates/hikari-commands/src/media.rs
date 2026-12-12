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
