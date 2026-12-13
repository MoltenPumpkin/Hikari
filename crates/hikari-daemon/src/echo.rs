//! Echo cancellation: the sound server's own echo canceller (WebRTC), set up
//! around your speakers and microphone so Hikari hears you without what the
//! speakers play.
//!
//! While it is on, the default output is the echo canceller's (it passes
//! everything on to your speakers unchanged, and uses it to know what to take
//! out), and Hikari listens to its cleaned microphone. Other apps keep the
//! microphone they had. Turning it off, or Hikari stopping, puts the output
//! back.

use crate::sound_server::{self, EC_SINK, EC_SOURCE};
use crate::state::Daemon;
use std::sync::Arc;

/// Make the echo canceller match `want`. Returns the microphone Hikari should
/// listen to when it is on.
pub async fn apply(daemon: &Arc<Daemon>, want: bool) -> Option<String> {
    let result = if want { ensure(daemon).await.map(Some) } else { remove().await.map(|_| None) };
    let mic = match result {
        Ok(mic) => mic,
        Err(e) => {
            if want {
                tracing::warn!("echo cancellation is unavailable: {e}");
                daemon.talk.voice.warn(format!("Echo cancellation is unavailable: {e}"));
            } else {
                tracing::debug!("echo cancellation: {e}");
            }
            None
        }
    };
    let on = mic.is_some();
    daemon.lock().music.ec_mic = mic.clone();
    if daemon.lock().music.echo_cancel != on {
        daemon.lock().music.echo_cancel = on;
        daemon.sync_music();
    }
    mic
}

/// Load it (or keep the one loaded), wrapped around the output in use.
async fn ensure(daemon: &Arc<Daemon>) -> Result<String, String> {
    let loaded = sound_server::echo_cancel().await?;
    let default = sound_server::default_sink().await?;
    let sinks = sound_server::sinks().await?;
    let real = |name: &str| name != EC_SINK && sinks.iter().any(|s| s.name == name);
    // The output the user wants: the default, unless that's ours already.
    let target = if default == EC_SINK {
        loaded.as_ref().map(|e| e.sink_master.clone()).filter(|m| real(m))
    } else {
        Some(default.clone()).filter(|d| real(d))
    }
    .or_else(|| sinks.iter().find(|s| s.name != EC_SINK && !s.name.ends_with(".monitor")).map(|s| s.name.clone()))
    .ok_or("there is no output to play through")?;

    if let Some(ec) = &loaded {
        if ec.sink_master == target {
            if default != EC_SINK {
                sound_server::set_default_sink(EC_SINK).await?;
            }
            return Ok(EC_SOURCE.into());
        }
        // The output changed (headphones plugged in, another one picked):
        // build it again around the new one.
        sound_server::unload_module(ec.module).await?;
    }
    let mic = daemon.lock().config.voice.microphone.clone();
    let source = if mic.is_empty() || mic.eq_ignore_ascii_case("auto") || mic.eq_ignore_ascii_case("default") {
        sound_server::default_source().await?
    } else {
        mic
    };
    if source == EC_SOURCE {
        return Err("the default microphone is Hikari's own echo-cancelled one; pick your real microphone".into());
    }
    let label = sinks.iter().find(|s| s.name == target).map(|s| s.description.clone()).unwrap_or_default();
    sound_server::load_echo_cancel(&target, &source, if label.is_empty() { "Speakers" } else { &label }).await?;
    sound_server::set_default_sink(EC_SINK).await?;
    tracing::info!("echo cancellation on: {target} and {source}");
    Ok(EC_SOURCE.into())
}

/// Unload it and give the output back.
async fn remove() -> Result<(), String> {
    let Some(ec) = sound_server::echo_cancel().await? else { return Ok(()) };
    let default = sound_server::default_sink().await.unwrap_or_default();
    sound_server::unload_module(ec.module).await?;
    if default == EC_SINK || default.is_empty() {
        let _ = sound_server::set_default_sink(&ec.sink_master).await;
    }
    tracing::info!("echo cancellation off; output back to {}", ec.sink_master);
    Ok(())
}

/// Hikari is stopping: leave the sound as it was before.
pub async fn on_exit(daemon: &Arc<Daemon>) {
    if daemon.lock().music.echo_cancel
        && let Err(e) = remove().await
    {
        tracing::warn!("couldn't remove the echo canceller: {e}");
    }
}

/// What `hikari echo-cancel status` says.
pub async fn describe() -> String {
    match sound_server::echo_cancel().await {
        Ok(Some(ec)) => {
            let default = sound_server::default_sink().await.unwrap_or_default();
            let note = if default == EC_SINK { "" } else { " (but it isn't the default output)" };
            format!("on: {} with {}{note}", ec.sink_master, ec.source_master)
        }
        Ok(None) => "off".into(),
        Err(e) => format!("unavailable: {e}"),
    }
}
