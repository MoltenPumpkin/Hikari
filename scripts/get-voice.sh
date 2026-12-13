#!/bin/sh
# Download Hikari's speech runtime and models into ~/.local/share/hikari/voice.
# After this, Hikari needs no internet connection to listen or speak.
#
#   scripts/get-voice.sh                      the defaults (about 380 MB)
#   scripts/get-voice.sh --stt moonshine-tiny-en   a smaller, faster recogniser
#   scripts/get-voice.sh --stt whisper-base.en
#   scripts/get-voice.sh --voice ryan         another voice: alan (British
#                                             male, the default), northern-male,
#                                             ryan (American male), alba
#                                             (Scottish female)
#
# With more than one recogniser or voice installed, choose with stt_model or
# tts_voice under [voice] in ~/.config/hikari/hikari.toml.
#
# Every file is checked against a pinned SHA-256 before it is used. Files
# already in place are skipped, so running it again is cheap.
set -eu

stt="moonshine-base-en"
tts="alan"
while [ $# -gt 0 ]; do
    case "$1" in
        --stt) stt="${2:?--stt needs a model name}"; shift 2 ;;
        --voice) tts="${2:?--voice needs a voice name}"; shift 2 ;;
        -h|--help) sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "get-voice.sh: unknown option: $1" >&2; exit 2 ;;
    esac
done

release="https://github.com/k2-fsa/sherpa-onnx/releases/download"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
case "$data" in /*) ;; *) data="$HOME/.local/share" ;; esac
voice="$data/hikari/voice"

case "$(uname -m)" in
    x86_64|amd64)
        runtime_url="v2.0.4/sherpa-onnx-v2.0.4-linux-x64-shared.tar.bz2"
        runtime_sum="941e4d2617bd6cc7a57c0b5db13d1066cecaf1972c500e885bbfd754d441f4d0" ;;
    aarch64|arm64)
        runtime_url="v2.0.4/sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu.tar.bz2"
        runtime_sum="e17a7c8a8871863f7d6ea5521d33b1ac9700dbf5ee131772834fbe17a1eced4e" ;;
    *)
        echo "The speech engine is not available for $(uname -m); Hikari will take typed commands only."
        exit 0 ;;
esac

case "$stt" in
    moonshine-base-en)
        stt_url="asr-models/sherpa-onnx-moonshine-base-en-int8.tar.bz2"
        stt_sum="21870cecaa2e44e4e2bf63e02d1072bed183ccd10284871353bd9d24dad14e5e" ;;
    moonshine-tiny-en)
        stt_url="asr-models/sherpa-onnx-moonshine-tiny-en-int8.tar.bz2"
        stt_sum="d5fe6ec4334fef36255b2a4010412cad4c007e33103fec62fb5d17cad88086f2" ;;
    whisper-base.en)
        stt_url="asr-models/sherpa-onnx-whisper-base.en.tar.bz2"
        stt_sum="475bc7052ce299c007f6d5d5407ba8601f819a2867f6eecee510ed17df581542" ;;
    *)
        echo "get-voice.sh: unknown model $stt (choose moonshine-base-en, moonshine-tiny-en or whisper-base.en)" >&2
        exit 2 ;;
esac

kws_url="kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2"
kws_sum="f170013b4716e41b62b9bfd809687c207cef798ef9bc6534d524e17af9b6561a"
vad_url="asr-models/silero_vad.onnx"
vad_sum="9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6"
case "$tts" in
    alan|en_GB-alan-medium)
        tts_name="en_GB-alan-medium"
        tts_sum="a48d4017da0f77668b27bed63fe6e04dd64c6397e1fadad4f460efb0ef7c9012" ;;
    northern-male|en_GB-northern_english_male-medium)
        tts_name="en_GB-northern_english_male-medium"
        tts_sum="2bb2c1e709f58c11f17c693b3b38f500e110e7f54f2651774ec48b8d41f12c55" ;;
    ryan|en_US-ryan-medium)
        tts_name="en_US-ryan-medium"
        tts_sum="c546af78b6395b4e7c4ce1ed899438b64426a362f5d4ec5fecd090ded9ad7505" ;;
    alba|en_GB-alba-medium)
        tts_name="en_GB-alba-medium"
        tts_sum="fcd45962906933eec4431d3688f7d74aaac8713c87c6717f91fd3b23463aa1a1" ;;
    *)
        echo "get-voice.sh: unknown voice $tts (choose alan, northern-male, ryan or alba)" >&2
        exit 2 ;;
esac
tts_url="tts-models/vits-piper-$tts_name.tar.bz2"

if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fL --retry 3 --progress-bar -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
    fetch() { wget -q --show-progress -O "$2" "$1"; }
else
    echo "get-voice.sh: needs curl or wget to download the speech models" >&2
    exit 1
fi
if command -v sha256sum >/dev/null 2>&1; then
    sha256() { sha256sum "$1" | cut -d' ' -f1; }
else
    sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
fi
command -v bzip2 >/dev/null 2>&1 || { echo "get-voice.sh: needs bzip2 to unpack the models" >&2; exit 1; }

work="$(mktemp -d "${TMPDIR:-/tmp}/hikari-voice.XXXXXX")"
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM

# get NAME URL SUM: download into $work/NAME and check it.
get() {
    echo "Downloading $1..."
    fetch "$release/$2" "$work/$1"
    got="$(sha256 "$work/$1")"
    if [ "$got" != "$3" ]; then
        echo "get-voice.sh: $1 failed its checksum (expected $3, got $got); nothing was installed from it" >&2
        exit 1
    fi
}

# installed DIR SUM: true when DIR already holds this exact download.
installed() { [ -f "$1/.sha256" ] && [ "$(cat "$1/.sha256")" = "$2" ]; }
mark() { printf '%s\n' "$2" > "$1/.sha256"; }

# unpack NAME: extract $work/NAME into $work/NAME.d and print the top folder.
unpack() {
    mkdir -p "$work/$1.d"
    tar -xjf "$work/$1" -C "$work/$1.d"
    find "$work/$1.d" -mindepth 1 -maxdepth 1 -type d | head -n 1
}

# Replace DIR with the files staged in DIR.new, all at once.
swap() {
    rm -rf "$1.old"
    if [ -d "$1" ]; then mv "$1" "$1.old"; fi
    mv "$1.new" "$1"
    rm -rf "$1.old"
}

mkdir -p "$voice"

dest="$voice/runtime"
if ! installed "$dest" "$runtime_sum"; then
    get runtime.tar.bz2 "$runtime_url" "$runtime_sum"
    src="$(unpack runtime.tar.bz2)"
    rm -rf "$dest.new" && mkdir -p "$dest.new/lib"
    cp -P "$src"/lib/libsherpa-onnx-c-api.so "$src"/lib/libonnxruntime.so* "$dest.new/lib/"
    mark "$dest.new" "$runtime_sum"
    swap "$dest"
fi

dest="$voice/kws/gigaspeech-3.3M"
if ! installed "$dest" "$kws_sum"; then
    get kws.tar.bz2 "$kws_url" "$kws_sum"
    src="$(unpack kws.tar.bz2)"
    rm -rf "$dest.new" && mkdir -p "$dest.new"
    cp "$src"/*.int8.onnx "$src"/tokens.txt "$src"/bpe.model "$dest.new/"
    mark "$dest.new" "$kws_sum"
    mkdir -p "$voice/kws" && swap "$dest"
fi

dest="$voice/vad"
if ! installed "$dest" "$vad_sum"; then
    get silero_vad.onnx "$vad_url" "$vad_sum"
    rm -rf "$dest.new" && mkdir -p "$dest.new"
    cp "$work/silero_vad.onnx" "$dest.new/"
    mark "$dest.new" "$vad_sum"
    swap "$dest"
fi

dest="$voice/stt/$stt"
if ! installed "$dest" "$stt_sum"; then
    get stt.tar.bz2 "$stt_url" "$stt_sum"
    src="$(unpack stt.tar.bz2)"
    rm -rf "$dest.new" && mkdir -p "$dest.new"
    case "$stt" in
        whisper-*) cp "$src"/*.int8.onnx "$src"/*tokens.txt "$dest.new/" ;;
        *) cp "$src"/*.onnx "$src"/tokens.txt "$dest.new/" ;;
    esac
    mark "$dest.new" "$stt_sum"
    mkdir -p "$voice/stt" && swap "$dest"
fi

dest="$voice/tts/$tts_name"
if ! installed "$dest" "$tts_sum"; then
    get tts.tar.bz2 "$tts_url" "$tts_sum"
    src="$(unpack tts.tar.bz2)"
    rm -rf "$dest.new" && mkdir -p "$dest.new"
    cp -R "$src"/*.onnx "$src"/*.onnx.json "$src"/tokens.txt "$src"/espeak-ng-data "$dest.new/"
    [ -f "$src/MODEL_CARD" ] && cp "$src/MODEL_CARD" "$dest.new/"
    mark "$dest.new" "$tts_sum"
    mkdir -p "$voice/tts" && swap "$dest"
fi

echo "Speech models are in $voice"

# Piper voices need espeak-ng to turn text into speech sounds.
have_espeak() {
    if command -v ldconfig >/dev/null 2>&1 && ldconfig -p 2>/dev/null | grep -q 'libespeak-ng\.so\.1'; then
        return 0
    fi
    for d in /usr/lib /usr/lib64 /usr/lib/x86_64-linux-gnu /usr/lib/aarch64-linux-gnu /usr/local/lib; do
        [ -e "$d/libespeak-ng.so.1" ] && return 0
    done
    return 1
}
if ! have_espeak; then
    if command -v apt-get >/dev/null 2>&1; then cmd="sudo apt-get install -y libespeak-ng1"
    elif command -v dnf >/dev/null 2>&1; then cmd="sudo dnf install -y espeak-ng"
    elif command -v pacman >/dev/null 2>&1; then cmd="sudo pacman -S --needed espeak-ng"
    elif command -v zypper >/dev/null 2>&1; then cmd="sudo zypper install -y libespeak-ng1"
    elif command -v apk >/dev/null 2>&1; then cmd="sudo apk add espeak-ng"
    else cmd=""; fi
    echo
    echo "Hikari needs espeak-ng to speak (it is small and in every distro)."
    if [ -n "$cmd" ] && [ -t 0 ]; then
        printf 'Install it now with "%s"? [Y/n] ' "$cmd"
        read -r answer || answer="n"
        case "$answer" in
            ""|y|Y|yes|Yes) $cmd ;;
            *) echo "Skipped. Hikari will show its replies without speaking until espeak-ng is installed." ;;
        esac
    elif [ -n "$cmd" ]; then
        echo "Install it with: $cmd"
    else
        echo "Install espeak-ng with your package manager."
    fi
fi
