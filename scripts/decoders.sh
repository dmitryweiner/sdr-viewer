#!/usr/bin/env bash
# Builds the decoders Homebrew does not have — redsea (RDS), multimon-ng
# (POCSAG), AIS-catcher (AIS) — and puts the programs in ~/.local/bin,
# each at the version the app was tried with, checked by its commit. The
# rest come from Homebrew: `brew install rtl_433 direwolf sox`.
#
#   scripts/decoders.sh                       # all three
#   scripts/decoders.sh redsea                # one
#   scripts/decoders.sh --prefix /opt/local   # into /opt/local/bin
#
# What the build needs is installed with Homebrew when it is missing. The
# sources go to a temporary directory, removed after. Only what the app
# uses is built in: AIS-catcher without receivers, web pages and
# databases, multimon-ng without a window. Under a minute on an M-series Mac.
#
# On Linux install the packages first (see `need` below); it has not been
# tried there yet.
set -euo pipefail

prefix=$HOME/.local
wanted=()
while (($#)); do
  case $1 in
    --prefix) prefix=${2:?--prefix wants a directory}; shift 2 ;;
    redsea | multimon-ng | AIS-catcher) wanted+=("$1"); shift ;;
    *) echo "usage: decoders.sh [--prefix DIR] [redsea|multimon-ng|AIS-catcher]..." >&2; exit 2 ;;
  esac
done
((${#wanted[@]})) || wanted=(redsea multimon-ng AIS-catcher)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# need FORMULA...: installed with Homebrew if missing.
need() {
  if ! command -v brew > /dev/null; then
    echo "no Homebrew here: these must be installed already: $*" >&2
    return
  fi
  local formula
  for formula in "$@"; do
    brew list --versions "$formula" > /dev/null || brew install "$formula"
  done
}

# fetch URL TAG COMMIT: the sources of the tag, in $work/src, refused when
# the tag is no longer that commit.
fetch() {
  rm -rf "$work/src" "$work/build"
  git -c advice.detachedHead=false clone --quiet --depth 1 --branch "$2" "$1" "$work/src"
  local got
  got=$(git -C "$work/src" rev-parse HEAD)
  [[ $got == "$3" ]] || { echo "$1: $2 is $got, not $3" >&2; exit 1; }
}

put() {
  mkdir -p "$prefix/bin"
  install -m 755 "$1" "$prefix/bin/$2"
  echo "installed $prefix/bin/$2"
}

build_redsea() {
  need meson ninja pkgconf libsndfile liquid-dsp nlohmann-json
  fetch https://github.com/windytan/redsea.git v1.3.1 \
    4cc27df9939798e800c4ff7cb484be6d9bf68b4d
  meson setup --buildtype release "$work/build" "$work/src"
  meson compile -C "$work/build"
  put "$work/build/redsea" redsea
}

build_multimon-ng() {
  need cmake
  fetch https://github.com/EliasOenal/multimon-ng.git 1.6.2 \
    0722194b7739748e49f18ac1fc76f236d4ca390d
  cmake -S "$work/src" -B "$work/build" -DCMAKE_BUILD_TYPE=Release \
    -DX11_SUPPORT=OFF -DPULSE_AUDIO_SUPPORT=OFF -DSDL3_SCOPE=OFF -DBUILD_GEN_NG=OFF
  cmake --build "$work/build" --parallel
  put "$work/build/multimon-ng" multimon-ng
}

build_AIS-catcher() {
  need cmake
  fetch https://github.com/jvde-github/AIS-catcher.git v0.70 \
    8833c64b3da0c42e9a724b9bd13eaab2fffadcca
  local off=()
  local option
  for option in RTLSDR AIRSPY SDRPLAY AIRSPYHF HACKRF HYDRASDR SOXR ZLIB \
    SAMPLERATE ZMQ PSQL SQLITE OPENSSL NMEA2000 WEBVIEWER; do
    off+=("-D$option=OFF")
  done
  cmake -S "$work/src" -B "$work/build" -DCMAKE_BUILD_TYPE=Release "${off[@]}"
  cmake --build "$work/build" --parallel
  put "$work/build/AIS-catcher" AIS-catcher
}

for decoder in "${wanted[@]}"; do
  echo "== $decoder"
  "build_$decoder"
done

case :$PATH: in
  *":$prefix/bin:"*) ;;
  *) echo "add $prefix/bin to the PATH: the app looks for the decoders there" ;;
esac
