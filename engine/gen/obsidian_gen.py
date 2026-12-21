#!/usr/bin/env python3
"""Generates engine/assets/textures/obsidian.png: the obsidian of TFC's obsidian shards.

TFC's obsidian shard block (`block/groundcover/obsidian_shard`) is drawn with Minecraft's
obsidian texture, which isn't open source. This makes our own 16x16 tile: dark volcanic
glass, nearly black, with a few conchoidal (shell-shaped) glints in violet, in the shades
of TFC's own obsidian shard item (`item/groundcover/obsidian_shard.png`). It tiles.

Deterministic (its own small random number generator), stdlib only. Run from anywhere:

    python3 engine/gen/obsidian_gen.py

The texture is ours: EUPL-1.2, like the rest of the engine.
"""

import math
import os
import struct
import zlib

TILE = 16
# TFC's obsidian shard item, darkest to lightest.
SHADES = [
    (6, 3, 11),
    (14, 6, 23),
    (16, 12, 28),
    (39, 30, 61),
    (59, 39, 84),
    (89, 62, 126),
    (117, 90, 153),
]
SEED = 0x0B51_D1A1
# How many glints, and how many rings of light each has.
GLINTS = 5


class Rng:
    """A 32-bit xorshift: the same numbers on every machine and Python version."""

    def __init__(self, seed):
        self.state = seed & 0xFFFF_FFFF or 1

    def below(self, n):
        """A whole number from 0 up to (not including) `n`."""
        x = self.state
        x ^= (x << 13) & 0xFFFF_FFFF
        x ^= x >> 17
        x ^= (x << 5) & 0xFFFF_FFFF
        self.state = x
        return x % n


def tile():
    """The tile, as rows of shade indices: a dark mottled ground, then each glint as part
    of a circle's edge, brightest in the middle of the arc."""
    rng = Rng(SEED)
    rows = [[rng.below(3) for _ in range(TILE)] for _ in range(TILE)]
    for _ in range(GLINTS):
        cx, cy = rng.below(TILE), rng.below(TILE)
        radius = 3 + rng.below(4)
        start = rng.below(360)
        sweep = 70 + rng.below(60)
        for step in range(sweep + 1):
            angle = math.radians(start + step)
            x = round(cx + radius * math.cos(angle)) % TILE
            y = round(cy + radius * math.sin(angle)) % TILE
            off_middle = abs(2 * step / sweep - 1)
            shade = 6 if off_middle < 0.2 else 5 if off_middle < 0.5 else 4 if off_middle < 0.8 else 3
            rows[y][x] = max(rows[y][x], shade)
    return rows


def write_png(path, rows):
    """Writes rows of shade indices as an 8-bit RGB PNG."""
    raw = b"".join(b"\0" + b"".join(bytes(SHADES[s]) for s in row) for row in rows)

    def chunk(kind, body):
        return (
            struct.pack(">I", len(body))
            + kind
            + body
            + struct.pack(">I", zlib.crc32(kind + body))
        )

    head = struct.pack(">IIBBBBB", len(rows[0]), len(rows), 8, 2, 0, 0, 0)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head))
        f.write(chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


if __name__ == "__main__":
    here = os.path.dirname(os.path.abspath(__file__))
    out = os.path.join(here, "..", "assets", "textures", "obsidian.png")
    write_png(out, tile())
    print("wrote", os.path.normpath(out))
