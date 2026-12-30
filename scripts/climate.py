#!/usr/bin/env python3
"""Builds crates/core/data/climate.bin, the Köppen-Geiger climate map the world builder looks
places up in (crates/core/src/world/climate.rs).

Source: Beck, H.E., et al. (2023), "High-resolution (1 km) Köppen-Geiger maps for 1901–2099 based
on constrained CMIP6 projections", Scientific Data 10, 724, doi:10.1038/s41597-023-02549-6, under
CC BY 4.0 (https://www.gloh2o.org/koppen/). The archive koppen_geiger_tif.zip
(https://figshare.com/ndownloader/files/61012822) holds the maps as GeoTIFFs; this reads the
present-day one (1991–2020) at RESOLUTION.

    python3 scripts/climate.py koppen_geiger_tif.zip crates/core/data/climate.bin

Only the standard library and numpy: a small reader for the TIFF layouts the archive uses
(8-bit, one band, strips or tiles, no compression, Deflate or LZW, with or without a predictor).

File layout (integers are little-endian varints unless noted):
    b"VPK1", width, height,
    per row from 90° N: run count, then per run: class (1 byte, 0 = sea or no data), length.
"""

import io
import struct
import sys
import zipfile
import zlib

import numpy as np

# The 1991-2020 map at 0.1° (about 11 km): fine enough to tell a valley from the mountains
# round it, and small enough to build in. Judgement call.
RESOLUTION = "0p1"
PERIOD = "1991_2020"


def lzw(data):
    """TIFF's LZW (MSB first, early change)."""
    out = bytearray()
    table = [bytes([i]) for i in range(256)] + [b"", b""]
    bits, pos, prev = 9, 0, None
    total = len(data) * 8
    while pos + bits <= total:
        byte, shift = pos >> 3, pos & 7
        chunk = int.from_bytes(data[byte:byte + 4].ljust(4, b"\0"), "big")
        code = (chunk >> (32 - shift - bits)) & ((1 << bits) - 1)
        pos += bits
        if code == 256:
            table = table[:258]
            bits, prev = 9, None
            continue
        if code == 257:
            break
        if prev is None:
            entry = table[code]
        elif code < len(table):
            entry = table[code]
            table.append(prev + entry[:1])
        else:
            entry = prev + prev[:1]
            table.append(entry)
        out += entry
        prev = entry
        if len(table) + 1 >= (1 << bits) and bits < 12:
            bits += 1
    return bytes(out)


def read_tiff(raw):
    bo = {b"II": "<", b"MM": ">"}[raw[:2]]
    (ifd,) = struct.unpack(bo + "I", raw[4:8])
    (count,) = struct.unpack(bo + "H", raw[ifd:ifd + 2])
    sizes = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 6: 1, 7: 1, 8: 2, 9: 4, 10: 8, 11: 4, 12: 8, 16: 8}
    fmt = {1: "B", 3: "H", 4: "I", 16: "Q"}
    tags = {}
    for k in range(count):
        tag, typ, n, val = struct.unpack(bo + "HHI4s", raw[ifd + 2 + k * 12: ifd + 14 + k * 12])
        size = sizes[typ] * n
        data = val if size <= 4 else raw[struct.unpack(bo + "I", val)[0]:][:size]
        if typ in fmt:
            tags[tag] = struct.unpack(bo + fmt[typ] * n, data[:size])
        else:
            tags[tag] = data[:size]
    width, height = tags[256][0], tags[257][0]
    assert tags.get(258, (8,))[0] == 8 and tags.get(277, (1,))[0] == 1, "only 8-bit, one band"
    compression = tags.get(259, (1,))[0]
    predictor = tags.get(317, (1,))[0]

    def decode(block):
        if compression == 1:
            return block
        if compression in (8, 32946):
            return zlib.decompress(block)
        if compression == 5:
            return lzw(block)
        raise SystemExit(f"compression {compression} not handled")

    image = np.zeros((height, width), np.uint8)
    if 322 in tags:  # tiles
        tw, th = tags[322][0], tags[323][0]
        across = (width + tw - 1) // tw
        for k, (off, n) in enumerate(zip(tags[324], tags[325])):
            tile = np.frombuffer(decode(raw[off:off + n]), np.uint8)[: tw * th].reshape(th, tw)
            if predictor == 2:
                tile = np.cumsum(tile, axis=1, dtype=np.uint8)
            r, c = (k // across) * th, (k % across) * tw
            h, w = min(th, height - r), min(tw, width - c)
            image[r:r + h, c:c + w] = tile[:h, :w]
    else:  # strips
        rows = tags.get(278, (height,))[0]
        for k, (off, n) in enumerate(zip(tags[273], tags[279])):
            strip = np.frombuffer(decode(raw[off:off + n]), np.uint8)
            r = k * rows
            h = min(rows, height - r)
            strip = strip[: h * width].reshape(h, width)
            if predictor == 2:
                strip = np.cumsum(strip, axis=1, dtype=np.uint8)
            image[r:r + h] = strip
    return image


def varint(v, out):
    while True:
        b = v & 0x7F
        v >>= 7
        if v:
            out.append(b | 0x80)
        else:
            out.append(b)
            return


def main(src, dst):
    with zipfile.ZipFile(src) as z:
        names = [n for n in z.namelist() if n.endswith(".tif") and PERIOD in n and RESOLUTION in n and "conf" not in n]
        assert len(names) == 1, names
        image = read_tiff(z.read(names[0]))
    height, width = image.shape
    out = bytearray(b"VPK1")
    varint(width, out)
    varint(height, out)
    runs_total = 0
    for row in image:
        change = np.flatnonzero(np.diff(row.astype(np.int16))) + 1
        starts = np.concatenate(([0], change))
        ends = np.concatenate((change, [width]))
        varint(len(starts), out)
        for a, b in zip(starts, ends):
            out.append(int(row[a]) if row[a] <= 30 else 0)
            varint(int(b - a), out)
        runs_total += len(starts)
    open(dst, "wb").write(out)
    print(f"{names[0]}: {width}x{height}, {runs_total} runs, {len(out)} bytes")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
