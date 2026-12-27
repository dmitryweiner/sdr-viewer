#!/usr/bin/env python3
"""Moves everything an event database holds back by whole days, as if it
had been received then, and makes every band listened to at least so many
minutes long: to see the novelty detector mark what is new (the plan's
section 12) without waiting a day and listening half an hour.

Only for a database of a check, never the user's own events.db (it
refuses the default path). Python 3 alone, with its sqlite3 module.

    scripts/novelty-yesterday.py DB [--days 1] [--listened-min 40]

Example — the generator "yesterday", the device's LPD recording now: most
of the recording's events are new (✦ in the log), those within some 15 kHz
of the generator's 433.5 and 434.2 MHz are usual. Each run with its own `q`
after some seconds:

    sdr-viewer --demo --db test.db --no-channels --no-alerts
    scripts/novelty-yesterday.py test.db
    sdr-viewer capture-433.cu8 --rate 2.4M --center 433.92M --db test.db \\
        --no-channels --no-alerts
"""

import argparse
import os
import sqlite3
import sys

DAY_MS = 86_400_000
BUCKET_MS = 600_000  # sdr_detect::novelty::BUCKET_MS
LAYOUT = 4  # the first with what the novelty detector learns from


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("db")
    parser.add_argument("--days", type=int, default=1)
    parser.add_argument("--listened-min", type=float, default=40.0)
    args = parser.parse_args()
    own = os.path.expanduser("~/.local/share/sdr-viewer/events.db")
    if os.path.realpath(args.db) == os.path.realpath(own):
        sys.exit(f"refused: {own} is the user's own; use a copy")
    if not os.path.exists(args.db):
        sys.exit(f"no such database: {args.db}")
    connection = sqlite3.connect(args.db)
    layout = connection.execute("PRAGMA user_version").fetchone()[0]
    if layout < LAYOUT:
        sys.exit(f"layout {layout}: run a build with the novelty detector on it first")
    shift = args.days * DAY_MS
    listened = int(args.listened_min * 60_000)
    with connection:
        connection.execute(
            "UPDATE sessions SET started_unix_ms = started_unix_ms - ?", (shift,)
        )
        connection.execute(
            "UPDATE events SET start_unix_ms = start_unix_ms - ?", (shift,)
        )
        connection.execute(
            "UPDATE listened SET from_unix_ms = from_unix_ms - ?1,"
            " until_unix_ms = MAX(until_unix_ms - ?1, from_unix_ms - ?1 + ?2)",
            (shift, listened),
        )
        connection.execute(
            "UPDATE heard SET bucket = bucket - ?", (shift // BUCKET_MS,)
        )
    events, bands = (
        connection.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0]
        for table in ("events", "listened")
    )
    print(
        f"{args.db}: {events} events and {bands} bands listened to moved "
        f"{args.days} day(s) back, each band at least {args.listened_min:g} min long"
    )


if __name__ == "__main__":
    main()
