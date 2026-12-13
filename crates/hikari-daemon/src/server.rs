//! The Unix socket: accepting clients, checking who they are, and serving them.

use crate::state::Daemon;
use hikari_core::ipc::{self, FromShell, Hello, PROTOCOL, Request, Role, ToShell, Welcome};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::broadcast::error::RecvError;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Bind the socket, replacing a stale one. Only the owner may connect.
pub fn bind(path: &Path) -> io::Result<UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub async fn serve(daemon: Arc<Daemon>, listener: UnixListener) {
    let mut shutdown = daemon.shutdown.subscribe();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let d = daemon.clone();
                    tokio::spawn(async move {
                        if let Err(e) = client(d, stream).await {
                            tracing::debug!("client ended: {e}");
                        }
                    });
                }
                Err(e) => {
                    tracing::warn!("accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
            _ = shutdown.changed() => break,
        }
    }
}

async fn client(daemon: Arc<Daemon>, mut stream: UnixStream) -> io::Result<()> {
    // Same user only, even if the socket's permissions were loosened.
    let peer = stream.peer_cred()?;
    let me = unsafe { libc::geteuid() };
    if peer.uid() != me {
        tracing::warn!("refused a connection from uid {}", peer.uid());
        return Ok(());
    }

    let hello: Hello = tokio::time::timeout(HANDSHAKE_TIMEOUT, ipc::read_frame(&mut stream))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no hello"))??
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "closed before hello"))?;
    if hello.protocol != PROTOCOL {
        let reason = format!(
            "protocol mismatch: the daemon speaks version {PROTOCOL} ({}), the client {} ({}). Restart Hikari after updating.",
            env!("CARGO_PKG_VERSION"),
            hello.protocol,
            hello.version
        );
        tracing::warn!("{reason}");
        ipc::write_frame(&mut stream, &Welcome::Rejected { reason }).await?;
        return Ok(());
    }
    ipc::write_frame(&mut stream, &Welcome::Accepted { version: env!("CARGO_PKG_VERSION").into() }).await?;

    match hello.role {
        Role::Cli => {
            let req: Request = tokio::time::timeout(HANDSHAKE_TIMEOUT, ipc::read_frame(&mut stream))
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no request"))??
                .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "closed before request"))?;
            tracing::debug!("request: {req:?}");
            let reply = daemon.handle(req).await;
            ipc::write_frame(&mut stream, &reply).await
        }
        Role::Shell => shell_session(daemon, stream).await,
    }
}

async fn shell_session(daemon: Arc<Daemon>, stream: UnixStream) -> io::Result<()> {
    tracing::info!("UI connected");
    let (mut reader, mut writer) = stream.into_split();
    let (in_tx, mut in_rx) = tokio::sync::mpsc::unbounded_channel::<FromShell>();
    let read_task = tokio::spawn(async move {
        while let Ok(Some(msg)) = ipc::read_frame::<_, FromShell>(&mut reader).await {
            if in_tx.send(msg).is_err() {
                break;
            }
        }
    });

    let (snapshot, mut rx) = daemon.subscribe();
    for msg in &snapshot {
        ipc::write_frame(&mut writer, msg).await?;
    }
    let result = loop {
        tokio::select! {
            out = rx.recv() => match out {
                Ok(msg) => {
                    let quit = msg == ToShell::Quit;
                    if let Err(e) = ipc::write_frame(&mut writer, &msg).await {
                        break Err(e);
                    }
                    if quit {
                        break Ok(());
                    }
                }
                Err(RecvError::Lagged(n)) => {
                    tracing::debug!("UI fell {n} messages behind; resending the full state");
                    let (snapshot, fresh) = daemon.subscribe();
                    rx = fresh;
                    for msg in &snapshot {
                        ipc::write_frame(&mut writer, msg).await?;
                    }
                }
                Err(RecvError::Closed) => break Ok(()),
            },
            incoming = in_rx.recv() => match incoming {
                Some(FromShell::Dismissed) => daemon.set_visible(false),
                Some(FromShell::Problem(p)) => tracing::warn!("UI: {p}"),
                Some(FromShell::SkipBoot) => {
                    crate::boot::skip(&daemon);
                }
                None => break Ok(()),
            },
        }
    };
    read_task.abort();
    tracing::info!("UI disconnected");
    result
}
