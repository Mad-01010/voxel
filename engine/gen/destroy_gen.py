#!/usr/bin/env python3
"""Generates engine/assets/textures/destroy.png: the cracks that spread over a block as it breaks.

Minecraft's `destroy_stage_0` to `destroy_stage_9` aren't open source, so this makes our own: ten
16x16 frames, top to bottom, in one 16x160 strip. Frame 0 is a few dark pixels; each frame is the
one before with more cracks added, so the damage only ever grows. Cracks are random walks that
start near the middle and branch, drawn dark and see-through (RGBA), to be blended over the block.

Deterministic (its own small random number generator), stdlib only. Run from anywhere:

    python3 engine/gen/destroy_gen.py

The texture is ours: EUPL-1.2, like the rest of the engine.
"""

import os
import struct
import zlib

TILE = 16
STAGES = 10
SEED = 0xC4AC_C5ED
# How many walks start from near the middle, and how long each can run.
WALKS = 7
WALK_LENGTH = 14
# How many pixels the last frame holds, as a fraction of the tile.
FULL_COVER = 0.42
# Colour of a crack pixel (alpha is picked per pixel: the older the crack, the fainter).
DARK = (14, 10, 8)
ALPHA_NEW, ALPHA_OLD = 235, 150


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


def crack_order():
    """Every crack pixel, in the order the cracks reach it: the walks advance together, one step
    each in turn, so every frame shows all of them a little longer."""
    rng = Rng(SEED)
    walkers = []
    for _ in range(WALKS):
        x, y = 5 + rng.below(6), 5 + rng.below(6)
        walkers.append([x, y, rng.below(8)])
    order, seen = [], set()
    for _ in range(WALK_LENGTH):
        for walker in walkers:
            x, y, heading = walker
            # Eight headings round a compass; a walk drifts one step either way, now and then.
            heading = (heading + rng.below(3) - 1) % 8
            dx, dy = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)][heading]
            x, y = x + dx, y + dy
            walker[:] = [x, y, heading]
            if 0 <= x < TILE and 0 <= y < TILE and (x, y) not in seen:
                seen.add((x, y))
                order.append((x, y))
    return order


def frames():
    """The strip as rows of RGBA pixels, `STAGES` frames tall."""
    order = crack_order()
    total = min(len(order), int(FULL_COVER * TILE * TILE))
    rows = []
    for stage in range(STAGES):
        shown = max(2, total * (stage + 1) // STAGES)
        grid = [[(0, 0, 0, 0)] * TILE for _ in range(TILE)]
        for age, (x, y) in enumerate(order[:shown]):
            fresh = age / max(1, shown - 1)  # 0 for the oldest pixel, 1 for the newest
            alpha = round(ALPHA_OLD + (ALPHA_NEW - ALPHA_OLD) * (1 - fresh))
            grid[y][x] = (*DARK, alpha)
        rows.extend(grid)
    return rows


def write_png(path, rows):
    """Writes rows of RGBA pixels as an 8-bit RGBA PNG."""
    raw = b"".join(b"\0" + b"".join(bytes(p) for p in row) for row in rows)

    def chunk(kind, body):
        return (
            struct.pack(">I", len(body))
            + kind
            + body
            + struct.pack(">I", zlib.crc32(kind + body))
        )

    head = struct.pack(">IIBBBBB", len(rows[0]), len(rows), 8, 6, 0, 0, 0)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head))
        f.write(chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


if __name__ == "__main__":
    here = os.path.dirname(os.path.abspath(__file__))
    out = os.path.join(here, "..", "assets", "textures", "destroy.png")
    write_png(out, frames())
    print("wrote", os.path.normpath(out))
