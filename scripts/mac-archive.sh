#!/usr/bin/env bash
# The archive of the app for a Mac with Apple silicon, from its release
# build already made: the binary, decoders.sh, README and the license.
# CI makes it on every run and puts it in the release; prints its path.
# The version is scripts/version.sh's.
#
#   cargo build --release && scripts/mac-archive.sh
#   → target/mac/sdr-viewer_0.1.2_macos-arm64.tar.gz
#
# The binary has the signature every Apple silicon binary needs to run
# (ad hoc, no developer's name), so a Mac refuses one downloaded with a
# browser until its quarantine is taken off: README's "Install" tells.
set -euo pipefail
cd "$(dirname "$0")/.."

name=sdr-viewer_$(scripts/version.sh)_macos-arm64
out=target/mac
rm -rf "${out:?}/$name"
mkdir -p "$out/$name"
cp target/release/sdr-viewer scripts/decoders.sh README.md LICENSE "$out/$name/"
strip "$out/$name/sdr-viewer"
# `strip` signs again what the linker signed; this proves it.
codesign --verify "$out/$name/sdr-viewer"
[[ $(lipo -archs "$out/$name/sdr-viewer") == arm64 ]] || {
  echo "not an Apple silicon binary" >&2
  exit 1
}
tar -czf "$out/$name.tar.gz" -C "$out" "$name"
echo "$out/$name.tar.gz"
