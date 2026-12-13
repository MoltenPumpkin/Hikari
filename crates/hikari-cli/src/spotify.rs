//! `hikari spotify`: sign in once so Hikari can play music on request.

use anyhow::{Result, anyhow, bail};
use clap::Subcommand;
use hikari_commands::spotify::{self, Callback, Spotify, Tokens};
use hikari_core::config::Config;
use hikari_core::paths::Paths;
use std::io::{BufRead, Write};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Subcommand)]
pub enum SpotifyCommand {
    /// Sign in to Spotify (opens your browser).
    Login {
        /// The Client ID of your app at developer.spotify.com.
        #[arg(long)]
        client_id: Option<String>,
    },
    /// Forget the Spotify sign-in.
    Logout,
    /// Show who is signed in and where music can play.
    Status,
}

fn token_file(paths: &Paths) -> std::path::PathBuf {
    paths.state.join("spotify.json")
}

pub async fn run(paths: &Paths, command: Option<SpotifyCommand>) -> Result<()> {
    match command.unwrap_or(SpotifyCommand::Status) {
        SpotifyCommand::Login { client_id } => login(paths, client_id).await,
        SpotifyCommand::Logout => {
            let file = token_file(paths);
            match std::fs::remove_file(&file) {
                Ok(()) => println!("Signed out of Spotify."),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("Spotify wasn't signed in."),
                Err(e) => bail!("couldn't remove {}: {e}", file.display()),
            }
            Ok(())
        }
        SpotifyCommand::Status => status(paths).await,
    }
}

async fn status(paths: &Paths) -> Result<()> {
    let config = Config::load(&paths.config_file()).config.spotify;
    if !config.enabled {
        println!("Spotify is turned off (spotify.enabled = false in hikari.toml).");
    }
    let client = Spotify::new(token_file(paths), config);
    if !client.is_connected() {
        println!("Spotify: not signed in. Run `hikari spotify login`.");
        return Ok(());
    }
    let (name, premium) = client.me().await.map_err(|e| anyhow!("{e}"))?;
    println!(
        "Spotify: signed in as {name}{}",
        if premium { " (Premium)" } else { " (not Premium: playing on request won't work)" }
    );
    let devices = client.devices().await.map_err(|e| anyhow!("{e}"))?;
    if devices.is_empty() {
        println!("Devices: none open now (Hikari opens the Spotify app when you ask for music)");
    }
    for d in devices {
        println!(
            "  {}{} ({}){}",
            d.name,
            if d.active { ", playing" } else { "" },
            d.kind,
            if d.restricted { ", can't be controlled" } else { "" }
        );
    }
    Ok(())
}

const SETUP: &str = "\
Spotify needs an app of your own to let Hikari control playback (it's free
and takes a minute):

  1. Open https://developer.spotify.com/dashboard and sign in.
  2. Create an app. Any name and description will do.
  3. For the Redirect URI, add exactly:  http://127.0.0.1:8898/callback
  4. Tick \"Web API\", agree to the terms and save.
  5. Copy the app's Client ID (not the secret) and paste it below.
";

async fn login(paths: &Paths, client_id: Option<String>) -> Result<()> {
    let config = Config::load(&paths.config_file()).config.spotify;
    let file = token_file(paths);
    let client_id = match client_id
        .or_else(|| Some(config.client_id.clone()).filter(|c| !c.trim().is_empty()))
        .or_else(|| Tokens::load(&file).map(|t| t.client_id))
    {
        Some(id) => id.trim().to_string(),
        None => {
            print!("{SETUP}\nClient ID: ");
            std::io::stdout().flush()?;
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line)?;
            line.trim().to_string()
        }
    };
    if client_id.len() < 16 || !client_id.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("that doesn't look like a Client ID (32 letters and digits from the app's page)");
    }

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", spotify::REDIRECT_PORT))
        .await
        .map_err(|e| anyhow!("couldn't listen on port {} for Spotify's reply: {e}", spotify::REDIRECT_PORT))?;
    let (verifier, challenge) = spotify::pkce();
    let state = spotify::random_text(24);
    let url = spotify::authorize_url(&client_id, &challenge, &state);
    println!("\nOpening Spotify in your browser. If it doesn't open, visit:\n\n  {url}\n");
    let _ = std::process::Command::new("xdg-open")
        .arg(&url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    println!("Waiting for you to agree in the browser (Ctrl+C to give up)...");

    let code = tokio::time::timeout(Duration::from_secs(300), wait_for_code(&listener, &state))
        .await
        .map_err(|_| anyhow!("no answer from the browser within 5 minutes"))??;
    let http = hikari_detect::http::client(Duration::from_secs(15))?;
    let tokens =
        spotify::exchange(&http, spotify::ACCOUNTS, &client_id, &code, &verifier).await.map_err(|e| anyhow!("{e}"))?;
    tokens.save(&file)?;

    let client = Spotify::new(file.clone(), config);
    match client.me().await {
        Ok((name, true)) => println!("Signed in as {name}. Try: \"Hikari, play Daft Punk\"."),
        Ok((name, false)) => println!(
            "Signed in as {name}, but the account isn't Premium: Spotify only lets apps start music on Premium."
        ),
        Err(e) => println!("Signed in, but checking the account failed: {e}"),
    }
    Ok(())
}

/// Answer the browser's visits until one brings the sign-in code.
async fn wait_for_code(listener: &tokio::net::TcpListener, state: &str) -> Result<String> {
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 8192];
        let n = sock.read(&mut buf).await.unwrap_or(0);
        let text = String::from_utf8_lossy(&buf[..n]);
        let first = text.lines().next().unwrap_or("");
        let (page, result) = match spotify::parse_callback(first) {
            Callback::Code { code, state: s } if s == state => {
                ("Hikari is connected to Spotify. You can close this tab.", Some(Ok(code)))
            }
            Callback::Code { .. } => ("That sign-in link was out of date. Run hikari spotify login again.", None),
            Callback::Refused(why) => (
                "Spotify access wasn't granted. You can close this tab.",
                Some(Err(anyhow!("Spotify sign-in was refused ({why})"))),
            ),
            Callback::Other => ("", None),
        };
        let body = if page.is_empty() {
            String::new()
        } else {
            format!(
                "<!doctype html><meta charset=utf-8><title>Hikari</title>\
                 <body style=\"font:18px sans-serif;background:#0b1220;color:#cfe8ff;display:grid;place-items:center;height:90vh\">\
                 <p>{page}</p>"
            )
        };
        let status = if page.is_empty() { "404 Not Found" } else { "200 OK" };
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(reply.as_bytes()).await;
        if let Some(r) = result {
            return r;
        }
    }
}
