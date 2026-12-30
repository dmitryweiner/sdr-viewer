#!/usr/bin/env python3
"""Aircraft and ships that were never there, for the map of screen 8.

Writes into a check's database what ADS-B and AIS would have told of a few
made-up aircraft and ships over New York — where the generator's own
aircraft is — up to this moment, so that the map has vectors, colours of
altitude and trails to show without a receiver: a climb, a cruise with a
gap in what was heard, a landing; a ship under way, one at anchor, one
leaving. The database is one the app made (run it once with `--db`); the
user's own `events.db` is refused. Python 3 alone.

    scripts/smoke.py --keys 8 --secs 3 -- --demo --db test.db --no-channels --no-alerts
    scripts/fake-traffic.py test.db
    target/release/sdr-viewer --demo --center 1090M --db test.db   # 8, v
    # the ships: --center 162M
"""

import argparse
import json
import math
import pathlib
import sqlite3
import sys
import time

KM_A_DEGREE = 111.195
KM_H_A_KNOT = 1.852
METRES_A_FOOT = 0.3048

# id, name, latitude, longitude, km/h, course at first and at the end,
# minutes, seconds between positions, metres at first and at the end,
# minutes from and to which nothing was heard.
AIRCRAFT = [
    ("a00001", "CLIMB1", 40.64, -73.78, 600, 300, 360, 8, 3, 0, 8000, None),
    ("a00002", "CRUISE2", 40.2, -75.2, 900, 60, 60, 10, 3, 11000, 11000, (2, 8)),
    ("a00003", "LAND3", 41.4, -74.4, 420, 150, 170, 9, 3, 4500, 300, None),
]
SHIPS = [
    ("211000001", "SEA STAR", 40.45, -73.95, 28, 330, 345, 25, 60, 0, 0, None),
    ("211000002", "ANCHOR", 40.62, -74.05, 0.3, 90, 90, 100, 180, 0, 0, None),
    ("211000003", "ORIENT", 40.52, -73.98, 30, 120, 95, 90, 60, 0, 0, (20, 55)),
]


def positions(track):
    """Seconds before now, latitude, longitude, course, metres."""
    _, _, lat, lon, km_h, begin, end, minutes, step, low, high, silent = track
    for second in range(0, minutes * 60 + 1, step):
        share = second / (minutes * 60)
        course = begin + (end - begin) * share
        if not silent or not silent[0] * 60 < second < silent[1] * 60:
            yield minutes * 60 - second, lat, lon, course, low + (high - low) * share
        degrees = km_h / 3600 * step / KM_A_DEGREE
        lat += degrees * math.cos(math.radians(course))
        lon += degrees * math.sin(math.radians(course)) / math.cos(math.radians(lat))


def messages():
    """When each began, seconds before now; its decoder, id and fields."""
    for decoder, tracks in (("ADS-B", AIRCRAFT), ("AIS", SHIPS)):
        for track in tracks:
            knots = round(track[4] / KM_H_A_KNOT, 1)
            for ago, lat, lon, course, metres in positions(track):
                place = {"latitude": round(lat, 5), "longitude": round(lon, 5)}
                if decoder == "ADS-B":
                    said = {
                        "flight": track[1],
                        "altitude_ft": round(metres / METRES_A_FOOT),
                        "speed_kt": round(knots),
                        "track_deg": round(course % 360),
                    }
                else:
                    said = {
                        "shipname": track[1],
                        "speed_kt": knots,
                        "course_deg": round(course % 360, 1),
                    }
                yield ago, decoder, track[0], {**said, **place}


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("db", type=pathlib.Path)
    path = parser.parse_args().db.resolve()
    own = pathlib.Path.home() / ".local/share/sdr-viewer/events.db"
    if path == own.resolve():
        sys.exit("this is the user's own database: use a check's")
    if not path.exists():
        sys.exit(f"{path} is not there: run the app once with --db")
    now_ms = int(time.time() * 1000)
    with sqlite3.connect(path) as db:
        (session,) = db.execute("SELECT max(id) FROM sessions").fetchone()
        if session is None:
            sys.exit(f"{path} has no session: run the app once with --db")
        rows = [
            (
                session,
                now_ms - ago * 1000,
                decoder,
                device,
                json.dumps({"model": decoder, "id": device, **said}),
                decoder,
            )
            for ago, decoder, device, said in messages()
        ]
        db.executemany(
            "INSERT INTO decoded (session_id, start_unix_ms, stream_start_us, model,"
            " device_id, json, decoder) VALUES (?, ?, 0, ?, ?, ?, ?)",
            rows,
        )
    print(f"{len(rows)} messages of {len(AIRCRAFT)} aircraft and {len(SHIPS)} ships")


if __name__ == "__main__":
    main()
