//! The connection to `hikarid`, as an iced subscription. It reconnects by itself
//! (backing off to every 3 s) so the UI survives a daemon restart.

use futures::SinkExt;
use futures::Stream;
use hikari_core::ipc::{self, FromShell, Role, ToShell};
use iced::Subscription;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum Event {
    Connected(Outbox),
    Message(ToShell),
    Lost(String),
}

/// Sends messages to the daemon over the current connection.
#[derive(Debug, Clone)]
pub struct Outbox(tokio::sync::mpsc::UnboundedSender<FromShell>);

impl Outbox {
    pub fn send(&self, msg: FromShell) {
        let _ = self.0.send(msg);
    }
}

pub fn subscription(socket: PathBuf) -> Subscription<Event> {
    Subscription::run_with(socket, |socket| connection(socket.clone()))
}

fn connection(socket: PathBuf) -> impl Stream<Item = Event> {
    iced::stream::channel(64, async move |mut out: futures::channel::mpsc::Sender<Event>| {
        let mut delay = Duration::from_millis(250);
        let mut reported = false;
        loop {
            match ipc::connect(&socket, Role::Shell).await {
                Ok(stream) => {
                    delay = Duration::from_millis(250);
                    reported = false;
                    let (mut reader, mut writer) = stream.into_split();
                    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<FromShell>();
                    let writer_task = tokio::spawn(async move {
                        while let Some(msg) = rx.recv().await {
                            if ipc::write_frame(&mut writer, &msg).await.is_err() {
                                break;
                            }
                        }
                    });
                    if out.send(Event::Connected(Outbox(tx))).await.is_err() {
                        return;
                    }
                    let why = loop {
                        match ipc::read_frame::<_, ToShell>(&mut reader).await {
                            Ok(Some(msg)) => {
                                if out.send(Event::Message(msg)).await.is_err() {
                                    writer_task.abort();
                                    return;
                                }
                            }
                            Ok(None) => break "the daemon closed the connection".to_string(),
                            Err(e) => break e.to_string(),
                        }
                    };
                    writer_task.abort();
                    tracing::warn!("lost the daemon: {why}");
                    let _ = out.send(Event::Lost(why)).await;
                }
                Err(e) => {
                    if !reported {
                        tracing::warn!("cannot reach the daemon at {}: {e}", socket.display());
                        let _ = out.send(Event::Lost(e.to_string())).await;
                        reported = true;
                    }
                }
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(3));
        }
    })
}
