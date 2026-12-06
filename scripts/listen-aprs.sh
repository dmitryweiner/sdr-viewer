#!/bin/sh
# Listens to APRS on the user's uConsole with rtl_fm and direwolf, the
# hub at 480M meanwhile (the built-in keyboard is dead), then back to
# 12M: every packet decoded, as direwolf's monitored line and its log's
# CSV line, goes to OUT. rtl_fm tunes a quarter of its rate beside FREQ,
# so the receiver's spike is not on the channel. With --pocsag, pagers
# instead: rtl_fm at 22 050 S/s into multimon-ng (POCSAG 512, 1200,
# 2400 and FLEX), each page with the time it came.
# Needs rtl-sdr, direwolf (or multimon-ng) and
# /usr/local/sbin/sdr-hub-speed.
#
#   ./listen-aprs.sh [--pocsag] FREQ GAIN SECS OUT
#   ./listen-aprs.sh 144.8M 40 1800 aprs-30min.txt
#   ./listen-aprs.sh --pocsag 166.35M 30 1800 pocsag-30min.txt
#
# SDR and LoRa are never used together: it refuses while meshtasticd runs.
set -e
POCSAG=
if [ "$1" = --pocsag ]; then
  POCSAG=1
  shift
fi
if systemctl -q is-active meshtasticd; then
  echo "meshtasticd is running: stop it first (lora.sh off)" >&2
  exit 1
fi
if [ -n "$POCSAG" ]; then
  sudo -n /usr/local/sbin/sdr-hub-speed high --while-pid $$ >&2
  exec sh -c "timeout -k 10 -s INT $3 rtl_fm -f $1 -M fm -s 22050 -g $2 -E dc - 2>/dev/null \
    | multimon-ng -t raw -q --timestamp -a POCSAG512 -a POCSAG1200 -a POCSAG2400 -a FLEX - >$4 2>&1"
fi
# direwolf keeps 99 characters of its configuration's name: mktemp's is
# short.
CONF=$(mktemp)
printf 'ADEVICE - null\nAGWPORT 0\nKISSPORT 0\nLOGFILE /dev/stdout\n' >"$CONF"
sudo -n /usr/local/sbin/sdr-hub-speed high --while-pid $$ >&2
exec sh -c "timeout -k 10 -s INT $3 rtl_fm -f $1 -M fm -s 24000 -g $2 -E dc - 2>/dev/null \
  | direwolf -c $CONF -r 24000 -t 0 -q hd -a 0 - >$4 2>&1; rm -f $CONF"
