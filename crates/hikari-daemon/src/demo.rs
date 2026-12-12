//! `hikari demo`: plays the shared demo script through the daemon, so the HUD
//! can be reviewed before the voice loop exists.

use crate::state::Daemon;
use std::time::{Duration, Instant};

pub async fn run(daemon: &Daemon) {
    let start = Instant::now();
    let mut last_caption = None;
    loop {
        let t = start.elapsed().as_secs_f32();
        let (voice, caption) = hikari_core::demo::state_at(t);
        if caption != last_caption {
            daemon.set_caption(caption.clone());
            last_caption = caption;
        }
        daemon.set_voice(voice);
        if t > hikari_core::demo::duration() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    daemon.lock().demo = None;
}
