#!/usr/bin/env python3
"""Generates the particle textures TFC borrows from Minecraft, which aren't open source:

* `bubble.png` (8x8): a ring with a glint, for bubbles.
* `drop.png` (8x8): a drop of liquid, white so it takes the liquid's colour.
* `smoke_0.png` to `smoke_3.png` (16x16): a puff that breaks up, for vent smoke.

All into `engine/assets/textures/particle/`. Deterministic, stdlib only. Run from anywhere:

    python3 engine/gen/particle_gen.py

The textures are ours: EUPL-1.2, like the rest of the engine.
"""

import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "assets", "textures", "particle")

# '.' is see-through; the others are greys (with their alpha).
SHADES = {
    ".": (0, 0, 0, 0),
    "w": (255, 255, 255, 255),
    "l": (215, 225, 235, 230),
    "m": (160, 175, 195, 200),
}

BUBBLE = [
    "..mmmm..",
    ".m....m.",
    "m.ww...m",
    "m.w....m",
    "m......m",
    "m.....lm",
    ".m...lm.",
    "..mmmm..",
]

DROP = [
    "........",
    "...w....",
    "...w....",
    "..wwl...",
    "..wwl...",
    "..lll...",
    "........",
    "........",
]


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


def write_png(name, pixels):
    """Writes rows of (r, g, b, a) pixels as `name` in the output folder."""
    height, width = len(pixels), len(pixels[0])

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    rows = b"".join(b"\x00" + bytes(c for pixel in row for c in pixel) for row in pixels)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
    png += chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")
    with open(os.path.join(OUT, name), "wb") as file:
        file.write(png)
    print("particle/" + name)


def smoke(frame):
    """A round puff in three greys, with more holes in each later frame."""
    rng = Rng(0x5304_6E00 + frame)
    # Blocky lumps, two pixels across, as Minecraft's art is chunky.
    lumps = [[(rng.below(100), rng.below(3)) for _ in range(8)] for _ in range(8)]
    pixels = []
    for y in range(16):
        row = []
        for x in range(16):
            far = ((x - 7.5) ** 2 + (y - 7.5) ** 2) ** 0.5
            hole, shade = lumps[y // 2][x // 2]
            inside = far < 5.0 or (far < 7.5 and hole < 55)
            if not inside or hole < 14 * frame:
                row.append((0, 0, 0, 0))
            else:
                grey = 120 + 30 * shade
                row.append((grey, grey, grey, 255))
        pixels.append(row)
    return pixels


def main():
    os.makedirs(OUT, exist_ok=True)
    write_png("bubble.png", [[SHADES[c] for c in row] for row in BUBBLE])
    write_png("drop.png", [[SHADES[c] for c in row] for row in DROP])
    for frame in range(4):
        write_png(f"smoke_{frame}.png", smoke(frame))


if __name__ == "__main__":
    main()
