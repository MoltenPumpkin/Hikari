//! Distribution, package manager, init system and user identity.

use crate::host::Host;
use hikari_core::profile::{InitInfo, InitSystem, OsInfo, PackageInfo, PackageManager, Privilege, UserInfo};

/// Parse `os-release` (from `/etc`, falling back to `/usr/lib`).
pub fn detect_os(host: &Host) -> OsInfo {
    let text = host.read("/etc/os-release").or_else(|| host.read("/usr/lib/os-release")).unwrap_or_default();
    let get = |key: &str| -> String {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| unquote(v.trim()))
            .unwrap_or_default()
    };
    let kernel = host.read_trim("/proc/sys/kernel/osrelease").unwrap_or_default();
    OsInfo {
        id: get("ID").to_ascii_lowercase(),
        id_like: get("ID_LIKE").split_whitespace().map(|s| s.to_ascii_lowercase()).collect(),
        name: get("NAME"),
        pretty_name: get("PRETTY_NAME"),
        version_id: get("VERSION_ID"),
        codename: {
            let c = get("VERSION_CODENAME");
            if c.is_empty() { get("UBUNTU_CODENAME") } else { c }
        },
        kernel,
        arch: std::env::consts::ARCH.to_string(),
    }
}

fn unquote(v: &str) -> String {
    let v = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(v);
    let v = v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')).unwrap_or(v);
    v.replace("\\\"", "\"").replace("\\$", "$").replace("\\\\", "\\")
}

/// The package manager a distribution family uses.
fn family_manager(id: &str) -> Option<PackageManager> {
    use PackageManager::*;
    Some(match id {
        "debian" | "ubuntu" | "linuxmint" | "pop" | "elementary" | "zorin" | "kali" | "raspbian" | "neon" | "mx"
        | "deepin" | "pureos" | "devuan" | "tuxedo" => Apt,
        "fedora" | "rhel" | "centos" | "rocky" | "almalinux" | "nobara" | "ultramarine" | "amzn" | "ol" | "bazzite" => {
            Dnf
        }
        "arch" | "manjaro" | "endeavouros" | "garuda" | "artix" | "cachyos" | "arcolinux" => Pacman,
        "suse" | "opensuse" | "opensuse-tumbleweed" | "opensuse-leap" | "sles" | "sled" => Zypper,
        "alpine" | "postmarketos" => Apk,
        "void" => Xbps,
        "gentoo" | "funtoo" | "calculate" => Emerge,
        "nixos" => Nix,
        _ => return None,
    })
}

/// The program whose presence shows a package manager is installed.
pub fn manager_binary(pm: &PackageManager) -> &'static str {
    match pm {
        PackageManager::Apt => "apt-get",
        PackageManager::Dnf => "dnf",
        PackageManager::Pacman => "pacman",
        PackageManager::Zypper => "zypper",
        PackageManager::Apk => "apk",
        PackageManager::Xbps => "xbps-install",
        PackageManager::Emerge => "emerge",
        PackageManager::Nix => "nix",
        PackageManager::Other(_) => "",
    }
}

/// Find the distribution's package manager and any others installed.
pub fn detect_packages(host: &Host, os: &OsInfo) -> PackageInfo {
    let installed: Vec<PackageManager> = PackageManager::known()
        .iter()
        .filter(|pm| {
            host.which(manager_binary(pm)).is_some() || (**pm == PackageManager::Nix && host.which("nix-env").is_some())
        })
        .cloned()
        .collect();

    let expected =
        std::iter::once(os.id.as_str()).chain(os.id_like.iter().map(String::as_str)).find_map(family_manager);

    let primary = match expected {
        Some(pm) if installed.contains(&pm) => Some(pm),
        // An unrecognised distribution: prefer any native manager over Nix,
        // which is often installed alongside one.
        _ => installed.iter().find(|pm| **pm != PackageManager::Nix).or(installed.first()).cloned(),
    };
    let mut available = installed;
    if let Some(p) = &primary {
        available.retain(|pm| pm != p);
        available.insert(0, p.clone());
    }

    let privilege = if host.which("sudo").is_some() {
        Privilege::Sudo
    } else if host.which("doas").is_some() {
        Privilege::Doas
    } else if host.which("run0").is_some() {
        Privilege::Run0
    } else {
        Privilege::None
    };

    PackageInfo { primary, available, nixos: os.id == "nixos", privilege }
}

/// Identify PID 1 and whether user services and logind are available.
pub fn detect_init(host: &Host) -> InitInfo {
    let comm = host.read_trim("/proc/1/comm").unwrap_or_default();
    let system = if host.exists("/run/systemd/system") || comm == "systemd" {
        InitSystem::Systemd
    } else {
        match comm.as_str() {
            "openrc-init" => InitSystem::OpenRc,
            "runit" | "runit-init" => InitSystem::Runit,
            "s6-svscan" => InitSystem::S6,
            "dinit" => InitSystem::Dinit,
            _ if host.exists("/run/openrc") => InitSystem::OpenRc,
            _ if host.exists("/run/runit") || host.exists("/etc/runit/1") => InitSystem::Runit,
            _ if host.exists("/run/s6") => InitSystem::S6,
            _ if host.exists("/run/dinitctl") => InitSystem::Dinit,
            "init" if host.exists("/etc/inittab") => InitSystem::SysVinit,
            "" => InitSystem::Unknown,
            other => InitSystem::Other(other.to_string()),
        }
    };
    let user_services = system == InitSystem::Systemd && host.which("systemctl").is_some();
    let logind =
        host.exists("/run/systemd/seats") || host.exists("/run/elogind.pid") || host.exists("/run/systemd/users");
    InitInfo { system, user_services, logind }
}

/// The user's name: GECOS full name, falling back to the login name.
pub fn detect_user(host: &Host) -> UserInfo {
    let uid = host.uid();
    let entry = if host.is_live() { passwd_live(uid) } else { None }.or_else(|| {
        host.read("/etc/passwd")?
            .lines()
            .map(|l| l.split(':').collect::<Vec<_>>())
            .find(|f| f.len() >= 7 && f[2].parse::<u32>().ok() == Some(uid))
            .map(|f| (f[0].to_string(), f[4].to_string(), f[5].to_string()))
    });
    let (username, gecos, home) = entry.unwrap_or_else(|| {
        (
            host.env("USER").or(host.env("LOGNAME")).unwrap_or("user").to_string(),
            String::new(),
            host.env("HOME").unwrap_or("/").to_string(),
        )
    });
    let full_name = gecos_full_name(&gecos).unwrap_or_else(|| username.clone());
    let display_name = full_name.split_whitespace().next().unwrap_or(&username).to_string();
    UserInfo { username, full_name, display_name, home, uid }
}

/// The full-name part of a GECOS field (`Ada Lovelace,Room 1,,` -> `Ada Lovelace`).
pub fn gecos_full_name(gecos: &str) -> Option<String> {
    let name = gecos.split(',').next()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Look up a passwd entry through NSS (so LDAP and systemd-homed users work).
fn passwd_live(uid: u32) -> Option<(String, String, String)> {
    let mut buf = vec![0u8; 16 * 1024];
    // SAFETY: passwd is plain data; zeroed is a valid initial value.
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: all pointers are valid for the duration of the call and buf's
    // length is passed correctly.
    let rc = unsafe { libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr().cast(), buf.len(), &mut result) };
    if rc != 0 || result.is_null() {
        return None;
    }
    let field = |p: *const libc::c_char| -> String {
        if p.is_null() {
            String::new()
        } else {
            // SAFETY: getpwuid_r succeeded, so non-null fields point to
            // NUL-terminated strings inside buf, which is still alive.
            unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    };
    Some((field(pwd.pw_name), field(pwd.pw_gecos), field(pwd.pw_dir)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fixture::Fixture;

    const MINT: &str = r#"NAME="Linux Mint"
VERSION="22.1 (Xia)"
ID=linuxmint
ID_LIKE="ubuntu debian"
PRETTY_NAME="Linux Mint 22.1"
VERSION_ID="22.1"
VERSION_CODENAME=xia
UBUNTU_CODENAME=noble
"#;

    #[test]
    fn mint_uses_apt_with_sudo() {
        let fx = Fixture::new().file("etc/os-release", MINT).bin("apt-get").bin("sudo");
        let host = fx.host(&[]);
        let os = detect_os(&host);
        assert_eq!(os.id, "linuxmint");
        assert_eq!(os.id_like, ["ubuntu", "debian"]);
        assert_eq!(os.codename, "xia");
        let pk = detect_packages(&host, &os);
        assert_eq!(pk.primary, Some(PackageManager::Apt));
        assert_eq!(pk.privilege, Privilege::Sudo);
    }

    #[test]
    fn nix_alongside_arch_prefers_pacman() {
        let fx = Fixture::new()
            .file("usr/lib/os-release", "ID=endeavouros\nID_LIKE=arch\n")
            .bin("pacman")
            .bin("nix")
            .bin("doas");
        let host = fx.host(&[]);
        let pk = detect_packages(&host, &detect_os(&host));
        assert_eq!(pk.primary, Some(PackageManager::Pacman));
        assert_eq!(pk.available, [PackageManager::Pacman, PackageManager::Nix]);
        assert_eq!(pk.privilege, Privilege::Doas);
    }

    #[test]
    fn unknown_distro_falls_back_to_installed_manager() {
        let fx = Fixture::new().file("etc/os-release", "ID=mystery\n").bin("xbps-install");
        let host = fx.host(&[]);
        assert_eq!(detect_packages(&host, &detect_os(&host)).primary, Some(PackageManager::Xbps));
    }

    #[test]
    fn init_systems() {
        let sd = Fixture::new().file("proc/1/comm", "systemd\n").dir("run/systemd/system").bin("systemctl");
        let i = detect_init(&sd.host(&[]));
        assert_eq!(i.system, InitSystem::Systemd);
        assert!(i.user_services);

        let rc = Fixture::new().file("proc/1/comm", "init\n").dir("run/openrc");
        assert_eq!(detect_init(&rc.host(&[])).system, InitSystem::OpenRc);

        let rn = Fixture::new().file("proc/1/comm", "runit\n");
        assert_eq!(detect_init(&rn.host(&[])).system, InitSystem::Runit);

        let s6 = Fixture::new().file("proc/1/comm", "s6-svscan\n");
        assert_eq!(detect_init(&s6.host(&[])).system, InitSystem::S6);
    }

    #[test]
    fn user_from_gecos_then_username() {
        let fx = Fixture::new().file(
            "etc/passwd",
            "root:x:0:0:root:/root:/bin/bash\nada:x:1000:1000:Ada Lovelace,,,:/home/ada:/bin/bash\n",
        );
        let u = detect_user(&fx.host(&[]));
        assert_eq!(u.full_name, "Ada Lovelace");
        assert_eq!(u.display_name, "Ada");
        assert_eq!(u.home, "/home/ada");

        let bare = Fixture::new().file("etc/passwd", "bob:x:1000:1000::/home/bob:/bin/sh\n");
        let u = detect_user(&bare.host(&[]));
        assert_eq!((u.full_name.as_str(), u.display_name.as_str()), ("bob", "bob"));

        let none = Fixture::new();
        assert_eq!(detect_user(&none.host(&[("USER", "carol")])).username, "carol");
    }
}
