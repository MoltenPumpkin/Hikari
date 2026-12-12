#!/bin/sh
# Build Hikari and install it for the current user.
#
#   ./install.sh            build, copy to ~/.local/bin, put that on PATH
#   ./install.sh --system   install to /usr/local/bin instead (asks for sudo)
#
# Works with any POSIX shell on any distro; the only requirement is a Rust
# toolchain (https://rustup.rs). Downloading the speech models is added in
# phase 3, and autostart at login in phase 9.
set -eu

cd "$(dirname "$0")"

system=""
for arg in "$@"; do
    case "$arg" in
        --system) system="--system" ;;
        -h|--help) sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "install.sh: unknown option: $arg" >&2; exit 2 ;;
    esac
done

if ! command -v cargo >/dev/null 2>&1; then
    if [ -x "$HOME/.cargo/bin/cargo" ]; then
        PATH="$HOME/.cargo/bin:$PATH"
    else
        echo "Rust is not installed. Install it from https://rustup.rs, then run ./install.sh again." >&2
        exit 1
    fi
fi

echo "Building Hikari (the first build takes a few minutes)..."
cargo build --release --locked

if [ -n "$system" ] && [ "$(id -u)" -ne 0 ]; then
    sudo ./target/release/hikari install --system
else
    ./target/release/hikari install $system
fi

echo
if [ -n "$system" ]; then
    /usr/local/bin/hikari doctor || true
else
    "$HOME/.local/bin/hikari" doctor || true
fi
