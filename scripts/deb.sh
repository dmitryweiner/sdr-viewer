#!/usr/bin/env bash
# The .deb of the app for a target, from its release build already made:
# `cargo deb` with the package's metadata (crates/sdr-viewer/Cargo.toml).
# CI runs it for amd64 and arm64; it needs cargo-deb (`cargo install
# cargo-deb`) and prints the package's path.
#
# The version: on a tag vX.Y.Z, which must be the crate's version, X.Y.Z;
# else the crate's version ~git, the commit's time (UTC) and the commit —
# 0.1.0~git20261217153000.2ba2adb — which is below the release it leads
# to and above the builds before it. So after a release the crate's
# version is raised at once.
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

id=$(cargo pkgid -p sdr-viewer)
crate=${id##*[#@]}
if [[ ${GITHUB_REF_TYPE:-} == tag ]]; then
  tag=$GITHUB_REF_NAME
else
  tag=$(git tag --points-at HEAD --list 'v*' | head -1)
fi
if [[ -n $tag ]]; then
  [[ $tag == "v$crate" ]] || {
    echo "the tag $tag is not the crate's version $crate" >&2
    exit 1
  }
  version=$crate
else
  when=$(TZ=UTC git log -1 --format=%cd --date=format-local:%Y%m%d%H%M%S)
  version="$crate~git$when.$(git rev-parse --short=7 HEAD)"
fi

strip=()
[[ $(uname -s) == Linux ]] || strip=(--no-strip)
cargo deb -p sdr-viewer --no-build --target "$TARGET" \
  --deb-version "$version-1" ${strip[@]+"${strip[@]}"} | tail -1
