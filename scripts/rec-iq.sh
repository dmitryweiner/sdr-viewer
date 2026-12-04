#!/bin/sh
# Records the RTL-SDR's samples with rtl_sdr on the user's uConsole: the
# hub at 480M for as long as it records (the built-in keyboard and
# trackball are dead meanwhile), then back to 12M. cu8 at 2.4 MS/s, what
# the app (`sdr-viewer FILE --rate 2.4M --center FREQ`) and the tests read.
# Needs scripts/hub-speed.sh installed as /usr/local/sbin/sdr-hub-speed.
#
#   ./rec-iq.sh FREQ GAIN SECS FILE
#   ./rec-iq.sh 162M 40 60 air-162-60s.cu8
#
# Centred on a signal, the receiver's own spike at the middle lies on it:
# record a little beside it (as for the tyres at 434.2 MHz). SDR and LoRa
# are never used together: it refuses while meshtasticd runs.
set -e
if systemctl -q is-active meshtasticd; then
  echo "meshtasticd is running: stop it first (lora.sh off)" >&2
  exit 1
fi
sudo -n /usr/local/sbin/sdr-hub-speed high --while-pid $$ >&2
exec rtl_sdr -f "$1" -s 2400000 -g "$2" -n $(($3 * 2400000)) "$4"
