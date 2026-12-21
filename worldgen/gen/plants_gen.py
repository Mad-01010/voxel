"""Generates the plant, crop, berry bush, fruit tree, kelp, coral, clinging plant,
groundcover, bamboo, krummholz, and feature placement tables from TerraFirmaCraft's
data (EUPL-1.2).

Usage: python3 -I plants_gen.py <tfc src/main dir> <worldgen table.rs> <engine table.rs> <texture list>

For each plant or model it bakes every look into quads the way Minecraft's FaceBakery
does: each element face becomes four corners (rotated about the element's origin, and
stretched back to size if `rescale` is set) with its texture rectangle. Variants by
position and seasonal stages (TFC's `tfc:plant` models) are all baked.

Note on deliberate departures from TFC:
- Minecraft-only models (`block/cross`, `block/tinted_cross`, `block/crop`,
  `block/leaves`, `block/template_seagrass`, coral fan/wall-fan) are written here.
- Leafy kelp borrows winged kelp's look; green bamboo borrows golden bamboo's stalk
  shape.
- Animated vertical-strip textures (e.g. milfoil, kelp) use their first frame.
- Faces textured `tfc:block/empty` or `#missing` (Blockbench driftwood) are dropped.
- `blood_lily` (vein indicator) is appended to `Plant::ALL` with a default unused patch.
- Spreading crops (pumpkin, melon) are left out of worldgen but keep their entries.
"""
import json, math, os, re, struct, subprocess, sys, zlib

main, wg_out, eng_out, tex_out = sys.argv[1:5]
tfc_src = os.path.dirname(main)
res = os.path.join(main, 'resources')
data = os.path.join(res, 'data/tfc')
assets = os.path.join(res, 'assets/tfc')
gen_tags = os.path.join(tfc_src, 'generated/resources/data')
engine_tex_dir = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(eng_out)), '../../../assets/textures'))

plant_java = open(os.path.join(main, 'java/net/dries007/tfc/common/blocks/plant/Plant.java')).read()
fruit_java = open(os.path.join(main, 'java/net/dries007/tfc/common/blocks/plant/fruit/FruitBlocks.java')).read()

# ---- Plant.java: block types, lifecycles, tint sets ----
enum = {}
for m in re.finditer(r'^\s+([A-Z_]+)\(BlockType\.([A-Z_]+)((?:,[^,()]+)*)\),?\s*$', plant_java, re.M):
    args = [a.strip().rstrip('Ff') for a in m.group(3).split(',')[1:]]
    enum[m.group(1).lower()] = (m.group(2), args)

def eset(name):
    m = re.search(name + r' = EnumSet\.of\(([^;]*)\);', plant_java)
    return set(x.strip().lower() for x in m.group(1).split(',')) if m else set()

tinted = eset('BLOCK_TINTED_PLANTS')
foliage = eset('FOLIAGE_COLOR_PLANTS')
# `Plant.isFoliage`: also every plant whose block type is one of BlockType.FOLIAGE_TYPES.
_ft = re.search(r'FOLIAGE_TYPES = EnumSet\.of\(([^;]*)\);', plant_java)
foliage_types = set(x.strip() for x in _ft.group(1).split(',')) if _ft else set()

def lifecycle(n):
    if n not in enum:
        return False, [-0.124, 0.25, 0.42, 0.5, 0.75, 0.88]
    a = enum[n][1]
    wet = len(a) > 1 and a[1] == 'true'
    times = [float(x) for x in a[2:8]] if len(a) >= 8 else [-0.124, 0.25, 0.42, 0.5, 0.75, 0.88]
    return wet, times

# ---- generated block tags (for replaceable / non_solid / halophyte) ----
def load_tag(ns, path, seen=None):
    if seen is None: seen = set()
    key = f'{ns}:{path}'
    if key in seen: return set()
    seen.add(key)
    for base in (gen_tags, os.path.join(res, 'data')):
        fp = os.path.join(base, ns, 'tags/block', path + '.json')
        if os.path.exists(fp):
            out = set()
            for v in json.load(open(fp)).get('values', []):
                if isinstance(v, dict): v = v['id']
                if v.startswith('#'):
                    tns, tp = v[1:].split(':', 1)
                    out |= load_tag(tns, tp, seen)
                else:
                    out.add(v)
            return out
    return set()

REPLACEABLE_BLOCKS = load_tag('tfc', 'single_block_replaceable')
NON_SOLID_BLOCKS = REPLACEABLE_BLOCKS | load_tag('tfc', 'can_be_snow_piled')
HALOPHYTE_BLOCKS = load_tag('tfc', 'halophyte')

# ---- helpers ----
def camel(s): return ''.join(p.capitalize() for p in s.split('_'))
def f32(v):
    s = repr(float(v))
    return s if '.' in s or 'e' in s or 'E' in s else s + '.0'
def fmt_f32(v):
    if v == float('-inf'): return 'f32::NEG_INFINITY'
    if v == float('inf'): return 'f32::INFINITY'
    return f32(v)

def read_feature_tag(name):
    return json.load(open(os.path.join(data, f'tags/worldgen/placed_feature/feature/{name}.json')))['values']

def read_pf(rel):
    return json.load(open(os.path.join(data, 'worldgen/placed_feature', rel + '.json')))

def read_cf(rel):
    return json.load(open(os.path.join(data, 'worldgen/configured_feature', rel + '.json')))

def tex_file(t):
    """Maps a model texture id to a path relative to engine/assets/textures/."""
    if ':' not in t:
        t = 'minecraft:' + t
    ns, p = t.split(':', 1)
    if ns == 'tfc':
        if p.startswith('item/groundcover/'):
            # Groundcover models are drawn with their item textures.
            return p[len('item/'):] + '.png'
        assert p.startswith('block/'), t
        p = p[len('block/'):]
        if p.startswith('wood/leaves/dense_leaves/'):
            p = 'wood/leaves/' + p[len('wood/leaves/dense_leaves/'):]
        return p + '.png'
    if ns == 'minecraft':
        assert p.startswith('block/'), t
        p = p[len('block/'):]
        if p == 'obsidian':
            return 'obsidian.png'
        if p.startswith('bamboo_'):
            return 'bamboo/' + p[len('bamboo_'):] + '.png'
        if 'coral' in p:
            return 'coral/' + p + '.png'
        raise SystemExit('unmapped minecraft texture ' + t)
    raise SystemExit('unmapped texture ' + t)

# ---- models ----
def cross_model(tex_key='#cross', tint=None):
    face_extra = {'tintindex': tint} if tint is not None else {}
    return {'ambientocclusion': False, 'textures': {'particle': tex_key}, 'elements': [
        {'from': [0.8, 0, 8], 'to': [15.2, 16, 8], 'shade': False,
         'rotation': {'origin': [8, 8, 8], 'axis': 'y', 'angle': 45, 'rescale': True},
         'faces': {'north': {'uv': [0, 0, 16, 16], 'texture': tex_key, **face_extra},
                   'south': {'uv': [0, 0, 16, 16], 'texture': tex_key, **face_extra}}},
        {'from': [8, 0, 0.8], 'to': [8, 16, 15.2], 'shade': False,
         'rotation': {'origin': [8, 8, 8], 'axis': 'y', 'angle': 45, 'rescale': True},
         'faces': {'west': {'uv': [0, 0, 16, 16], 'texture': tex_key, **face_extra},
                   'east': {'uv': [0, 0, 16, 16], 'texture': tex_key, **face_extra}}}]}

def cube_model(tex_key='#all', tint=None):
    extra = {'tintindex': tint} if tint is not None else {}
    faces = {f: {'uv': [0, 0, 16, 16], 'texture': tex_key, **extra}
             for f in ('down', 'up', 'north', 'south', 'west', 'east')}
    return {'elements': [{'from': [0, 0, 0], 'to': [16, 16, 16], 'faces': faces}]}

def crop_model():
    return {'ambientocclusion': False, 'textures': {'particle': '#crop'}, 'elements': [
        {'from': [4, -1, 0], 'to': [4, 15, 16], 'shade': False,
         'faces': {'west': {'uv': [0, 0, 16, 16], 'texture': '#crop'},
                   'east': {'uv': [0, 0, 16, 16], 'texture': '#crop'}}},
        {'from': [12, -1, 0], 'to': [12, 15, 16], 'shade': False,
         'faces': {'west': {'uv': [0, 0, 16, 16], 'texture': '#crop'},
                   'east': {'uv': [0, 0, 16, 16], 'texture': '#crop'}}},
        {'from': [0, -1, 4], 'to': [16, 15, 4], 'shade': False,
         'faces': {'north': {'uv': [0, 0, 16, 16], 'texture': '#crop'},
                   'south': {'uv': [0, 0, 16, 16], 'texture': '#crop'}}},
        {'from': [0, -1, 12], 'to': [16, 15, 12], 'shade': False,
         'faces': {'north': {'uv': [0, 0, 16, 16], 'texture': '#crop'},
                   'south': {'uv': [0, 0, 16, 16], 'texture': '#crop'}}}]}

def model(path):
    ns, p = path.split(':') if ':' in path else ('minecraft', path)
    f = os.path.join(res, 'assets', ns, 'models', p + '.json')
    if os.path.exists(f):
        return json.load(open(f))
    if p == 'block/cross':
        return cross_model('#cross')
    if p == 'block/tinted_cross':
        return cross_model('#cross', tint=0)
    if p == 'block/template_seagrass':
        return cross_model('#texture')
    if p == 'block/crop':
        return crop_model()
    if p in ('block/leaves', 'block/cube_all'):
        return cube_model('#all')
    if p == 'block/block':
        return {}
    if p == 'block/coral_fan':
        # Minecraft's coral fan: two crossed planes tilted slightly up from the floor.
        return {'ambientocclusion': False, 'textures': {'particle': '#fan'}, 'elements': [
            {'from': [0, 0, 8], 'to': [16, 16, 8], 'shade': False,
             'rotation': {'origin': [8, 0, 8], 'axis': 'x', 'angle': 22.5, 'rescale': False},
             'faces': {'north': {'uv': [0, 0, 16, 16], 'texture': '#fan'},
                       'south': {'uv': [0, 0, 16, 16], 'texture': '#fan'}}},
            {'from': [0, 0, 8], 'to': [16, 16, 8], 'shade': False,
             'rotation': {'origin': [8, 0, 8], 'axis': 'x', 'angle': -22.5, 'rescale': False},
             'faces': {'north': {'uv': [0, 0, 16, 16], 'texture': '#fan'},
                       'south': {'uv': [0, 0, 16, 16], 'texture': '#fan'}}},
            {'from': [8, 0, 0], 'to': [8, 16, 16], 'shade': False,
             'rotation': {'origin': [8, 0, 8], 'axis': 'z', 'angle': 22.5, 'rescale': False},
             'faces': {'west': {'uv': [0, 0, 16, 16], 'texture': '#fan'},
                       'east': {'uv': [0, 0, 16, 16], 'texture': '#fan'}}},
            {'from': [8, 0, 0], 'to': [8, 16, 16], 'shade': False,
             'rotation': {'origin': [8, 0, 8], 'axis': 'z', 'angle': -22.5, 'rescale': False},
             'faces': {'west': {'uv': [0, 0, 16, 16], 'texture': '#fan'},
                       'east': {'uv': [0, 0, 16, 16], 'texture': '#fan'}}}]}
    if p == 'block/coral_wall_fan':
        # Facing north (attached to the south wall, z=16).
        return {'ambientocclusion': False, 'textures': {'particle': '#fan'}, 'elements': [
            {'from': [0, 4, 0], 'to': [16, 4, 16], 'shade': False,
             'rotation': {'origin': [8, 4, 16], 'axis': 'x', 'angle': 22.5, 'rescale': False},
             'faces': {'up': {'uv': [0, 0, 16, 16], 'texture': '#fan'},
                       'down': {'uv': [0, 0, 16, 16], 'texture': '#fan'}}},
            {'from': [0, 4, 0], 'to': [16, 4, 16], 'shade': False,
             'rotation': {'origin': [8, 4, 16], 'axis': 'x', 'angle': -22.5, 'rescale': False},
             'faces': {'up': {'uv': [0, 0, 16, 16], 'texture': '#fan'},
                       'down': {'uv': [0, 0, 16, 16], 'texture': '#fan'}}}]}
    if p in ('block/bamboo_small_leaves', 'block/bamboo_large_leaves'):
        return cross_model('#texture')
    raise SystemExit('no model ' + path)

def flatten(path):
    """A model's elements and texture resolver, through its parents."""
    m = model(path)
    textures = dict(m.get('textures', {}))
    elements = m.get('elements')
    p = m.get('parent')
    while p:
        pm = model(p)
        for k, v in pm.get('textures', {}).items():
            textures.setdefault(k, v)
        if elements is None:
            elements = pm.get('elements')
        p = pm.get('parent')
    def tex(ref):
        seen = 0
        while ref.startswith('#'):
            if ref[1:] not in textures:
                return None
            ref = textures[ref[1:]]
            seen += 1
            assert seen < 10, (path, ref)
        return ref
    return elements or [], tex

FACE_CORNERS = {
    'down':  [(0, 0, 1), (0, 0, 0), (1, 0, 0), (1, 0, 1)],
    'up':    [(0, 1, 0), (0, 1, 1), (1, 1, 1), (1, 1, 0)],
    'north': [(1, 1, 0), (1, 0, 0), (0, 0, 0), (0, 1, 0)],
    'south': [(0, 1, 1), (0, 0, 1), (1, 0, 1), (1, 1, 1)],
    'west':  [(0, 1, 0), (0, 0, 0), (0, 0, 1), (0, 1, 1)],
    'east':  [(1, 1, 1), (1, 0, 1), (1, 0, 0), (1, 1, 0)],
}
NORMALS = {'east': (1, 0, 0), 'west': (-1, 0, 0), 'up': (0, 1, 0), 'down': (0, -1, 0), 'south': (0, 0, 1), 'north': (0, 0, -1)}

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

def turn_blockstate(p, x_turn, y_turn):
    # Minecraft applies X rotation first (about block centre [8,8,8]), then Y. Both turn the
    # opposite way to `rotate`'s right-handed one: x 270 takes a layer on the floor to the
    # north wall, y 90 takes north to east.
    x, y, z = p[0] - 8, p[1] - 8, p[2] - 8
    if x_turn:
        x, y, z = rotate((x, y, z), 'x', -x_turn)
    if y_turn:
        x, y, z = rotate((x, y, z), 'y', -y_turn)
    return (x + 8, y + 8, z + 8)

def turn_normal(n, x_turn, y_turn):
    if x_turn:
        n = rotate(n, 'x', -x_turn)
    if y_turn:
        n = rotate(n, 'y', -y_turn)
    return n

def bake(path, y_turn=0, x_turn=0):
    """Quads: (corners in blocks, uvs 0..1, texture id, tintindex, engine face)."""
    elements, tex = flatten(path)
    quads = []
    for e in elements:
        f, t = e['from'], e['to']
        r = e.get('rotation')
        for face, info in e['faces'].items():
            resolved = tex(info['texture'])
            if info['texture'] == '#missing' or resolved in ('tfc:block/empty', 'missing'):
                continue
            if resolved is None:
                # A placeholder (`#fan`, `#crop`...) the caller swaps for a real texture.
                resolved = info['texture']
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
            if x_turn or y_turn:
                corners = [turn_blockstate(p, x_turn, y_turn) for p in corners]
                normal = turn_normal(normal, x_turn, y_turn)
            uv = info.get('uv') or default_uv(face, f, t)
            rot = info.get('rotation', 0) // 90
            uvs = []
            for i in range(4):
                s = (i + rot) % 4
                uvs.append((uv[0] if s in (0, 1) else uv[2], uv[1] if s in (0, 3) else uv[3]))
            if e.get('shade', True) is False:
                shade = 'PosY'
            else:
                axis = max(range(3), key=lambda i: abs(normal[i]))
                shade = [('PosX', 'NegX'), ('PosY', 'NegY'), ('PosZ', 'NegZ')][axis][0 if normal[axis] > 0 else 1]
            quads.append(([tuple(round(v / 16, 5) for v in p) for p in corners],
                          [tuple(round(v / 16, 5) for v in u) for u in uvs],
                          resolved, info.get('tintindex'), shade))
    return quads

STAGES = ['dormant', 'sprouting', 'budding', 'blooming', 'seeding', 'dying']

def staged(path, y_turn=0, x_turn=0):
    m = model(path)
    if 'loader' in m:
        return [bake(m[s]['parent'], y_turn, x_turn) for s in STAGES]
    b = bake(path, y_turn, x_turn)
    return [b] * 6

def matches(when, props):
    if when is None:
        return True
    if 'OR' in when:
        return any(matches(sub, props) for sub in when['OR'])
    if 'AND' in when:
        return all(matches(sub, props) for sub in when['AND'])
    for k, want in when.items():
        if k not in props:
            return False
        got = props[k]
        want_s = str(want).lower() if isinstance(want, bool) else str(want)
        got_s = str(got).lower() if isinstance(got, bool) else str(got)
        if got_s not in want_s.split('|'):
            return False
    return True

def multipart_variants(bs, props):
    """Combines every matching multipart entry for `props` into (weight, six quad lists)."""
    combos = [(1, [[] for _ in STAGES])]
    for part in bs['multipart']:
        if not matches(part.get('when'), props):
            continue
        opts = part['apply'] if isinstance(part['apply'], list) else [part['apply']]
        combos = [(w * o.get('weight', 1),
                   [a + b for a, b in zip(q, staged(o['model'], o.get('y', 0), o.get('x', 0)))])
                  for w, q in combos for o in opts]
    return combos

# ---- textures bigger than a tile (and animated strips) ----
TILE = 16
_png_size_cache = {}
_png_alpha_cache = {}

def engine_png_path(t):
    return os.path.join(engine_tex_dir, tex_file(t))

def png_size(t):
    if t not in _png_size_cache:
        d = open(engine_png_path(t), 'rb').read(24)
        _png_size_cache[t] = struct.unpack('>II', d[16:24])
    return _png_size_cache[t]

def png_alpha(t):
    if t in _png_alpha_cache:
        return _png_alpha_cache[t]
    raw_file = open(engine_png_path(t), 'rb').read()
    pos, idat, head = 8, b'', None
    while pos < len(raw_file):
        length, kind = struct.unpack('>I4s', raw_file[pos:pos + 8])
        body = raw_file[pos + 8:pos + 8 + length]
        if kind == b'IHDR': head = struct.unpack('>IIBBBBB', body)
        elif kind == b'IDAT': idat += body
        pos += 12 + length
    w, h, depth, colour, _, _, interlace = head
    channels = {6: 4, 4: 2}.get(colour)
    if depth != 8 or interlace or channels is None:
        _png_alpha_cache[t] = None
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
    _png_alpha_cache[t] = rows
    return rows

def tile_drawn(t, col, row):
    alpha = png_alpha(t)
    if alpha is None: return True
    return any(alpha[y][x] for y in range(row * TILE, (row + 1) * TILE) for x in range(col * TILE, (col + 1) * TILE))

def split_large(quads):
    out = []
    for corners, uvs, t, tint, shade in quads:
        w, h = png_size(t)
        # Animated strip (e.g. milfoil, kelp): treat as its top square frame.
        if h > w and h % w == 0:
            h = w
        if (w, h) == (TILE, TILE):
            out.append((corners, uvs, (t, (0, 0)), tint, shade)); continue
        assert w == h and w % TILE == 0, (t, w, h)
        n = w // TILE
        lerp = lambda p, a, b: tuple(p[0][k] + a * (p[1][k] - p[0][k]) + b * (p[3][k] - p[0][k]) for k in range(len(p[0])))
        du = (uvs[1][0] - uvs[0][0], uvs[3][0] - uvs[0][0])
        dv = (uvs[1][1] - uvs[0][1], uvs[3][1] - uvs[0][1])
        det = du[0] * dv[1] - du[1] * dv[0]
        if abs(det) < 1e-9:
            out.append((corners, uvs, (t, (0, 0)), tint, shade)); continue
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
                sub_uv = [(u * n - col, v * n - row) for u, v in (lerp(uvs, a, b) for a, b in st)]
                out.append((sub, sub_uv, (t, (col, row)), tint, shade))
    return out

# ---- engine look/model table accumulator ----
all_textures = []
tex_index = {}
models = {}

def add_tex(t_tile):
    if t_tile not in tex_index:
        tex_index[t_tile] = len(all_textures)
        all_textures.append(t_tile)
    return tex_index[t_tile]

def register_look(vs, tint_fn, offset=False, colour='None', life=(False, [-0.124, 0.25, 0.42, 0.5, 0.75, 0.88])):
    textures = []
    looks = []
    for weight, stages in vs:
        refs = []
        for quads in stages:
            body = []
            for corners, uvs, t, tint, shade in split_large(quads):
                corners = [tuple(round(v, 5) for v in p) for p in corners]
                uvs = [tuple(round(v, 5) for v in u) for u in uvs]
                add_tex(t)
                if t not in textures:
                    textures.append(t)
                tint_on = bool(tint_fn(tint))
                c = ', '.join('[' + ', '.join(f32(v) for v in p) + ']' for p in corners)
                u = ', '.join('[' + ', '.join(f32(v) for v in u) + ']' for u in uvs)
                body.append(f'q([{c}], [{u}], {textures.index(t)}, {str(tint_on).lower()}, Face::{shade})')
            key = tuple(body)
            if key not in models:
                models[key] = f'MODEL_{len(models)}'
            refs.append(models[key])
        looks.append((weight, refs))
    return dict(textures=[tex_index[t] for t in textures], looks=looks, offset=offset, colour=colour, life=life)

def fmt_look(lk, indent='    ', comment=None):
    wet, t = lk['life']
    c = f'{indent}// {comment}\n' if comment else ''
    lines = [
        f'{c}{indent}PlantLook {{',
        f'{indent}    textures: &[{", ".join(str(i) for i in lk["textures"])}],',
        f'{indent}    variants: &[',
    ]
    for w, refs in lk['looks']:
        lines.append(f'{indent}        ({w}, [{", ".join("&" + r for r in refs)}]),')
    lines += [
        f'{indent}    ],',
        f'{indent}    colour: {lk["colour"]},',
        f'{indent}    offset: {str(lk["offset"]).lower()},',
        f'{indent}    lifecycle: Lifecycle {{ wet_season: {str(wet).lower()}, bloom_offset: {f32(t[0])}, blooming_end: {f32(t[1])}, seeding_end: {f32(t[2])}, dying_end: {f32(t[3])}, dormant_end: {f32(t[4])}, sprouting_end: {f32(t[5])} }},',
        f'{indent}}}',
    ]
    return '\n'.join(lines)

def tint_for_plant(n):
    if n in tinted:
        if n in foliage or enum.get(n, ('',))[0] in foliage_types:
            return 'Some(ColourMap::Evergreen)', lambda tint: tint == 0
        if enum.get(n, ('',))[0] == 'TALL_GRASS':
            return 'Some(ColourMap::TallGrass)', lambda tint: tint in (0, 1)
        return 'Some(ColourMap::Grass)', lambda tint: tint in (0, 1)
    return 'None', lambda tint: False

def plant_variants(n, part=None):
    bs = json.load(open(os.path.join(assets, 'blockstates/plant', n + '.json')))
    if 'variants' in bs:
        out = []
        for k, v in bs['variants'].items():
            parts = dict(kv.split('=') for kv in k.split(',') if '=' in kv)
            if part is not None and parts.get('part') != part:
                continue
            if 'age' in parts and parts['age'] not in ('0', '1', '2', '3'):
                continue
            if 'stage' in parts and parts['stage'] != '0':
                continue
            for x in (v if isinstance(v, list) else [v]):
                out.append((x.get('weight', 1), staged(x['model'], x.get('y', 0), x.get('x', 0))))
        return out
    props = {}
    if part is not None:
        props['part'] = part
    # Check if multipart references age (e.g. tall grass ages 1..3)
    uses_age = any('age' in (p.get('when') or {}) for p in bs['multipart'])
    if uses_age:
        ages = sorted({str(p['when']['age']) for p in bs['multipart'] if 'age' in (p.get('when') or {})})
        out = []
        for a in ages:
            out.extend(multipart_variants(bs, {**props, 'age': a}))
        return out
    return multipart_variants(bs, props)

# ---- placement modifiers -> Rust ----
def climate_rust(cl):
    def pair(lo_k, hi_k, dlo, dhi):
        return f'({fmt_f32(cl.get(lo_k, dlo))}, {fmt_f32(cl.get(hi_k, dhi))})'
    ftypes = ', '.join(f'ForestType::{camel(t)}' for t in cl.get('forest_types', []))
    return (
        f'FeatureClimate {{ '
        f'temperature: {pair("min_temperature", "max_temperature", float("-inf"), float("inf"))}, '
        f'groundwater: {pair("min_groundwater", "max_groundwater", float("-inf"), float("inf"))}, '
        f'rain_variance: {pair("min_rain_variance", "max_rain_variance", -1.0, 1.0)}, '
        f'rain_variance_absolute: {str(cl.get("rain_variance_absolute", False)).lower()}, '
        f'forest: ({cl.get("min_forest", 0)}, {cl.get("max_forest", 4)}), '
        f'forest_types: &[{ftypes}], '
        f'elevation: ({cl.get("min_elevation", -64)}, {cl.get("max_elevation", 320)}), '
        f'fuzzy: {str(cl.get("fuzzy", False)).lower()}, '
        f'ignore_rivers: {str(cl.get("ignore_rivers", False)).lower()} }}'
    )

def modifier_rust(p):
    t = p['type']
    if t == 'minecraft:heightmap':
        return 'Modifier::Heightmap'
    if t == 'minecraft:in_square':
        return 'Modifier::InSquare'
    if t == 'minecraft:rarity_filter':
        return f'Modifier::Rarity({p["chance"]})'
    if t == 'minecraft:count':
        return f'Modifier::Count({p["count"]})'
    if t == 'minecraft:height_range':
        h = p['height']
        assert h['type'] == 'uniform', h
        return f'Modifier::HeightRange({h["min_inclusive"]["absolute"]}, {h["max_inclusive"]["absolute"]})'
    if t == 'tfc:carving_mask':
        return f'Modifier::CarvingMask({p["min_y"]["absolute"]}, {p["max_y"]["absolute"]})'
    if t == 'tfc:climate':
        return f'Modifier::Climate({climate_rust(p)})'
    if t == 'tfc:near_fluid':
        return f'Modifier::NearFluid({p["radius"]})'
    if t == 'block_predicate_filter':
        pt = p['predicate']['type']
        if pt == 'tfc:air_or_empty_fluid':
            return 'Modifier::AirOrEmptyFluid'
        if pt == 'tfc:replaceable':
            return 'Modifier::Replaceable'
        if pt == 'would_survive':
            return None
        raise SystemExit(f'unhandled predicate {pt}')
    raise SystemExit(f'unhandled modifier {p}')

def fmt_plant_climate(cl):
    return (
        f'PlantClimate {{ '
        f'temperature: ({fmt_f32(cl.get("min_temperature", float("-inf")))}, {fmt_f32(cl.get("max_temperature", float("inf")))}), '
        f'groundwater: ({fmt_f32(cl.get("min_groundwater", float("-inf")))}, {fmt_f32(cl.get("max_groundwater", float("inf")))}), '
        f'rain_variance: ({fmt_f32(cl.get("min_rain_variance", -1.0))}, {fmt_f32(cl.get("max_rain_variance", 1.0))}), '
        f'rain_variance_absolute: {str(cl.get("rain_variance_absolute", False)).lower()} }}'
    )

# ---- 1. Single & tall plants (LAND, CLAY_INDICATORS, OCEAN, VEIN_INDICATORS) ----
SINGLE_FOOTING = {
    'STANDARD': 'Footing::Soil',
    'SHRUB': 'Footing::Soil',
    'SHORT_SHRUB': 'Footing::Soil',
    'FLOWERBED': 'Footing::Soil',
    'DRY': 'Footing::Dry',
    'DEAD_BUSH': 'Footing::DeadBush',
    'WATER': 'Footing::Underwater(Fluid::Salt)',
    'WATER_FRESH': 'Footing::Underwater(Fluid::Fresh)',
    'GRASS_WATER': 'Footing::Underwater(Fluid::Salt)',
    'GRASS_WATER_FRESH': 'Footing::Underwater(Fluid::Fresh)',
    'FLOATING': 'Footing::Floating(Fluid::Salt)',
    'FLOATING_FRESH': 'Footing::Floating(Fluid::Fresh)',
}
TALL_TYPES = {'TALL_GRASS', 'TALL_SHRUB', 'TALL_WATER', 'TALL_WATER_FRESH'}

def patch_info(n):
    bt = enum[n][0]
    if n == 'blood_lily':
        return dict(
            name=n, tall=False, footing='Footing::Soil', holds='None',
            rarity=1, tries=1, spread=1, dynamic=False,
            cl=dict(min_temperature=-40.0, max_temperature=40.0, min_groundwater=0.0, max_groundwater=500.0),
            forest=(0, 4), elev=(-64, 320), no_solid=False, above_tide='None', shallow='None',
            non_solid=f'tfc:plant/{n}' in NON_SOLID_BLOCKS,
            replaceable=f'tfc:plant/{n}' in REPLACEABLE_BLOCKS,
            offset=True,
        )
    pf = read_pf('plant/' + n + '_patch')
    cf = read_cf('plant/' + n + '_patch')
    cfg = cf['config']
    dynamic = cf['type'] == 'tfc:dynamic_random_patch'
    sub = cfg['feature']
    sub_mods = []
    if isinstance(sub, str):
        sub_mods = read_pf(sub.split(':', 1)[1])['placement']
    elif isinstance(sub, dict):
        sub_mods = sub.get('placement', [])
    rarity = next((p['chance'] for p in pf['placement'] if p['type'] == 'minecraft:rarity_filter'), 1)
    cl = next(p for p in pf['placement'] if p['type'] == 'tfc:climate')
    no_solid = any(p['type'] == 'tfc:no_solid_neighbors' for p in sub_mods)
    it = next((p for p in sub_mods if p['type'] == 'tfc:intertidal'), None)
    above_tide = f'Some({it.get("min_elevation", 0)})' if it else 'None'
    sw = next((p for p in sub_mods if p['type'] == 'tfc:shallow_water'), None)
    shallow = f'Some(({sw.get("min_depth", 0)}, {sw["max_depth"]}))' if sw else 'None'
    tall = bt in TALL_TYPES
    if tall:
        if bt == 'TALL_WATER':
            if n == 'badderlocks':
                footing = 'Footing::SubmergedTall(Fluid::Salt)'
            else:
                halo = 'true' if f'tfc:plant/{n}' in HALOPHYTE_BLOCKS else 'false'
                footing = f'Footing::Emergent {{ water: Fluid::Salt, halophyte: {halo} }}'
            holds = 'Some(Fluid::Salt)'
        elif bt == 'TALL_WATER_FRESH':
            halo = 'true' if f'tfc:plant/{n}' in HALOPHYTE_BLOCKS else 'false'
            footing = f'Footing::Emergent {{ water: Fluid::Fresh, halophyte: {halo} }}'
            holds = 'Some(Fluid::Fresh)'
        else:
            footing = 'Footing::Soil'
            holds = 'None'
    else:
        footing = SINGLE_FOOTING[bt]
        if bt in ('WATER', 'GRASS_WATER'):
            holds = 'Some(Fluid::Salt)'
        elif bt in ('WATER_FRESH', 'GRASS_WATER_FRESH'):
            holds = 'Some(Fluid::Fresh)'
        else:
            holds = 'None'
    return dict(
        name=n, tall=tall, footing=footing, holds=holds,
        rarity=rarity, tries=cfg.get('tries', 128), spread=cfg['xz_spread'], dynamic=dynamic,
        cl=cl, forest=(cl.get('min_forest', 0), cl.get('max_forest', 4)),
        elev=(cl.get('min_elevation', -64), cl.get('max_elevation', 320)),
        no_solid=no_solid, above_tide=above_tide, shallow=shallow,
        non_solid=f'tfc:plant/{n}' in NON_SOLID_BLOCKS,
        replaceable=f'tfc:plant/{n}' in REPLACEABLE_BLOCKS,
        offset=bt in ('STANDARD', 'DRY', 'DEAD_BUSH', 'WATER', 'WATER_FRESH', 'GRASS_WATER', 'GRASS_WATER_FRESH'),
    )

def tag_patch_names(tag_name):
    return [v.split('/')[-1][:-len('_patch')] for v in read_feature_tag(tag_name)
            if v.startswith('tfc:plant/') and v.endswith('_patch')
            and v.split('/')[-1][:-len('_patch')] in enum
            and enum[v.split('/')[-1][:-len('_patch')]][0] in (set(SINGLE_FOOTING) | TALL_TYPES)]

land_patch_names = tag_patch_names('land_plants')
clay_patch_names = tag_patch_names('clay_indicators')
ocean_patch_names = tag_patch_names('ocean_plants')

land_singles = [n for n in land_patch_names if enum[n][0] in SINGLE_FOOTING]
clay_singles = [n for n in clay_patch_names if enum[n][0] in SINGLE_FOOTING]
ocean_singles = [n for n in ocean_patch_names if enum[n][0] in SINGLE_FOOTING]
vein_singles = ['blood_lily']
all_single_names = land_singles + clay_singles + ocean_singles + vein_singles

land_talls = [n for n in land_patch_names if enum[n][0] in TALL_TYPES]
clay_talls = [n for n in clay_patch_names if enum[n][0] in TALL_TYPES]
ocean_talls = [n for n in ocean_patch_names if enum[n][0] in TALL_TYPES]
all_tall_names = land_talls + clay_talls + ocean_talls

single_infos = [patch_info(n) for n in all_single_names]
tall_infos = [patch_info(n) for n in all_tall_names]

single_looks = []
for p in single_infos:
    col, tfn = tint_for_plant(p['name'])
    single_looks.append((p['name'], register_look(plant_variants(p['name']), tfn, offset=p['offset'], colour=col, life=lifecycle(p['name']))))

tall_looks = []
for p in tall_infos:
    col, tfn = tint_for_plant(p['name'])
    life = lifecycle(p['name'])
    # Minecraft's XZ offset: tall grasses are nudged off the grid, tall shrubs and water plants aren't.
    nudged = enum[p['name']][0] == 'TALL_GRASS'
    lo = register_look(plant_variants(p['name'], 'lower'), tfn, offset=nudged, colour=col, life=life)
    hi = register_look(plant_variants(p['name'], 'upper'), tfn, offset=nudged, colour=col, life=life)
    tall_looks.append((p['name'], lo, hi))

# ---- 2. Kelp ----
kelp_names = ['winged', 'leafy']
winged_body = register_look(plant_variants('winged_kelp_plant'), lambda _: False)
winged_head = register_look(plant_variants('winged_kelp'), lambda _: False)
kelp_looks = [('winged', winged_body, winged_head), ('leafy', winged_body, winged_head)]

# ---- 3. Column plants & features ----
column_names = ['hanging_vines', 'spanish_moss', 'liana', 'tree_fern', 'arundo', 'flame_vine', 'cycad']
column_looks = []
for n in column_names:
    col, tfn = tint_for_plant(n)
    life = lifecycle(n)
    # The body is its own plant in TFC's tint list (the cycad's trunk isn't tinted).
    body_col, body_tfn = tint_for_plant(n + '_plant')
    body = register_look(plant_variants(n + '_plant'), body_tfn, offset=False, colour=body_col, life=life)
    head = register_look(plant_variants(n), tfn, offset=False, colour=col, life=life)
    column_looks.append((n, body, head))

COLUMN_FEATURE_ORDER = [
    'hanging_vines', 'hanging_vines_cave', 'spanish_moss', 'liana',
    'tree_fern', 'arundo', 'flame_vine', 'cycad', 'arundo_forest',
]
column_features = []
for fname in COLUMN_FEATURE_ORDER:
    pf = read_pf('plant/' + fname)
    cf = read_cf('plant/' + fname)
    cfg = cf['config']
    plant_id = cfg['head'].split('/')[-1]
    grows = 'Grows::Down' if cf['type'] == 'tfc:weeping_vines' else 'Grows::Up'
    mods = [m for m in (modifier_rust(p) for p in pf['placement']) if m is not None]
    column_features.append(dict(
        name=fname, plant=camel(plant_id), grows=grows,
        tries=cfg['tries'], radius=cfg['radius'],
        height=(cfg['min_height'], cfg['max_height']),
        mods=mods,
    ))

# ---- 4. Creeping plants (ocean + land) ----
OCEAN_CREEPING = ['anemone_purple', 'anemone_green', 'barnacles', 'mussels']
LAND_CREEPING = ['cobblestone_lichen', 'ivy', 'morning_glory', 'philodendron', 'moss', 'reindeer_lichen', 'elegant_sunburst_lichen']
creeping_names = OCEAN_CREEPING + LAND_CREEPING
DIRS = [('down', 'Down'), ('up', 'Up'), ('north', 'North'), ('south', 'South'), ('west', 'West'), ('east', 'East')]

creeping_looks = []
for n in creeping_names:
    bs = json.load(open(os.path.join(assets, 'blockstates/plant', n + '.json')))
    col, tfn = tint_for_plant(n)
    life = lifecycle(n)
    has_open = any('open' in (p.get('when') or {}) for p in bs['multipart'])
    closed_arr, open_arr = [], []
    for dk, _ in DIRS:
        if has_open:
            vc = multipart_variants(bs, {dk: 'true', 'open': 'false'})
            vo = multipart_variants(bs, {dk: 'true', 'open': 'true'})
            closed_arr.append(register_look(vc, tfn, offset=False, colour=col, life=life))
            open_arr.append(register_look(vo, tfn, offset=False, colour=col, life=life))
        else:
            v = multipart_variants(bs, {dk: 'true'})
            lk = register_look(v, tfn, offset=False, colour=col, life=life)
            closed_arr.append(lk)
            open_arr.append(lk)
    creeping_looks.append((n, closed_arr, open_arr))

# ---- 5. Rotatable ocean plants ----
rotatable_names = ['starfish', 'anemone_large_purple', 'anemone_large_orange']
rotatable_looks = []
for n in rotatable_names:
    bs = json.load(open(os.path.join(assets, 'blockstates/plant', n + '.json')))
    has_open = any('open' in (p.get('when') or {}) for p in bs['multipart'])
    closed_arr, open_arr = [], []
    for dk, _ in DIRS:
        if has_open:
            closed_arr.append(register_look(multipart_variants(bs, {'facing': dk, 'open': 'false'}), lambda _: False))
            open_arr.append(register_look(multipart_variants(bs, {'facing': dk, 'open': 'true'}), lambda _: False))
        else:
            lk = register_look(multipart_variants(bs, {'facing': dk}), lambda _: False)
            closed_arr.append(lk)
            open_arr.append(lk)
    rotatable_looks.append((n, closed_arr, open_arr))

# ---- 6. Giant kelp, jungle vines, saguaro, saguaro fruit ----
def dir_looks(bs_name, extra_props=None):
    bs = json.load(open(os.path.join(assets, 'blockstates/plant', bs_name + '.json')))
    arr = []
    for dk, _ in DIRS:
        props = {dk: 'true'}
        if extra_props: props.update(extra_props)
        arr.append(register_look(multipart_variants(bs, props), lambda _: False))
    return arr

giant_kelp_looks = dir_looks('giant_kelp_plant')
jungle_vine_looks = []
jbs = json.load(open(os.path.join(assets, 'blockstates/plant/jungle_vines.json')))
for dk, _ in DIRS:
    props = {dk: 'true'}
    col, tfn = tint_for_plant('jungle_vines')
    vs = multipart_variants(jbs, props)
    jungle_vine_looks.append(register_look(vs, tfn, offset=False, colour=col, life=lifecycle('jungle_vines')))
saguaro_looks = dir_looks('saguaro')

gfk_bs = json.load(open(os.path.join(assets, 'blockstates/plant/giant_kelp_flower.json')))
giant_kelp_flower_looks = []
for age in ('0', '5'):
    arr = []
    for dk, _ in DIRS:
        arr.append(register_look(multipart_variants(gfk_bs, {'facing': dk, 'age': age}), lambda _: False))
    giant_kelp_flower_looks.append(arr)

saguaro_fruit_look = register_look(plant_variants('saguaro_fruit'), lambda _: False)

# ---- 7. Bamboo ----
bamboo_looks = []
gbb_bs = json.load(open(os.path.join(assets, 'blockstates/plant/golden_bamboo.json')))
for kind, stalk_tex in (('green', 'minecraft:block/bamboo_stalk'), ('golden', None)):
    row = []
    for leaf_mode, leaf_tex in (('none', None), ('small', 'minecraft:block/bamboo_small_leaves'), ('large', 'minecraft:block/bamboo_large_leaves')):
        vs = multipart_variants(gbb_bs, {'age': '0', 'leaves': 'none'})
        if stalk_tex:
            vs = [(w, [[(c, u, stalk_tex if 'golden_bamboo' in t else t, tint, sh) for c, u, t, tint, sh in qlist] for qlist in st]) for w, st in vs]
        if leaf_tex:
            leaf_q = bake('minecraft:block/cross')
            leaf_q = [(c, u, leaf_tex, tint, sh) for c, u, _, tint, sh in leaf_q]
            vs = [(w, [qlist + leaf_q for qlist in st]) for w, st in vs]
        row.append(register_look(vs, lambda _: False))
    bamboo_looks.append((kind, row))

# ---- 8. Groundcover ----
groundcover_names = ['clam', 'mollusk', 'mussel', 'driftwood', 'seaweed', 'guano', 'salt_lick', 'pumice', 'obsidian_shard', 'sea_urchin']
groundcover_looks = []
for n in groundcover_names:
    bs = json.load(open(os.path.join(assets, 'blockstates/groundcover', n + '.json')))
    vs = []
    for v in bs['variants'].values():
        for x in (v if isinstance(v, list) else [v]):
            vs.append((x.get('weight', 1), staged(x['model'], x.get('y', 0), x.get('x', 0))))
    groundcover_looks.append((n, register_look(vs, lambda _: False)))

# ---- 9. Corals ----
coral_names = ['tube', 'brain', 'bubble', 'fire', 'horn']
coral_looks = []
coral_block_textures = []
for c in coral_names:
    plant_q = [(co, u, f'minecraft:block/{c}_coral', ti, sh) for co, u, _, ti, sh in bake('minecraft:block/cross')]
    fan_q = [(co, u, f'minecraft:block/{c}_coral_fan', ti, sh) for co, u, _, ti, sh in bake('minecraft:block/coral_fan')]
    wf_n = [(co, u, f'minecraft:block/{c}_coral_fan', ti, sh) for co, u, _, ti, sh in bake('minecraft:block/coral_wall_fan', y_turn=0)]
    wf_s = [(co, u, f'minecraft:block/{c}_coral_fan', ti, sh) for co, u, _, ti, sh in bake('minecraft:block/coral_wall_fan', y_turn=180)]
    wf_w = [(co, u, f'minecraft:block/{c}_coral_fan', ti, sh) for co, u, _, ti, sh in bake('minecraft:block/coral_wall_fan', y_turn=270)]
    wf_e = [(co, u, f'minecraft:block/{c}_coral_fan', ti, sh) for co, u, _, ti, sh in bake('minecraft:block/coral_wall_fan', y_turn=90)]
    arr = [register_look([(1, [q] * 6)], lambda _: False) for q in (plant_q, fan_q, wf_n, wf_s, wf_w, wf_e)]
    coral_looks.append((c, arr))
    coral_block_textures.append(add_tex((f'minecraft:block/{c}_coral_block', (0, 0))))

# ---- 10. Crops ----
crop_names = [v.split('/')[-1][:-len('_patch')] for v in read_feature_tag('crops')]
crop_infos = []
crop_looks = []
for n in crop_names:
    pf = read_pf('plant/wild_crop/' + n + '_patch')
    cf = read_cf('plant/wild_crop/' + n + '_patch')
    cfg = cf['config']
    sub = read_pf(cfg['feature'].split(':', 1)[1])
    sub_cf = read_cf(sub['feature'].split(':', 1)[1])
    ct = sub_cf['type']
    if ct == 'tfc:tall_wild_crop': kind = 'Tall'
    elif ct == 'tfc:spreading_crop': kind = 'Spreading'
    elif ct == 'tfc:block_with_fluid': kind = 'Flooded'
    else: kind = 'Single'
    rarity = next((p['chance'] for p in pf['placement'] if p['type'] == 'minecraft:rarity_filter'), 1)
    cl = next(p for p in pf['placement'] if p['type'] == 'tfc:climate')
    crop_infos.append(dict(name=n, kind=kind, rarity=rarity, tries=cfg['tries'], spread=cfg['xz_spread'], cl=cl))
    bs = json.load(open(os.path.join(assets, 'blockstates/wild_crop', n + '.json')))
    empty_lk = register_look([(1, [[] for _ in STAGES])], lambda _: False)
    def crop_lk(part, mature):
        if kind != 'Tall' and part == 'top':
            return empty_lk
        if 'multipart' in bs:
            # Pumpkin and melon: the plant, and a stem for each side with fruit (none here).
            return register_look(multipart_variants(bs, {'mature': str(mature).lower()}),
                                 lambda t: t == 0, colour='Some(ColourMap::Grass)' if mature else 'None')
        key_opts = []
        for k, v in bs.get('variants', {}).items():
            parts = dict(kv.split('=') for kv in k.split(',') if '=' in kv)
            if parts.get('mature') != str(mature).lower():
                continue
            if kind == 'Tall' and parts.get('part') != part:
                continue
            for x in (v if isinstance(v, list) else [v]):
                key_opts.append((x.get('weight', 1), staged(x['model'], x.get('y', 0), x.get('x', 0))))
        if not key_opts:
            return empty_lk
        return register_look(key_opts, lambda t: t == 0, colour='Some(ColourMap::Grass)' if mature else 'None')
    crop_looks.append((n, [crop_lk('bottom', False), crop_lk('bottom', True)], [crop_lk('top', False), crop_lk('top', True)]))

# ---- 11. Berry bushes & canes ----
LIFE_MAP = {'DORMANT': 'Dormant', 'HEALTHY': 'Healthy', 'FLOWERING': 'Flowering', 'FRUITING': 'Fruiting'}
def parse_fb_lifecycles(enum_name):
    out = {}
    m = re.search(r'public enum ' + enum_name + r'\b.*?\{(.*?);', fruit_java, re.S)
    for em in re.finditer(r'([A-Z_]+)\([^,]+,\s*(?:\d+,\s*)?(?:new Lifecycle\[\]\s*\{([^}]+)\}|((?:DORMANT|HEALTHY|FLOWERING|FRUITING)(?:,\s*(?:DORMANT|HEALTHY|FLOWERING|FRUITING)){11}))', m.group(1)):
        raw = em.group(2) or em.group(3)
        out[em.group(1).lower()] = [LIFE_MAP[x.strip()] for x in raw.split(',')]
    return out

fb_spreading = parse_fb_lifecycles('SpreadingBush')
fb_stationary = parse_fb_lifecycles('StationaryBush')
fb_trees = parse_fb_lifecycles('Tree')
def parse_const_lifecycle(name):
    m = re.search(r'private static final Lifecycle\[\] ' + name + r' = new Lifecycle\[\]\s*\{([^}]+)\};', fruit_java)
    return [LIFE_MAP[x.strip()] for x in m.group(1).split(',')]
cranberry_life = parse_const_lifecycle('CRANBERRY_STAGES')
banana_life = parse_const_lifecycle('BANANA_STAGES')

bush_entries = read_feature_tag('berry_bushes')
bush_infos = []
bush_lifecycles = []
bush_looks = []
cane_looks = []
for v in bush_entries:
    rel = v.split(':', 1)[1]
    base_name = rel.split('/')[-1]
    pf = read_pf(rel)
    cf = read_cf(rel)
    if base_name.endswith('_patch'):
        bname = base_name[:-len('_bush_patch')]
    else:
        bname = base_name[:-len('_bush')]
    if cf['type'] == 'tfc:spreading_bush':
        kind = 'Spreading'
        tries, spread = cf['config'].get('tries', 5), cf['config'].get('xz_spread', 2)
        life = fb_spreading[bname]
    elif bname == 'cranberry':
        kind = 'Waterlogged'
        tries, spread = cf['config']['tries'], cf['config']['xz_spread']
        life = cranberry_life
    else:
        kind = 'Stationary'
        tries, spread = cf['config']['tries'], cf['config']['xz_spread']
        life = fb_stationary[bname]
    rarity = next((p['chance'] for p in pf['placement'] if p['type'] == 'minecraft:rarity_filter'), 1)
    cl = next(p for p in pf['placement'] if p['type'] == 'tfc:climate')
    bush_infos.append(dict(name=bname, kind=kind, rarity=rarity, tries=tries, spread=spread, cl=cl))
    bush_lifecycles.append(life)
    bs = json.load(open(os.path.join(assets, 'blockstates/plant', bname + '_bush.json')))
    stages_arr = []
    for st in ('0', '1', '2'):
        lc_arr = []
        for lc in ('dormant', 'healthy', 'flowering', 'fruiting'):
            opts = []
            for k, val in bs['variants'].items():
                parts = dict(kv.split('=') for kv in k.split(',') if '=' in kv)
                if parts.get('lifecycle') == lc and parts.get('stage', '0') == st:
                    for x in (val if isinstance(val, list) else [val]):
                        opts.append((x.get('weight', 1), staged(x['model'], x.get('y', 0), x.get('x', 0))))
            if not opts:
                # Fallback to stage 0 (stationary bushes only have stage 0).
                for k, val in bs['variants'].items():
                    parts = dict(kv.split('=') for kv in k.split(',') if '=' in kv)
                    if parts.get('lifecycle') == lc and parts.get('stage', '0') == '0':
                        for x in (val if isinstance(val, list) else [val]):
                            opts.append((x.get('weight', 1), staged(x['model'], x.get('y', 0), x.get('x', 0))))
            lc_arr.append(register_look(opts, lambda _: False))
        stages_arr.append(lc_arr)
    bush_looks.append((bname, stages_arr))
    if kind == 'Spreading':
        cbs = json.load(open(os.path.join(assets, 'blockstates/plant', bname + '_bush_cane.json')))
        sides_arr = []
        for side in ('north', 'south', 'west', 'east'):
            lc_arr = []
            for lc in ('dormant', 'healthy', 'flowering', 'fruiting'):
                opts = []
                for k, val in cbs['variants'].items():
                    parts = dict(kv.split('=') for kv in k.split(',') if '=' in kv)
                    if parts.get('lifecycle') == lc and parts.get('facing') == side and parts.get('stage', '0') == '0':
                        for x in (val if isinstance(val, list) else [val]):
                            opts.append((x.get('weight', 1), staged(x['model'], x.get('y', 0), x.get('x', 0))))
                lc_arr.append(register_look(opts, lambda _: False))
            sides_arr.append(lc_arr)
        cane_looks.append((bname, sides_arr))

# ---- 12. Fruit trees & bananas ----
fruit_entries = read_feature_tag('fruit_trees')
fruit_tree_names = []
fruit_tree_infos = []
fruit_tree_lifecycles = []
fruit_branch_looks = []
fruit_leaves_looks = []
banana_patch = None
for v in fruit_entries:
    rel = v.split(':', 1)[1]
    name = rel.split('/')[-1]
    pf = read_pf(rel)
    rarity = next((p['chance'] for p in pf['placement'] if p['type'] == 'minecraft:rarity_filter'), 1)
    cl = next(p for p in pf['placement'] if p['type'] == 'tfc:climate')
    if name == 'banana':
        banana_patch = dict(rarity=rarity, cl=cl)
        continue
    fruit_tree_names.append(name)
    fruit_tree_infos.append(dict(name=name, rarity=rarity, cl=cl))
    fruit_tree_lifecycles.append(fb_trees[name])
    bbs = json.load(open(os.path.join(assets, 'blockstates/plant', name + '_branch.json')))
    core_vs = [(1, staged(bbs['multipart'][0]['apply']['model']))]
    core_lk = register_look(core_vs, lambda _: False)
    core_set = set(tuple(round(c, 5) for pt in q[0] for c in pt) for q in core_vs[0][1][0])
    branch_arr = [core_lk]
    for dk, _ in DIRS:
        vs = multipart_variants(bbs, {dk: 'true'})
        # Strip core quads from each arm part.
        stripped = [(w, [[q for q in ql if tuple(round(c, 5) for pt in q[0] for c in pt) not in core_set] for ql in st]) for w, st in vs]
        branch_arr.append(register_look(stripped, lambda _: False))
    fruit_branch_looks.append((name, branch_arr))
    lbs = json.load(open(os.path.join(assets, 'blockstates/plant', name + '_leaves.json')))
    lc_arr = []
    for lc in ('dormant', 'healthy', 'flowering', 'fruiting'):
        opts = []
        for k, val in lbs['variants'].items():
            parts = dict(kv.split('=') for kv in k.split(',') if '=' in kv)
            if parts.get('lifecycle') == lc:
                for x in (val if isinstance(val, list) else [val]):
                    opts.append((x.get('weight', 1), staged(x['model'], x.get('y', 0), x.get('x', 0))))
        lc_arr.append(register_look(opts, lambda _: False))
    fruit_leaves_looks.append((name, lc_arr))

banana_looks = []
ban_bs = json.load(open(os.path.join(assets, 'blockstates/plant/banana_plant.json')))
for st in ('0', '1', '2'):
    lc_arr = []
    for lc in ('dormant', 'healthy', 'flowering', 'fruiting'):
        opts = []
        for k, val in ban_bs['variants'].items():
            parts = dict(kv.split('=') for kv in k.split(',') if '=' in kv)
            if parts.get('lifecycle') == lc and parts.get('stage') == st:
                for x in (val if isinstance(val, list) else [val]):
                    opts.append((x.get('weight', 1), staged(x['model'], x.get('y', 0), x.get('x', 0))))
        lc_arr.append(register_look(opts, lambda _: False))
    banana_looks.append(lc_arr)

# ---- 13. Krummholz ----
KRUMMHOLZ_WOODS = ['aspen', 'douglas_fir', 'pine', 'spruce', 'white_cedar']
krummholz_looks = []
for w in KRUMMHOLZ_WOODS:
    kbs = json.load(open(os.path.join(assets, 'blockstates/plant', w + '_krummholz.json')))
    col = f'Some(ColourMap::Seasonal(Wood::{camel(w)}.autumn_index()))'
    body = register_look(multipart_variants(kbs, {'tip': False, 'snowy': False}), lambda t: t == 0, colour=col)
    tip = register_look(multipart_variants(kbs, {'tip': True, 'snowy': False}), lambda t: t == 0, colour=col)
    krummholz_looks.append((w, body, tip))

# ---- 14. LAND_FEATURES & FOREST_FEATURES ----
def build_creeping_feature(fname):
    pf = read_pf('plant/' + fname)
    cf = read_cf('plant/' + fname)
    cfg = cf['config']
    plant_id = cfg['block'].split('/')[-1]
    mods = [m for m in (modifier_rust(p) for p in pf['placement']) if m is not None]
    return dict(name=fname, plant=camel(plant_id), radius=cfg['radius'], height=cfg['height'],
                integrity=cfg['integrity'], tide_height=cfg['tide_height'], mods=mods)

def build_placed_feature(fname):
    pf = read_pf('plant/' + fname)
    mods = [m for m in (modifier_rust(p) for p in pf['placement']) if m is not None]
    return dict(name=fname, mods=mods)

land_features = []
for v in read_feature_tag('land_plants'):
    if not v.startswith('tfc:plant/'):
        continue
    fname = v.split('/')[-1]
    if fname in COLUMN_FEATURE_ORDER:
        land_features.append(('column', next(c for c in column_features if c['name'] == fname)))
    elif fname == 'jungle_vines':
        land_features.append(('jungle_vines', build_placed_feature(fname)))
    elif fname == 'saguaro_patch':
        land_features.append(('saguaro', build_placed_feature(fname)))
    else:
        cf = read_cf('plant/' + fname)
        if cf['type'] == 'tfc:creeping_plant':
            land_features.append(('creeping', build_creeping_feature(fname)))

sl_pf = read_pf('salt_lick_patch')
sl_cf = read_cf('salt_lick_patch')
sl_mods = [m for m in (modifier_rust(p) for p in sl_pf['placement']) if m is not None]
sl_mods.append(f'Modifier::RandomPatch {{ tries: {sl_cf["config"]["tries"]}, xz_spread: {sl_cf["config"]["xz_spread"]}, y_spread: {sl_cf["config"]["y_spread"]} }}')
sl_sub = read_pf(sl_cf['config']['feature'].split(':', 1)[1])
sl_mods += [m for m in (modifier_rust(p) for p in sl_sub['placement']) if m is not None]
forest_features = [dict(name='salt_lick_patch', item='SaltLick', mods=sl_mods)]

# ---- write worldgen/src/plants/table.rs ----
with open(wg_out, 'w') as f:
    f.write("//! TFC's plants, crops, berry bushes, fruit trees, kelps, corals, groundcover and\n"
            "//! feature placements, generated by `gen/plants_gen.py` from TerraFirmaCraft's data\n"
            "//! (EUPL-1.2). Regenerate rather than editing by hand.\n\n"
            "use super::{Footing, PatchPlant, PlantClimate, PlantPatch};\n"
            "use crate::{\n"
            "    berries::{BushKind, BushPatch},\n"
            "    clinging::CreepingFeature,\n"
            "    crops::{CropKind, CropPatch},\n"
            "    fluid::Fluid,\n"
            "    fruit_trees::FruitPatch,\n"
            "    land_plants::{GroundcoverFeature, LandFeature, PlacedFeature},\n"
            "    placement::{FeatureClimate, Modifier},\n"
            "    trees::forest::ForestType,\n"
            "    vines::{ColumnFeature, Grows},\n"
            "};\n"
            "use serde::{Deserialize, Serialize};\n\n")

    def write_simple_enum(ename, doc, names):
        f.write(f"/// {doc}\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]\npub enum {ename} {{\n")
        for n in names: f.write(f"    {camel(n)},\n")
        f.write(f"}}\n\nimpl {ename} {{\n    /// Every variant, in order.\n    pub const ALL: [{ename}; {len(names)}] = [\n")
        for n in names: f.write(f"        {ename}::{camel(n)},\n")
        f.write("    ];\n}\n\n")

    # Plant
    f.write("/// One of TFC's single-block plants.\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]\npub enum Plant {\n")
    for n in all_single_names: f.write(f"    {camel(n)},\n")
    f.write("}\n\nimpl Plant {\n")
    for label, lst in (('ALL', all_single_names), ('LAND', land_singles), ('CLAY_INDICATORS', clay_singles), ('OCEAN', ocean_singles), ('VEIN_INDICATORS', vein_singles)):
        f.write(f"    /// TFC's `{label.lower()}` single-block plants.\n    pub const {label}: [Plant; {len(lst)}] = [\n")
        for n in lst: f.write(f"        Plant::{camel(n)},\n")
        f.write("    ];\n")
    f.write("\n    /// TFC's name for it.\n    pub fn name(self) -> &'static str {\n        match self {\n")
    for n in all_single_names: f.write(f"            Plant::{camel(n)} => \"{n}\",\n")
    f.write("        }\n    }\n")
    f.write("\n    /// The water it holds, if it's an underwater plant.\n    pub fn holds(self) -> Option<Fluid> {\n        match self {\n")
    for p in single_infos: f.write(f"            Plant::{camel(p['name'])} => {p['holds']},\n")
    f.write("        }\n    }\n")
    f.write("\n    /// Whether it doesn't count as solid beside another plant.\n    pub fn non_solid(self) -> bool {\n        match self {\n")
    for p in single_infos: f.write(f"            Plant::{camel(p['name'])} => {str(p['non_solid']).lower()},\n")
    f.write("        }\n    }\n")
    f.write("\n    /// Whether worldgen features may replace it.\n    pub fn replaceable(self) -> bool {\n        match self {\n")
    for p in single_infos: f.write(f"            Plant::{camel(p['name'])} => {str(p['replaceable']).lower()},\n")
    f.write("        }\n    }\n")
    f.write("\n    /// Where and how often it grows.\n    pub fn patch(self) -> PlantPatch {\n        match self {\n")
    for p in single_infos:
        f.write(f"            Plant::{camel(p['name'])} => PlantPatch {{\n"
                f"                rarity: {p['rarity']}, tries: {p['tries']}, spread: {p['spread']},\n"
                f"                dynamic_density: {str(p['dynamic']).lower()},\n"
                f"                footing: {p['footing']},\n"
                f"                climate: {fmt_plant_climate(p['cl'])},\n"
                f"                forest: ({p['forest'][0]}, {p['forest'][1]}),\n"
                f"                elevation: ({p['elev'][0]}, {p['elev'][1]}),\n"
                f"                no_solid_neighbours: {str(p['no_solid']).lower()},\n"
                f"                above_tide: {p['above_tide']},\n"
                f"                shallow_water: {p['shallow']},\n"
                f"            }},\n")
    f.write("        }\n    }\n}\n\n")

    # TallPlant
    f.write("/// One of TFC's two-block-tall plants.\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]\npub enum TallPlant {\n")
    for n in all_tall_names: f.write(f"    {camel(n)},\n")
    f.write("}\n\nimpl TallPlant {\n")
    for label, lst in (('ALL', all_tall_names), ('LAND', land_talls), ('CLAY_INDICATORS', clay_talls), ('OCEAN', ocean_talls)):
        f.write(f"    /// TFC's `{label.lower()}` tall plants.\n    pub const {label}: [TallPlant; {len(lst)}] = [\n")
        for n in lst: f.write(f"        TallPlant::{camel(n)},\n")
        f.write("    ];\n")
    f.write("\n    /// TFC's name for it.\n    pub fn name(self) -> &'static str {\n        match self {\n")
    for n in all_tall_names: f.write(f"            TallPlant::{camel(n)} => \"{n}\",\n")
    f.write("        }\n    }\n")
    f.write("\n    /// The water it holds, if it's an underwater or emergent plant.\n    pub fn holds(self) -> Option<Fluid> {\n        match self {\n")
    for p in tall_infos: f.write(f"            TallPlant::{camel(p['name'])} => {p['holds']},\n")
    f.write("        }\n    }\n")
    f.write("\n    /// Whether it doesn't count as solid beside another plant.\n    pub fn non_solid(self) -> bool {\n        match self {\n")
    for p in tall_infos: f.write(f"            TallPlant::{camel(p['name'])} => {str(p['non_solid']).lower()},\n")
    f.write("        }\n    }\n")
    f.write("\n    /// Whether worldgen features may replace it.\n    pub fn replaceable(self) -> bool {\n        match self {\n")
    for p in tall_infos: f.write(f"            TallPlant::{camel(p['name'])} => {str(p['replaceable']).lower()},\n")
    f.write("        }\n    }\n")
    f.write("\n    /// Where and how often it grows.\n    pub fn patch(self) -> PlantPatch {\n        match self {\n")
    for p in tall_infos:
        f.write(f"            TallPlant::{camel(p['name'])} => PlantPatch {{\n"
                f"                rarity: {p['rarity']}, tries: {p['tries']}, spread: {p['spread']},\n"
                f"                dynamic_density: {str(p['dynamic']).lower()},\n"
                f"                footing: {p['footing']},\n"
                f"                climate: {fmt_plant_climate(p['cl'])},\n"
                f"                forest: ({p['forest'][0]}, {p['forest'][1]}),\n"
                f"                elevation: ({p['elev'][0]}, {p['elev'][1]}),\n"
                f"                no_solid_neighbours: {str(p['no_solid']).lower()},\n"
                f"                above_tide: {p['above_tide']},\n"
                f"                shallow_water: {p['shallow']},\n"
                f"            }},\n")
    f.write("        }\n    }\n}\n\n")

    # Patch lists
    for const_name, names in (('LAND_PATCHES', land_patch_names), ('CLAY_INDICATOR_PATCHES', clay_patch_names), ('OCEAN_PATCHES', ocean_patch_names)):
        f.write(f"/// TFC's `{const_name.lower()}` in tag order.\npub const {const_name}: [PatchPlant; {len(names)}] = [\n")
        for n in names:
            if enum[n][0] in TALL_TYPES:
                f.write(f"    PatchPlant::Tall(TallPlant::{camel(n)}),\n")
            else:
                f.write(f"    PatchPlant::Single(Plant::{camel(n)}),\n")
        f.write("];\n\n")

    write_simple_enum('Kelp', "TFC's kelp species.", kelp_names)
    write_simple_enum('Groundcover', "Groundcover items lying on the ground or sea bed.", groundcover_names)
    write_simple_enum('RotatablePlant', "TFC's rotatable ocean plants.", rotatable_names)
    write_simple_enum('Coral', "Minecraft/TFC's reef coral colours.", coral_names)
    write_simple_enum('ColumnPlant', "TFC's weeping and twisting column plants.", column_names)

    # CreepingPlant with on_land / on_stone
    f.write("/// TFC's creeping plants (ocean and land).\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]\npub enum CreepingPlant {\n")
    for n in creeping_names: f.write(f"    {camel(n)},\n")
    f.write("}\n\nimpl CreepingPlant {\n    /// Every creeping plant, ocean first then land.\n    pub const ALL: [CreepingPlant; " + str(len(creeping_names)) + "] = [\n")
    for n in creeping_names: f.write(f"        CreepingPlant::{camel(n)},\n")
    f.write("    ];\n\n    /// Whether it grows on land (not in the sea).\n    pub fn on_land(self) -> bool {\n        matches!(self, " + " | ".join(f"CreepingPlant::{camel(n)}" for n in LAND_CREEPING) + ")\n    }\n")
    stone_ones = [n for n in LAND_CREEPING if enum[n][0] == 'CREEPING_STONE']
    f.write("\n    /// Whether it clings only to stone (`CREEPING_STONE`).\n    pub fn on_stone(self) -> bool {\n        matches!(self, " + " | ".join(f"CreepingPlant::{camel(n)}" for n in stone_ones) + ")\n    }\n}\n\n")

    # Crop
    f.write("/// TFC's wild crops.\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]\npub enum Crop {\n")
    for c in crop_infos: f.write(f"    {camel(c['name'])},\n")
    f.write(f"}}\n\nimpl Crop {{\n    /// Every crop in tag order.\n    pub const ALL: [Crop; {len(crop_infos)}] = [\n")
    for c in crop_infos: f.write(f"        Crop::{camel(c['name'])},\n")
    f.write("    ];\n\n    /// How this crop is placed.\n    pub fn kind(self) -> CropKind {\n        match self {\n")
    for c in crop_infos: f.write(f"            Crop::{camel(c['name'])} => CropKind::{c['kind']},\n")
    f.write("        }\n    }\n\n    /// Where and how often it grows.\n    pub fn patch(self) -> CropPatch {\n        match self {\n")
    for c in crop_infos:
        cl = c['cl']
        f.write(f"            Crop::{camel(c['name'])} => CropPatch {{\n"
                f"                rarity: {c['rarity']}, tries: {c['tries']}, spread: {c['spread']},\n"
                f"                climate: {fmt_plant_climate(cl)},\n"
                f"                forest: ({cl.get('min_forest', 0)}, {cl.get('max_forest', 4)}),\n"
                f"            }},\n")
    f.write("        }\n    }\n}\n\n")

    # BerryBush
    f.write("/// TFC's wild berry bushes.\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]\npub enum BerryBush {\n")
    for b in bush_infos: f.write(f"    {camel(b['name'])},\n")
    f.write(f"}}\n\nimpl BerryBush {{\n    /// Every berry bush in tag order.\n    pub const ALL: [BerryBush; {len(bush_infos)}] = [\n")
    for b in bush_infos: f.write(f"        BerryBush::{camel(b['name'])},\n")
    f.write("    ];\n\n    /// How this bush grows.\n    pub fn kind(self) -> BushKind {\n        match self {\n")
    for b in bush_infos: f.write(f"            BerryBush::{camel(b['name'])} => BushKind::{b['kind']},\n")
    f.write("        }\n    }\n\n    /// Where and how often it grows.\n    pub fn patch(self) -> BushPatch {\n        match self {\n")
    for b in bush_infos:
        cl = b['cl']
        f.write(f"            BerryBush::{camel(b['name'])} => BushPatch {{\n"
                f"                rarity: {b['rarity']}, tries: {b['tries']}, spread: {b['spread']},\n"
                f"                climate: {fmt_plant_climate(cl)},\n"
                f"                forest: ({cl.get('min_forest', 0)}, {cl.get('max_forest', 4)}),\n"
                f"            }},\n")
    f.write("        }\n    }\n}\n\n")

    # FruitTree + BANANA_PATCH
    f.write("/// TFC's wild fruit trees.\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]\npub enum FruitTree {\n")
    for ft in fruit_tree_infos: f.write(f"    {camel(ft['name'])},\n")
    f.write(f"}}\n\nimpl FruitTree {{\n    /// Every fruit tree in tag order.\n    pub const ALL: [FruitTree; {len(fruit_tree_infos)}] = [\n")
    for ft in fruit_tree_infos: f.write(f"        FruitTree::{camel(ft['name'])},\n")
    f.write("    ];\n\n    /// Where and how often it grows.\n    pub fn patch(self) -> FruitPatch {\n        match self {\n")
    for ft in fruit_tree_infos:
        cl = ft['cl']
        f.write(f"            FruitTree::{camel(ft['name'])} => FruitPatch {{\n"
                f"                rarity: {ft['rarity']},\n"
                f"                climate: {fmt_plant_climate(cl)},\n"
                f"                forest: ({cl.get('min_forest', 0)}, {cl.get('max_forest', 4)}),\n"
                f"            }},\n")
    f.write("        }\n    }\n}\n\n")
    bcl = banana_patch['cl']
    f.write(f"/// Where and how often wild bananas grow.\npub const BANANA_PATCH: FruitPatch = FruitPatch {{\n"
            f"    rarity: {banana_patch['rarity']},\n"
            f"    climate: {fmt_plant_climate(bcl)},\n"
            f"    forest: ({bcl.get('min_forest', 0)}, {bcl.get('max_forest', 4)}),\n}};\n\n")

    # Column features
    f.write(f"/// TFC's weeping and twisting column features in `land_plants` order.\npub const COLUMN_FEATURES: [ColumnFeature; {len(column_features)}] = [\n")
    for cf in column_features:
        f.write(f"    ColumnFeature {{\n"
                f"        name: \"{cf['name']}\",\n"
                f"        plant: ColumnPlant::{cf['plant']},\n"
                f"        grows: {cf['grows']},\n"
                f"        tries: {cf['tries']},\n"
                f"        radius: {cf['radius']},\n"
                f"        height: ({cf['height'][0]}, {cf['height'][1]}),\n"
                f"        placement: &[{', '.join(cf['mods'])}],\n"
                f"    }},\n")
    f.write("];\n\n")

    # Land features
    f.write(f"/// TFC's placement-driven `land_plants` features in tag order.\npub const LAND_FEATURES: [LandFeature; {len(land_features)}] = [\n")
    for kind, item in land_features:
        if kind == 'column':
            idx = next(i for i, c in enumerate(column_features) if c['name'] == item['name'])
            f.write(f"    LandFeature::Column(&COLUMN_FEATURES[{idx}]),\n")
        elif kind == 'creeping':
            f.write(f"    LandFeature::Creeping(&CreepingFeature {{ name: \"{item['name']}\", plant: CreepingPlant::{item['plant']}, radius: {item['radius']}, height: {item['height']}, integrity: {f32(item['integrity'])}, tide_height: {item['tide_height']}, placement: &[{', '.join(item['mods'])}] }}),\n")
        elif kind == 'jungle_vines':
            f.write(f"    LandFeature::JungleVines(&PlacedFeature {{ name: \"{item['name']}\", placement: &[{', '.join(item['mods'])}] }}),\n")
        elif kind == 'saguaro':
            f.write(f"    LandFeature::Saguaro(&PlacedFeature {{ name: \"{item['name']}\", placement: &[{', '.join(item['mods'])}] }}),\n")
    f.write("];\n\n")

    # Forest features
    f.write(f"/// TFC's `forest_plants` groundcover features.\npub const FOREST_FEATURES: [LandFeature; {len(forest_features)}] = [\n")
    for ff in forest_features:
        f.write(f"    LandFeature::Groundcover(&GroundcoverFeature {{ name: \"{ff['name']}\", item: Groundcover::{ff['item']}, placement: &[{', '.join(ff['mods'])}] }}),\n")
    f.write("];\n")

# ---- write engine/src/blocks/plants/table.rs ----
with open(eng_out, 'w') as f:
    f.write("//! How TFC's plants, crops, berry bushes, fruit trees, kelps, corals, groundcover,\n"
            "//! bamboo, krummholz and clinging plants look, generated by `gen/plants_gen.py`\n"
            "//! from TerraFirmaCraft's assets (EUPL-1.2). Regenerate rather than editing by hand.\n\n"
            "// Baked corners land on values like 1/sqrt(2): they're positions, not constants.\n"
            "#![allow(clippy::approx_constant)]\n\n"
            "use super::{FruitLifecycle, Lifecycle, PlantLook, PlantQuad, PlantTexture, q};\n"
            "use crate::{blocks::appearance::ColourMap, meshing::mesh::Face};\n"
            "use worldgen::wood::Wood;\n\n")

    f.write(f"/// Every plant texture, each once.\npub static PLANT_TEXTURES: [PlantTexture; {len(all_textures)}] = [\n")
    for t, (col, row) in all_textures:
        f.write(f'    PlantTexture {{ png: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/{tex_file(t)}")), tile: [{col}, {row}] }},\n')
    f.write("];\n\n")

    f.write(f"/// Every single-block plant's look, in `Plant::ALL` order.\npub static PLANT_LOOKS: [PlantLook; {len(single_looks)}] = [\n")
    for n, lk in single_looks:
        f.write(fmt_look(lk, comment=n) + ',\n')
    f.write("];\n\n")

    f.write(f"/// Every tall plant's lower and upper looks, in `TallPlant::ALL` order.\npub static TALL_PLANT_LOOKS: [[PlantLook; 2]; {len(tall_looks)}] = [\n")
    for n, lo, hi in tall_looks:
        f.write(f'    // {n}\n    [\n{fmt_look(lo, "        ")},\n{fmt_look(hi, "        ")},\n    ],\n')
    f.write("];\n\n")

    f.write(f"/// Every kelp's body and head looks, in `Kelp::ALL` order.\npub static KELP_LOOKS: [[PlantLook; 2]; {len(kelp_looks)}] = [\n")
    for n, b, h in kelp_looks:
        f.write(f'    // {n}\n    [\n{fmt_look(b, "        ")},\n{fmt_look(h, "        ")},\n    ],\n')
    f.write("];\n\n")

    f.write(f"/// Every column plant's body and head looks, in `ColumnPlant::ALL` order.\npub static COLUMN_LOOKS: [[PlantLook; 2]; {len(column_looks)}] = [\n")
    for n, b, h in column_looks:
        f.write(f'    // {n}\n    [\n{fmt_look(b, "        ")},\n{fmt_look(h, "        ")},\n    ],\n')
    f.write("];\n\n")

    f.write(f"/// Every crop's looks: `[crop][half][unripe, ripe]`.\npub static CROP_LOOKS: [[[PlantLook; 2]; 2]; {len(crop_looks)}] = [\n")
    for n, lo, hi in crop_looks:
        f.write(f'    // {n}\n    [\n        [\n{fmt_look(lo[0], "            ")},\n{fmt_look(lo[1], "            ")},\n        ],\n        [\n{fmt_look(hi[0], "            ")},\n{fmt_look(hi[1], "            ")},\n        ],\n    ],\n')
    f.write("];\n\n")

    f.write(f"/// Every berry bush's lifecycle in each month, January first.\npub static BUSH_LIFECYCLES: [[FruitLifecycle; 12]; {len(bush_lifecycles)}] = [\n")
    for life in bush_lifecycles:
        f.write("    [" + ", ".join(f"FruitLifecycle::{x}" for x in life) + "],\n")
    f.write("];\n\n")

    f.write(f"/// Every berry bush's looks: `[bush][stage][lifecycle]`.\npub static BUSH_LOOKS: [[[PlantLook; 4]; 3]; {len(bush_looks)}] = [\n")
    for n, sts in bush_looks:
        f.write(f'    // {n}\n    [\n')
        for lcs in sts:
            f.write('        [\n' + ',\n'.join(fmt_look(lk, '            ') for lk in lcs) + ',\n        ],\n')
        f.write('    ],\n')
    f.write("];\n\n")

    f.write(f"/// Every spreading bush's cane looks: `[bush][N,S,W,E][lifecycle]`.\npub static CANE_LOOKS: [[[PlantLook; 4]; 4]; {len(cane_looks)}] = [\n")
    for n, sides in cane_looks:
        f.write(f'    // {n}\n    [\n')
        for lcs in sides:
            f.write('        [\n' + ',\n'.join(fmt_look(lk, '            ') for lk in lcs) + ',\n        ],\n')
        f.write('    ],\n')
    f.write("];\n\n")

    f.write(f"/// Every fruit tree's lifecycle in each month, January first.\npub static FRUIT_TREE_LIFECYCLES: [[FruitLifecycle; 12]; {len(fruit_tree_lifecycles)}] = [\n")
    for life in fruit_tree_lifecycles:
        f.write("    [" + ", ".join(f"FruitLifecycle::{x}" for x in life) + "],\n")
    f.write("];\n\n")

    f.write(f"/// Every fruit tree's branch looks: `[tree][core, down, up, north, south, west, east]`.\npub static FRUIT_BRANCH_LOOKS: [[PlantLook; 7]; {len(fruit_branch_looks)}] = [\n")
    for n, arr in fruit_branch_looks:
        f.write(f'    // {n}\n    [\n' + ',\n'.join(fmt_look(lk, '        ') for lk in arr) + ',\n    ],\n')
    f.write("];\n\n")

    f.write(f"/// Every fruit tree's leaves looks: `[tree][lifecycle]`.\npub static FRUIT_LEAVES_LOOKS: [[PlantLook; 4]; {len(fruit_leaves_looks)}] = [\n")
    for n, arr in fruit_leaves_looks:
        f.write(f'    // {n}\n    [\n' + ',\n'.join(fmt_look(lk, '        ') for lk in arr) + ',\n    ],\n')
    f.write("];\n\n")

    f.write("/// The banana plant's lifecycle in each month, January first.\npub static BANANA_LIFECYCLES: [FruitLifecycle; 12] = [" + ", ".join(f"FruitLifecycle::{x}" for x in banana_life) + "];\n\n")

    f.write("/// The banana plant's looks: `[stage][lifecycle]`.\npub static BANANA_LOOKS: [[PlantLook; 4]; 3] = [\n")
    for lcs in banana_looks:
        f.write('    [\n' + ',\n'.join(fmt_look(lk, '        ') for lk in lcs) + ',\n    ],\n')
    f.write("];\n\n")

    f.write(f"/// The woods with krummholz.\npub static KRUMMHOLZ_WOODS: [Wood; {len(KRUMMHOLZ_WOODS)}] = [" + ", ".join(f"Wood::{camel(w)}" for w in KRUMMHOLZ_WOODS) + "];\n\n")
    f.write(f"/// Each krummholz's body and tip looks.\npub static KRUMMHOLZ_LOOKS: [[PlantLook; 2]; {len(krummholz_looks)}] = [\n")
    for w, b, t in krummholz_looks:
        f.write(f'    // {w}\n    [\n{fmt_look(b, "        ")},\n{fmt_look(t, "        ")},\n    ],\n')
    f.write("];\n\n")

    f.write(f"/// Each coral's looks: `[coral][plant, fan, wall N, wall S, wall W, wall E]`.\npub static CORAL_LOOKS: [[PlantLook; 6]; {len(coral_looks)}] = [\n")
    for c, arr in coral_looks:
        f.write(f'    // {c}\n    [\n' + ',\n'.join(fmt_look(lk, '        ') for lk in arr) + ',\n    ],\n')
    f.write("];\n\n")

    f.write(f"/// Each coral block's texture index in `PLANT_TEXTURES`.\npub static CORAL_BLOCK_TEXTURES: [u16; {len(coral_block_textures)}] = [{', '.join(str(i) for i in coral_block_textures)}];\n\n")

    f.write(f"/// Groundcover item looks, in `Groundcover::ALL` order.\npub static GROUNDCOVER_LOOKS: [PlantLook; {len(groundcover_looks)}] = [\n")
    for n, lk in groundcover_looks:
        f.write(fmt_look(lk, comment=n) + ',\n')
    f.write("];\n\n")

    f.write(f"/// Creeping plant looks: `[plant][closed, open][direction]`.\npub static CREEPING_LOOKS: [[[PlantLook; 6]; 2]; {len(creeping_looks)}] = [\n")
    for n, cl, op in creeping_looks:
        f.write(f'    // {n}\n    [\n        [\n' + ',\n'.join(fmt_look(lk, '            ') for lk in cl) + ',\n        ],\n        [\n' + ',\n'.join(fmt_look(lk, '            ') for lk in op) + ',\n        ],\n    ],\n')
    f.write("];\n\n")

    f.write(f"/// Rotatable ocean plant looks: `[plant][closed, open][direction]`.\npub static ROTATABLE_LOOKS: [[[PlantLook; 6]; 2]; {len(rotatable_looks)}] = [\n")
    for n, cl, op in rotatable_looks:
        f.write(f'    // {n}\n    [\n        [\n' + ',\n'.join(fmt_look(lk, '            ') for lk in cl) + ',\n        ],\n        [\n' + ',\n'.join(fmt_look(lk, '            ') for lk in op) + ',\n        ],\n    ],\n')
    f.write("];\n\n")

    f.write("/// Giant kelp stem parts by direction.\npub static GIANT_KELP_LOOKS: [PlantLook; 6] = [\n" + ',\n'.join(fmt_look(lk, '    ') for lk in giant_kelp_looks) + ',\n];\n\n')
    f.write("/// Giant kelp flower looks: `[alive, dead][direction]`.\npub static GIANT_KELP_FLOWER_LOOKS: [[PlantLook; 6]; 2] = [\n")
    for arr in giant_kelp_flower_looks:
        f.write('    [\n' + ',\n'.join(fmt_look(lk, '        ') for lk in arr) + ',\n    ],\n')
    f.write("];\n\n")

    f.write("/// Jungle vine parts by direction.\npub static JUNGLE_VINE_LOOKS: [PlantLook; 6] = [\n" + ',\n'.join(fmt_look(lk, '    ') for lk in jungle_vine_looks) + ",\n];\n\n")
    f.write("/// Saguaro stem parts by direction.\npub static SAGUARO_LOOKS: [PlantLook; 6] = [\n" + ',\n'.join(fmt_look(lk, '    ') for lk in saguaro_looks) + ",\n];\n\n")
    f.write("/// Saguaro fruit look.\npub static SAGUARO_FRUIT_LOOK: PlantLook = " + fmt_look(saguaro_fruit_look, '    ').lstrip() + ";\n\n")

    f.write("/// Bamboo looks: `[green, golden][none, small, large]`.\npub static BAMBOO_LOOKS: [[PlantLook; 3]; 2] = [\n")
    for k, row in bamboo_looks:
        f.write(f'    // {k}\n    [\n' + ',\n'.join(fmt_look(lk, '        ') for lk in row) + ',\n    ],\n')
    f.write("];\n")

    for body, name in models.items():
        f.write(f"\nstatic {name}: [PlantQuad; {len(body)}] = [\n")
        for b in body:
            f.write(f"    {b},\n")
        f.write("];\n")

with open(tex_out, 'w') as f:
    for t in dict.fromkeys(t for t, _ in all_textures):
        f.write(tex_file(t) + '\n')

subprocess.run(['rustfmt', wg_out, eng_out], check=False)
print(f'{len(all_single_names)} plants, {len(all_tall_names)} tall, {len(creeping_names)} creeping, '
      f'{len(crop_infos)} crops, {len(bush_infos)} bushes, {len(fruit_tree_infos)} fruit trees, '
      f'{len(all_textures)} textures, {len(models)} models')
