//! Access to the machine being detected.
//!
//! Every probe reads files, environment variables and command output through
//! [`Host`], so tests can point it at a fake filesystem root, a fixed
//! environment and canned command output. Probes that need a live connection
//! (D-Bus, X11, Wayland, the network) check [`Host::is_live`] first.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

/// Runs external programs.
pub trait CommandRunner: Send + Sync {
    /// Run `program` with `args` and return stdout if it exits successfully.
    fn run(&self, program: &Path, args: &[&str], env: &BTreeMap<String, String>) -> Option<String>;
}

/// Runs real programs with a timeout.
pub struct SystemRunner {
    pub timeout: Duration,
}

impl CommandRunner for SystemRunner {
    fn run(&self, program: &Path, args: &[&str], env: &BTreeMap<String, String>) -> Option<String> {
        let mut child = Command::new(program)
            .args(args)
            .env_clear()
            .envs(env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let deadline = std::time::Instant::now() + self.timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let out = child.wait_with_output().ok()?;
                    return status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned());
                }
                Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    tracing::debug!(?program, "command timed out");
                    return None;
                }
            }
        }
    }
}

/// Canned command output for tests, keyed by `"program arg1 arg2"`.
#[derive(Default)]
pub struct FakeRunner {
    pub outputs: BTreeMap<String, String>,
}

impl FakeRunner {
    pub fn with(mut self, command: &str, output: &str) -> Self {
        self.outputs.insert(command.to_string(), output.to_string());
        self
    }
}

impl CommandRunner for FakeRunner {
    fn run(&self, program: &Path, args: &[&str], _env: &BTreeMap<String, String>) -> Option<String> {
        let name = program.file_name()?.to_str()?;
        let key = std::iter::once(name).chain(args.iter().copied()).collect::<Vec<_>>().join(" ");
        self.outputs.get(&key).cloned()
    }
}

/// The machine being detected: a filesystem root, an environment and a command runner.
#[derive(Clone)]
pub struct Host {
    root: PathBuf,
    env: BTreeMap<String, String>,
    runner: Arc<dyn CommandRunner>,
    live: bool,
    uid: u32,
}

impl Host {
    /// The real machine this process runs on.
    pub fn live() -> Self {
        Self {
            root: PathBuf::from("/"),
            env: std::env::vars().collect(),
            runner: Arc::new(SystemRunner { timeout: Duration::from_secs(3) }),
            live: true,
            // SAFETY: getuid has no preconditions and cannot fail.
            uid: unsafe { libc::getuid() },
        }
    }

    /// A fake machine rooted at `root`, for tests.
    pub fn fake(root: impl Into<PathBuf>, env: &[(&str, &str)], runner: FakeRunner) -> Self {
        Self {
            root: root.into(),
            env: env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            runner: Arc::new(runner),
            live: false,
            uid: 1000,
        }
    }

    /// Whether this is the real machine, so sockets, D-Bus and dlopen may be used.
    pub fn is_live(&self) -> bool {
        self.live
    }

    pub fn uid(&self) -> u32 {
        self.uid
    }

    /// Map an absolute path on the host to a path under the root.
    pub fn path(&self, path: impl AsRef<Path>) -> PathBuf {
        let path = path.as_ref();
        self.root.join(path.strip_prefix("/").unwrap_or(path))
    }

    pub fn read(&self, path: impl AsRef<Path>) -> Option<String> {
        std::fs::read_to_string(self.path(path)).ok()
    }

    /// Read a file and trim whitespace; `None` when missing or empty.
    pub fn read_trim(&self, path: impl AsRef<Path>) -> Option<String> {
        self.read(path).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    pub fn read_bytes(&self, path: impl AsRef<Path>) -> Option<Vec<u8>> {
        std::fs::read(self.path(path)).ok()
    }

    /// Read a file holding a single integer.
    pub fn read_u64(&self, path: impl AsRef<Path>) -> Option<u64> {
        self.read_trim(path)?.parse().ok()
    }

    pub fn exists(&self, path: impl AsRef<Path>) -> bool {
        self.path(path).exists()
    }

    /// Entry names in a directory, sorted; empty when it does not exist.
    pub fn list(&self, dir: impl AsRef<Path>) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.path(dir))
            .map(|rd| rd.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect())
            .unwrap_or_default();
        names.sort_by(|a, b| natural_cmp(a, b));
        names
    }

    /// The final component of a symlink's target, e.g. the driver name behind `device/driver`.
    pub fn link_name(&self, path: impl AsRef<Path>) -> Option<String> {
        let target = std::fs::read_link(self.path(path)).ok()?;
        Some(target.file_name()?.to_string_lossy().into_owned())
    }

    /// The full target of a symlink.
    pub fn link_target(&self, path: impl AsRef<Path>) -> Option<PathBuf> {
        std::fs::read_link(self.path(path)).ok()
    }

    /// An environment variable, when set and not empty.
    pub fn env(&self, key: &str) -> Option<&str> {
        self.env.get(key).map(String::as_str).filter(|v| !v.is_empty())
    }

    pub fn env_map(&self) -> &BTreeMap<String, String> {
        &self.env
    }

    /// Find a program on `$PATH` (plus the sbin directories, which are often missing for users).
    pub fn which(&self, program: &str) -> Option<PathBuf> {
        let path = self.env("PATH").unwrap_or("/usr/local/bin:/usr/bin:/bin");
        path.split(':')
            .chain(["/usr/sbin", "/sbin", "/usr/local/sbin", "/run/current-system/sw/bin"])
            .filter(|d| !d.is_empty())
            .map(|d| Path::new(d).join(program))
            .find(|p| self.path(p).is_file())
    }

    /// Run a program found on `$PATH`; returns stdout on success.
    pub fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let bin = self.which(program)?;
        let real = if self.live { bin } else { self.path(&bin) };
        self.runner.run(&real, args, &self.env)
    }
}

/// Compare strings so that embedded numbers sort numerically (`card2` < `card10`).
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn split(s: &str) -> Vec<Result<u64, String>> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut digits = false;
        for c in s.chars() {
            if c.is_ascii_digit() != digits && !cur.is_empty() {
                out.push(if digits { cur.parse().map_err(|_| cur.clone()) } else { Err(cur.clone()) });
                cur.clear();
            }
            digits = c.is_ascii_digit();
            cur.push(c);
        }
        if !cur.is_empty() {
            out.push(if digits { cur.parse().map_err(|_| cur.clone()) } else { Err(cur) });
        }
        out
    }
    let (pa, pb) = (split(a), split(b));
    for (x, y) in pa.iter().zip(&pb) {
        let ord = match (x, y) {
            (Ok(m), Ok(n)) => m.cmp(n),
            (Err(m), Err(n)) => m.cmp(n),
            (Ok(_), Err(_)) => std::cmp::Ordering::Less,
            (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        };
        if ord.is_ne() {
            return ord;
        }
    }
    pa.len().cmp(&pb.len())
}

/// Builds fake filesystem trees for tests.
#[cfg(test)]
pub mod fixture {
    use super::*;

    pub struct Fixture {
        pub dir: tempfile::TempDir,
    }

    impl Default for Fixture {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Fixture {
        pub fn new() -> Self {
            Self { dir: tempfile::tempdir().expect("tempdir") }
        }

        pub fn file(self, path: &str, contents: impl AsRef<[u8]>) -> Self {
            let p = self.dir.path().join(path.trim_start_matches('/'));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, contents).unwrap();
            self
        }

        pub fn dir(self, path: &str) -> Self {
            std::fs::create_dir_all(self.dir.path().join(path.trim_start_matches('/'))).unwrap();
            self
        }

        pub fn symlink(self, path: &str, target: &str) -> Self {
            let p = self.dir.path().join(path.trim_start_matches('/'));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(target, p).unwrap();
            self
        }

        /// An executable stub so [`Host::which`] finds the program.
        pub fn bin(self, name: &str) -> Self {
            self.file(&format!("usr/bin/{name}"), "#!/bin/sh\n")
        }

        pub fn host(&self, env: &[(&str, &str)]) -> Host {
            self.host_with(env, FakeRunner::default())
        }

        pub fn host_with(&self, env: &[(&str, &str)], runner: FakeRunner) -> Host {
            let mut env = env.to_vec();
            if !env.iter().any(|(k, _)| *k == "PATH") {
                env.push(("PATH", "/usr/bin"));
            }
            Host::fake(self.dir.path(), &env, runner)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::Fixture;
    use super::*;

    #[test]
    fn natural_sort() {
        let mut v = vec!["card10", "card2", "card1", "renderD128"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["card1", "card2", "card10", "renderD128"]);
    }

    #[test]
    fn reads_under_root_and_finds_programs() {
        let fx = Fixture::new().file("etc/hostname", " box \n").bin("pacman");
        let host = fx.host(&[]);
        assert_eq!(host.read_trim("/etc/hostname").as_deref(), Some("box"));
        assert!(host.which("pacman").is_some());
        assert!(host.which("apt").is_none());
    }

    #[test]
    fn fake_runner_matches_program_and_args() {
        let fx = Fixture::new().bin("locale");
        let host = fx.host_with(&[], FakeRunner::default().with("locale t_fmt", "%r\n"));
        assert_eq!(host.run("locale", &["t_fmt"]).as_deref(), Some("%r\n"));
        assert_eq!(host.run("locale", &["d_fmt"]), None);
    }
}
