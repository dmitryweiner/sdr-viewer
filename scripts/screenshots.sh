#!/usr/bin/env bash
# The README's screenshots: the release binary in a real terminal
# recorded by VHS (charmbracelet/vhs, with ttyd and ffmpeg: `brew install
# ttyd`, and `brew install --ignore-dependencies vhs` beside a tap's
# ffmpeg — without it brew upgrades libraries that ffmpeg links), each
# screen saved as a PNG in docs/screenshots/.
#
# Four sessions: one on 433.92 MHz for the spectrum, the
# periodicity, the density and the log — on a recording when one is
# given (a `cu8` at 2.4 MS/s centred there, looped: the device's
# `capture-433.cu8`, a frequency hopper on 66 channels, makes the
# busiest pictures), else on the generator; one on a band with voices
# and Morse on it for the channel strip (made by a Mac's `say` and
# scripts/make-air.py, which needs numpy); one sweeping the generator
# for the panorama; one on the generator's aircraft for screen 8 (ADS-B)
# and its map (`v`), with the made-up traffic of scripts/fake-traffic.py
# in its database and scripts/fake-gpsd.py beside it, so the rows tell
# distances (all of it over New York). Nothing of the
# user's is touched: the database, the channels, the alerts and the
# samples go to a temporary directory. No person: the mesh's screen is
# left out, its nodes are people's.
#
#   ./scripts/screenshots.sh [--recording capture-433.cu8]   # all, ~3 min
#   ./scripts/screenshots.sh decoders   # one session: main, strip, panorama, decoders
set -euo pipefail

recording=""
if [[ ${1:-} == --recording ]]; then
    recording="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
    shift 2
fi
cd "$(dirname "$0")/.."
root=$(pwd)
which="${1:-all}"
out="$root/docs/screenshots"
mkdir -p "$out"
cargo build --release --quiet
tmp=$(mktemp -d)
trap 'kill "${gps:-}" 2>/dev/null || true; rm -rf "$tmp"' EXIT

# What every tape begins with: the look, and the app started out of sight.
header() {
    cat <<TAPE
Output "$tmp/$1.gif"
Set Shell bash
Set FontSize 15
Set Width 1600
Set Height 940
Set Padding 14
Set Margin 24
Set MarginFill "#5b6ee1"
Set WindowBar Colorful
Set BorderRadius 10
Set TypingSpeed 0
Hide
Type "cd '$root' && clear && target/release/sdr-viewer --db '$tmp/$1.db' --channels '$tmp/$1.toml' --alerts '$tmp/$1-alerts.toml' --iq-dir '$tmp/iq' $2"
Enter
TAPE
}

main_tape() {
    if [[ -n $recording ]]; then
        header main "'$recording' --rate 2.4M --center 433.92M --loop --no-gps"
    else
        header main "--demo --no-gps"
    fi
    cat <<TAPE
Sleep 40s
Show
Screenshot "$out/spectrum.png"
Type "3"
Down
Sleep 1s
Screenshot "$out/periodicity.png"
Escape
Type "4"
Sleep 1s
Screenshot "$out/density.png"
Type "5"
Down
Down
Down
Sleep 2s
Screenshot "$out/log.png"
Hide
Type "q"
Sleep 1s
TAPE
}

strip_tape() {
    header strip "'$tmp/two-metres.cu8' --rate 2.4M --center 144.7M --loop --no-gps --no-rtl433"
    cat <<TAPE
Type "2"
Sleep 40s
Down
Down
Sleep 1s
Show
Screenshot "$out/channels.png"
Hide
Type "q"
Sleep 1s
TAPE
}

panorama_tape() {
    header panorama "--demo --no-gps --sweep 430M-440M"
    cat <<TAPE
Type "7"
Sleep 12s
Show
Screenshot "$out/panorama.png"
Hide
Type "q"
Sleep 1s
TAPE
}

decoders_tape() {
    header decoders "--demo --center 1090M --gps localhost:2948"
    cat <<TAPE
Sleep 4s
Type "8"
Type "+"
Sleep 1s
Show
Screenshot "$out/decoders.png"
Type "v"
Sleep 1s
Screenshot "$out/map.png"
Hide
Type "q"
Sleep 1s
TAPE
}

if [[ $which == all || $which == main ]]; then
    main_tape >"$tmp/main.tape"
    vhs "$tmp/main.tape"
fi
if [[ $which == all || $which == strip ]]; then
    say -o "$tmp/speech.wav" --data-format=LEI16@24000 \
        "Good evening, the signal is strong here. The antenna is on the roof, and the wind is light. Over."
    python3 scripts/make-air.py "$tmp/speech.wav" "$tmp/two-metres.cu8" \
        cw:-650k:25 usb:-400k:25 usb:-368k:18 nfm:500k:30 nfm:725k:20 nfm:900k:35
    strip_tape >"$tmp/strip.tape"
    vhs "$tmp/strip.tape"
fi
if [[ $which == all || $which == panorama ]]; then
    panorama_tape >"$tmp/panorama.tape"
    vhs "$tmp/panorama.tape"
fi
if [[ $which == all || $which == decoders ]]; then
    python3 scripts/fake-gpsd.py --port 2948 >/dev/null 2>&1 &
    gps=$!
    # The app makes the database, then the traffic goes into it.
    python3 scripts/smoke.py --keys 8 --secs 2 -- --demo --no-gps --no-channels --no-alerts \
        --db "$tmp/decoders.db" >/dev/null
    python3 scripts/fake-traffic.py "$tmp/decoders.db"
    decoders_tape >"$tmp/decoders.tape"
    vhs "$tmp/decoders.tape"
fi
ls -la "$out"
