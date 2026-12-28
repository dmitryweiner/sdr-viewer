#!/usr/bin/env bash
# The archive of the app for Windows (x86-64), from its release build
# already made there: the program, decoders.ps1, README and the license.
# For Git Bash on Windows, with 7-Zip on the PATH (CI's runner has both).
# CI makes it on every run and puts it in the release; prints its path.
# The version is scripts/version.sh's.
#
#   cargo build --release && scripts/windows-archive.sh
#   → target/windows/sdr-viewer_1.0.1_windows-x64.zip
set -euo pipefail
cd "$(dirname "$0")/.."

name=sdr-viewer_$(scripts/version.sh)_windows-x64
out=target/windows
rm -rf "${out:?}/$name" "$out/$name.zip"
mkdir -p "$out/$name"
cp target/release/sdr-viewer.exe scripts/decoders.ps1 README.md LICENSE "$out/$name/"
# .cargo/config.toml puts the C runtime in.
if grep -qi 'vcruntime140' "$out/$name/sdr-viewer.exe"; then
  echo "the program needs Visual C++'s redistributable" >&2
  exit 1
fi
(cd "$out" && 7z a -tzip -bso0 "$name.zip" "$name")
echo "$out/$name.zip"
