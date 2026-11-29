#!/usr/bin/env bash
# Fetches TerraFirmaCraft's block textures and tree structures, and copies the ones the
# project uses: textures into engine/assets/textures (under the engine's file names), and
# the forest trees' structure files (NBT) into worldgen/assets/structure.
#
# It also checks out what worldgen's generator scripts read (tree configs, and the plant
# models, blockstates and features), so they can be rerun against
# ~/projects/rust/refs/tfc. For the plants:
#   python3 -I gen/plants_gen.py ~/projects/rust/refs/tfc/src/main \
#       src/plants/table.rs ../engine/src/plants/table.rs /tmp/plant_textures.txt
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
TFC_COLOUR_MAPS="src/main/resources/assets/tfc/textures/colormap"
TFC_STRUCTURES="src/main/resources/data/tfc/structure"
# The tree configs: only needed to rerun worldgen's gen/trees_gen.py.
TFC_TREE_CONFIGS="src/main/resources/data/tfc/worldgen/configured_feature/tree"
# What gen/plants_gen.py reads: the plants' models and blockstates, their features and
# the land_plants list, and Plant.java (lifecycles, tints). Only needed to rerun it.
TFC_PLANT_SOURCES=(
  "src/main/resources/assets/tfc/models/block"
  "src/main/resources/assets/tfc/blockstates/plant"
  "src/main/resources/data/tfc/worldgen/placed_feature/plant"
  "src/main/resources/data/tfc/worldgen/configured_feature/plant"
  "src/main/resources/data/tfc/tags/worldgen/placed_feature/feature"
  "src/main/java/net/dries007/tfc/common/blocks/plant"
)

COLOURS=(yellow red brown white pink black green)
ROCKS=(andesite basalt chalk chert claystone conglomerate dacite diorite dolomite gabbro
  gneiss granite limestone marble phyllite quartzite rhyolite schist shale slate tuff)
# Metal ores come in three grades, each with its own overlay.
METALS=(native_copper native_gold native_silver hematite cassiterite bismuthinite garnierite
  malachite magnetite limonite sphalerite tetrahedrite)
GRADES=(poor normal rich)
MINERALS=(amethyst borax cinnabar cryolite diamond emerald graphite gypsum lapis_lazuli opal
  pyrite ruby saltpeter sulfur sylvite)
# The flowers, ferns and shrubs worldgen places: each one's texture folder (snapdragons
# and tulips share one).
PLANTS=(allium anthurium black_orchid blue_ginger blue_orchid buttercup butterfly_milkweed
  calendula cornflower dandelion dead_bush desert_flame dry_grass edelweiss field_horsetail
  grape_hyacinth heather heliconia houstonia kangaroo_paw kinnikinnick labrador_tea lady_fern
  lily_of_the_valley maiden_pink meads_milkweed moss_campion nasturtium oxeye_daisy penwortel
  poppy primrose pulsatilla qantu ramunda sacred_datura sagebrush shawiash silver_spurflower
  snapdragon strelitzia sword_fern trillium tropical_milkweed tulip yellow_saxifrage yucca)
# The forest's trees (TFC's #tfc:forest_trees), in worldgen's `Wood::ALL` order.
WOODS=(acacia ash aspen birch blackwood chestnut douglas_fir hickory kapok maple oak palm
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
git -C "$REFS_DIR" sparse-checkout set "$TFC_BLOCKS" "$TFC_COLOUR_MAPS" "$TFC_STRUCTURES" "$TFC_TREE_CONFIGS" \
  "${TFC_PLANT_SOURCES[@]}"

SRC="$REFS_DIR/$TFC_BLOCKS"
if [[ ! -d "$SRC" ]]; then
  echo "error: $SRC not found. Has TFC moved its textures?" >&2
  exit 1
fi

mkdir -p "$ENGINE_TEXTURES" "$ENGINE_TEXTURES/rock/raw" "$ENGINE_TEXTURES/rock/gravel" "$ENGINE_TEXTURES/ore" \
  "$ENGINE_TEXTURES/rock/mossy_cobble" \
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
copy "mud/fluvisol.png" "mud.png"
copy "hardened_clay.png" "dry_mud.png"
copy "halite.png" "salted_earth.png"
# Grayscale grass tuft, tinted in the shader like the grass top.
copy "plant/ryegrass/ryegrass_0.png" "tall_grass.png"
for r in "${ROCKS[@]}"; do
  copy "rock/raw/$r.png" "rock/raw/$r.png"
  copy "rock/gravel/$r.png" "rock/gravel/$r.png"
  # Mossy loose stones.
  copy "rock/mossy_cobble/$r.png" "rock/mossy_cobble/$r.png"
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
copy "bituminous_coal.png" "bituminous_coal.png"
copy "lignite.png" "lignite.png"
# Thin calcite spikes in caves. (Icicles use your ice.png, as TFC uses ice.)
copy "calcite.png" "calcite.png"
# Sticks and pinecones on the forest floor.
copy "groundcover/stick.png" "stick.png"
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
# Trees: bark, rings, and the dense (fancy) leaves, grayscale for tinting.
for w in "${WOODS[@]}"; do
  copy "wood/log/$w.png" "wood/log/$w.png"
  copy "wood/log_top/$w.png" "wood/log_top/$w.png"
  copy "wood/leaves/dense_leaves/$w.png" "wood/leaves/$w.png"
done

# ---- colour maps ----

# Grass, tall grass and leaf colours by climate and season (256x256 each).
echo "Copying colour maps into $ENGINE_COLOUR_MAPS"
mkdir -p "$ENGINE_COLOUR_MAPS"
for m in grass tall_grass foliage foliage_fall; do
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
    "$ENGINE_TEXTURES"/{mud,dry_mud,salted_earth,tall_grass}.png \
    "$ENGINE_TEXTURES"/rock/raw/*.png "$ENGINE_TEXTURES"/rock/gravel/*.png \
    "$ENGINE_TEXTURES"/rock/mossy_cobble/*.png "$ENGINE_TEXTURES"/stick.png \
    "$ENGINE_TEXTURES"/plant/*/*.png \
    "$ENGINE_TEXTURES"/ore/*.png "$ENGINE_TEXTURES"/{bituminous_coal,lignite,calcite}.png \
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
