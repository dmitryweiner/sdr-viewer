#!/bin/sh
# For the user's uConsole with the HackerGadgets AIO V2 board
# (docs/hardware.md, section 7): switches the GPS and gpsd on and off.
# Runs on the device, as root for on and off.
#
#   sudo ./gps.sh on       # power, gpsd; waits for the module's first report
#   sudo ./gps.sh off      # gpsd stopped, GPS power off
#   ./gps.sh status        # power, gpsd, the fix and the satellites
#
# `on` powers the module (GPIO 27: after a boot nothing drives it) and
# (re)starts gpsd, which reads /dev/ttyS0 at 9600 baud (DEVICES in
# /etc/default/gpsd; the kernel's console is off that port since
# 2026-12-06), read-only (`-b`): the module answers u-blox's binary
# protocol in part, and gpsd switched to it loses the satellites. gpsd is
# not started at boot; its socket is, and a client's connection starts
# it, harmless with the power off; `off` stops both. Prints the
# state at the end; `on` exits 1 if gpsd brought no report of the module
# within 10 s. `status` asks gpsd only when it runs, so it never starts
# it. Without root `on` and `off` change nothing and say so.
set -u
GPS_POWER_PIN=27

running() { [ "$(systemctl is-active gpsd)" = active ]; }

# gpsd's reports for about $1 seconds, one JSON object a line, and the
# module's NMEA sentences between them.
reports() { timeout "$1" gpspipe -w -r 2>/dev/null; }

# How many satellites the GSV sentences of REPORTS give a signal level:
# heard, though gpsd lists none before it knows where they are.
heard() {
  printf '%s\n' "$1" | grep '^\$..GSV' |
    awk -F'[,*]' '{ for (i = 5; i + 3 <= NF; i += 4) if ($(i + 3) != "") print substr($1, 2, 2) $i }' |
    sort -u | wc -l
}

# A field's value in the last report of a class that has it:
# field CLASS NAME REPORTS.
field() {
  printf '%s\n' "$3" | grep "\"class\":\"$1\"" | grep "\"$2\":" | tail -1 |
    sed -n "s/.*\"$2\":\"\{0,1\}\([^,\"}]*\).*/\1/p"
}

status() {
  echo "power: $(pinctrl get $GPS_POWER_PIN | sed 's/.*| \([a-z-]*\).*/\1/')"
  if ! running; then
    echo "gpsd: $(systemctl is-active gpsd)"
    return
  fi
  echo "gpsd: active"
  got=$(reports 4)
  case "$(field TPV mode "$got")" in
  3) fix=3D ;;
  2) fix=2D ;;
  "") fix="no report" ;;
  *) fix=none ;;
  esac
  case $fix in
  2D | 3D)
    echo "fix: $fix $(field TPV lat "$got") $(field TPV lon "$got")" \
      "alt $(field TPV altMSL "$got") m"
    ;;
  *) echo "fix: $fix" ;;
  esac
  time=$(field TPV time "$got")
  echo "time: ${time:-none}"
  used=$(field SKY uSat "$got")
  echo "satellites: ${used:-0} used, $(heard "$got") heard"
}

as_root() {
  if [ "$(id -u)" -ne 0 ]; then
    echo "$0 $1: needs root — sudo $0 $1" >&2
    exit 1
  fi
}

case "${1:-}" in
on)
  as_root on
  pinctrl set $GPS_POWER_PIN op dh
  systemctl restart gpsd
  if ! reports 10 | grep -q '"class":"TPV"'; then
    echo "no report from the GPS through gpsd in 10 s" >&2
    status
    exit 1
  fi
  status
  ;;
off)
  as_root off
  systemctl stop gpsd.socket gpsd
  pinctrl set $GPS_POWER_PIN op dl
  status
  ;;
status)
  status
  ;;
*)
  echo "usage: $0 on|off|status" >&2
  exit 2
  ;;
esac
