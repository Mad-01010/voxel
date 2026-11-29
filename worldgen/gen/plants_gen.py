"""Generates the flower/fern/shrub tables from TerraFirmaCraft's data (EUPL-1.2).

Usage: python3 -I plants_gen.py <tfc src/main dir> <worldgen table.rs> <engine table.rs> <texture list>

Takes the plants TFC's `land_plants` places that are one block tall and stand on the
ground: its STANDARD, DRY, DEAD_BUSH, SHRUB, SHORT_SHRUB and FLOWERBED plants.

For each plant it bakes every model it can show into quads, the way Minecraft's
FaceBakery does: each element face becomes four corners (rotated about the element's
origin, and stretched back to size if the element says `rescale`) with its texture
rectangle. A plant can look different by position (a blockstate's random variants, a
flowerbed's age) and by season (TFC's `tfc:plant` models, one model per lifecycle
stage); every combination is baked.
"""
import json, math, os, re, struct, sys, zlib

main, wg_out, eng_out, tex_out = sys.argv[1:5]
res = os.path.join(main, 'resources')
data = os.path.join(res, 'data/tfc'); assets = os.path.join(res, 'assets/tfc')
src = open(os.path.join(main, 'java/net/dries007/tfc/common/blocks/plant/Plant.java')).read()

# ---- Plant.java: block types, lifecycles, tint sets ----
enum = {}
for m in re.finditer(r'^\s+([A-Z_]+)\(BlockType\.([A-Z_]+)((?:,[^,()]+)*)\),?\s*$', src, re.M):
    args = [a.strip().rstrip('Ff') for a in m.group(3).split(',')[1:]]
    enum[m.group(1).lower()] = (m.group(2), args)
def eset(name):
    m = re.search(name + r' = EnumSet\.of\(([^;]*)\);', src)
    return set(x.strip().lower() for x in m.group(1).split(','))
tinted = eset('BLOCK_TINTED_PLANTS'); foliage = eset('FOLIAGE_COLOR_PLANTS')

def lifecycle(n):
    # Plant(type, speed[, wetSeason[, offset, bloomingEnd, seedingEnd, dyingEnd, dormantEnd, sproutingEnd[, startHour, endHour]]])
    a = enum[n][1]
    wet = len(a) > 1 and a[1] == 'true'
    times = [float(x) for x in a[2:8]] if len(a) >= 8 else [-0.124, 0.25, 0.42, 0.5, 0.75, 0.88]
    return wet, times

FOOTING = {'STANDARD': 'Soil', 'SHRUB': 'Soil', 'SHORT_SHRUB': 'Soil', 'FLOWERBED': 'Soil', 'DRY': 'Dry', 'DEAD_BUSH': 'DeadBush'}
land = json.load(open(os.path.join(data, 'tags/worldgen/placed_feature/feature/land_plants.json')))['values']
names = [v.split('/')[-1][:-len('_patch')] for v in land if v.startswith('tfc:plant/') and v.endswith('_patch')]
names = [n for n in names if n in enum and enum[n][0] in FOOTING]

# ---- models ----
def model(path):
    ns, p = path.split(':') if ':' in path else ('minecraft', path)
    f = os.path.join(res, 'assets', ns, 'models', p + '.json')
    if os.path.exists(f): return json.load(open(f))
    if p == 'block/cross':   # Minecraft's, which TFC doesn't carry
        return {'ambientocclusion': False, 'textures': {'particle': '#cross'}, 'elements': [
            {'from': [0.8, 0, 8], 'to': [15.2, 16, 8], 'shade': False, 'rotation': {'origin': [8, 8, 8], 'axis': 'y', 'angle': 45, 'rescale': True},
             'faces': {'north': {'uv': [0, 0, 16, 16], 'texture': '#cross'}, 'south': {'uv': [0, 0, 16, 16], 'texture': '#cross'}}},
            {'from': [8, 0, 0.8], 'to': [8, 16, 15.2], 'shade': False, 'rotation': {'origin': [8, 8, 8], 'axis': 'y', 'angle': 45, 'rescale': True},
             'faces': {'west': {'uv': [0, 0, 16, 16], 'texture': '#cross'}, 'east': {'uv': [0, 0, 16, 16], 'texture': '#cross'}}}]}
    if p == 'block/tinted_cross':
        m = model('block/cross'); [f.update(tintindex=0) for e in m['elements'] for f in e['faces'].values()]; return m
    if p == 'block/block':
        return {}
    raise SystemExit('no model ' + path)

def flatten(path):
    """A model's elements and textures, through its parents."""
    m = model(path)
    textures = dict(m.get('textures', {}))
    elements = m.get('elements')
    p = m.get('parent')
    while p:
        pm = model(p)
        for k, v in pm.get('textures', {}).items(): textures.setdefault(k, v)
        if elements is None: elements = pm.get('elements')
        p = pm.get('parent')
    def tex(ref):
        seen = 0
        while ref.startswith('#'):
            ref = textures[ref[1:]]; seen += 1
            assert seen < 10
        return ref
    return elements or [], tex

# Minecraft's FaceBakery: corners of each face, counter-clockwise from outside.
FACE_CORNERS = {
    'down':  [(0, 0, 1), (0, 0, 0), (1, 0, 0), (1, 0, 1)],
    'up':    [(0, 1, 0), (0, 1, 1), (1, 1, 1), (1, 1, 0)],
    'north': [(1, 1, 0), (1, 0, 0), (0, 0, 0), (0, 1, 0)],
    'south': [(0, 1, 1), (0, 0, 1), (1, 0, 1), (1, 1, 1)],
    'west':  [(0, 1, 0), (0, 0, 0), (0, 0, 1), (0, 1, 1)],
    'east':  [(1, 1, 1), (1, 0, 1), (1, 0, 0), (1, 1, 0)],
}
NORMALS = {'east': (1, 0, 0), 'west': (-1, 0, 0), 'up': (0, 1, 0), 'down': (0, -1, 0), 'south': (0, 0, 1), 'north': (0, 0, -1)}
ENGINE_FACE = {'east': 'PosX', 'west': 'NegX', 'up': 'PosY', 'down': 'NegY', 'south': 'PosZ', 'north': 'NegZ'}

def default_uv(face, f, t):
    return {'down': [f[0], 16 - t[2], t[0], 16 - f[2]], 'up': [f[0], f[2], t[0], t[2]],
            'north': [16 - t[0], 16 - t[1], 16 - f[0], 16 - f[1]], 'south': [f[0], 16 - t[1], t[0], 16 - f[1]],
            'west': [f[2], 16 - t[1], t[2], 16 - f[1]], 'east': [16 - t[2], 16 - t[1], 16 - f[2], 16 - f[1]]}[face]

def rotate(v, axis, angle):
    s, c = math.sin(math.radians(angle)), math.cos(math.radians(angle))
    x, y, z = v
    if axis == 'x': return (x, y * c - z * s, y * s + z * c)
    if axis == 'y': return (x * c + z * s, y, -x * s + z * c)
    return (x * c - y * s, x * s + y * c, z)

def bake(path, y_turn):
    """Quads: (corners in blocks, uvs 0..1, texture name, tintindex, engine face)."""
    elements, tex = flatten(path)
    quads = []
    for e in elements:
        f, t = e['from'], e['to']
        r = e.get('rotation')
        for face, info in e['faces'].items():
            corners = [tuple(t[i] if c[i] else f[i] for i in range(3)) for c in FACE_CORNERS[face]]
            normal = NORMALS[face]
            if r:
                o = r['origin']
                scale = 1 / math.cos(math.radians(r['angle'])) if r.get('rescale') else 1
                sv = [1 if a == r['axis'] else scale for a in 'xyz']
                def turn(p):
                    q = rotate(tuple(p[i] - o[i] for i in range(3)), r['axis'], r['angle'])
                    return tuple(q[i] * sv[i] + o[i] for i in range(3))
                corners = [turn(p) for p in corners]
                normal = rotate(normal, r['axis'], r['angle'])
            if y_turn:   # a blockstate's y: clockwise from above
                def turn_y(p):
                    q = rotate((p[0] - 8, p[1], p[2] - 8), 'y', -y_turn)
                    return (q[0] + 8, q[1], q[2] + 8)
                corners = [turn_y(p) for p in corners]
                normal = rotate(normal, 'y', -y_turn)
            uv = info.get('uv') or default_uv(face, f, t)
            rot = info.get('rotation', 0) // 90
            uvs = []
            for i in range(4):
                s = (i + rot) % 4
                uvs.append((uv[0] if s in (0, 1) else uv[2], uv[1] if s in (0, 3) else uv[3]))
            if e.get('shade', True) is False:
                shade = 'PosY'   # unshaded: drawn as bright as a top face
            else:
                axis = max(range(3), key=lambda i: abs(normal[i]))
                shade = [('PosX', 'NegX'), ('PosY', 'NegY'), ('PosZ', 'NegZ')][axis][0 if normal[axis] > 0 else 1]
            quads.append(([tuple(round(v / 16, 5) for v in p) for p in corners], [tuple(round(v / 16, 5) for v in u) for u in uvs],
                          tex(info['texture']), info.get('tintindex'), shade))
    return quads

STAGES = ['dormant', 'sprouting', 'budding', 'blooming', 'seeding', 'dying']

def staged(path, y_turn):
    """Six quad lists, one per lifecycle stage (the same for a model that doesn't change)."""
    m = model(path)
    if 'loader' in m:
        return [bake(m[s]['parent'], y_turn) for s in STAGES]
    return [bake(path, y_turn)] * 6

def variants(n):
    """(weight, six quad lists) for every look the plant has by position."""
    bs = json.load(open(os.path.join(assets, 'blockstates/plant', n + '.json')))
    if 'variants' in bs:
        out = []
        keys = [k for k in bs['variants'] if k in ('', 'age=0', 'age=1', 'age=2', 'age=3')]
        # Plants that place a random age only change model with it if the blockstate says so.
        for k in keys:
            v = bs['variants'][k]
            for x in (v if isinstance(v, list) else [v]):
                out.append((x.get('weight', 1), staged(x['model'], x.get('y', 0))))
        return out
    combos = [(1, [[] for _ in STAGES])]
    for part in bs['multipart']:
        assert 'when' not in part, n
        opts = part['apply'] if isinstance(part['apply'], list) else [part['apply']]
        combos = [(w * o.get('weight', 1), [a + b for a, b in zip(q, staged(o['model'], o.get('y', 0)))]) for w, q in combos for o in opts]
    return combos

# Deliberate departures from TFC, by plant: every quad scaled by this much about the
# middle of the cell's floor, e.g. {'heather': 0.75}. Empty: every plant at TFC's size.
# (Heather is a large_cross, two blocks tall and wide, its visible part about 1.25.)
SCALE = {}

def scaled(n, corners):
    s = SCALE.get(n)
    if s is None: return corners
    return [((x - 0.5) * s + 0.5, y * s, (z - 0.5) * s + 0.5) for x, y, z in corners]

def camel(s): return ''.join(p.capitalize() for p in s.split('_'))
def f32(v): return repr(float(v))
# ---- textures bigger than a tile ----
# The engine's textures are all 16x16. A few plants have 32x32 textures (drawn at 16
# pixels a block over two blocks): rather than shrink them, each quad that shows one is
# cut into the parts that fall on each 16x16 tile, and each tile is its own texture.

TILE = 16

def png_path(t):
    return os.path.join(assets, 'textures', 'block', tex_path(t) + '.png')

def png_size(t):
    data = open(png_path(t), 'rb').read(24)
    return struct.unpack('>II', data[16:24])

def png_alpha(t):
    """A non-interlaced 8-bit PNG's alpha, as rows of bytes, or None if it's some
    other kind (then every tile counts as drawn)."""
    data = open(png_path(t), 'rb').read()
    pos, idat, head = 8, b'', None
    while pos < len(data):
        length, kind = struct.unpack('>I4s', data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + length]
        if kind == b'IHDR': head = struct.unpack('>IIBBBBB', body)
        elif kind == b'IDAT': idat += body
        pos += 12 + length
    w, h, depth, colour, _, _, interlace = head
    channels = {6: 4, 4: 2}.get(colour)
    if depth != 8 or interlace or channels is None:
        return None
    raw, stride = zlib.decompress(idat), w * channels
    rows, prev, i = [], bytearray(stride), 0
    for _ in range(h):
        f, line = raw[i], bytearray(raw[i + 1:i + 1 + stride]); i += 1 + stride
        for x in range(stride):
            a = line[x - channels] if x >= channels else 0
            b, c = prev[x], prev[x - channels] if x >= channels else 0
            if f == 1: line[x] = (line[x] + a) & 255
            elif f == 2: line[x] = (line[x] + b) & 255
            elif f == 3: line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c; pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(bytes(line[channels - 1::channels])); prev = line
    return rows

def tile_drawn(t, col, row):
    alpha = png_alpha(t)
    if alpha is None: return True
    return any(alpha[y][x] for y in range(row * TILE, (row + 1) * TILE) for x in range(col * TILE, (col + 1) * TILE))

def split_large(quads):
    """Each quad on a texture bigger than a tile, cut into a quad per tile its texture
    rectangle covers (tiles with nothing drawn left out). Other quads as they are, on
    tile (0, 0). Textures come out as (name, (col, row))."""
    out = []
    for corners, uvs, t, tint, shade in quads:
        w, h = png_size(t)
        if (w, h) == (TILE, TILE):
            out.append((corners, uvs, (t, (0, 0)), tint, shade)); continue
        assert w == h and w % TILE == 0, (t, w, h)
        n = w // TILE
        # The quad is a parallelogram and its texture rectangle another, so both are
        # affine in (s, t): corner 0 at (0, 0), 1 at (1, 0), 3 at (0, 1).
        lerp = lambda p, a, b: tuple(p[0][k] + a * (p[1][k] - p[0][k]) + b * (p[3][k] - p[0][k]) for k in range(len(p[0])))
        du = (uvs[1][0] - uvs[0][0], uvs[3][0] - uvs[0][0])
        dv = (uvs[1][1] - uvs[0][1], uvs[3][1] - uvs[0][1])
        det = du[0] * dv[1] - du[1] * dv[0]
        to_st = lambda u, v: (((u - uvs[0][0]) * dv[1] - (v - uvs[0][1]) * du[1]) / det,
                              ((v - uvs[0][1]) * du[0] - (u - uvs[0][0]) * dv[0]) / det)
        us, vs = [p[0] for p in uvs], [p[1] for p in uvs]
        for row in range(n):
            for col in range(n):
                u0, u1 = max(min(us), col / n), min(max(us), (col + 1) / n)
                v0, v1 = max(min(vs), row / n), min(max(vs), (row + 1) / n)
                if u1 - u0 < 1e-6 or v1 - v0 < 1e-6 or not tile_drawn(t, col, row):
                    continue
                s_vals = sorted({to_st(u, v)[0] for u in (u0, u1) for v in (v0, v1)})
                t_vals = sorted({to_st(u, v)[1] for u in (u0, u1) for v in (v0, v1)})
                (sa, sb), (ta, tb) = (s_vals[0], s_vals[-1]), (t_vals[0], t_vals[-1])
                st = [(sa, ta), (sb, ta), (sb, tb), (sa, tb)]
                sub = [lerp(corners, a, b) for a, b in st]
                sub_uv = [lerp(uvs, a, b) for a, b in st]
                sub_uv = [(u * n - col, v * n - row) for u, v in sub_uv]
                out.append((sub, sub_uv, (t, (col, row)), tint, shade))
    return out

def tex_path(t):
    ns, p = t.split(':')
    assert ns == 'tfc' and p.startswith('block/'), t
    return p[len('block/'):]

plants, all_textures, models = [], [], {}
for n in names:
    vs = variants(n)
    textures = []
    looks = []
    for weight, stages in vs:
        refs = []
        for quads in stages:
            body = []
            for corners, uvs, t, tint, shade in split_large(quads):
                corners = [tuple(round(v, 5) for v in p) for p in scaled(n, corners)]
                uvs = [tuple(round(v, 5) for v in p) for p in uvs]
                if t not in textures: textures.append(t)
                if t not in all_textures: all_textures.append(t)
                tint_on = n in tinted and tint in ((0,) if n in foliage else (0, 1))
                c = ', '.join('[' + ', '.join(f32(v) for v in p) + ']' for p in corners)
                u = ', '.join('[' + ', '.join(f32(v) for v in p) + ']' for p in uvs)
                body.append(f'q([{c}], [{u}], {textures.index(t)}, {str(tint_on).lower()}, Face::{shade})')
            key = tuple(body)
            if key not in models: models[key] = f'MODEL_{len(models)}'
            refs.append(models[key])
        looks.append((weight, refs))
    pf = json.load(open(os.path.join(data, 'worldgen/placed_feature/plant', n + '_patch.json')))
    cf = json.load(open(os.path.join(data, 'worldgen/configured_feature/plant', n + '_patch.json')))['config']
    plants.append(dict(name=n, footing=FOOTING[enum[n][0]],
                       rarity=next(p['chance'] for p in pf['placement'] if p['type'] == 'minecraft:rarity_filter'),
                       cl=next(p for p in pf['placement'] if p['type'] == 'tfc:climate'),
                       tries=cf['tries'], spread=cf['xz_spread'],
                       textures=textures, offset=enum[n][0] in ('STANDARD', 'DRY', 'DEAD_BUSH'), looks=looks, life=lifecycle(n),
                       colour=('Some(ColourMap::Evergreen)' if n in foliage else 'Some(ColourMap::Grass)') if n in tinted else 'None'))

# ---- worldgen ----
with open(wg_out, 'w') as f:
    f.write("//! TFC's single-block land plants (flowers, ferns, shrubs) and where they grow, generated\n"
            "//! by `gen/plants_gen.py` from TerraFirmaCraft's data (EUPL-1.2). Regenerate rather than\n//! editing by hand.\n\n")
    f.write("use super::{Footing, PlantClimate, PlantPatch};\n\n")
    f.write("/// One of TFC's single-block land plants, in its `land_plants` order.\n")
    f.write("#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]\npub enum Plant {\n")
    for p in plants: f.write(f"    {camel(p['name'])},\n")
    f.write("}\n\nimpl Plant {\n")
    f.write(f"    /// Every plant, in `land_plants` order: the index is `plant as usize`.\n    pub const ALL: [Plant; {len(plants)}] = [\n")
    for p in plants: f.write(f"        Plant::{camel(p['name'])},\n")
    f.write("    ];\n\n    /// TFC's name for it, as in its texture folder.\n    pub fn name(self) -> &'static str {\n        match self {\n")
    for p in plants: f.write(f"            Plant::{camel(p['name'])} => \"{p['name']}\",\n")
    f.write("        }\n    }\n\n    /// Where and how often it grows (its `_patch` feature in TFC).\n    pub fn patch(self) -> PlantPatch {\n        match self {\n")
    for p in plants:
        c = p['cl']
        f.write(f"            Plant::{camel(p['name'])} => PlantPatch {{\n"
                f"                rarity: {p['rarity']},\n                tries: {p['tries']},\n                spread: {p['spread']},\n"
                f"                footing: Footing::{p['footing']},\n"
                f"                climate: PlantClimate {{\n                    temperature: ({f32(c['min_temperature'])}, {f32(c['max_temperature'])}),\n"
                f"                    groundwater: ({f32(c['min_groundwater'])}, {f32(c['max_groundwater'])}),\n"
                f"                    rain_variance: ({f32(c['min_rain_variance'])}, {f32(c['max_rain_variance'])}),\n"
                f"                    rain_variance_absolute: {str(c['rain_variance_absolute']).lower()},\n                }},\n"
                f"                forest: ({c['min_forest']}, {c['max_forest']}),\n                elevation: ({c['min_elevation']}, {c['max_elevation']}),\n            }},\n")
    f.write("        }\n    }\n}\n")

# ---- engine ----
with open(eng_out, 'w') as f:
    f.write("//! How TFC's single-block land plants look, generated by `gen/plants_gen.py` from\n"
            "//! TerraFirmaCraft's models, blockstates and `Plant.java` (EUPL-1.2). Regenerate rather\n//! than editing by hand.\n\n")
    f.write("// Baked corners land on values like 1/sqrt(2): they're positions, not constants.\n#![allow(clippy::approx_constant)]\n\n")
    f.write("use super::{Lifecycle, PlantLook, PlantQuad, PlantTexture, q};\nuse crate::{appearance::ColourMap, mesh::Face};\n\n")
    f.write(f"/// Every plant texture, each once: a plant's `textures` index into this.\npub static PLANT_TEXTURES: [PlantTexture; {len(all_textures)}] = [\n")
    for t, (col, row) in all_textures:
        f.write(f"    PlantTexture {{ png: include_bytes!(\"../../assets/textures/{tex_path(t)}.png\"), tile: [{col}, {row}] }},\n")
    f.write("];\n\n")
    f.write(f"/// Every plant's look, in `Plant::ALL` order.\npub static PLANT_LOOKS: [PlantLook; {len(plants)}] = [\n")
    for p in plants:
        wet, t = p['life']
        f.write(f"    // {p['name']}\n    PlantLook {{\n        textures: &[{', '.join(str(all_textures.index(t)) for t in p['textures'])}],\n        variants: &[\n")
        for w, refs in p['looks']:
            f.write(f"            ({w}, [{', '.join('&' + r for r in refs)}]),\n")
        f.write(f"        ],\n        colour: {p['colour']},\n        offset: {str(p['offset']).lower()},\n"
                f"        lifecycle: Lifecycle {{ wet_season: {str(wet).lower()}, bloom_offset: {f32(t[0])}, blooming_end: {f32(t[1])}, seeding_end: {f32(t[2])}, dying_end: {f32(t[3])}, dormant_end: {f32(t[4])}, sprouting_end: {f32(t[5])} }},\n    }},\n")
    f.write("];\n")
    for body, name in models.items():
        f.write(f"\nstatic {name}: [PlantQuad; {len(body)}] = [\n")
        for b in body: f.write(f"    {b},\n")
        f.write("];\n")

with open(tex_out, 'w') as f:
    for t in dict.fromkeys(t for t, _ in all_textures): f.write(tex_path(t) + '\n')
print(len(plants), 'plants,', len(all_textures), 'textures,', len(set(all_textures)), 'unique,', len(models), 'models,',
      sum(len(k) for k in models), 'quads')
