#!/usr/bin/env bash
# The .deb of the app for a target, from its release build already made:
# `cargo deb` with the package's metadata (crates/sdr-viewer/Cargo.toml).
# CI runs it for amd64 and arm64; it needs cargo-deb (`cargo install
# cargo-deb`) and prints the package's path.
#
# The version is scripts/version.sh's.
#
#   cargo build --release --target aarch64-unknown-linux-musl
#   scripts/deb.sh aarch64-unknown-linux-musl
#   → target/debian/sdr-viewer_0.1.0~git…-1_arm64.deb
#
# Elsewhere than Linux the binary is packed as it is (`--no-strip`): the
# host's `strip` does not know the target's.
set -euo pipefail
TARGET=${1:?usage: deb.sh TARGET}
cd "$(dirname "$0")/.."

version=$(scripts/version.sh)

strip=()
[[ $(uname -s) == Linux ]] || strip=(--no-strip)
cargo deb -p sdr-viewer --no-build --target "$TARGET" \
  --deb-version "$version-1" ${strip[@]+"${strip[@]}"} | tail -1
