#!/usr/bin/env bash
# The version of a package of this commit, for deb.sh and mac-archive.sh:
# on a tag vX.Y.Z, which must be the crate's version, X.Y.Z; else the
# crate's version ~git, the commit's time (UTC) and the commit —
# 0.1.0~git20261217153000.2ba2adb — which for Debian is below the release
# it leads to and above the builds before it. So after a release the
# crate's version is raised at once.
#
#   scripts/version.sh        → 0.1.1~git20261227090000.7ea0269
set -euo pipefail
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
  echo "$crate"
else
  when=$(TZ=UTC git log -1 --format=%cd --date=format-local:%Y%m%d%H%M%S)
  echo "$crate~git$when.$(git rev-parse --short=7 HEAD)"
fi
