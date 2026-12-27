#!/usr/bin/env python3
"""A stand-in gpsd, for checks without a GPS: listens on 127.0.0.1:PORT
and tells every client that asks (`?WATCH`) a TPV and a SKY a second, as
gpsd 3.25 does — a 3D fix at --at LAT,LON of 7 satellites of 11, the
time the clock's, or --ahead SECS ahead of it (as if this machine's
clock were behind) — or, with --no-fix, the time alone. Python 3 alone.

    scripts/fake-gpsd.py [--port 2948] [--at 40.74,-73.99] [--ahead 0] [--no-fix]
    cargo run --release -- --demo --gps localhost:2948 --center 1090M
    scripts/fake-gpsd.py --ahead 691200    # a clock eight days behind

The generator's aircraft (DEMO1, at 1090 MHz) is over 40.75 N 73.98 W,
New York, and its APRS station (N0CALL-9, at 144.8 MHz) at 40.725 N
74.0 W: the default place is some 1.4 km from the one and 1.9 km from
the other.
"""
import argparse
import json
import socket
import threading
import time
from datetime import datetime, timedelta, timezone


def reports(place, fix, ahead):
    now = datetime.now(timezone.utc) + timedelta(seconds=ahead)
    tpv = {
        "class": "TPV",
        "device": "/dev/fake",
        "mode": 3 if fix else 1,
        "time": now.strftime("%Y-%m-%dT%H:%M:%S.") + f"{now.microsecond // 1000:03d}Z",
    }
    sky = {"class": "SKY", "device": "/dev/fake", "hdop": 1.4}
    if fix:
        tpv.update(lat=place[0], lon=place[1], altHAE=120.0, altMSL=100.0)
        sky.update(nSat=11, uSat=7)
    return [tpv, sky]


def serve(client, place, fix, ahead):
    with client:
        client.sendall(b'{"class":"VERSION","release":"3.25","rev":"fake"}\n')
        client.settimeout(5)
        if b"?WATCH" not in client.recv(1024):
            return
        while True:
            lines = "".join(json.dumps(r) + "\n" for r in reports(place, fix, ahead))
            client.sendall(lines.encode())
            time.sleep(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--port", type=int, default=2948)
    parser.add_argument("--at", default="40.74,-73.99", help="LAT,LON in degrees")
    parser.add_argument("--no-fix", action="store_true", help="the time alone")
    parser.add_argument("--ahead", type=float, default=0, help="seconds the time is ahead")
    args = parser.parse_args()
    place = tuple(float(part) for part in args.at.split(","))
    with socket.create_server(("127.0.0.1", args.port)) as server:
        print(f"fake gpsd on 127.0.0.1:{args.port}", flush=True)
        while True:
            client, _ = server.accept()
            # Its own client each, not the loop's latest.
            threading.Thread(
                target=_quietly,
                args=(serve, client, place, not args.no_fix, args.ahead),
                daemon=True,
            ).start()


def _quietly(serve, *args):
    """A client that goes is no error."""
    try:
        serve(*args)
    except OSError:
        pass


if __name__ == "__main__":
    main()
