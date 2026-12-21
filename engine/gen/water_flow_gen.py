#!/usr/bin/env python3
"""Generates engine/assets/textures/water/water_flow.png and its .mcmeta: flowing water.

TFC draws a river's current with Minecraft's `block/water_flow`, which isn't open
source. This makes our own in the same format, so the engine plays it as it would any
Minecraft-style water pack:

- A 16x16 tile of faint dashes running down it (along v, which the shader lines up
  with the flow), in two brightness steps over the water's own colour, with a few
  slightly darker specks. Matched to footage of TFC's rivers: soft, a little lighter,
  about a block long, nothing like foam.
- The base colour is the still water's (`water_still.png`, barce's flat pale
  grey-blue at 62% opacity), so a river's top and a lake's meet without a seam; the
  shader tints both with TFC's water colour map.
- A strip of 32 frames, each 32x32 (the tile twice across and down, as Minecraft's
  flowing texture is laid out; the engine uses the top-left 16x16), each frame the
  last moved one pixel down. At one tick a frame (the .mcmeta), the dashes move a
  block in 16 frames: 1.25 blocks a second, Minecraft's speed.

Deterministic (its own small random number generator), stdlib only. Run from anywhere:

    python3 engine/gen/water_flow_gen.py

The texture is ours: EUPL-1.2, like the rest of the engine.
"""

import os
import struct
import zlib

TILE = 16
FRAMES = 32
# The still water's colour and opacity (barce's water_still.png).
BASE = (187, 200, 218)
ALPHA = 158
# Brightness of each step, as a factor of the base: a speck, plain, a dash's tail, its
# middle. The tints multiply this, so the steps stay about ±8% of the water's colour.
STEPS = {-1: 0.96, 0: 1.0, 1: 1.06, 2: 1.12}
SEED = 0x5EED_F10E
# How many dashes, short faint wisps and specks the tile has.
DASHES = 4
WISPS = 3
SPECKS = 3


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
    """The tile's brightness steps, [y][x]: 0 plain, dashes 1 and 2, specks -1."""
    rng = Rng(SEED)
    steps = [[0] * TILE for _ in range(TILE)]
    def mark(x, y, step):
        x, y = x % TILE, y % TILE
        steps[y][x] = max(steps[y][x], step)

    for _ in range(DASHES):
        # A dash down column x, wrapping round the tile's edges: its two ends a step up
        # from plain, the rest two (a long one) or one (a short one). Partway along it
        # may jog a pixel sideways, so dashes wander a little as real streaks do.
        x, y, length = rng.below(TILE), rng.below(TILE), 3 + rng.below(7)
        middle = 2 if length >= 5 else 1
        jog_at = 1 + rng.below(length)
        jog = rng.below(3) - 1
        for i in range(length):
            end = i == 0 or i == length - 1
            mark(x + (jog if i >= jog_at else 0), y + i, 1 if end else middle)
    for _ in range(WISPS):
        # Two pixels, one step up: faint flecks between the dashes.
        x, y = rng.below(TILE), rng.below(TILE)
        mark(x, y, 1)
        mark(x, y + 1, 1)
    for _ in range(SPECKS):
        x, y = rng.below(TILE), rng.below(TILE)
        if steps[y][x] == 0:
            steps[y][x] = -1
    return steps


def pixel(step):
    """The RGBA of a pixel at a brightness step."""
    factor = STEPS[step]
    return tuple(min(255, round(c * factor)) for c in BASE) + (ALPHA,)


def strip(steps):
    """Rows of RGBA pixels: FRAMES frames of 2x2 tiles, each moved a pixel down."""
    rows = []
    for frame in range(FRAMES):
        for y in range(2 * TILE):
            source = steps[(y - frame) % TILE]
            rows.append([pixel(source[x % TILE]) for x in range(2 * TILE)])
    return rows


def png(rows):
    """A PNG file's bytes for rows of RGBA tuples."""

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    height, width = len(rows), len(rows[0])
    raw = b"".join(b"\x00" + bytes(c for p in row for c in p) for row in rows)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def main():
    folder = os.path.normpath(
        os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets", "textures", "water")
    )
    with open(os.path.join(folder, "water_flow.png"), "wb") as f:
        f.write(png(strip(tile())))
    with open(os.path.join(folder, "water_flow.png.mcmeta"), "w") as f:
        f.write('{\n  "animation": {\n    "frametime": 1\n  }\n}\n')
    print(f"wrote {folder}/water_flow.png and its .mcmeta")


if __name__ == "__main__":
    main()
