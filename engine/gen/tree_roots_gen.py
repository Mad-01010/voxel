#!/usr/bin/env python3
"""Generates engine/assets/textures/tree_roots.png: the tangled roots of a mangrove.

TFC draws its `tree_roots` block (what a mangrove's roots grow as wherever there's no
soil to root into: in water and air) with Minecraft's `mangrove_roots` model and
textures, which aren't open source. This makes our own:

- A 16x16 tile, see-through between the roots (a cutout texture: every pixel is fully
  opaque or fully clear), so the block shows what's behind it as Minecraft's does.
- Roots are strands 1 or 2 pixels wide that wander down the tile, leaning one way or
  the other, with a few crossing them sideways: a tangle, not a grid.
- Coloured with the five shades of TFC's mangrove bark (`wood/log/mangrove.png`): a
  thick root light on one side and dark on the other, thin ones in between, so the
  roots read as round and match the trunk they grow from.
- It tiles: strands wrap round the edges, so a wall of root blocks shows no seams.

Deterministic (its own small random number generator), stdlib only. Run from anywhere:

    python3 engine/gen/tree_roots_gen.py

The texture is ours: EUPL-1.2, like the rest of the engine.
"""

import os
import struct
import zlib

TILE = 16
# TFC's mangrove bark, darkest to lightest (wood/log/mangrove.png's palette).
SHADES = [(60, 47, 35), (68, 53, 34), (78, 63, 39), (90, 72, 44), (103, 82, 48)]
SEED = 0x2007_5EED
# How many roots run down the tile, and how many cross it.
DOWN = 5
ACROSS = 2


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


def strand(cells, rng, start, along, wide):
    """Draws one root into `cells` (a dict of (x, y) to shade index).

    * `start`: Where it begins, (x, y).
    * `along`: 0 to run down the tile (y grows), 1 to run across it (x grows).
    * `wide`: Whether it's 2 pixels wide (a thick root) or 1.

    Each step goes one pixel along and, every other step or so, one pixel to the side
    it leans, the lean turning now and then: a root that curves but doesn't zigzag. It
    runs the tile's whole length, so it meets itself across the wrapped edge (each
    strand's sideways steps cancel out, so it lines up).
    """
    # Sideways steps to take, half each way so the strand ends where it started.
    sideways = [1, -1] * 3
    # Shuffle them into runs: a root leans one way for a while, then the other.
    order = []
    while sideways:
        order.append(sideways.pop(rng.below(len(sideways))))
    order.sort(key=lambda step: (step, rng.below(2)) if rng.below(4) else (-step, 0))
    steps = set()
    while len(steps) < len(order):
        steps.add(rng.below(TILE))
    turns = dict(zip(sorted(steps), order))
    pos = list(start)
    for i in range(TILE):
        x, y = pos
        if wide:
            # The first pixel is the strand's lit side, the second its shaded one.
            side = (x + 1, y) if along == 0 else (x, y + 1)
            put(cells, (x, y), 3 + rng.below(2))
            put(cells, side, rng.below(2))
        else:
            put(cells, (x, y), 1 + rng.below(2))
        pos[along] += 1
        pos[1 - along] += turns.get(i, 0)


def put(cells, at, shade):
    """Puts a pixel of a root at `at`, wrapped into the tile, keeping the lighter of two
    roots where they cross (the nearer root's lit side)."""
    at = (at[0] % TILE, at[1] % TILE)
    cells[at] = max(cells.get(at, 0), shade)


def tile():
    """The roots, as rows of (r, g, b, a) pixels."""
    rng = Rng(SEED)
    cells = {}
    for i in range(DOWN):
        # Spread out across the tile, a little off even spacing.
        x = (i * TILE // DOWN + rng.below(3)) % TILE
        strand(cells, rng, (x, rng.below(TILE)), 0, wide=i % 2 == 0)
    for i in range(ACROSS):
        y = (i * TILE // ACROSS + 3 + rng.below(4)) % TILE
        strand(cells, rng, (rng.below(TILE), y), 1, wide=i == 0)
    return [
        [
            SHADES[cells[(x, y)]] + (255,) if (x, y) in cells else (0, 0, 0, 0)
            for x in range(TILE)
        ]
        for y in range(TILE)
    ]


def png(rows):
    """Encodes rows of (r, g, b, a) pixels as an RGBA PNG."""

    def chunk(kind, data):
        body = kind + data
        return struct.pack('>I', len(data)) + body + struct.pack('>I', zlib.crc32(body))

    height, width = len(rows), len(rows[0])
    raw = b''.join(b'\0' + bytes(c for px in row for c in px) for row in rows)
    return (
        b'\x89PNG\r\n\x1a\n'
        + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 6, 0, 0, 0))
        + chunk(b'IDAT', zlib.compress(raw, 9))
        + chunk(b'IEND', b'')
    )


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    out = os.path.join(here, '..', 'assets', 'textures', 'tree_roots.png')
    rows = tile()
    with open(out, 'wb') as f:
        f.write(png(rows))
    filled = sum(px[3] == 255 for row in rows for px in row)
    print('%s: %d of %d pixels root' % (os.path.normpath(out), filled, TILE * TILE))


if __name__ == '__main__':
    main()
