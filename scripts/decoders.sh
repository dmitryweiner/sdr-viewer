#!/usr/bin/env bash
# Builds the decoders the system's own archive does not have — redsea
# (RDS), AIS-catcher (AIS), rs41mod (radiosondes), acarsdec (ACARS) and
# dumpvdl2 (VDL Mode 2), and for a Mac multimon-ng (POCSAG) — and puts the programs in ~/.local/bin, each at the version the app was tried
# with, checked by its commit. The rest are packages: `brew install
# rtl_433 direwolf sox`; on Debian and Ubuntu the app's .deb brings them.
#
#   scripts/decoders.sh                       # all the system needs
#   scripts/decoders.sh redsea                # one
#   scripts/decoders.sh --prefix /opt/local   # into /opt/local/bin
#
# What the build needs is installed when it is missing: with Homebrew, or
# with apt (sudo asks for the password). The sources go to a temporary
# directory, removed after. Only what the app uses is built in:
# AIS-catcher without receivers, web pages and databases, multimon-ng
# without a window. Under a minute on an M-series Mac; an old netbook
# takes much longer.
set -euo pipefail

prefix=$HOME/.local
wanted=()
while (($#)); do
  case $1 in
    --prefix) prefix=${2:?--prefix wants a directory}; shift 2 ;;
    redsea | multimon-ng | AIS-catcher | rs41mod | acarsdec | dumpvdl2) wanted+=("$1"); shift ;;
    *) echo "usage: decoders.sh [--prefix DIR] [redsea|multimon-ng|AIS-catcher|rs41mod|acarsdec|dumpvdl2]..." >&2; exit 2 ;;
  esac
done
if ((${#wanted[@]} == 0)); then
  wanted=(redsea AIS-catcher rs41mod acarsdec dumpvdl2)
  # Debian has multimon-ng.
  command -v apt-get > /dev/null || wanted+=(multimon-ng)
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# need "FORMULA..." "PACKAGE...": installed if missing, with Homebrew or
# with apt.
need() {
  local missing=() name
  if command -v brew > /dev/null; then
    for name in $1; do
      brew list --versions "$name" > /dev/null || missing+=("$name")
    done
    ((${#missing[@]} == 0)) || brew install "${missing[@]}"
  elif command -v apt-get > /dev/null; then
    for name in $2; do
      dpkg-query -W -f '${Status}' "$name" 2> /dev/null | grep -q 'ok installed' ||
        missing+=("$name")
    done
    ((${#missing[@]} == 0)) || sudo apt-get install -y "${missing[@]}"
  else
    echo "neither Homebrew nor apt here: the build needs $1" >&2
  fi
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

# fetch_commit URL COMMIT: the same of a project that tags no versions.
fetch_commit() {
  rm -rf "$work/src" "$work/build"
  git init --quiet "$work/src"
  git -C "$work/src" fetch --quiet --depth 1 "$1" "$2"
  git -C "$work/src" -c advice.detachedHead=false checkout --quiet FETCH_HEAD
}

put() {
  mkdir -p "$prefix/bin"
  install -m 755 "$1" "$prefix/bin/$2"
  echo "installed $prefix/bin/$2"
}

build_redsea() {
  need "meson ninja pkgconf libsndfile liquid-dsp nlohmann-json" \
    "git g++ meson ninja-build pkgconf libsndfile1-dev libliquid-dev nlohmann-json3-dev"
  fetch https://github.com/windytan/redsea.git v1.3.1 \
    4cc27df9939798e800c4ff7cb484be6d9bf68b4d
  meson setup --buildtype release "$work/build" "$work/src"
  meson compile -C "$work/build"
  put "$work/build/redsea" redsea
}

build_multimon-ng() {
  need "cmake" "git g++ cmake"
  fetch https://github.com/EliasOenal/multimon-ng.git 1.6.2 \
    0722194b7739748e49f18ac1fc76f236d4ca390d
  cmake -S "$work/src" -B "$work/build" -DCMAKE_BUILD_TYPE=Release \
    -DX11_SUPPORT=OFF -DPULSE_AUDIO_SUPPORT=OFF -DSDL3_SCOPE=OFF -DBUILD_GEN_NG=OFF
  cmake --build "$work/build" --parallel
  put "$work/build/multimon-ng" multimon-ng
}

build_AIS-catcher() {
  need "cmake" "git g++ cmake"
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

build_rs41mod() {
  need "" "git gcc make libc6-dev"
  fetch_commit https://github.com/rs1729/RS.git a69621005be4ffc174ca7ae172c9183661097f2a
  make -C "$work/src/demod/mod" rs41mod
  put "$work/src/demod/mod/rs41mod" rs41mod
}

# libacars reads what is inside an ACARS message, and puts a long one's
# parts together: a library of its own, linked into the decoder.
build_libacars() {
  [[ -d $work/libacars ]] && return
  fetch https://github.com/szpajder/libacars.git v2.2.3 \
    88402846bd0521627503e13c7c69e513f37979a0
  cmake -S "$work/src" -B "$work/build" -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_INSTALL_PREFIX="$work/libacars" -DCMAKE_INSTALL_LIBDIR=lib \
    -DZLIB=OFF -DLIBXML2=OFF -DJANSSON=OFF
  cmake --build "$work/build" --parallel
  cmake --install "$work/build"
  # The static one in place of the shared, which would have to stay.
  find "$work/libacars/lib" \( -name '*.so*' -o -name '*.dylib' \) -delete
  cp "$work/build/libacars/libacars-2.a" "$work/libacars/lib/"
}

build_acarsdec() {
  need "cmake pkgconf cjson" "git gcc cmake pkgconf libcjson-dev"
  build_libacars
  fetch https://github.com/f00b4r0/acarsdec.git v4.7 \
    4f0e5541240f930bc3b5d206e8a4033391120a5d
  PKG_CONFIG_PATH=$work/libacars/lib/pkgconfig \
    cmake -S "$work/src" -B "$work/build" -DCMAKE_BUILD_TYPE=Release \
    -DRTLSDR=OFF -DSOAPYSDR=OFF -DAIRSPY=OFF -DSDRPLAY=OFF -DSNDFILE=OFF \
    -DALSA=OFF -DMQTT=OFF -DCMAKE_C_STANDARD_LIBRARIES=-lm
  cmake --build "$work/build" --parallel
  put "$work/build/acarsdec" acarsdec
}

build_dumpvdl2() {
  need "cmake pkgconf glib" "git gcc cmake pkgconf libglib2.0-dev"
  build_libacars
  fetch https://github.com/szpajder/dumpvdl2.git v2.7.0 \
    686e87f2294ef6275855ba7364bd4bb9a0f8f56a
  local off=()
  local option
  for option in RTLSDR MIRISDR SDRPLAY SDRPLAY3 SOAPYSDR ZMQ ETSY_STATSD SQLITE; do
    off+=("-D$option=OFF")
  done
  PKG_CONFIG_PATH=$work/libacars/lib/pkgconfig \
    cmake -S "$work/src" -B "$work/build" -DCMAKE_BUILD_TYPE=Release \
    "${off[@]}" -DCMAKE_C_STANDARD_LIBRARIES=-lm
  cmake --build "$work/build" --parallel
  put "$work/build/src/dumpvdl2" dumpvdl2
}

for decoder in "${wanted[@]}"; do
  echo "== $decoder"
  "build_$decoder"
done

case :$PATH: in
  *":$prefix/bin:"*) ;;
  *) echo "add $prefix/bin to the PATH: the app looks for the decoders there" ;;
esac
