"""Rewrites the engine's old flat module paths to the new folders, then takes the
old-name aliases out of lib.rs, so the compiler shows whatever's left.

Run from the project root, after reorganise_engine.sh:
    python3 fix_module_paths.py

Handles both plain paths (`crate::chunk::BlockId`, `engine::renderer::Renderer`) and
grouped imports (`use crate::{chunk::BlockId, mesh::Face};`, over several lines too).
Safe to run twice: rewritten paths don't match again.
"""
import os, re, sys

SRC = 'engine/src'
if not (os.path.isfile(f'{SRC}/lib.rs') and os.path.isdir(f'{SRC}/world')):
    sys.exit('error: run this from the project root, after reorganise_engine.sh')

# old module -> new path
MAP = {
    'outline_renderer': 'render::outline', 'sky_renderer': 'render::sky', 'ui_renderer': 'render::ui',
    'renderer': 'render', 'texture_assets': 'render::texture_assets', 'texture': 'render::texture',
    'vertex': 'render::vertex', 'depth': 'render::depth', 'frustum': 'render::frustum',
    'mipmaps': 'render::mipmaps',
    'app': 'platform::app', 'input': 'platform::input', 'timing': 'platform::timing',
    'frame_stats': 'platform::frame_stats',
    'mesher': 'meshing::mesher', 'mesh_input': 'meshing::mesh_input', 'mesh': 'meshing::mesh',
    'ao': 'meshing::ao',
    'appearance': 'blocks::appearance', 'plants': 'blocks::plants',
    'chunk': 'world::chunk', 'gen_scheduler': 'world::generation',
    'light_scheduler': 'world::light_scheduler', 'light': 'world::light', 'raycast': 'world::raycast',
    'calendar': 'world::calendar', 'daylight': 'world::daylight', 'snapshot': 'world::snapshot',
    'camera': 'game::camera',
    'icons': 'ui::icons', 'outline': 'ui::outline',
}

def crate_name():
    """The crate's name as main.rs sees it: [lib] name, else the package name."""
    section, lib, pkg = None, None, None
    for line in open('engine/Cargo.toml'):
        line = line.strip()
        if line.startswith('['):
            section = line
        m = re.match(r'name\s*=\s*"([^"]+)"', line)
        if m:
            if section == '[lib]': lib = m.group(1)
            elif section == '[package]': pkg = m.group(1)
    return (lib or pkg).replace('-', '_')

CRATE = crate_name()
ROOTS = f'(?:crate|{CRATE})'
OLD = '|'.join(sorted(MAP, key=len, reverse=True))

def rewrite_group(body):
    """The items of `use crate::{...}` with each top-level item's first segment moved."""
    items, depth, start = [], 0, 0
    for i, c in enumerate(body):
        if c == '{': depth += 1
        elif c == '}': depth -= 1
        elif c == ',' and depth == 0:
            items.append(body[start:i]); start = i + 1
    items.append(body[start:])
    out = []
    for item in items:
        m = re.match(r'(\s*)([A-Za-z_][A-Za-z0-9_]*)(.*)', item, re.S)
        if m and m.group(2) in MAP and (m.group(3) == '' or re.match(r'\s*(::|,|$|\s+as\b)', m.group(3), re.S)):
            item = m.group(1) + MAP[m.group(2)] + m.group(3)
        out.append(item)
    return ','.join(out)

def rewrite(text):
    # Grouped imports first: find each `crate::{` and its matching `}`.
    result, pos = [], 0
    for m in re.finditer(rf'\b{ROOTS}::\{{', text):
        if m.start() < pos: continue
        depth, i = 1, m.end()
        while depth and i < len(text):
            depth += {'{': 1, '}': -1}.get(text[i], 0); i += 1
        result += [text[pos:m.end()], rewrite_group(text[m.end():i - 1]), '}']
        pos = i
    text = ''.join(result) + text[pos:]
    # Then plain paths.
    return re.sub(rf'\b({ROOTS})::({OLD})\b', lambda m: f'{m.group(1)}::{MAP[m.group(2)]}', text)

print(f'Crate name: {CRATE}')
print('Rewriting paths')
for root, _, files in os.walk(SRC):
    for name in files:
        if not name.endswith('.rs') or (root == SRC and name == 'lib.rs'):
            continue
        path = os.path.join(root, name)
        text = open(path).read()
        new = rewrite(text)
        if new != text:
            open(path, 'w').write(new)
            print('  ' + os.path.relpath(path, SRC))

print('Removing the old-name aliases from lib.rs')
lib = f'{SRC}/lib.rs'
lines = open(lib).read().split('\n')
alias = re.compile(r'^pub use (blocks|game|meshing|platform|render|ui|world)\b.*;$')
comments = ('// ---- old module names', '// Delete each one once nothing uses it', '// and so on); the compiler then tells you')
kept = [l for l in lines if not alias.match(l) and not l.startswith(comments)]
while kept and kept[-1] == '' and len(kept) > 1 and kept[-2] == '':
    kept.pop()
open(lib, 'w').write('\n'.join(kept))

print()
print("Done. cargo build lists what's left: super:: paths that pointed at an old sibling,")
print('and anything outside engine/src (tests/, benches/, examples/).')
