#!/usr/bin/env python3
"""Generates engine/assets/textures/lava.png: lava, 32 frames of 16x16, top to bottom.

TFC's lava is Minecraft's, whose textures aren't open source. This makes our own, in the
layout of Minecraft's animated textures (and of our water: the shader plays both the same
way): dark crust drifting over glowing melt.

- Each frame is a slice through smooth noise in three dimensions (across, down, time), all
  three of which wrap round: the tile joins up with itself, and the last frame leads into
  the first.
- The noise picks one of eight colours, so it stays pixel art rather than a gradient.

Deterministic (its own small random number generator), stdlib only. Run from anywhere:

    python3 engine/gen/lava_gen.py

The texture is ours: EUPL-1.2, like the rest of the engine. How long each frame shows is up
to the shader (`LAVA_FRAME_SECONDS` in block.wgsl).
"""

import os
import struct
import zlib

TILE = 16
FRAMES = 32
# Crust to melt.
SHADES = [
    (125, 34, 12),
    (158, 46, 12),
    (190, 62, 12),
    (212, 82, 14),
    (228, 104, 18),
    (240, 130, 26),
    (249, 160, 42),
    (255, 198, 78),
]
# The noise's layers: how many cells across (and down), through time, and how strong.
LAYERS = [(3, 3, 1.0), (6, 4, 0.5)]
SEED = 0x1A7A_0FF5


class Rng:
    """A 32-bit xorshift: the same numbers on every machine and Python version."""

    def __init__(self, seed):
        self.state = seed & 0xFFFF_FFFF or 1

    def unit(self):
        """A number from 0 to 1."""
        x = self.state
        x ^= (x << 13) & 0xFFFF_FFFF
        x ^= x >> 17
        x ^= (x << 5) & 0xFFFF_FFFF
        self.state = x
        return x / 0xFFFF_FFFF


def smooth(t):
    """Eases 0..1 in and out, so cells join without creases."""
    return t * t * (3 - 2 * t)


def value_noise(grid, across, deep, x, y, t):
    """Smooth noise from a wrapping grid of random numbers.

    * `grid`: The numbers, `deep` layers of `across` by `across`.
    * `x`, `y`, `t`: Where, in cells.
    """
    x0, y0, t0 = int(x), int(y), int(t)
    fx, fy, ft = smooth(x - x0), smooth(y - y0), smooth(t - t0)
    total = 0.0
    for dt, wt in ((0, 1 - ft), (1, ft)):
        for dy, wy in ((0, 1 - fy), (1, fy)):
            for dx, wx in ((0, 1 - fx), (1, fx)):
                cell = grid[(t0 + dt) % deep][(y0 + dy) % across][(x0 + dx) % across]
                total += cell * wt * wy * wx
    return total


def frames():
    """Every frame's rows, one under another, as shade indices."""
    rng = Rng(SEED)
    layers = [
        (
            across,
            deep,
            strength,
            [
                [[rng.unit() for _ in range(across)] for _ in range(across)]
                for _ in range(deep)
            ],
        )
        for across, deep, strength in LAYERS
    ]
    values = [
        [
            sum(
                strength
                * value_noise(
                    grid,
                    across,
                    deep,
                    x * across / TILE,
                    y * across / TILE,
                    frame * deep / FRAMES,
                )
                for across, deep, strength, grid in layers
            )
            for x in range(TILE)
        ]
        for frame in range(FRAMES)
        for y in range(TILE)
    ]
    # Spread over the whole palette, whatever range the noise came out in.
    low = min(map(min, values))
    high = max(map(max, values))
    top = len(SHADES) - 1
    return [
        [min(top, int((v - low) / (high - low) * len(SHADES))) for v in row]
        for row in values
    ]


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
    out = os.path.join(here, "..", "assets", "textures", "lava.png")
    write_png(out, frames())
    print("wrote", os.path.normpath(out))
