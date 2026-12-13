//! The Spotify client against a small fake of the Web API.

use hikari_commands::spotify::{Spotify, Tokens, Want};
use hikari_core::config::SpotifyConfig;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    auth: String,
    body: String,
}

type Handler = Arc<dyn Fn(&Seen) -> (u16, Value) + Send + Sync>;

/// Serve one request per connection with `handler`; returns the base URL and
/// what was asked.
async fn serve(handler: Handler) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let (handler, log) = (handler.clone(), log.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                // Read the head, then as much body as Content-Length says.
                let (head, mut body) = loop {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break (String::from_utf8_lossy(&buf[..i]).to_string(), buf[i + 4..].to_vec());
                    }
                };
                let header = |name: &str| {
                    head.lines()
                        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(name)))
                        .map(|(_, v)| v.trim().to_string())
                        .unwrap_or_default()
                };
                let len: usize = header("content-length").parse().unwrap_or(0);
                while body.len() < len {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&chunk[..n]);
                }
                let mut first = head.lines().next().unwrap_or("").split_whitespace();
                let seen = Seen {
                    method: first.next().unwrap_or("").to_string(),
                    path: first.next().unwrap_or("").to_string(),
                    auth: header("authorization"),
                    body: String::from_utf8_lossy(&body).to_string(),
                };
                let (status, reply) = handler(&seen);
                log.lock().unwrap().push(seen);
                let text = if reply.is_null() { String::new() } else { reply.to_string() };
                let out = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                );
                let _ = sock.write_all(out.as_bytes()).await;
            });
        }
    });
    (base, seen)
}

fn signed_in(dir: &std::path::Path) -> std::path::PathBuf {
    let file = dir.join("spotify.json");
    Tokens {
        client_id: "cid".into(),
        access_token: "old".into(),
        refresh_token: "r1".into(),
        expires_at: i64::MAX / 2,
    }
    .save(&file)
    .unwrap();
    file
}

#[tokio::test]
async fn finds_and_plays_refreshing_an_expired_token() {
    let handler: Handler = Arc::new(|s: &Seen| {
        if s.path == "/api/token" {
            assert!(s.body.contains("grant_type=refresh_token") && s.body.contains("refresh_token=r1"), "{}", s.body);
            return (200, json!({ "access_token": "new", "expires_in": 3600 }));
        }
        if s.auth != "Bearer new" {
            return (401, json!({ "error": { "status": 401, "message": "The access token expired" } }));
        }
        match (s.method.as_str(), s.path.split('?').next().unwrap()) {
            ("GET", "/v1/search") => (
                200,
                json!({ "tracks": { "items": [
                    { "uri": "spotify:track:bib", "name": "Back In Black", "artists": [{ "name": "AC/DC" }] }
                ]}}),
            ),
            ("GET", "/v1/me/player/devices") => (
                200,
                json!({ "devices": [
                    { "id": "phone1", "name": "Pixel", "type": "Smartphone", "is_active": false, "is_restricted": false },
                    { "id": "pc1", "name": "framework-desk", "type": "Computer", "is_active": false, "is_restricted": false }
                ]}),
            ),
            ("PUT", "/v1/me/player") | ("PUT", "/v1/me/player/play") => (204, Value::Null),
            other => panic!("unexpected {other:?}"),
        }
    });
    let (base, seen) = serve(handler).await;
    let dir = tempfile::tempdir().unwrap();
    let file = signed_in(dir.path());
    let spotify = Spotify::with_servers(file.clone(), SpotifyConfig::default(), &base, &base);

    let item = spotify.find("back in black by ac dc on spotify", Want::Any).await.unwrap();
    assert_eq!(item.uri, "spotify:track:bib");
    let said = spotify.play(&item).await.unwrap();
    assert!(said.starts_with("Playing Back In Black by AC/DC"), "{said}");

    let seen = seen.lock().unwrap().clone();
    let search = seen.iter().find(|s| s.path.starts_with("/v1/search") && s.auth == "Bearer new").unwrap();
    // "title by artist" searches by field.
    assert!(search.path.contains("q=track%3Aback%20in%20black%20artist%3Aac%20dc"), "{}", search.path);
    // Moved to the computer (no device was active), then played the song there.
    let transfer = seen.iter().find(|s| s.method == "PUT" && s.path == "/v1/me/player").unwrap();
    assert!(transfer.body.contains("\"pc1\""), "{}", transfer.body);
    let play = seen.iter().find(|s| s.path.starts_with("/v1/me/player/play")).unwrap();
    assert_eq!(play.path, "/v1/me/player/play?device_id=pc1");
    assert_eq!(serde_json::from_str::<Value>(&play.body).unwrap(), json!({ "uris": ["spotify:track:bib"] }));
    // The new token was saved, keeping the refresh token.
    let saved = Tokens::load(&file).unwrap();
    assert_eq!((saved.access_token.as_str(), saved.refresh_token.as_str()), ("new", "r1"));
}

#[tokio::test]
async fn says_why_it_cannot_play() {
    // Not signed in.
    let dir = tempfile::tempdir().unwrap();
    let spotify = Spotify::new(dir.path().join("spotify.json"), SpotifyConfig::default());
    let e = spotify.find("anything", Want::Any).await.unwrap_err();
    assert!(e.to_string().contains("hikari spotify login"), "{e}");

    // A free account, and no devices with the app not allowed to open.
    let handler: Handler = Arc::new(|s: &Seen| match s.path.split('?').next().unwrap() {
        "/v1/me/player/devices" => (200, json!({ "devices": [] })),
        "/v1/me/tracks" => (200, json!({ "items": [] })),
        "/v1/me/player/shuffle" => (
            403,
            json!({ "error": { "status": 403, "message": "Player command failed: Premium required", "reason": "PREMIUM_REQUIRED" } }),
        ),
        other => panic!("unexpected {other}"),
    });
    let (base, _) = serve(handler).await;
    let file = signed_in(dir.path());
    let config = SpotifyConfig { open_app: false, ..SpotifyConfig::default() };
    let spotify = Spotify::with_servers(file, config, &base, &base);
    let e = spotify.shuffle(true).await.unwrap_err();
    assert!(e.to_string().contains("Premium"), "{e}");
    let e = spotify.play_liked().await.unwrap_err();
    assert!(e.to_string().contains("liked songs"), "{e}");
    let e = spotify.device().await.unwrap_err();
    assert!(e.to_string().contains("open Spotify"), "{e}");
}
