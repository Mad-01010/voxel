#!/usr/bin/env bash
# Moves engine/src's flat files into folders by job: platform, render, meshing, blocks,
# world, game, ui. Run from the project root (~/projects/rust/voxel). If it stops part
# way, fix the cause and run it again: it skips whatever it has already done.
#
# What it does:
#   1. Moves (git mv, so history follows) each file into its folder. A folder's main
#      file becomes its mod.rs (renderer.rs -> render/mod.rs, world.rs -> world/mod.rs...),
#      and blocks/mod.rs is created.
#   2. Declares each folder's files in its mod.rs (`pub mod ...;`, after any `//!` docs).
#   3. Makes every `include_bytes!` of an asset relative to the crate root
#      (CARGO_MANIFEST_DIR), so asset paths never depend on where a file sits again,
#      and points the renderers at the shaders in render/shaders/.
#   4. Saves your lib.rs as lib.rs.old and writes a new one: the folder modules, plus an
#      alias for every old module name (`pub use world::chunk;`), so `crate::chunk::...`
#      keeps working. Copy anything else from lib.rs.old into it, then fix imports at
#      your own pace and delete the aliases as they stop being used.

set -euo pipefail

SRC=engine/src
if [[ ! -f "$SRC/lib.rs" ]] || [[ ! -f "$SRC/world.rs" && ! -f "$SRC/world/mod.rs" ]]; then
    echo "error: run this from the project root (no $SRC/lib.rs or $SRC/world.rs here)" >&2
    exit 1
fi

# ---- 1. move ----

# Whether git tracks a path (a file, or anything in a folder). Files git doesn't know
# about yet (never committed) are moved with plain mv: git mv refuses them.
tracked() {
    [[ -n "$(git ls-files -- "$1" 2>/dev/null)" ]]
}

move() {  # move <from, relative to src> <to, relative to src>
    if [[ ! -e "$SRC/$1" && -e "$SRC/$2" ]]; then
        echo "  $1 -> $2 (already moved)"
        return
    fi
    mkdir -p "$SRC/$(dirname "$2")"
    if tracked "$SRC/$1"; then
        git mv "$SRC/$1" "$SRC/$2"
    else
        mv "$SRC/$1" "$SRC/$2"
    fi
    echo "  $1 -> $2"
}

echo "Moving files"
move platform.rs         platform/mod.rs
move app.rs              platform/app.rs
move input.rs            platform/input.rs
move timing.rs           platform/timing.rs
move frame_stats.rs      platform/frame_stats.rs

move renderer.rs         render/mod.rs
move sky_renderer.rs     render/sky.rs
move outline_renderer.rs render/outline.rs
move ui_renderer.rs      render/ui.rs
move vertex.rs           render/vertex.rs
move depth.rs            render/depth.rs
move frustum.rs          render/frustum.rs
move texture.rs          render/texture.rs
move texture_assets.rs   render/texture_assets.rs
move mipmaps.rs          render/mipmaps.rs
move shader.wgsl         render/shaders/block.wgsl
move sky.wgsl            render/shaders/sky.wgsl
move outline.wgsl        render/shaders/outline.wgsl
move ui.wgsl             render/shaders/ui.wgsl

move meshing.rs          meshing/mod.rs
move mesher.rs           meshing/mesher.rs
move mesh.rs             meshing/mesh.rs
move mesh_input.rs       meshing/mesh_input.rs
move ao.rs               meshing/ao.rs

move appearance.rs       blocks/appearance.rs
move plants              blocks/plants

move world.rs            world/mod.rs
move chunk.rs            world/chunk.rs
move gen_scheduler.rs    world/generation.rs
move light.rs            world/light.rs
move light_scheduler.rs  world/light_scheduler.rs
move raycast.rs          world/raycast.rs
move calendar.rs         world/calendar.rs
move daylight.rs         world/daylight.rs
move snapshot.rs         world/snapshot.rs

move game.rs             game/mod.rs
move camera.rs           game/camera.rs

move ui.rs               ui/mod.rs
move icons.rs            ui/icons.rs
move outline.rs          ui/outline.rs

[[ -f "$SRC/blocks/mod.rs" ]] || cat > "$SRC/blocks/mod.rs" <<'RS'
//! What blocks are and how they look: their appearance (textures, tints) and the
//! plants' generated models. `BlockId` itself still lives in `world::chunk` for now.
RS

# ---- 2. declare each folder's files in its mod.rs ----

declare() {  # declare <folder> <module>...: inserts `pub mod x;` lines after the docs
    local folder="$1"; shift
    local file="$SRC/$folder/mod.rs"
    if grep -q "^pub mod $1;" "$file"; then
        echo "  $folder/mod.rs (already declared)"
        return
    fi
    local decls=""
    for m in "$@"; do decls+="pub mod $m;\n"; done
    awk -v decls="$decls" '
        !done && !/^\/\/!/ && !/^#!\[/ && !/^[[:space:]]*$/ { printf "%s\n", decls; done = 1 }
        { print }
        END { if (!done) printf "%s", decls }
    ' "$file" > "$file.tmp"
    mv "$file.tmp" "$file"
    echo "  $folder/mod.rs declares: $*"
}

echo "Declaring modules"
declare platform app input timing frame_stats
declare render   sky outline ui vertex depth frustum texture texture_assets mipmaps
declare meshing  mesher mesh mesh_input ao
declare blocks   appearance plants
declare world    chunk generation light light_scheduler raycast calendar daylight snapshot
declare game     camera
declare ui       icons outline

# ---- 3. asset and shader paths ----

echo "Fixing include paths"
# include_bytes!(concat!("../assets/...", ...)) and include_bytes!("../assets/...") (one
# folder up from src), and the plants table's "../../assets/...": all from the crate root.
find "$SRC" -name '*.rs' -print0 | xargs -0 sed -i \
    -e 's#concat!("\.\./assets/#concat!(env!("CARGO_MANIFEST_DIR"), "/assets/#g' \
    -e 's#include_bytes!("\(\.\./\)\{1,2\}assets/\([^"]*\)")#include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/\2"))#g' \
    -e 's#include_str!("\(\.\./\)\{1,2\}assets/\([^"]*\)")#include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/\2"))#g'
# The renderers now sit next to shaders/.
sed -i \
    -e 's#"shader\.wgsl"#"shaders/block.wgsl"#g' \
    -e 's#"sky\.wgsl"#"shaders/sky.wgsl"#g' \
    -e 's#"outline\.wgsl"#"shaders/outline.wgsl"#g' \
    -e 's#"ui\.wgsl"#"shaders/ui.wgsl"#g' \
    "$SRC"/render/*.rs

# ---- 4. lib.rs ----

if [[ -f "$SRC/lib.rs.old" ]]; then
    echo "lib.rs already rewritten (lib.rs.old exists): leaving it"
    exit 0
fi
echo "Writing lib.rs (old one saved as lib.rs.old)"
mv "$SRC/lib.rs" "$SRC/lib.rs.old"
cat > "$SRC/lib.rs" <<'RS'
pub mod blocks;
pub mod game;
pub mod meshing;
pub mod platform;
pub mod render;
pub mod ui;
pub mod world;

// ---- old module names, so existing `crate::x::...` paths keep compiling ----
// Delete each one once nothing uses it (rename `crate::chunk` to `crate::world::chunk`
// and so on); the compiler then tells you about any you missed.
pub use blocks::{appearance, plants};
pub use game::camera;
pub use meshing::{ao, mesh, mesh_input, mesher};
pub use platform::{app, frame_stats, input, timing};
pub use render as renderer;
pub use render::outline as outline_renderer;
pub use render::sky as sky_renderer;
pub use render::ui as ui_renderer;
pub use render::{depth, frustum, mipmaps, texture, texture_assets, vertex};
pub use ui::{icons, outline};
pub use world::generation as gen_scheduler;
pub use world::{calendar, chunk, daylight, light, light_scheduler, raycast, snapshot};
RS

echo
echo "Done. Next:"
echo "  1. Copy anything that isn't a 'mod' line from $SRC/lib.rs.old into $SRC/lib.rs, then delete lib.rs.old."
echo "  2. cargo build. Expect errors only from 'super::' paths in moved files and anything step 1 missed."
echo "  3. The plants generator now writes to $SRC/blocks/plants/table.rs."
