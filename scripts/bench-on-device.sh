#!/bin/sh
# Runs a crate's benchmarks (the ignored tests named bench_…) on the user's
# uConsole: the Mac's numbers do not scale to the CM4's Cortex-A72. Builds
# the crate's tests here for aarch64-unknown-linux-musl, linked by
# rust-lld (no cross toolchain needed: `rustup target add
# aarch64-unknown-linux-musl` once), copies the binary to
# ~/sdr-viewer-check/ on the device and runs it there. Needs no receiver:
# the hub and the keyboard are not touched.
#
#   scripts/bench-on-device.sh sdr-dsp bench_downconverter
#   scripts/bench-on-device.sh sdr-decode bench_bridge
#   DEVICE=dmw@192.168.1.246 scripts/bench-on-device.sh CRATE [FILTER]
#
# The bench of the bridge runs `cat` in place of rtl_433, which needs no
# installing. Runs a bench twice: the first run of a cold core is slow.
set -eu
CRATE=${1:?usage: bench-on-device.sh CRATE [FILTER]}
FILTER=${2:-bench_}
DEVICE=${DEVICE:-dmw@192.168.1.246}
TARGET=aarch64-unknown-linux-musl
DIR=$(cd "$(dirname "$0")/.." && pwd)
export CARGO_TARGET_DIR="$DIR/target/bench-on-device"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
NAME=$(echo "$CRATE" | tr - _)
BIN=$(cargo test --release --no-run --target "$TARGET" -p "$CRATE" \
    --manifest-path "$DIR/Cargo.toml" --message-format json 2>/dev/null |
    python3 -c '
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("profile", {}).get("test") and msg.get("executable") \
            and msg["target"]["name"] == sys.argv[1]:
        print(msg["executable"])
' "$NAME" | head -1)
[ -n "$BIN" ] || { echo "no test binary of $CRATE for $TARGET" >&2; exit 1; }
scp -q "$BIN" "$DEVICE:sdr-viewer-check/bench-$CRATE"
ssh "$DEVICE" "cd ~/sdr-viewer-check && for run in 1 2; do \
    timeout -s KILL 300 ./bench-$CRATE --ignored --nocapture $FILTER 2>&1 | \
    grep -E 'ns/|%' ; done; rm -f bench-$CRATE"
