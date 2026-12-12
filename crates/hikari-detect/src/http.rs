//! A shared HTTPS client using the pure-Rust `ring` TLS provider.

use std::sync::Once;
use std::time::Duration;

static INSTALL: Once = Once::new();

/// Build an HTTP client with a request timeout.
pub fn client(timeout: Duration) -> reqwest::Result<reqwest::Client> {
    INSTALL.call_once(|| {
        // `ring` lacks the post-quantum key exchange that the aws-lc provider
        // has, but needs no C toolchain or CMake to build, which keeps
        // building from source simple on every distribution. TLS 1.3 with
        // X25519 is still used. Another component may have installed a
        // provider first; that is fine.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let _ = provider.install_default();
    });
    reqwest::Client::builder().timeout(timeout).user_agent(concat!("hikari/", env!("CARGO_PKG_VERSION"))).build()
}
