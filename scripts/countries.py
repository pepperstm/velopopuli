#!/usr/bin/env python3
"""Builds crates/core/data/countries.bin, the country borders the world builder looks places up in
(crates/core/src/world/country.rs).

Source: Natural Earth's 1:10m Admin 0 countries (public domain), as GeoJSON:
https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_10m_admin_0_countries.geojson

    python3 scripts/countries.py ne_10m_admin_0_countries.geojson crates/core/data/countries.bin

Only the standard library. The borders are simplified (Douglas-Peucker, TOLERANCE degrees) and
stored as delta-coded varints, so the file is small enough to build into the app.

File layout (all integers little-endian varints unless noted):
    b"VPC1"
    count
    per country: 2 ASCII bytes (ISO 3166-1 alpha-2), 1 byte continent (CONTINENTS index),
                 ring count, per ring: point count, then per point zigzag(dlon), zigzag(dlat)
                 in units of 1/SCALE degree, each relative to the previous point (the first
                 relative to 0, 0).
"""

import json
import sys

# Judgement call: about 500 m. Borders only decide things like which side of the road is driven
# on, a route rarely runs along a border, and a coastal road just outside the simplified coast
# takes the nearest country (country.rs). 200 m made the file 1.5 MB; 500 m makes it 1.1 MB.
TOLERANCE = 0.005
SCALE = 10_000
CONTINENTS = ["Africa", "Antarctica", "Asia", "Europe", "North America", "Oceania", "Seven seas (open ocean)", "South America"]

# Natural Earth gives these no ISO code (-99). The parts of Cyprus share one island's traffic
# rules (Wikipedia, "Left- and right-hand traffic": its divisions "All are LHT"), so for the
# roads they are taken as CY; this says nothing about sovereignty. The rest are left out, so a
# point in them has no country and gets the defaults.
EXTRA = {"N. Cyprus": "CY", "Cyprus U.N. Buffer Zone": "CY", "Akrotiri": "CY", "Dhekelia": "CY", "USNB Guantanamo Bay": "US"}


def simplify(ring, tol):
    """Douglas-Peucker on a closed ring (first point == last), iteratively."""
    n = len(ring)
    if n <= 4:
        return ring
    keep = [False] * n
    keep[0] = keep[-1] = True
    stack = [(0, n - 1)]
    tol2 = tol * tol
    while stack:
        a, b = stack.pop()
        (ax, ay), (bx, by) = ring[a], ring[b]
        dx, dy = bx - ax, by - ay
        len2 = dx * dx + dy * dy
        worst, at = -1.0, -1
        for i in range(a + 1, b):
            px, py = ring[i]
            if len2 == 0:
                d2 = (px - ax) ** 2 + (py - ay) ** 2
            else:
                t = max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / len2))
                d2 = (px - ax - t * dx) ** 2 + (py - ay - t * dy) ** 2
            if d2 > worst:
                worst, at = d2, i
        if worst > tol2:
            keep[at] = True
            stack.append((a, at))
            stack.append((at, b))
    out = [p for p, k in zip(ring, keep) if k]
    if len(out) < 4:
        # A small island would vanish: keep a few of its own points instead.
        step = max(1, (n - 1) // 6)
        out = ring[:-1:step] + [ring[0]]
    return out


def varint(v, out):
    while True:
        b = v & 0x7F
        v >>= 7
        if v:
            out.append(b | 0x80)
        else:
            out.append(b)
            return


def zigzag(v):
    return (v << 1) ^ (v >> 63)


def main(src, dst):
    features = json.load(open(src))["features"]
    by_code = {}
    for f in features:
        p = f["properties"]
        code = p["ISO_A2_EH"] if p["ISO_A2_EH"] != "-99" else EXTRA.get(p["NAME"])
        if not code:
            continue
        g = f["geometry"]
        polys = g["coordinates"] if g["type"] == "MultiPolygon" else [g["coordinates"]]
        entry = by_code.setdefault(code, {"continent": CONTINENTS.index(p["CONTINENT"]), "rings": []})
        # Several entries can share a code (France and Clipperton Island): the continent is the
        # home part's, so all of France, French Guiana included, counts as Europe.
        if p["HOMEPART"] == 1:
            entry["continent"] = CONTINENTS.index(p["CONTINENT"])
        for poly in polys:
            for ring in poly:
                entry["rings"].append(simplify([tuple(pt[:2]) for pt in ring], TOLERANCE))
    out = bytearray(b"VPC1")
    varint(len(by_code), out)
    points = 0
    for code in sorted(by_code):
        entry = by_code[code]
        out += code.encode("ascii")
        out.append(entry["continent"])
        varint(len(entry["rings"]), out)
        for ring in entry["rings"]:
            varint(len(ring), out)
            px = py = 0
            for lon, lat in ring:
                x, y = round(lon * SCALE), round(lat * SCALE)
                varint(zigzag(x - px), out)
                varint(zigzag(y - py), out)
                px, py = x, y
            points += len(ring)
    open(dst, "wb").write(out)
    print(f"{len(by_code)} countries, {points} points, {len(out)} bytes")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
