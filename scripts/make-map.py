#!/usr/bin/env python3
"""The world map compiled into the app: crates/sdr-map/data/world.map.

Made from Natural Earth's 1:10m GeoJSON (public domain,
https://www.naturalearthdata.com, as kept in
github.com/nvkelso/natural-earth-vector/geojson): the land and the minor
islands as rings, and the populated places of at least --min-people, and
every capital. Python 3 alone.

    curl -LO https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_10m_land.geojson
    (and ne_10m_minor_islands, ne_10m_populated_places_simple)
    scripts/make-map.py DIR [--out crates/sdr-map/data/world.map]

The format (crates/sdr-map/src/data.rs reads it): b"SDRMAP\\x01"; the
ring count, then each ring as its point count and its points, each the
change of longitude and latitude from the point before (the first from
0, 0) in 1e-4 degrees, zigzag varints, a ring's closing point left out;
the city count, then each city as its longitude and latitude (zigzag
varints, 1e-4 degrees), its people (a varint), 1 for a capital else 0,
its name's length and its name in UTF-8.
"""

import argparse
import json
import os

SCALE = 10_000  # units a degree: 1e-4 degrees, some 11 m


def varint(value, out):
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return


def zigzag(value, out):
    varint((value << 1) if value >= 0 else ((-value << 1) - 1), out)


def rings_of(path):
    with open(path, encoding="utf-8") as file:
        features = json.load(file)["features"]
    for feature in features:
        geometry = feature["geometry"]
        polygons = geometry["coordinates"]
        if geometry["type"] == "Polygon":
            polygons = [polygons]
        for polygon in polygons:
            yield from polygon


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("dir", help="where the three GeoJSON files are")
    parser.add_argument("--out", default="crates/sdr-map/data/world.map")
    parser.add_argument("--min-people", type=int, default=50_000)
    args = parser.parse_args()

    out = bytearray(b"SDRMAP\x01")
    rings = []
    points = 0
    for name in ("ne_10m_land", "ne_10m_minor_islands"):
        for ring in rings_of(os.path.join(args.dir, name + ".geojson")):
            quantized = []
            for lon, lat in ring:
                point = (round(lon * SCALE), round(lat * SCALE))
                if not quantized or quantized[-1] != point:
                    quantized.append(point)
            if len(quantized) > 1 and quantized[0] == quantized[-1]:
                quantized.pop()
            if len(quantized) >= 3:
                rings.append(quantized)
                points += len(quantized)
    varint(len(rings), out)
    for ring in rings:
        varint(len(ring), out)
        last = (0, 0)
        for point in ring:
            zigzag(point[0] - last[0], out)
            zigzag(point[1] - last[1], out)
            last = point
    land = len(out)

    path = os.path.join(args.dir, "ne_10m_populated_places_simple.geojson")
    with open(path, encoding="utf-8") as file:
        places = [feature["properties"] for feature in json.load(file)["features"]]
    cities = [
        place
        for place in places
        if (place.get("pop_max") or 0) >= args.min_people or place.get("adm0cap")
    ]
    cities.sort(key=lambda place: -(place.get("pop_max") or 0))
    varint(len(cities), out)
    for place in cities:
        zigzag(round(place["longitude"] * SCALE), out)
        zigzag(round(place["latitude"] * SCALE), out)
        varint(max(0, int(place.get("pop_max") or 0)), out)
        out.append(1 if place.get("adm0cap") else 0)
        name = place["name"].encode("utf-8")
        varint(len(name), out)
        out.extend(name)

    with open(args.out, "wb") as file:
        file.write(out)
    print(
        f"{args.out}: {len(rings)} rings, {points} points ({land} bytes), "
        f"{len(cities)} cities ({len(out) - land} bytes), {len(out)} bytes"
    )


if __name__ == "__main__":
    main()
