#!/bin/sh
# Listens to APRS on the user's uConsole with rtl_fm and direwolf, the
# hub at 480M meanwhile (the built-in keyboard is dead), then back to
# 12M: every packet decoded, as direwolf's monitored line and its log's
# CSV line, goes to OUT. rtl_fm tunes a quarter of its rate beside FREQ,
# so the receiver's spike is not on the channel.
# Needs rtl-sdr, direwolf and /usr/local/sbin/sdr-hub-speed.
#
#   ./listen-aprs.sh FREQ GAIN SECS OUT
#   ./listen-aprs.sh 144.8M 40 1800 aprs-30min.txt
#
# SDR and LoRa are never used together: it refuses while meshtasticd runs.
set -e
if systemctl -q is-active meshtasticd; then
  echo "meshtasticd is running: stop it first (lora.sh off)" >&2
  exit 1
fi
# direwolf keeps 99 characters of its configuration's name: mktemp's is
# short.
CONF=$(mktemp)
printf 'ADEVICE - null\nAGWPORT 0\nKISSPORT 0\nLOGFILE /dev/stdout\n' >"$CONF"
sudo -n /usr/local/sbin/sdr-hub-speed high --while-pid $$ >&2
exec sh -c "timeout -k 10 -s INT $3 rtl_fm -f $1 -M fm -s 24000 -g $2 -E dc - 2>/dev/null \
  | direwolf -c $CONF -r 24000 -t 0 -q hd -a 0 - >$4 2>&1; rm -f $CONF"
