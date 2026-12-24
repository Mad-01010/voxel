#!/usr/bin/env bash
# Fetches TerraFirmaCraft's block textures and tree structures, and copies the ones the
# project uses: textures into engine/assets/textures (under the engine's file names), and
# the forest trees' structure files (NBT) into worldgen/assets/structure.
#
# It also checks out what worldgen's generator scripts read (tree configs, and the plant
# models, blockstates and features), so they can be rerun against
# ~/projects/rust/refs/tfc, and TFC's feature code and configs, which worldgen ports by
# hand (veins and their ore indicators, snow and ice, boulders, soil discs...). For the plants:
#   python3 -I gen/plants_gen.py ~/projects/rust/refs/tfc/src/main \
#       src/plants/table.rs ../engine/src/blocks/plants/table.rs /tmp/plant_textures.txt
#
# The TFC repo is cloned once, sparsely (only the folders below are checked out, not
# the whole mod), into ~/projects/rust/refs/tfc. Run the script again to pull updates
# and re-copy.
#
# TFC's assets are under the EUPL-1.2. Fine for personal use; if you ever share the
# engine, follow the EUPL's terms for these files.

set -euo pipefail

REPO_URL="https://github.com/TerraFirmaCraft/TerraFirmaCraft.git"
REFS_DIR="$HOME/projects/rust/refs/tfc"
ENGINE_TEXTURES="$HOME/projects/rust/voxel/engine/assets/textures"
ENGINE_COLOUR_MAPS="$HOME/projects/rust/voxel/engine/assets/colormap"
WORLDGEN_STRUCTURES="$HOME/projects/rust/voxel/worldgen/assets/structure"
TFC_BLOCKS="src/main/resources/assets/tfc/textures/block"
# TFC's own coral textures, which it keeps under Minecraft's names (overriding
# Minecraft's): reef corals' plants, fans and blocks.
TFC_CORALS="src/main/resources/assets/minecraft/textures/block"
# Item textures: the small ore pieces lying on the surface use these.
TFC_ITEMS="src/main/resources/assets/tfc/textures/item"
TFC_COLOUR_MAPS="src/main/resources/assets/tfc/textures/colormap"
TFC_ENVIRONMENT="src/main/resources/assets/tfc/textures/environment"
TFC_PARTICLES="src/main/resources/assets/tfc/textures/particle"
TFC_STRUCTURES="src/main/resources/data/tfc/structure"
# The tree configs, and the tags listing each forest's entries (forest_trees,
# dead_forest_trees, mangrove_forest_trees): only needed to rerun worldgen's
# gen/trees_gen.py.
TFC_TREE_CONFIGS="src/main/resources/data/tfc/worldgen/configured_feature/tree"
TFC_TREE_TAGS="src/main/resources/data/tfc/tags/worldgen/configured_feature"
# What gen/plants_gen.py reads: the plants' and groundcover items' models and
# blockstates, their features and the land_plants, clay_indicators and ocean_plants
# lists, Plant.java (lifecycles, tints), FruitBlocks.java (berry bushes' lifecycles), and the
# block tags (generated, so under src/generated) that say which plants count as solid
# to TFC's `no_solid_neighbors` placement. Only needed to rerun it.
TFC_PLANT_SOURCES=(
  "src/main/resources/assets/tfc/models/block"
  "src/main/resources/assets/tfc/blockstates/plant"
  "src/main/resources/assets/tfc/blockstates/groundcover"
  "src/main/resources/assets/tfc/blockstates/coral"
  "src/main/resources/assets/tfc/blockstates/wild_crop"
  "src/main/resources/data/tfc/worldgen/placed_feature/plant"
  "src/main/resources/data/tfc/worldgen/configured_feature/plant"
  "src/main/resources/data/tfc/tags/worldgen/placed_feature/feature"
  "src/main/java/net/dries007/tfc/common/blocks/plant"
  "src/generated/resources/data/tfc/tags/block"
  "src/generated/resources/data/minecraft/tags/block"
)
# TFC's worldgen features, ported by hand into worldgen/src (veins, snow and ice,
# boulders, soil discs, shore items...): the feature code, every configured and placed
# feature, the biomes and their feature lists (tags/worldgen/placed_feature/in_biome), and the
# small ore blockstates (their random rotations). Also the rivers (their flow, river
# water and its fluid), the shores and the tree root placers (stateprovider). Reference only:
# nothing here is copied into the crates.
TFC_FEATURE_SOURCES=(
  "src/main/java/net/dries007/tfc/world/feature"
  "src/main/java/net/dries007/tfc/world/stateprovider"
  "src/main/java/net/dries007/tfc/world/river"
  "src/main/java/net/dries007/tfc/world/shore"
  "src/main/java/net/dries007/tfc/world/region"
  "src/main/java/net/dries007/tfc/common/fluids"
  "src/main/resources/data/tfc/worldgen/configured_feature"
  "src/main/resources/data/tfc/worldgen/placed_feature"
  "src/main/resources/data/tfc/tags/worldgen/placed_feature"
  "src/main/resources/data/tfc/worldgen/biome"
  # What blocks drop (engine/assets/drops.json).
  "src/main/resources/data/tfc/loot_table/blocks"
  "src/main/resources/assets/tfc/blockstates/ore"
)

COLOURS=(yellow red brown white pink black green)
ROCKS=(andesite basalt chalk chert claystone conglomerate dacite diorite dolomite gabbro
  gneiss granite limestone marble phyllite quartzite rhyolite schist shale slate tuff)
# Metal ores come in three grades, each with its own overlay.
METALS=(native_copper native_gold native_silver hematite cassiterite bismuthinite garnierite
  malachite magnetite limonite sphalerite tetrahedrite)
GRADES=(poor normal rich)
MINERALS=(amethyst borax cinnabar cryolite diamond emerald graphite gypsum lapis_lazuli opal
  pyrite ruby saltpeter sapphire sulfur sylvite topaz)
# The igneous rocks, which have a magma block too.
IGNEOUS=(andesite basalt dacite diorite gabbro granite rhyolite)
# The flowers, ferns and shrubs worldgen places (the clay indicators from athyrium fern
# on), then the two-block-tall ones (pampas grass is a clay indicator), then the water
# plants (water canna, a clay indicator, uses canna's): each one's texture folder
# (snapdragons and tulips share one, and so do the three water lilies), then the kelps
# and the ocean plants that cling to rock, then the column plants (hanging vines and the
# like, tree ferns, cycads, arundo), then the creeping plants on land (moss, lichens...),
# the jungle vines and the saguaro.
PLANTS=(allium anthurium black_orchid blood_lily blue_ginger blue_orchid buttercup butterfly_milkweed
  calendula cornflower dandelion dead_bush desert_flame dry_grass edelweiss field_horsetail
  grape_hyacinth heather heliconia houstonia kangaroo_paw kinnikinnick labrador_tea lady_fern
  lily_of_the_valley maiden_pink meads_milkweed moss_campion nasturtium oxeye_daisy penwortel
  poppy primrose pulsatilla qantu ramunda sacred_datura sagebrush shawiash silver_spurflower
  snapdragon strelitzia sword_fern trillium tropical_milkweed tulip yellow_saxifrage yucca
  athyrium_fern canna goldenrod perovskia
  foxglove king_fern lilac ostrich_fern red_sealing_wax_palm rose sapphire_tower switchgrass
  tall_fescue_grass toquilla_palm bear_grass fan_palm sunflower hibiscus azalea
  mountain_hullwort palash pampas_grass
  arrowhead badderlocks bur_reed cattail coontail cordgrass duckweed eel_grass green_algae
  gutweed laminaria lotus manatee_grass marigold milfoil phragmite pickerelweed pistia
  red_algae sago sargassum sea_lavender star_grass turtle_grass water_taro
  water_lily
  winged_kelp
  anemone_purple anemone_green barnacles mussels starfish anemone_large_purple
  anemone_large_orange giant_kelp
  hanging_vines spanish_moss liana tree_fern arundo flame_vine cycad
  moss reindeer_lichen morning_glory philodendron cobblestone_lichen ivy
  elegant_sunburst_lichen jungle_vines saguaro saguaro_fruit golden_bamboo)
# Groundcover items on beaches and the sea floor (shells, seaweed, driftwood, guano), and
# the forest's salt licks; and the sea urchins of tide pools.
GROUNDCOVER=(clam mollusk mussel seaweed driftwood guano salt_lick sea_urchin sea_urchin_spikes)
# Every wood (the forest's trees and mangrove), in worldgen's `Wood::ALL` order.
WOODS=(acacia ash aspen birch blackwood chestnut douglas_fir hickory kapok mangrove maple oak palm
  pine rosewood sequoia spruce sycamore white_cedar willow)

# ---- clone or update ----

if [[ -d "$REFS_DIR/.git" ]]; then
  echo "Updating $REFS_DIR"
  git -C "$REFS_DIR" pull --ff-only
else
  echo "Cloning TFC (block textures only) into $REFS_DIR"
  mkdir -p "$(dirname "$REFS_DIR")"
  # --filter=blob:none fetches file contents only when they're checked out, and the
  # sparse checkout limits that to the block textures: a few MB instead of the whole repo.
  git clone --depth 1 --filter=blob:none --sparse "$REPO_URL" "$REFS_DIR"
fi
# Every run, so a clone made before a folder was added here picks it up.
git -C "$REFS_DIR" sparse-checkout set "$TFC_BLOCKS" "$TFC_CORALS" "$TFC_COLOUR_MAPS" "$TFC_ENVIRONMENT" "$TFC_PARTICLES" "$TFC_STRUCTURES" "$TFC_TREE_CONFIGS" \
  "$TFC_TREE_TAGS" "${TFC_PLANT_SOURCES[@]}" "$TFC_ITEMS/ore" "$TFC_ITEMS/groundcover" "${TFC_FEATURE_SOURCES[@]}"

SRC="$REFS_DIR/$TFC_BLOCKS"
if [[ ! -d "$SRC" ]]; then
  echo "error: $SRC not found. Has TFC moved its textures?" >&2
  exit 1
fi

mkdir -p "$ENGINE_TEXTURES" "$ENGINE_TEXTURES/groundcover" "$ENGINE_TEXTURES/rock/raw" "$ENGINE_TEXTURES/rock/gravel" "$ENGINE_TEXTURES/ore" \
  "$ENGINE_TEXTURES/ore/small" \
  "$ENGINE_TEXTURES/rock/cobble" "$ENGINE_TEXTURES/rock/mossy_cobble" "$ENGINE_TEXTURES/rock/magma" \
  "$ENGINE_TEXTURES/kaolin" "$ENGINE_TEXTURES/deposit" \
  "$ENGINE_TEXTURES/soil/dirt" "$ENGINE_TEXTURES/soil/coarse_dirt" "$ENGINE_TEXTURES/soil/clay" \
  "$ENGINE_TEXTURES/soil/mud" "$ENGINE_TEXTURES/soil/mud_top" \
  "$ENGINE_TEXTURES/soil/rooted_dirt" "$ENGINE_TEXTURES/soil/rooted_dirt_top" \
  "$ENGINE_TEXTURES/soil/muddy_roots_side" "$ENGINE_TEXTURES/soil/muddy_roots_top" \
  "$ENGINE_TEXTURES/wood/log" "$ENGINE_TEXTURES/wood/log_top" "$ENGINE_TEXTURES/wood/leaves"

# ---- copy ----

copied=0
missing=0

# copy <path under TFC's block textures> <engine file name>
copy() {
  local from="$SRC/$1" to="$ENGINE_TEXTURES/$2"
  if [[ -f "$from" ]]; then
    cp "$from" "$to"
    echo "  $1 -> $2"
    copied=$((copied + 1))
  else
    echo "  MISSING: $1" >&2
    missing=$((missing + 1))
  fi
}

echo "Copying into $ENGINE_TEXTURES"
for c in "${COLOURS[@]}"; do
  copy "sand/$c.png" "sand_$c.png"
done
for c in "${COLOURS[@]}"; do
  # TFC's raw sandstone has top, bottom and side textures; the engine uses the side
  # on every face.
  copy "sandstone/side/$c.png" "sandstone_$c.png"
done
copy "hardened_clay.png" "dry_mud.png"
copy "halite.png" "salted_earth.png"
# The edge of snow down the sides of grass under it.
copy "grass_snowy_side.png" "grass_snowy_side.png"
# Peat; peat grass draws the grass over it.
copy "peat.png" "peat.png"
# The frozen sea.
copy "sea_ice.png" "sea_ice.png"
# The vents of ocean ridges.
copy "hydrothermal_vent_side.png" "hydrothermal_vent_side.png"
copy "hydrothermal_vent_top.png" "hydrothermal_vent_top.png"
# Kaolin clay, red at the top of its lenses to white at the bottom, and what's under its
# grass.
for c in red_kaolin_clay pink_kaolin_clay white_kaolin_clay kaolin_clay_grass; do
  copy "$c.png" "kaolin/$c.png"
done
# The specks of metal in gravel deposits, drawn over each rock's gravel.
for o in native_copper native_silver native_gold cassiterite; do
  copy "deposit/$o.png" "deposit/$o.png"
done
# Duff, the forest floor: its top, and the overlay its sides draw over the soil.
copy "duff_top.png" "duff_top.png"
copy "duff_side.png" "duff_side.png"
# Grayscale grass tuft, tinted in the shader like the grass top.
copy "plant/ryegrass/ryegrass_0.png" "tall_grass.png"
for r in "${ROCKS[@]}"; do
  copy "rock/raw/$r.png" "rock/raw/$r.png"
  copy "rock/gravel/$r.png" "rock/gravel/$r.png"
  # Cobble (boulders), and mossy cobble (mossy boulders and mossy loose stones).
  copy "rock/cobble/$r.png" "rock/cobble/$r.png"
  copy "rock/mossy_cobble/$r.png" "rock/mossy_cobble/$r.png"
done
# Magma: three frames in a strip, of which the engine shows the first.
for r in "${IGNEOUS[@]}"; do
  copy "rock/magma/$r.png" "rock/magma/$r.png"
done
# TFC's eight soils, each as dirt, coarse dirt, clay, mud, rooted dirt and muddy roots.
# Grass and clay grass draw the grass over their dirt or clay. Fluvisol and podzol mud
# and rooted dirt are columns, with their own texture on top and bottom, as is every
# soil's muddy roots. (Tree roots aren't TFC's texture: engine/gen/tree_roots_gen.py.)
SOILS=(entisol aridisol oxisol fluvisol andisol podzol alfisol mollisol)
for s in "${SOILS[@]}"; do
  copy "dirt/$s.png" "soil/dirt/$s.png"
  copy "coarse_dirt/$s.png" "soil/coarse_dirt/$s.png"
  copy "clay/$s.png" "soil/clay/$s.png"
  copy "mud/$s.png" "soil/mud/$s.png"
  copy "rooted_dirt/$s.png" "soil/rooted_dirt/$s.png"
  copy "mud/${s}_roots_side.png" "soil/muddy_roots_side/$s.png"
  copy "mud/${s}_roots_top.png" "soil/muddy_roots_top/$s.png"
done
for s in fluvisol podzol; do
  copy "mud/${s}_top.png" "soil/mud_top/$s.png"
  copy "rooted_dirt/${s}_top.png" "soil/rooted_dirt_top/$s.png"
done
# Ore overlays: mostly transparent, drawn over the raw rock's texture.
for m in "${METALS[@]}"; do
  for g in "${GRADES[@]}"; do
    copy "ore/${g}_$m.png" "ore/${g}_$m.png"
  done
done
for m in "${MINERALS[@]}"; do
  copy "ore/$m.png" "ore/$m.png"
done
# Small ore pieces on the surface above metal veins (TFC's vein indicators): one per
# metal, not per grade. TFC textures them with the small ore item's texture.
for m in "${METALS[@]}"; do
  from="$REFS_DIR/$TFC_ITEMS/ore/small_$m.png"
  if [[ -f "$from" ]]; then
    cp "$from" "$ENGINE_TEXTURES/ore/small/$m.png"
    echo "  item/ore/small_$m.png -> ore/small/$m.png"
    copied=$((copied + 1))
  else
    echo "  MISSING: item/ore/small_$m.png" >&2
    missing=$((missing + 1))
  fi
done
copy "bituminous_coal.png" "bituminous_coal.png"
copy "lignite.png" "lignite.png"
# Thin calcite spikes in caves. (Icicles use your ice.png, as TFC uses ice.)
copy "calcite.png" "calcite.png"
# Sticks and pinecones on the forest floor.
copy "groundcover/stick.png" "stick.png"
for g in "${GROUNDCOVER[@]}"; do
  copy "groundcover/$g.png" "groundcover/$g.png"
done
# Pumice, on volcanoes: TFC draws the block with the item's texture. (Obsidian shards use
# Minecraft's obsidian; ours is made by engine/gen/obsidian_gen.py. So is lava, by
# engine/gen/lava_gen.py.)
from="$REFS_DIR/$TFC_ITEMS/groundcover/pumice.png"
if [[ -f "$from" ]]; then
  cp "$from" "$ENGINE_TEXTURES/groundcover/pumice.png"
  echo "  item/groundcover/pumice.png -> groundcover/pumice.png"
  copied=$((copied + 1))
else
  echo "  MISSING: item/groundcover/pumice.png" >&2
  missing=$((missing + 1))
fi
# Short grasses: each species' four heights, under one naming scheme. TFC names its
# files differently per species (and fountain and orchard grass use one file for all).
# grass <species> <full> <short> <shorter> <shortest>
grass() {
  local sp=$1
  mkdir -p "$ENGINE_TEXTURES/plant/$sp"
  copy "plant/$sp/$2.png" "plant/$sp/full.png"
  copy "plant/$sp/$3.png" "plant/$sp/short.png"
  copy "plant/$sp/$4.png" "plant/$sp/shorter.png"
  copy "plant/$sp/$5.png" "plant/$sp/shortest.png"
}
grass bluegrass bluegrass bluegrass_short bluegrass_shorter bluegrass_shortest
grass bromegrass bromegrass bromegrass_short bromegrass_shorter bromegrass_shortest
grass fountain_grass fountain_grass_0 fountain_grass_0 fountain_grass_0 fountain_grass_0
grass orchard_grass placeholder placeholder placeholder placeholder
grass ryegrass ryegrass_0 ryegrass_short_0 ryegrass_shorter_0 ryegrass_shortest_0
grass scutch_grass tall short shorter shortest
grass timothy_grass tall short shorter shortest
grass raddia_grass raddia_grass raddia_grass_short raddia_grass_shorter raddia_grass_shortest
grass red_oat_grass red_oat_grass red_oat_grass_short red_oat_grass_shorter red_oat_grass_shortest
# Fountain grass's seed heads, drawn over its blades.
copy "plant/fountain_grass/fountain_grass_0b.png" "plant/fountain_grass/seeds.png"
# Flowers, ferns and shrubs: each plant's whole folder, under TFC's own names. The
# engine's generated plants/table.rs embeds the ones its models use (each stage of the
# year has its own); the rest sit unused.
for p in "${PLANTS[@]}"; do
  if [[ -d "$SRC/plant/$p" ]]; then
    mkdir -p "$ENGINE_TEXTURES/plant/$p"
    cp "$SRC/plant/$p"/*.png "$ENGINE_TEXTURES/plant/$p/"
    n=$(ls "$SRC/plant/$p"/*.png | wc -l)
    echo "  plant/$p/ ($n files)"
    copied=$((copied + n))
  else
    echo "  MISSING: plant/$p/" >&2
    missing=$((missing + 1))
  fi
done
# Wild crops: each crop's ripe (`_wild`) and unripe (`_dead`) textures, halves for the
# tall ones, and the grass drawn round a ripe one (not the spreading crops' sides:
# pumpkins and melons are left out). The
# engine's generated plants/table.rs embeds the ones its models use.
mkdir -p "$ENGINE_TEXTURES/crop"
for f in "$SRC"/crop/*_wild*.png "$SRC"/crop/*_dead.png "$SRC"/crop/*_dead_{top,bottom}.png \
  "$SRC"/crop/wild_crop_grass.png; do
  [[ -f "$f" ]] || continue
  cp "$f" "$ENGINE_TEXTURES/crop/"
  copied=$((copied + 1))
done
echo "  crop/ (wild and dead crops)"
# Berry bushes: each bush's (and spreading bush's cane's) textures for its four
# lifecycles (plain, dry, flowering, fruiting). Not the dead bush and cane: worldgen
# never places them.
mkdir -p "$ENGINE_TEXTURES/berry_bush"
for f in "$SRC"/berry_bush/*.png; do
  case "$(basename "$f")" in dead_*) continue ;; esac
  cp "$f" "$ENGINE_TEXTURES/berry_bush/"
  copied=$((copied + 1))
done
echo "  berry_bush/ (berry bushes and canes)"
# Fruit trees and bananas: branches, leaves in each lifecycle, the banana plant's parts.
# Not the saplings, the banana's unused branch texture, or its dead leaves (worldgen never
# places a dead banana).
mkdir -p "$ENGINE_TEXTURES/fruit_tree"
for f in "$SRC"/fruit_tree/*.png; do
  case "$(basename "$f")" in *_sapling.png | banana_branch.png | banana_leaves_dead.png) continue ;; esac
  cp "$f" "$ENGINE_TEXTURES/fruit_tree/"
  copied=$((copied + 1))
done
echo "  fruit_tree/ (fruit trees and bananas)"
# Trees: bark, rings, and the dense (fancy) leaves, grayscale for tinting.
for w in "${WOODS[@]}"; do
  copy "wood/log/$w.png" "wood/log/$w.png"
  copy "wood/log_top/$w.png" "wood/log_top/$w.png"
  copy "wood/leaves/dense_leaves/$w.png" "wood/leaves/$w.png"
done

# Bamboo: TFC's own stalk and leaves, which it also keeps under Minecraft's names (see
# engine/assets/textures/bamboo/CREDITS.md). Golden bamboo's stalk is among the plants.
mkdir -p "$ENGINE_TEXTURES/bamboo"
for b in stalk small_leaves large_leaves; do
  from="$REFS_DIR/$TFC_CORALS/bamboo_$b.png"
  if [[ -f "$from" ]]; then
    cp "$from" "$ENGINE_TEXTURES/bamboo/$b.png"
    echo "  bamboo/$b.png"
    copied=$((copied + 1))
  else
    echo "  MISSING: bamboo/$b.png" >&2
    missing=$((missing + 1))
  fi
done
# Corals: each colour's plant, fan and block, from TFC's own textures under
# Minecraft's names (see engine/assets/textures/coral/CREDITS.md).
mkdir -p "$ENGINE_TEXTURES/coral"
for c in tube brain bubble fire horn; do
  for kind in coral coral_fan coral_block; do
    from="$REFS_DIR/$TFC_CORALS/${c}_$kind.png"
    if [[ -f "$from" ]]; then
      cp "$from" "$ENGINE_TEXTURES/coral/${c}_$kind.png"
      echo "  coral/${c}_$kind.png"
      copied=$((copied + 1))
    else
      echo "  MISSING: coral/${c}_$kind.png" >&2
      missing=$((missing + 1))
    fi
  done
done

# ---- weather ----

# Rain and snow, from light to heavy (64x256 each).
echo "Copying weather textures into $ENGINE_TEXTURES/weather"
mkdir -p "$ENGINE_TEXTURES/weather"
for t in rain_{0..3} snow_{0..3}; do
  from="$REFS_DIR/$TFC_ENVIRONMENT/$t.png"
  if [[ -f "$from" ]]; then
    cp "$from" "$ENGINE_TEXTURES/weather/$t.png"
    echo "  weather/$t.png"
    copied=$((copied + 1))
  else
    echo "  MISSING: weather/$t.png" >&2
    missing=$((missing + 1))
  fi
done

# ---- particles ----

# Leaves, snowflakes, steam, foam, sparks, wind, butterflies and moths. (bubble.png, drop.png
# and smoke_*.png beside them are ours: engine/gen/particle_gen.py.)
echo "Copying particle textures into $ENGINE_TEXTURES/particle"
mkdir -p "$ENGINE_TEXTURES/particle"
for from in "$REFS_DIR/$TFC_PARTICLES"/{falling_leaf_{0..11},leaf{1..3},snowflake{1..4},steam,foam,foam2,foam_clear,spark,wind}.png \
    "$REFS_DIR/$TFC_PARTICLES"/{butterfly,moth}/*.png; do
  if [[ -f "$from" ]]; then
    cp "$from" "$ENGINE_TEXTURES/particle/"
    echo "  particle/$(basename "$from")"
    copied=$((copied + 1))
  else
    echo "  MISSING: particle/$(basename "$from")" >&2
    missing=$((missing + 1))
  fi
done

# ---- colour maps ----

# Grass, tall grass, leaf and water colours by climate and season (256x256 each).
echo "Copying colour maps into $ENGINE_COLOUR_MAPS"
mkdir -p "$ENGINE_COLOUR_MAPS"
for m in grass tall_grass foliage foliage_fall water; do
  from="$REFS_DIR/$TFC_COLOUR_MAPS/$m.png"
  if [[ -f "$from" ]]; then
    cp "$from" "$ENGINE_COLOUR_MAPS/$m.png"
    echo "  colormap/$m.png"
    copied=$((copied + 1))
  else
    echo "  MISSING: colormap/$m.png" >&2
    missing=$((missing + 1))
  fi
done

# ---- tree structures ----

# Each species' normal, dead and large trees. worldgen embeds the files its table lists
# (a few in these folders go unused).
STRUCTURES="$REFS_DIR/$TFC_STRUCTURES"
if [[ ! -d "$STRUCTURES" ]]; then
  echo "error: $STRUCTURES not found. Has TFC moved its structures?" >&2
  exit 1
fi
echo "Copying tree structures into $WORLDGEN_STRUCTURES"
mkdir -p "$WORLDGEN_STRUCTURES"
for w in "${WOODS[@]}"; do
  for kind in "" _dead _large; do
    if [[ -d "$STRUCTURES/$w$kind" ]]; then
      rm -rf "$WORLDGEN_STRUCTURES/$w$kind"
      cp -r "$STRUCTURES/$w$kind" "$WORLDGEN_STRUCTURES/"
      echo "  $w$kind/ ($(ls "$STRUCTURES/$w$kind" | wc -l) files)"
    fi
  done
done

# ---- check sizes ----

# Every texture must be 16x16, or a larger square power of two, which the engine halves
# down (a few large plants are 32x32); anything else it rejects at startup. Checked with
# ImageMagick if it's installed.
if command -v magick >/dev/null 2>&1; then
  for f in "$ENGINE_TEXTURES"/sand_*.png "$ENGINE_TEXTURES"/sandstone_*.png \
    "$ENGINE_TEXTURES"/{dry_mud,salted_earth,peat,duff_top,duff_side,tall_grass}.png \
    "$ENGINE_TEXTURES"/rock/raw/*.png "$ENGINE_TEXTURES"/rock/gravel/*.png \
    "$ENGINE_TEXTURES"/rock/cobble/*.png "$ENGINE_TEXTURES"/rock/mossy_cobble/*.png \
    "$ENGINE_TEXTURES"/stick.png "$ENGINE_TEXTURES"/soil/*/*.png \
    "$ENGINE_TEXTURES"/groundcover/*.png \
    "$ENGINE_TEXTURES"/plant/*/*.png "$ENGINE_TEXTURES"/crop/*.png "$ENGINE_TEXTURES"/berry_bush/*.png "$ENGINE_TEXTURES"/fruit_tree/*.png \
    "$ENGINE_TEXTURES"/ore/*.png "$ENGINE_TEXTURES"/ore/small/*.png \
    "$ENGINE_TEXTURES"/{bituminous_coal,lignite,calcite}.png \
    "$ENGINE_TEXTURES"/wood/*/*.png; do
    [[ -f "$f" ]] || continue
    size=$(magick identify -format '%wx%h' "$f")
    if [[ "$size" != "16x16" && "$size" != "32x32" && "$size" != "64x64" ]]; then
      echo "  warning: $(basename "$f") is $size, not 16x16 (or 32x32, 64x64)" >&2
    fi
  done
fi

echo "Done: $copied copied, $missing missing."
[[ $missing -eq 0 ]]
