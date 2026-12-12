//! Sound server and ALSA cards.
//!
//! Picking the best microphone needs a short recording from each input; that
//! level test belongs to the voice pipeline, so `preferred_mic` stays empty here.

use crate::host::Host;
use hikari_core::profile::{AudioInfo, AudioServer, SoundCard};

/// Names of running processes, from `/proc/<pid>/comm`.
pub fn process_names(host: &Host) -> Vec<String> {
    host.list("/proc")
        .into_iter()
        .filter(|p| p.chars().all(|c| c.is_ascii_digit()))
        .filter_map(|pid| host.read_trim(format!("/proc/{pid}/comm")))
        .collect()
}

pub fn detect_audio(host: &Host, processes: &[String]) -> AudioInfo {
    let running = |name: &str| processes.iter().any(|p| p == name);
    let runtime = host.env("XDG_RUNTIME_DIR").map(str::to_string);
    let socket = |rel: &str| runtime.as_ref().is_some_and(|d| host.exists(format!("{d}/{rel}")));

    let pipewire = running("pipewire") || socket("pipewire-0");
    let pulse_socket = socket("pulse/native");
    let cards = alsa_cards(host);
    let (server, pulse_compatible) = if pipewire {
        (AudioServer::PipeWire, running("pipewire-pulse") || pulse_socket)
    } else if running("pulseaudio") || pulse_socket {
        (AudioServer::PulseAudio, true)
    } else if !cards.is_empty() {
        (AudioServer::Alsa, false)
    } else {
        (AudioServer::None, false)
    };
    AudioInfo { server, pulse_compatible, cards, preferred_mic: None }
}

/// Parse `/proc/asound/cards` and count each card's capture and playback devices.
pub fn alsa_cards(host: &Host) -> Vec<SoundCard> {
    let text = host.read("/proc/asound/cards").unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let (index, rest) = line.split_once(' ')?;
            let index: u32 = index.parse().ok()?;
            let id = rest.split_once('[')?.1.split_once(']')?.0.trim().to_string();
            let (_, desc) = rest.split_once("]:")?;
            let (driver, name) = desc.split_once(" - ").unwrap_or((desc, desc));
            let dir = format!("/proc/asound/card{index}");
            let pcms = host.list(&dir);
            let count =
                |suffix: char| pcms.iter().filter(|p| p.starts_with("pcm") && p.ends_with(suffix)).count() as u32;
            Some(SoundCard {
                index,
                id,
                name: name.trim().to_string(),
                usb: driver.trim() == "USB-Audio" || host.exists(format!("{dir}/usbid")),
                capture_devices: count('c'),
                playback_devices: count('p'),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fixture::Fixture;

    const CARDS: &str = " 0 [Generic        ]: HDA-Intel - HD-Audio Generic\n                      HD-Audio Generic at 0xd0bc8000 irq 104\n 1 [Microphones    ]: USB-Audio - Blue Yeti\n                      Blue Microphones Yeti Stereo Microphone at usb-0000:00:14.0-2\n";

    fn fixture() -> Fixture {
        Fixture::new()
            .file("proc/asound/cards", CARDS)
            .dir("proc/asound/card0/pcm0p")
            .dir("proc/asound/card0/pcm0c")
            .dir("proc/asound/card0/pcm3p")
            .dir("proc/asound/card1/pcm0c")
            .file("proc/asound/card1/usbid", "b58e:9e84")
    }

    #[test]
    fn pipewire_with_pulse_compat() {
        let fx = fixture().dir("run/user/1000/pulse/native").file("run/user/1000/pipewire-0", "");
        let a = detect_audio(
            &fx.host(&[("XDG_RUNTIME_DIR", "/run/user/1000")]),
            &["pipewire".into(), "wireplumber".into()],
        );
        assert_eq!(a.server, AudioServer::PipeWire);
        assert!(a.pulse_compatible);
        assert_eq!(a.cards.len(), 2);
        assert_eq!((a.cards[0].playback_devices, a.cards[0].capture_devices), (2, 1));
        assert!(a.cards[1].usb);
        assert_eq!(a.cards[1].name, "Blue Yeti");
    }

    #[test]
    fn plain_alsa_and_pulseaudio() {
        let fx = fixture();
        assert_eq!(detect_audio(&fx.host(&[]), &[]).server, AudioServer::Alsa);
        assert_eq!(detect_audio(&fx.host(&[]), &["pulseaudio".into()]).server, AudioServer::PulseAudio);
        let empty = Fixture::new();
        assert_eq!(detect_audio(&empty.host(&[]), &[]).server, AudioServer::None);
    }
}
