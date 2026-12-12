//! Checking for shared libraries without linking against them.

use crate::host::Host;

const LIB_DIRS: &[&str] = &[
    "/usr/lib",
    "/usr/lib64",
    "/lib",
    "/lib64",
    "/usr/lib/x86_64-linux-gnu",
    "/usr/lib/aarch64-linux-gnu",
    "/usr/lib/riscv64-linux-gnu",
    "/usr/local/lib",
    "/usr/local/lib64",
    "/run/opengl-driver/lib",
    "/run/current-system/sw/lib",
    "/opt/rocm/lib",
    "/usr/local/cuda/lib64",
];

/// Whether a shared library (by soname, e.g. `libvulkan.so.1`) can be loaded.
///
/// On the live system this asks the dynamic loader itself, which honours
/// `ld.so.cache`, `LD_LIBRARY_PATH` and distribution-specific paths. Against a
/// fake root it searches the usual library directories.
pub fn available(host: &Host, soname: &str) -> bool {
    if host.is_live() {
        // SAFETY: loading a system library runs its initialisers. The
        // libraries probed here are well-known system libraries whose
        // initialisers are safe to run; the handle is dropped immediately.
        if unsafe { libloading::Library::new(soname) }.is_ok() {
            return true;
        }
    }
    let extra = host.env("LD_LIBRARY_PATH").unwrap_or("");
    extra
        .split(':')
        .filter(|d| !d.is_empty())
        .chain(LIB_DIRS.iter().copied())
        .any(|d| host.exists(format!("{d}/{soname}")))
}
