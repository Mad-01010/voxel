"""Generates worldgen's tree table from TerraFirmaCraft's data (EUPL-1.2).

Usage: python3 -I trees_gen.py <tfc src/main dir> <worldgen src/trees/table.rs>

Reads TFC's forest entries (`worldgen/configured_feature/tree/*_entry.json`, in the order
of the `#tfc:forest_trees` tag under `tags/worldgen/configured_feature`, then those of
`#tfc:dead_forest_trees` and `#tfc:mangrove_forest_trees`) and the tree
configs they name (`worldgen/configured_feature/tree/<name>.json`): random trees (a
list of `structures`), overlay trees (a `base` and an `overlay` template) and stacked
trees (`layers` of templates). Each template gets a `TemplateId`, numbered in the
order the trees first use them, and `TEMPLATE_FILES` embeds its NBT file (copied into
`worldgen/assets/structure` by `fetch_tfc_textures.sh`).

Fields an entry leaves out take the defaults of TFC's codecs: `ForestConfig.Entry`
(old growth 1 in 6, spoiler old growth 1 in 200, dead 1 in 75, fallen tree 1 in 14,
not floating; no old growth tree means the normal one) and `ClimatePlacement`
(unbounded temperature and groundwater, rain variance -1 to 1, elevation -64 to 320).
An overlay tree's `overlay_integrity` defaults to 0.5. A krummholz config is checked against
what worldgen's `place_krummholz` does, not copied. Each entry's soil area (`soil_disc`)
becomes one of the areas in worldgen's `soil_discs.rs`.

The output is run through `rustfmt` (part of the Rust toolchain), so it comes out as
`cargo fmt` would leave it.
"""
import json, os, subprocess, sys

main, out = sys.argv[1:3]
data = os.path.join(main, 'resources/data/tfc')
trees = os.path.join(data, 'worldgen/configured_feature/tree')
tags = os.path.join(data, 'tags/worldgen/configured_feature')


def load(name):
    """A configured feature under `tree/`, by its id (`tfc:tree/<name>`)."""
    assert name.startswith('tfc:tree/'), name
    with open(os.path.join(trees, name[len('tfc:tree/'):] + '.json')) as f:
        return json.load(f)


def tag(name):
    with open(os.path.join(tags, name + '.json')) as f:
        return json.load(f)['values']


def camel(snake):
    return ''.join(w.capitalize() for w in snake.split('_'))


def f32(x):
    """A Rust f32 literal for a JSON number (or TFC's infinite defaults)."""
    x = float(x)
    if x == float('inf'):
        return 'f32::INFINITY'
    if x == float('-inf'):
        return 'f32::NEG_INFINITY'
    return repr(x)


def wood_of(block):
    """The `Wood` of a block id like `tfc:wood/log/ash`."""
    return 'Wood::' + camel(block.rsplit('/', 1)[1])


# The soil areas a species can bring (its `soil_disc`, a configured feature), as
# worldgen's constants: the areas' numbers and block maps are ported by hand in
# `soil_discs.rs` and `features::SoilChange`.
SOILS = {'tfc:duff_disc': 'DUFF_AREA', 'tfc:podzol_disc': 'PODZOL_AREA',
         'tfc:alfisol_disc': 'ALFISOL_AREA'}

GROUNDS = {'normal': 'Normal', 'sand': 'Sand', 'shallow_water': 'ShallowWater',
           'submerged': 'Submerged', 'shallow_allow_saltwater': 'ShallowAllowSaltwater',
           'submerged_allow_saltwater': 'SubmergedAllowSaltwater', 'floating': 'Floating'}

# ---- templates, numbered as the trees first use them ----
template_ids = {}


def template(name):
    assert name.startswith('tfc:'), name
    name = name[len('tfc:'):]
    if name not in template_ids:
        template_ids[name] = len(template_ids)
    return 'TemplateId(%d)' % template_ids[name]


def templates(names):
    return '&[' + ', '.join(template(n) for n in names) + ']'


def trunk(t):
    return ('Trunk { wood: %s, min_height: %d, max_height: %d, wide: %s }'
            % (wood_of(t['state']['Name']), t['min_height'], t['max_height'],
               'true' if t['wide'] else 'false'))


def placement(p):
    return ('TreePlacement { width: %d, height: %d, ground: Ground::%s }'
            % (p['width'], p['height'], GROUNDS[p.get('ground_type', 'normal')]))


# The block map every root system has (`features::SoilChange::Roots`, ported by hand):
# grass and dirt to rooted dirt, mud to muddy roots, of each soil.
ROOT_SOILS = ['entisol', 'aridisol', 'oxisol', 'fluvisol', 'andisol', 'podzol', 'alfisol',
              'mollisol']
ROOT_BLOCKS = [(['tfc:%s/%s' % (kind, soil)], [{'block': 'tfc:%s/%s' % (into, soil)}])
               for soil in ROOT_SOILS
               for kind, into in [('grass', 'rooted_dirt'), ('dirt', 'rooted_dirt')]] + \
              [(['tfc:mud/%s' % soil], [{'block': 'tfc:muddy_roots/%s' % soil}])
               for soil in ROOT_SOILS]


def roots(c):
    """A tree config's `root_system` (TFC's `RootConfig`) as an `Option<RootSystem>`."""
    r = c.get('root_system')
    if r is None:
        return 'None'
    blocks = sorted((b['replace'], b['with']) for b in r['blocks'])
    assert blocks == sorted(ROOT_BLOCKS), 'a root system with its own block map'
    special = r.get('special_placer')
    return ('Some(RootSystem { width: %d, height: %d, tries: %d, special: %s })'
            % (r.get('width', 4), r.get('height', 3), r.get('tries', 5),
               'Some(%s)' % f32(special['skew_chance']) if special else 'None'))


def tree(name):
    """A tree config as a `Tree` expression."""
    d = load(name)
    kind, c = d['type'], d['config']
    if kind == 'tfc:random_tree':
        t = c.get('trunk')
        return ('Tree::Random { templates: %s, trunk: %s, placement: %s, roots: %s }'
                % (templates(c['structures']), 'Some(%s)' % trunk(t) if t else 'None',
                   placement(c['placement']), roots(c)))
    if kind == 'tfc:overlay_tree':
        t = c.get('trunk')
        return ('Tree::Overlay { base: %s, overlay: %s, trunk: %s, integrity: %s, placement: %s, '
                'roots: %s }'
                % (template(c['base']), template(c['overlay']),
                   'Some(%s)' % trunk(t) if t else 'None',
                   f32(c.get('overlay_integrity', 0.5)), placement(c['placement']), roots(c)))
    if kind == 'tfc:stacked_tree':
        layers = ', '.join('Layer { templates: %s, min_count: %d, max_count: %d }'
                           % (templates(l['templates']), l['min_count'], l['max_count'])
                           for l in c['layers'])
        return ('Tree::Stacked { layers: &[%s], trunk: %s, placement: %s, roots: %s }'
                % (layers, trunk(c['trunk']), placement(c['placement']), roots(c)))
    raise ValueError('%s: unknown tree type %s' % (name, kind))


# ---- the entries ----
statics = []      # (STATIC_NAME, Tree expression), in the order first used
static_names = set()


def tree_static(name):
    """The static holding tree config `name`, writing it out the first time."""
    static = name[len('tfc:tree/'):].upper()
    if static not in static_names:
        static_names.add(static)
        statics.append((static, tree(name)))
    return '&' + static


def entry(name):
    c = load(name)['config']
    cl = c['climate']
    # The species, from its normal tree (a dead forest's `dead_<wood>_entry` is <wood>).
    wood = c['normal_tree'][len('tfc:tree/'):]
    normal = tree_static(c['normal_tree'])
    dead = tree_static(c['dead_tree'])
    old_growth = tree_static(c['old_growth_tree']) if 'old_growth_tree' in c else normal
    groundcover = [g['block'] for g in c.get('groundcover', [])]
    if 'krummholz' in c:
        # Worldgen's `place_krummholz` is written for this config: the species' own
        # block, 1 to 4 tall, on `tree_grows_on` only.
        k = load(c['krummholz'])
        assert k['type'] == 'tfc:krummholz', (name, k)
        assert k['config'] == {'block': 'tfc:plant/%s_krummholz' % wood,
                               'height': {'type': 'uniform', 'min_inclusive': 1,
                                          'max_inclusive': 4}}, (name, k)
    fields = [
        ('wood', 'Wood::' + camel(wood)),
        ('climate', 'Climate { %s }' % ', '.join('%s: %s' % kv for kv in [
            ('min_temperature', f32(cl.get('min_temperature', float('-inf')))),
            ('max_temperature', f32(cl.get('max_temperature', float('inf')))),
            ('min_groundwater', f32(cl.get('min_groundwater', float('-inf')))),
            ('max_groundwater', f32(cl.get('max_groundwater', float('inf')))),
            ('min_rain_variance', f32(cl.get('min_rain_variance', -1))),
            ('max_rain_variance', f32(cl.get('max_rain_variance', 1))),
            ('rain_variance_absolute', 'true' if cl.get('rain_variance_absolute') else 'false'),
            ('min_elevation', str(cl.get('min_elevation', -64))),
            ('max_elevation', str(cl.get('max_elevation', 320))),
        ])),
        ('normal', normal),
        ('dead', dead),
        ('old_growth', old_growth),
        ('krummholz', 'true' if 'krummholz' in c else 'false'),
        ('old_growth_chance', str(c.get('old_growth_chance', 6))),
        ('spoiler_old_growth_chance', str(c.get('spoiler_old_growth_chance', 200))),
        ('dead_chance', str(c.get('dead_chance', 75))),
        ('floating', 'true' if c.get('floating') else 'false'),
        # Twigs always; fallen leaves too when they're among the groundcover.
        ('fallen_leaves', 'true' if any('/fallen_leaves/' in g for g in groundcover)
         else 'false'),
        ('bush', 'true' if 'bush_log' in c and 'bush_leaves' in c else 'false'),
        ('fallen_tree_chance', str(c.get('fallen_tree_chance', 14))),
        ('soil', 'Some(%s)' % SOILS[c['soil_disc']] if 'soil_disc' in c else 'None'),
    ]
    return 'ForestEntry { %s }' % ', '.join('%s: %s' % f for f in fields)


forest = tag('forest_trees')
entries = [entry(n) for n in forest]
dead_entries = [entry(n) for n in tag('dead_forest_trees')]
mangrove_entries = [entry(n) for n in tag('mangrove_forest_trees')]

# ---- write ----
lines = [
    "//! TFC's forest entries and tree configs, generated by `gen/trees_gen.py` from",
    "//! TerraFirmaCraft's `worldgen/configured_feature/tree/*.json` (EUPL-1.2). Regenerate",
    "//! rather than editing by hand.",
    "",
    "use super::{",
    "    forest::{Climate, ForestEntry},",
    "    template::TemplateId,",
    "    tree::{Ground, Layer, RootSystem, Tree, TreePlacement, Trunk},",
    "};",
    "use crate::{",
    "    soil_discs::{%s}," % ', '.join(sorted(set(SOILS.values()))),
    "    wood::Wood,",
    "};",
    "",
    "/// The forest's species (TFC's `#tfc:forest_trees` tag), in the tag's order.",
    "pub static FOREST_ENTRIES: [ForestEntry; %d] = [%s];" % (len(entries), ', '.join(entries)),
    "",
    "/// The dead forest's species (TFC's `#tfc:dead_forest_trees` tag), in the tag's order.",
    "pub static DEAD_FOREST_ENTRIES: [ForestEntry; %d] = [%s];" % (len(dead_entries), ', '.join(dead_entries)),
    "",
    "/// The mangrove forest's species (TFC's `#tfc:mangrove_forest_trees` tag), in the tag's order.",
    "pub static MANGROVE_FOREST_ENTRIES: [ForestEntry; %d] = [%s];" % (len(mangrove_entries), ', '.join(mangrove_entries)),
    "",
]
for static, expr in statics:
    lines.append('static %s: Tree = %s;' % (static, expr))
lines += [
    "",
    "/// Every template the trees use, by [`TemplateId`]: its name (`<folder>/<file>`, as",
    "/// TFC names them) and its NBT file, gzipped as TFC ships it.",
    "pub static TEMPLATE_FILES: [(&str, &[u8]); %d] = [%s];" % (len(template_ids), ', '.join(
        '(%s, include_bytes!("../../assets/structure/%s.nbt"))' % (json.dumps(n), n)
        for n in template_ids)),
]
with open(out, 'w') as f:
    f.write('\n'.join(lines) + '\n')
subprocess.run(['rustfmt', '--edition', '2024', out], check=True)
print('%s: %d + %d dead + %d mangrove entries, %d trees, %d templates' % (out, len(entries), len(dead_entries), len(mangrove_entries), len(statics), len(template_ids)))
