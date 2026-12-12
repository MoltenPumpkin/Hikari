//! Hotplug: kernel device events over a netlink socket.
//!
//! Reading `NETLINK_KOBJECT_UEVENT` directly works on every distribution,
//! with or without systemd-udevd, eudev or mdev, and needs no privileges.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// A part of the profile that a device event can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Monitors,
    Gpus,
    Power,
    Audio,
    Network,
    Disks,
    Sensors,
}

impl Section {
    pub fn name(self) -> &'static str {
        match self {
            Section::Monitors => "monitors",
            Section::Gpus => "gpus",
            Section::Power => "power",
            Section::Audio => "audio",
            Section::Network => "network",
            Section::Disks => "disks",
            Section::Sensors => "sensors",
        }
    }
}

/// One kernel uevent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uevent {
    pub action: String,
    pub subsystem: String,
    pub devpath: String,
}

/// Parse a kernel uevent datagram: `action@devpath\0KEY=value\0...`.
pub fn parse_uevent(buf: &[u8]) -> Option<Uevent> {
    let mut parts = buf.split(|&b| b == 0).filter(|p| !p.is_empty());
    let header = std::str::from_utf8(parts.next()?).ok()?;
    let (action, devpath) = header.split_once('@')?;
    let mut ev = Uevent { action: action.into(), subsystem: String::new(), devpath: devpath.into() };
    for p in parts {
        if let Some(v) = std::str::from_utf8(p).ok().and_then(|s| s.strip_prefix("SUBSYSTEM=")) {
            ev.subsystem = v.to_string();
        }
    }
    Some(ev)
}

/// Which profile sections an event affects.
pub fn sections_for(ev: &Uevent) -> &'static [Section] {
    match ev.subsystem.as_str() {
        "drm" => &[Section::Monitors, Section::Gpus],
        "power_supply" => &[Section::Power],
        "sound" => &[Section::Audio],
        "net" => &[Section::Network],
        "block" => &[Section::Disks],
        "hwmon" | "thermal" => &[Section::Sensors],
        "pci" => &[Section::Gpus],
        _ => &[],
    }
}

/// A socket receiving kernel device events.
pub struct UeventSocket {
    fd: OwnedFd,
}

impl UeventSocket {
    pub fn open() -> io::Result<Self> {
        // SAFETY: plain socket(2) call; the result is checked before use.
        let raw = unsafe {
            libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, libc::NETLINK_KOBJECT_UEVENT)
        };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: raw is a freshly created, valid descriptor we own.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        // SAFETY: sockaddr_nl is plain data; zeroed is valid.
        let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        addr.nl_groups = 1; // kernel event multicast group
        // SAFETY: addr is a valid sockaddr_nl and its size is passed correctly.
        let rc = unsafe {
            libc::bind(
                fd.as_raw_fd(),
                (&addr as *const libc::sockaddr_nl).cast(),
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { fd })
    }

    /// Block until the next event arrives.
    pub fn recv(&self) -> io::Result<Option<Uevent>> {
        let mut buf = [0u8; 8192];
        // SAFETY: buf is valid for writes of buf.len() bytes.
        let n = unsafe { libc::recv(self.fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(parse_uevent(&buf[..n as usize]))
    }
}

/// Start a background thread that forwards affected sections to `tx`.
pub fn spawn_watcher(tx: tokio::sync::mpsc::UnboundedSender<Section>) -> io::Result<()> {
    let sock = UeventSocket::open()?;
    std::thread::Builder::new().name("hikari-uevent".into()).spawn(move || {
        loop {
            match sock.recv() {
                Ok(Some(ev)) => {
                    for s in sections_for(&ev) {
                        if tx.send(*s).is_err() {
                            return;
                        }
                    }
                }
                Ok(None) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => {
                    tracing::warn!("uevent socket closed: {e}");
                    return;
                }
            }
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_drm_hotplug() {
        let msg = b"change@/devices/pci0000:00/0000:00:08.1/0000:c1:00.0/drm/card1\0ACTION=change\0DEVPATH=/devices/pci0000:00/0000:00:08.1/0000:c1:00.0/drm/card1\0SUBSYSTEM=drm\0HOTPLUG=1\0SEQNUM=4242\0";
        let ev = parse_uevent(msg).unwrap();
        assert_eq!(ev.action, "change");
        assert_eq!(ev.subsystem, "drm");
        assert_eq!(sections_for(&ev), [Section::Monitors, Section::Gpus]);
    }

    #[test]
    fn ignores_garbage_and_unrelated() {
        assert!(parse_uevent(b"\0\0").is_none());
        let ev = parse_uevent(b"add@/devices/x\0SUBSYSTEM=usb\0").unwrap();
        assert!(sections_for(&ev).is_empty());
    }
}
