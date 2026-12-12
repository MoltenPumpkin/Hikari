#!/bin/sh
# Build Hikari and install it for the current user.
#
#   ./install.sh                       build, copy to ~/.local/bin, put that on
#                                      PATH, and download the speech models
#   ./install.sh --system              install to /usr/local/bin (asks for sudo)
#   ./install.sh --no-voice            skip the speech models (typed commands only)
#   ./install.sh --stt moonshine-tiny-en   a smaller recogniser (see scripts/get-voice.sh)
#
# Works with any POSIX shell on any distro; the only requirement is a Rust
# toolchain (https://rustup.rs). The models are downloaded once (about 380 MB);
# after that Hikari runs fully offline. Autostart at login comes in phase 9.
set -eu

cd "$(dirname "$0")"

system=""
voice="yes"
stt=""
while [ $# -gt 0 ]; do
    case "$1" in
        --system) system="--system"; shift ;;
        --no-voice) voice=""; shift ;;
        --stt) stt="${2:?--stt needs a model name}"; shift 2 ;;
        -h|--help) sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "install.sh: unknown option: $1" >&2; exit 2 ;;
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

if [ -n "$voice" ]; then
    echo
    echo "Getting Hikari's voice..."
    if [ -n "$stt" ]; then
        scripts/get-voice.sh --stt "$stt" || echo "The speech models could not be downloaded; run scripts/get-voice.sh to try again."
    else
        scripts/get-voice.sh || echo "The speech models could not be downloaded; run scripts/get-voice.sh to try again."
    fi
fi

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
