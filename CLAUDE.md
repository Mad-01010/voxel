# voxel

A Rust + wgpu + winit voxel engine (`engine/`, crate `wgpu-voxel-engine`) with a terrain
generator that ports TerraFirmaCraft's worldgen as faithfully as possible
(`worldgen/`, crate `worldgen`). A Cargo workspace at `~/projects/rust/voxel`.

## Working with me

- I have years of gamedev experience but I'm newer to Rust: explain Rust idioms and
  graphics concepts when they come up.
- I learn by reading full implementations and then working through **a set of
  questions about the code** at the end of each piece of work. Give me both.
- Give **complete files**, not snippets to paste into a file. When sending several,
  keep them as individual files, never an archive.
- Change things **gradually**: everything builds and the tests pass between steps.
  Ask before large restructures or anything hard to undo.
- Don't touch my Neovim Java DAP setup (`~/.config/nvim/lua/plugins/java-dap.lua`); any
  new nvim config goes in separate files.
- Licence: **EUPL-1.2** for my code. Dependencies and assets must be compatible open
  source (TFC's code and assets are EUPL-1.2; MIT/Apache crates are fine; fonts under
  the SIL OFL are fine). MIT and CC BY-SA 4.0 assets are fine too, kept separate
  with their credits. Asset credits live beside the files (the water textures:
  `engine/assets/textures/water/CREDITS.md`; the volcanoes':
  `engine/assets/textures/CREDITS.md`; rain and snow: `engine/assets/textures/weather/CREDITS.md`; particles:
  `engine/assets/textures/particle/CREDITS.md`).
- Hardware: desktop has a GTX 1650 with 4 GB of VRAM, so keep VRAM use low. The laptop
  has no dedicated GPU (needs Vulkan drivers or wgpu's GL fallback).

## Conventions

- British spelling in code and docs (`colour`, `grey`).
- Every public item has a doc comment saying what it does; functions list their
  arguments as `/// * \`name\`: meaning.` and say what they return. Module docs (`//!`)
  say what the module is for and what it must not depend on.
- Tests live in each file's `#[cfg(test)] mod tests`, named as sentences
  (`set_block_in_unloaded_chunk_is_rejected`). New behaviour gets tests.
- Worldgen follows TFC exactly, bugs included, citing the TFC class or JSON it mirrors.
  Deliberate departures are documented where they're made (e.g. the `SCALE` table in
  `worldgen/gen/plants_gen.py`).
- Generated files (`worldgen/src/trees/table.rs`, `worldgen/src/plants/table.rs`,
  `engine/src/blocks/plants/table.rs`, `engine/assets/textures/water/water_flow.png`
  and its `.mcmeta` from `engine/gen/water_flow_gen.py`, `engine/assets/textures/tree_roots.png`
  from `engine/gen/tree_roots_gen.py`, `lava.png` and `obsidian.png` beside it from
  `engine/gen/lava_gen.py` and `obsidian_gen.py`, and `destroy.png` from `destroy_gen.py`, and `particle/bubble.png`, `drop.png`, `smoke_*.png` from
  `particle_gen.py`) are never edited by hand: change the generator
  in `worldgen/gen/` (or `engine/gen/`) and rerun it.
- Assets are embedded with paths from the crate root:
  `include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/..."))`.
- Run `cargo test` and `cargo clippy --all-targets` in both crates before calling
  something done.

## Layout

```
voxel/
├── fetch_tfc_textures.sh   sparse-checks out TFC into ~/projects/rust/refs/tfc and
│                           copies textures/colour maps/structures into the crates
├── engine/src/
│   ├── lib.rs              `time_if_slow!` macro (must stay ABOVE the mod lines:
│   │                       macro_rules! is only visible below its definition), then
│   │                       private `mod` declarations and `run()`
│   ├── platform/           winit app/event loop, input, timing, frame stats
│   ├── render/             wgpu renderer, sky/outline/precipitation/particle/ui/text renderers, vertex format,
│   │                       textures + mipmaps, frustum, depth, shaders/*.wgsl
│   ├── meshing/            mesh scheduler (worker threads), mesher, mesh, mesh_input, AO
│   ├── blocks/             BlockId (mod.rs), liquid.rs (water and lava as what flows), box
│   │                       models (models.rs), hardness.rs (break times and tools), appearance
│   │                       (textures/tints per face), plants/ (generated models)
│   ├── world/              World (the game-facing interface, mod.rs), ChunkStore
│   │                       (store.rs), chunk.rs, generation scheduler, light + light
│   │                       scheduler, raycast, calendar, daylight, climate (the weather now), snapshot,
│   │                       save.rs (changed cells on disk), cache.rs (generated
│   │                       chunks on disk), terrain.rs, flow.rs (how
│   │                       water and lava flow)
│   ├── game/               Game: camera, hotbar, break/place (breaking.rs: hold to break), time, frame snapshot,
│   │                       F3 debug text (debug.rs: pure formatting, tested), particles/, weather.rs (rain round
│   │                       the camera), save.rs (`world.json`)
│   └── ui/                 the HUD's layout, the outline's and cracks' geometry
└── worldgen/
    ├── build.rs            fingerprints the source and assets (`worldgen::FINGERPRINT`)
    ├── gen/                Python generators (stdlib only): trees_gen.py, plants_gen.py
    ├── assets/structure/   TFC tree NBT structures
    └── src/                regions, biomes, heights, rivers, shores, surfaces, rock
                            layers, volcanic surfaces, caves, carvers, veins, decoration, features,
                            trees/, plants (+ plants/table.rs), litter, coast
                            (kelp, shells, shore litter), coral reefs, loose rocks,
                            volcano/ (centred features: cells.rs, samplers),
                            volcanic_surface, ice_surface, dry_surface, karst_surface,
                            cenotes, hollow, frost_surface, sea_ice, erosion, tidal_flats,
                            volcanic_features, geode, aquifer, underground_lakes, springs,
                            hot_springs, ridge_features, cave_vegetation, bamboo
```

## Key design points

- **Game code only uses `world::World`**: `block`, `set_block` (returns
  `Result<(), EditError>`; does relighting and remeshing itself; `Busy` means a relight
  is in flight nearby, retry next frame; it replaces the whole cell, water included),
  `remove_block` (breaking: leaves the cell's water), `fluid`, `set_fluid`
  (waterlogs a cutout block; `CantHoldFluid` for solid ones), `is_loaded`,
  `climate_at`, `top_block_y`, `blocks_in_radius`, `raycast` (looks through water and lava,
  as Minecraft's does), `tick_fluids` (20 times a second), `drawn_sections`, `rain_lands_at`,
  `block_light`, `save`, and `update(focus)` once a frame
  (streaming, lighting, cave culling, meshing; returns per-section `Vec<MeshUpdate>`). Chunks never appear in game
  code. `ChunkStore` is the engine-side storage behind it.
- **Coordinates:** engine y 0..384 is TFC y -64..319 (`engine_y = tfc_y + 64`). Sea
  level is TFC 63 = engine 127. The world is one chunk tall (chunks 16x384x16; only
  chunk y = 0 exists).
- **Worldgen pipeline:** `ChunkGenerator::generate_proto` (terrain + caves + ores +
  cave decoration) → `features(proto) -> Placements` (per chunk, from its own proto
  only; may reach into neighbours) → `finish` applies the 3x3 neighbourhood's
  placements in canonical order (by `Step`, then origin chunk, then list order). The
  engine's `GenScheduler` caches feature lists and only finishes a chunk once its 9 are
  in. Features so far: clay discs and their indicator plants, peat discs, powder snow, mollisol, ore indicators, boulders,
  forests (TFC forest types, NBT trees with root systems, krummholz, forest soils, floor
  litter, dead forests, mangroves), sticks and pinecones, short
  grasses, 53 single-block flowers/ferns/shrubs, 18 two-block tall plants, 29 water
  plants (salt and fresh: on the bed, tall, floating), kelp, giant kelp, anemones,
  barnacles, mussels, starfish, shells, driftwood, seaweed, shore sticks and guano,
  coral reefs, loose rocks, wild crops, berry bushes, fruit trees and bananas, hanging
  vines, spanish moss, lianas, flame vines, tree ferns, cycads, arundo, moss/lichen/ivy/
  morning glory/philodendron covers, jungle vines, saguaros and salt licks.
  Placements apply by `Step`:
  `SoilDiscs`, `UndergroundOres`, `LargeFeatures`, `SurfaceDecoration`, `TopLayer`.
  Features that read the ground past their chunk use the `features::Ground` trait
  (`fluid` gives the water's kind too: neighbours come from
  `ChunkGenerator::surface_columns`, height and water per column from the noise).
- **BlockId** is a 3-byte enum (a test pins this): adding a dataful variant can break
  the niche optimisation.
- **Rendering:** packed 28-byte vertices (see `render/vertex.rs`), meshes per 16-cubed
  section (only those the camera might see: see **Cave culling**), one shared quad index
  buffer, a texture array of 16x16 layers (1338 layers, so the device asks for the
  adapter's `max_texture_array_layers`), TFC colour maps sampled in the shader by
  per-vertex climate. The time of year comes from the game's `Calendar` (see
  **Calendar**): the shader colours leaves by it (`FrameSnapshot::time_of_year`), and
  the mesher picks plant lifecycle stages from `MeshInput::time_of_year`.
- **Face shading** in `render/shaders/block.wgsl` matches Minecraft's (its sRGB shades
  raised to the power 2.2, because the shader works in linear light).

## Status

Done recently:
- Engine reorganised into the folders above; old flat module names are gone.
- `chunk.rs` split into `blocks/mod.rs`, `blocks/models.rs`, `world/chunk.rs`. The
  temporary re-exports are gone: block types are imported from `crate::blocks` /
  `crate::blocks::models` only.
- `World` interface added; `ChunkStore` is the old storage.
- Warnings and clippy lints all cleared: `cargo check`, `cargo test` and
  `cargo clippy --all-targets` are clean in both crates. Keep them clean. Test-only
  helpers are `#[cfg(test)]`; the `cargo d` alias lives in `.cargo/config.toml`.
- **F3 debug screen** done: `game/debug.rs` builds the lines (position, chunk, facing,
  fps from `platform/frame_stats`, chunk/job counts from `World::stats`, climate,
  forest type via `World::forest_type_at`, time and month, targeted block);
  `render/text.rs` draws them with glyphon 0.12 (matches wgpu 30) and the embedded
  JetBrains Mono (OFL, `engine/assets/fonts/`). Text only, with a drop shadow; no
  background panel yet.
- **Surface ore indicators** (TFC's vein `Indicator`) done: veins roll them column by
  column with their ore (same rng, TFC's order) and keep them on the proto
  (`TerrainChunk::indicators`); `features()` hands them on as `Step::UndergroundOres`
  placements with `Condition::OnSurfaceNear { depth }` (ground within 35 of the vein
  top) or `Condition::CaveFloor` (5+ below the surface). Engine block
  `BlockId::SmallOre(Metal)`: per-metal box models converted from TFC's
  `groundcover/<metal>` JSON (`blocks/models.rs`), textures `ore/small/<metal>.png`.
  They're sparse by design: a few per 16 land chunks, none at sea.
- `fetch_tfc_textures.sh` also checks out all of TFC's feature Java, configured/placed
  feature JSON and per-biome feature lists (`TFC_FEATURE_SOURCES`, reference for
  porting features), and copies the small ore and cobble textures. It isn't
  executable: run it with `bash fetch_tfc_textures.sh`.
- **Snow and ice**: nothing to port. TFC 1.21's `IceAndSnowFeature` is an empty stub
  (snow comes from weather at runtime); ice sheets and snow caps come from surfaces.
- **Boulders** done (`worldgen/src/boulders.rs`, TFC's `BouldersFeature` and
  `BabyBoulderFeature`): big raw/cobble/mossy blobs (`Metaballs3D::with`, which now
  supports negative balls) and patches of small ones, in TFC's boulder biomes
  (`ChunkGenerator::biome_nearby(.., has_boulders)` checks the 3x3 chunks' quart biomes), as
  `Step::LargeFeatures` placements with `Condition::Always`, before the trees. They
  read the ground past the chunk edge through a `Ground` trait: `fill.rs`'s
  `NearbyGround` uses the proto for its own chunk and
  `ChunkGenerator::surface_heights` (exact, noise only) for neighbours. New rock forms
  `RockForm::Cobble`/`MossyCobble` (engine textures `rock/cobble/`). Departure: chunk
  heights aren't raised by boulders, so nothing lands on top of them.

- **Soil types** done: TFC's 8 soils (`worldgen/src/soil.rs`: `Soil`, and `SoilBlock`
  dirt/grass/coarse dirt/clay/clay grass); `TerrainBlock::Soil(SoilBlock, Soil)` and
  `BlockId::Soil(..)`, with `GRASS`/`DIRT` constants (entisol). Associated constants
  aren't brought in by glob imports: write `TerrainBlock::GRASS`. Textures per soil
  (`TextureId::Dirt/CoarseDirt/Clay(Soil)`); `engine/assets/textures/dirt.png` is now
  unused. Mud is per soil too (see **Per-soil mud**).
- **Climate soil** done (`worldgen/src/soil_surface.rs`, TFC's `SoilSurfaceState`):
  surfaces marked `with_soil()` pick snow/ice/gravel/coarse dirt/aridisol/entisol/oxisol
  by temperature and groundwater (fluvisol by flooding rivers: see **Base
  groundwater**). Packed ice is plain ice.
- **Clay discs** done (`worldgen/src/soil_discs.rs`, TFC's `clay_disc` and
  `water_clay_disc` with their indicators): `Step::SoilDiscs` placements with
  `Condition::Clay { mud }`, which turn dirt/grass (and mud) to clay of the same soil at
  apply time. Then the clay indicator plants (athyrium fern, canna, goldenrod,
  perovskia: `Plant::CLAY_INDICATORS`, generated by `plants_gen.py` after
  `Plant::LAND`); pampas grass and water canna wait for tall and floating plants. Seed 42
  chunk (12, 2), around (200, 65, 33), has one. The other soil discs: see **Soil discs**.

- **Block states** (in progress). Design: state never goes to the GPU (only meshes
  do), so the budget is CPU memory (~480 KiB per chunk now). Per-block-kind state
  (half, facing, age) goes in `BlockId`/`TerrainBlock` payloads: free as long as each
  variant's payload is at most 2 bytes (the niche keeps `BlockId` at 3 bytes).
  Waterlogging goes in a sparse per-chunk overlay (sorted `(cell index, Fluid)` list),
  not a dense per-cell byte (that would be +115 MB at full load). Steps: (1) done:
  `worldgen::fluid::Fluid` (TFC's `fluid` property: fresh, salt, spring) and
  `Water(Fluid)` in both crates, with `is_water()`. (2) done: `Chunk::waterlogged` overlay with `fluid`/`set_fluid`/`dims_sky`
  per cell (`set` clears the cell's water); `BlockId::can_hold_fluid` (cutout blocks);
  `ChunkStore`/`World` `fluid` and `set_fluid` (relight + remesh via
  `ChunkStore::after_edit`), `World::remove_block` (the game's break); light jobs and
  the store's `LightGrid` read `Chunk::dims_sky`, so held water dims sky light. Placing
  into water isn't allowed yet. (3) done: `Chunk::waterlogged()` lists held cells;
  `MeshInput::held_fluid`/`fluid` (held array allocated only if a cell in or around the
  chunk holds water); the mesher's cube code is `push_cube`, a waterlogged cell gets a
  translucent water cube, water faces are hidden by the same water held or plain, and
  `is_water_surface` goes by `fluid()`. (4) done: `TerrainBlock::can_hold(fluid)` (only
  small ore: TFC's groundcover `WATER` property, fresh or salt, not spring);
  `TerrainChunk` has the same sparse held-water list (`set_waterlogged`, `fluid`,
  `waterlogged()`; `set` clears); `features::fill_with_fluid` ports TFC's
  `FluidHelpers.fillWithFluid`, and the indicator conditions (`OnSurfaceNear`,
  `CaveFloor`) go into air or water they can hold, keeping the water;
  `chunk_from_terrain` copies held water to the engine. Seed 42 chunk (-6, -5), e.g.
  (-88, 62, -74), has waterlogged ore in shallow sea. (5) done: double-tall
  plants. `worldgen::plants::{TallPlant, Half}` (TFC's TALL_GRASS and TALL_SHRUB plants,
  18 with pampas grass), `TerrainBlock::TallPlant`/`BlockId::TallPlant(plant, half)`.
  `plants_gen.py` emits both enums, `LAND_PATCHES`/`CLAY_INDICATOR_PATCHES` (every
  ported patch in TFC's order: they share one rng) and `TALL_PLANT_LOOKS` (a look per
  half); it reads TFC's generated block tags (fetch script now checks them out) for
  `non_solid`. Placement: `PatchPlant`, `Condition::PlantOnSoil { tall,
  no_solid_neighbours }` (apply puts the upper half in too; needs air above). TFC's
  `intertidal` and the terrain part of `no_solid_neighbors` are checked when features
  are worked out (`PlantPatch::spot_fits`, `Ground::tide`); in-chunk neighbours at
  apply. This also fixed single plants that skipped those filters (heather, sword fern,
  dead bush, sagebrush...). Dynamic-density patches thin tries (`grass_tries`).
  `World::set_block` takes a tall plant's partner half with it. Engine `Model::Plant`
  now holds a `&PlantLook`. (6) done: directional states (see **Clinging ocean plants
  and giant kelp**). (7) done: shore items.
- **Salt water** done: `fill::water_at` (TFC's `ChunkBaseBlockSource.useAccurateBiome`)
  picks each column's water from its biome blend (`Biome::is_salty`, `has_rivers`):
  the sea, shores and coastal pools are salt, rivers and inland lakes fresh;
  `block_at` takes it. The engine already draws a face where salt meets fresh, as TFC
  does.
- **River water** done: `worldgen::flow::Flow` (TFC's 16 compass directions plus none,
  `lerp4`), `Fluid::River(Flow)` (TFC's `river_water`: nothing can hold it, so water
  plants only grow at a river's still sides). `MidpointFractal::flow_at` (TFC's
  `calculateFlow`), `RiverInfo::flow`, `ChunkRivers::flow_at` (samples every 4 blocks
  where `norm_dist_sq < 0.28`, blended); `fill::ColumnWater { fluid, flow }` per column
  (`SurfaceColumn.water` too), `.at(y, height)` per cell. `Fluid::joins` is TFC's
  one-way `isSame` (river joins fresh and salt, not back); the mesher hides water faces
  by it. Engine: `FLAG_FLOW_SHIFT` (bits 10-14) carries the flow; the camera uniform's
  `eye.w` is a clock (`CLOCK_WRAP` 1024 s); `block.wgsl` gives flowing water's top faces
  world-space texture coordinates turned along the flow (v downstream). **Water
  textures**: TFC draws water with Minecraft's `water_still`/`water_flow` (not open
  source), so still water is from barce / vexio's "Makes water a solid color!" pack
  (one flat grey-blue, tinted; **MIT**) and flowing water is ours
  (`engine/gen/water_flow_gen.py`: faint pixel dashes along the flow over the same
  colour, in Minecraft's strip layout, each frame a pixel further down), both in
  `engine/assets/textures/water/` with `CREDITS.md`. (Tried and dropped: Pixel
  Perfection's, too rough; a flat flow texture, rivers looked still; shader-drawn lines
  and soft noise dashes, out of place in a pixel game.) Any Minecraft-format water pack
  drops in: replace the files and set `WATER_FRAMES` and the shader's
  `WATER_FRAMES`/`STILL_FRAME_SECONDS`/`STILL_BLEND` from its strips and `.mcmeta`
  (tests check they agree). `TextureId::WaterStill(frame)` / `WaterFlow(frame)`, 32
  frames each, cut from the strips at load (`tile_of`; flowing frames are 32x32, the
  top-left 16x16 used). Minecraft's choice of face: still on top and underneath,
  flowing on the sides and on a river's top. `FLAG_WATER_SHIFT` (bits 24-25: none,
  still, flowing); the vertex shader adds the frame to the layer from the clock (still
  0.1 s a frame, optionally blended into the next through the overlay slot; flowing
  0.05 s, each frame moving the dashes a texel downstream, 1.25 blocks/s), and water
  is tinted from TFC's `colormap/water.png` (`MAP_WATER`, `TFCColors.getWaterColor`).
  Tests tie the frame times to the `.mcmeta` files and the shader. Departures:
  no `WATER_FLOW` particles, no push on the player; the mesher draws no face between
  river and still water either way round (TFC's one-way `isSame` draws the river's
  side, a pale wall along its edges); salt against fresh still draws one. Seed 42: a
  river along z = -190, chunk (11, -12) all flowing south-west.
- **Water plants** done (generated by `plants_gen.py` like the land plants, in the same
  `Plant`/`TallPlant` enums): fresh ones from `land_plants` and salt ones from
  `ocean_plants` (`Plant::OCEAN`, `OCEAN_PATCHES`, `place_ocean_plants`), and water
  canna among the clay indicators. `Footing::Underwater` (on the bed, waterlogged),
  `Emergent` (tall, top out of water one deep; halophytes on dirt only),
  `SubmergedTall` (badderlocks) and `Floating` (lilies, algae; `shallow_water` depth
  filter at features time), each a `Condition` of the same name. `Plant::holds()`
  gives the water a plant can hold; `TerrainBlock::can_hold` uses it. A chunk runs
  ocean plants, then land plants (with grasses and litter), only if a biome nearby
  lists them (`has_ocean_plants`, `has_land_plants`). Departures: milfoil shows its
  animation's first frame; Minecraft's `template_seagrass` geometry is written into
  the generator. The clinging ones are below. Seed 42:
  fresh water plants around (91, 62, -192), gutweed in chunk (-12, -12).
- **Shore items** done (`worldgen/src/coast.rs`, TFC's `ocean_decorations` and
  `shore_decorations`, run after the ocean plants if a biome nearby lists them:
  `has_ocean_decorations`, `has_shore_decorations`; shells are in both). Winged and
  leafy kelp (`TFCKelpFeature`: columns 7 to 14 tall, bodies under a head,
  `TerrainBlock::Kelp(Kelp, KelpPart)`, `Condition::Kelp` per block, bottom up, salt
  water only, fuzzy climate via `coast::Climate`), and groundcover patches
  (`TerrainBlock::Groundcover`: clam, mollusk, mussel in salt water; driftwood at the
  tide line; seaweed; shore sticks; guano on stone, `Condition::OnStone`), with
  `Condition::Groundcover { salt_water_only }` (air or water it can hold, on a
  `features::sturdy` block). Sticks and groundcover hold fresh or salt water. The
  `Kelp`/`Groundcover` enums and looks are generated by `plants_gen.py` (engine
  `BlockId::Kelp`/`Groundcover`, `plants::kelp_look`/`groundcover_look`). Departures:
  leafy kelp borrows winged kelp's look (TFC uses Minecraft's kelp model and textures,
  which aren't open source); kelp textures show their first animation frame; driftwood
  models' Blockbench `#missing` faces are left out; shore sticks pick their shape from
  the column. Seed 42: giant kelp in chunk (-16, -12), and with clams in chunk (-16, -14),
  winged kelp in chunk (0, 2), leafy kelp in chunk (-16, -10), driftwood in chunk (0, -14).
- **Clinging ocean plants and giant kelp** done. `worldgen::direction::{Direction,
  Directions}` (Minecraft's order; `Directions` is a 6-bit set in one byte).
  `worldgen/src/clinging.rs`: TFC's creeping ocean plants (`CreepingOceanPlantFeature`:
  purple/green anemones, barnacles, mussels; `TerrainBlock::Creeping(plant, faces)`)
  and rotatable ones (`RotatableWaterPlantFeature`: starfish, large anemones;
  `Rotatable(plant, facing)`), last in `ocean_plants`. Creeping faces are worked out at
  apply time (`Condition::Creeping { outside }`: faces past the chunk edge come from
  the feature, against the ground). Rotatables only try the chunk's corner column, so
  they land on beaches at the tide line. `worldgen/src/giant_kelp.rs`
  (`KelpTreeFlowerBlock.generatePlant`, first in `ocean_decorations`): a `Grower` grows
  the branching plant against the ground and its own blocks, putting blocks in again
  as neighbours grow, as TFC does (TFC's bugs kept: a plant that reaches the surface
  loses its root); `GiantKelp(joins)`, `GiantKelpFlower(facing, age)`,
  `Condition::GiantKelp`. All hold salt water only; creeping and rotatable plants also
  go in air (above the water at the tide line), dry. Engine: the same four `BlockId`s
  (still 3 bytes), drawn by `Model::Parts(PlantParts)`: per-direction looks from the
  generator's multipart blockstates (`CREEPING_LOOKS`, `ROTATABLE_LOOKS`,
  `GIANT_KELP_LOOKS`, `GIANT_KELP_FLOWER_LOOKS`), a part per direction set, open (TFC's
  `open`) when the cell holds salt water, every part picking its variant with one hash
  of the cell (as `MultiPartBakedModel` does). `appearance::Part` now carries the
  `PlantLook` its face came from. Departure: past the chunk edge, the features see only
  the terrain's shape, so any solid block counts as one to cling to. Rotatables are rare (9 in seed 42's 80x80 chunks round the origin): a starfish at
  (64, 63, 32), a large purple anemone at (64, 63, 16).

- **Base groundwater** done (`worldgen/src/groundwater.rs`, TFC's
  `RegionChunkDataGenerator` river loop and `ChunkData.modifyBaseGroundwater`): rivers
  at least 12 wide add up to 300 mm at a chunk's four corners (by width and squared
  distance, within 40 blocks), faded by corner height (gone by sea level + 25);
  `BaseGroundwater` per chunk, blended per column like TFC's `LerpFloatLayer` (its
  quirks kept). `generate_proto` works out heights first, then the layer, then
  surfaces; `TerrainChunk::base_groundwater`; `ChunkClimate` holds the 3x3 chunks'
  layers (`feature_climate` works out the neighbours' from their rivers and noise
  heights). `ColumnClimate::groundwater()` (rainfall + base, surfaces) and
  `average_groundwater()` (capped at 500: every climate placement, forests, litter,
  clay discs, coast, and the engine's colour maps); loose rocks still go by rainfall,
  as TFC's do. Fluvisol where base groundwater > 25 and |rain variance| > 0.5. F3 shows
  groundwater. Seed 42: chunk (5, -12) gets 150-290 mm from the river at z = -190;
  fluvisol round chunk (34, -40) and (13, -16).

- **Cave culling** done (Minecraft's `VisGraph` and `SectionOcclusionGraph`): meshes
  are built, uploaded and drawn per 16-cubed section (24 a chunk; `SectionPos` is
  `[chunk x, section, chunk z]`). `world/visibility.rs`: `SectionVisibility::of` (which
  faces a section's open cells join; worked out on the generation worker, kept per chunk
  in `ChunkStore` and redone for a section when an edit turns a cell opaque or open,
  bumping `visibility_epoch`) and `visible_sections` (breadth-first from the camera's
  section, never turning back, only through faces a section joins; no frustum test, so
  turning doesn't change it; ~0.9 ms at radius 16). `world/residency.rs`: which sections
  are wanted (reached lately: kept for `KEEP_MOVES` = 8 camera section changes after the
  search last reached them), meshed and drawn. `World::update` reruns the search when
  the camera changes section or the epoch changes, meshes only wanted sections
  (`MeshJob::sections` mask) and sends
  removals for the rest. Culling is off (every loaded section in reach wanted) while
  the camera is below the world or inside an opaque block, like Minecraft's spectator
  in rock (`smartCull` false; below the world Minecraft searches up from the bottom
  layer instead: a departure the user asked for). Renderer: `GpuChunk` (one origin bind group) holding
  `[Option<GpuSection>; 24]`; frustum culling per section (`section_bounds`, a block of
  slack); F3 shows sections drawn/visible and mesh MiB (`GpuStats`, the renderer's one
  report back to the game). Lighting is still worked out for whole chunks on the CPU
  (it must be, for light to spread correctly); only meshing and VRAM are saved.
  Measured on seed 42 before wiring in: from the surface the search reaches 40%, 72%
  and 39% of quads at chunks (20, 20), (40, -7) and (11, -12) (TFC's caves are big and
  often open to the surface); in a sealed cave, almost nothing else.

- **Coral reefs** done (`worldgen/src/coral.rs`, TFC's `coral_mushroom`, `coral_tree`
  and `coral_claw`, Minecraft's coral features with TFC's `CoralHelpers.placeCoralBlock`):
  in the `large_features` of reef biomes (`has_reefs`), after the boulders, 12 to 50 °C
  at the chunk corner, `reef_count` 0 to 14 a chunk from a noise every 160 blocks
  (`ceil((noise + 1) * 7)`). A `Reef` grows each shape against the ground and its own
  blocks (like the giant kelp's `Grower`); a coral block goes only into salt water with
  salt water above, and may be topped with a plant or fan and hung with wall fans.
  `TerrainBlock::CoralBlock(Coral)` (replaces the water) and `Coral(Coral, CoralForm)`
  (plant, fan, `WallFan(Direction)`; holds salt water), `Condition::Coral` (salt water,
  or a coral block over a standing plant or fan, as Minecraft's `corals` tag allows).
  Engine `BlockId::CoralBlock`/`Coral`: looks from `plants_gen.py` (`CORAL_LOOKS`,
  `CORAL_BLOCK_TEXTURES`, `plants::coral_look`/`coral_block_texture`), textures TFC's own
  under Minecraft's names (`engine/assets/textures/coral/`, with `CREDITS.md`).
  `Direction::clockwise`/`counter_clockwise` added for the claw. Departures: the three
  shapes and the fan/wall-fan models are written from how Minecraft's work (not open
  source); the count's noise is our `OpenSimplex2D` with Minecraft's seed; no sea
  pickles (Minecraft texture; their random numbers are still drawn); reefs don't see
  the boulders. Atolls' corals: see **Tidal flats**. Seed 42: warm reefs
  from chunk (-18, 192) south; chunk (44, 179), around (704, 55, 2866), has ~385 coral
  blocks.

- **Per-soil mud** done: `SoilBlock::Mud` (TFC's `SoilBlockType.MUD`); `TerrainBlock::Mud`
  and `BlockId::Mud` are gone. `TerrainBlock::MUD` (entisol mud) is the stand-in for
  TFC's climate-sensitive `MUD` state (`buildSurfaceType(MUD, GRAVEL)`):
  `SoilState::Mud` in `soil_surface.rs`, the top state's regions with mud for grass
  (snow, gravel, coarse dirt, aridisol mud, then entisol/oxisol/fluvisol), at every
  depth it's used. Lowlands, salt marshes and wet flats use it; the sea floor is
  `TerrainBlock::OCEAN_MUD` (fluvisol, TFC's `OCEAN_MUD`, not swapped). Water clay discs
  turn mud to clay of the same soil. Engine: `TextureId::Mud(Soil)` (a fourth soil
  group) and `FluvisolMudTop`/`PodzolMudTop` (simple layers 22 and 30) for those two
  soils' column ends. `engine/assets/textures/mud.png` is now unused. Seed 42: entisol
  mud by the river at chunk (8, -15), around (136, 61, -232).

- **Soil discs** done (`worldgen/src/soil_discs.rs`, TFC's
  `soil_discs` list in its order, each feature its own `disc_rng` number: clay 0, water
  clay 1, peat 2, powder snow 3, rooted dirt 4, mollisol 5). `Condition::Clay` became
  `Condition::Soil(SoilChange)` (`SoilChange::{Clay { mud }, Peat, Mollisol}`, `turn`
  gives what a block becomes). **Peat** (`PEAT_DISC`, `place_soil_disc`: 1 in 40, 12 °C
  and 350 mm and up, radius 5-8, 7 up and down): dirt and mud to `TerrainBlock::Peat`,
  grass to `PeatGrass` (engine `BlockId::Peat`/`PeatGrass`, `TextureId::Peat`, layer 31;
  peat grass is drawn like grass over peat, `appearance::grass_look`). Peat isn't in
  `soil`/`dirt`/`grows_on`: only TFC's `grass_plantable_on` takes it (`grass_soil`), so
  short grasses (`Condition::OnSurfaceGrassSoil`) and tall plants (`PlantOnSoil { tall:
  true }`) grow on it, single flowers don't. **Mollisol** (TFC's `SoilForestAreaFeature`,
  `place_soil_area` with `MOLLISOL_AREA`, ready for duff/podzol/alfisol): forest density
  of the 3x3 chunks (`ChunkGenerator::forest_densities`) averaged at the corners,
  smoothstepped across, plus noise (`simplex(913703, 0)`, coordinates times `spread` in
  f32 as TFC), inverted, fading over 3 blocks past the chunk; one
  `Condition::SoilColumn { change, depth }` placement per column (surface down 7), not
  one per block. Climate: -9 to 3 °C, rainfall (not groundwater, `ignore_rivers`) 250+,
  the chunk's forest density 3 or less. **Rooted dirt** is left out on purpose: TFC's
  fuzzy climate check with no temperature bounds compares against NaN and always fails,
  so TFC never places it (a test shows it); `coast::Climate::fits` now keeps NaN as
  Java's `Math.max` does. **Powder snow** (`place_powder_snow`, TFC's
  `PowderSnowFeature`: 1 in 2, -15 °C or colder, a `Metaballs3D` drift around the first
  air above the ground, only above sea level): `SoilChange::PowderSnow` turns `Snow` and
  `Ice` (TFC's `powder_snow_replaceable`: snow, packed and blue ice) to
  `TerrainBlock::PowderSnow`. Engine `BlockId::PowderSnow` is a solid block drawn with
  `snow.png` (the user's choice: Minecraft's texture isn't open source, and nobody goes
  that far north); you don't sink into it. Seed 42: powder snow at chunk (-508, -536),
  around (-8122, 84, -8565), in an ice sheet; peat at chunk
  (318, 213), around (5095, 68, 3411) (the nearest hot, soaked land); mollisol at
  chunk (40, -240), around (649, 69, -3828).

- **Tree table generator** rebuilt: `worldgen/gen/trees_gen.py` (the original was lost)
  writes `trees/table.rs` from TFC's tree entries in the order of the `forest_trees` tag
  (`tags/worldgen/configured_feature`, now in the fetch script's sparse checkout), with
  the defaults of TFC's codecs for what entries leave out, then runs `rustfmt`. Rebuilt
  to reproduce the old table byte for byte before anything changed.
- **Forest soils** done (TFC's `ForestFeature.placeSoilDisc`): each entry's
  `soil_disc` is `ForestEntry::soil` (`DUFF_AREA`, `PODZOL_AREA`, `ALFISOL_AREA` in
  `soil_discs.rs`, via `place_soil_area`, now taking a `Step`). `place_forest` places
  them first, before the per-chunk chance, for the candidates at the chunk's corner, in
  order (later ones win), as `Step::LargeFeatures` `SoilColumn` placements; it now takes
  the `Ground` and the 3x3 forest densities. TFC calls the configured features
  directly, so their placed features' `max_temperature: 20` never applies (kept).
  `SoilChange::{Duff, Podzol, Alfisol}` follow the JSON maps (duff: grass and clay grass
  of entisol, aridisol, oxisol, alfisol; podzol and alfisol take every soil block, grass
  becoming duff). New `SoilBlock::Duff`/`ClayDuff` (`SoilBlock::bare`); duff is in
  `dirt` and `grows_on`, clay duff only in `soil`. Engine: `TextureId::DuffTop`/
  `DuffSide` (simple layers 32, 33; `engine/assets/textures/duff_top.png`,
  `duff_side.png`), `appearance::duff_look` (litter top, soil underneath, the side's
  edge as a decal). Seed 42: podzol duff over most wooded chunks near the origin
  (chunk (12, 2) is nearly all `Duff/Podzol`).
- **Krummholz** done (TFC's `KrummholzFeature`): where `place_tree` rolls krummholz
  (within 5 °C of a species' cold limit), `place_krummholz` puts a column of
  `TerrainBlock::Krummholz(wood, tip)` on dirt, 1 to 4 tall (height drawn first), up to
  the first thing in the way, the top one a tip; `trees_gen.py` asserts each krummholz
  config is what that code assumes. Engine `BlockId::Krummholz`, `Model::Plant` from
  `plants::krummholz_look` (`plants_gen.py`: `KRUMMHOLZ_WOODS`, `KRUMMHOLZ_LOOKS` from
  the multipart blockstates with `snowy` false; textures the wood's log and dense
  leaves, which are the engine's `wood/leaves`). Tinted with TFC's seasonal foliage
  colours in the wood's autumn row, conifers included (TFC's `ClientEventHandler`; so
  pine krummholz goes maple-red in autumn, as in TFC). `plants_gen.py`'s `matches` now
  reads JSON booleans in multipart `when`s. Rare: the cold band (around chunk
  z -450 to -550 in seed 42) is nearly treeless. Seed 42: Douglas fir krummholz in
  chunk (95, -452), around (1523, 74, -7232).

- **Lakes** done (`worldgen/src/lakes.rs`, TFC's `flood_fill_lake`, `FloodFillLakeFeature`,
  last in `large_features` of every biome but the burren and shilin karst: `has_lakes`):
  1 chunk in 5, a random column at -17 °C and up with 125 mm average groundwater; from
  the surface + 1 a flood fill (sideways and down) through open dry blocks
  (`lakes::fillable`: not solid, not leaves, no water) within the chunk and 14 round
  it; at least 20 blocks, no leak, and they become fresh water (`Condition::Lake`) and
  the grass under them bare (`SoilChange::Bare`: grass, clay grass, peat grass). Own rng
  (`lake_rng`). A lake that holds by the neighbours' shape and reaches its chunk's edge is filled again
  against their real terrain (`Ground::real_block`, which generates their protos): carvers
  don't lower the height, and lakes used to stand on open water with sheer sides along chunk
  borders. Departures: no neighbouring trees are seen; lakes get no water plants (decoration is worked out from the
  terrain before any feature). TFC's `underground_flood_fill_lake` is in no biome's
  list, so it's left out. Rare: 3 in seed 42's 40x40 chunks round the origin, ~200
  blocks each; one at chunk (10, 6), around (160, 55, 101).
- **Tree roots and mangroves** done. Roots (TFC's `TreeHelpers.placeRoots`): the trees'
  `roots: Option<RootSystem>` (from `trees_gen.py`, which asserts every root system has
  the one block map), grown after the trunk checks (`grow_roots`). Plain systems (kapok,
  sequoias, willows, dead mangrove) scatter `Condition::Soil(SoilChange::Roots)`
  placements (grass and dirt to `SoilBlock::RootedDirt`, mud to `SoilBlock::MuddyRoots`);
  the mangrove's (`SpecialRootPlacer`) lifts the tree 0-3 and arches roots out and down,
  as `Condition::Root` (soil turned, air/water/short grass/fallen leaves to
  `TerrainBlock::TreeRoots`, holding fresh or salt water). Roots past the chunk edge
  see only `Ground::solid` (solid counts as soil): `Site` now has a `ground`. Rooted dirt
  is in `dirt`/`soil` (trees and plants grow on it), muddy roots in nothing; the
  podzol/alfisol/mollisol areas take rooted dirt, not muddy roots. All seven of TFC's
  tree ground types are ported (`Ground::ShallowWater`/`Submerged` used to be dry land
  only: 24 trees, mostly dead ones, now also stand in fresh water;
  `SubmergedAllowSaltwater`, `Floating`, and `ShallowAllowSaltwater`, which is TFC's
  normal by a bug). `Wood::Mangrove` (TFC order, between kapok and maple; autumn row
  100), `MANGROVE_FOREST_ENTRIES`, `Forest::mangrove` near salt marshes
  (`has_mangrove_forest`, `MANGROVE_FOREST_FEATURE`); floating entries put the tree at
  the world surface + 0 or 1 (`Ground::world_surface`), if the bed is no deeper than sea
  level - 4. Engine: `BlockId::TreeRoots` (cutout cube; hides the up and down faces of
  tree roots next to it, as TFC's `skipRendering`), `TextureId::RootedDirt`/
  `MuddyRootsSide`/`MuddyRootsTop` (soil groups 5-7), `RootedFluvisolTop`/
  `RootedPodzolTop`/`TreeRoots` (simple layers 34-36). The tree roots texture is ours
  (`engine/gen/tree_roots_gen.py`: tangled strands in the mangrove bark's five shades;
  TFC uses Minecraft's). Seed 42: rooted dirt around kapoks or willows at chunk
  (27, -6), around (446, 61, -82); mangroves only in hot marshes far out, chunk
  (320, 312), around (5120, 67, 5006).
- **Dead forests** done, and the forest now only grows where TFC's biomes list it
  (`has_forest`: not the sea, shores, flats, dunes, ice sheets or salt marshes, checked
  over the 3x3 chunks' biomes). `trees_gen.py` also writes `DEAD_FOREST_ENTRIES` (TFC's
  `#tfc:dead_forest_trees`: the same species and trees, `dead_chance` 1, fallen tree 1
  in 8; an entry's wood comes from its `normal_tree`). `Forest { forest_type, species }`
  (`Forest::normal`/`dead`) is what `place_forest` and its helpers take. The dead forest
  runs after the forest near lowlands (`has_dead_forest`), with its own rng
  (`forest_rng(seed, DEAD_FOREST_FEATURE, ..)`). Seed 42: lowlands by the river at
  chunk (3, -14), around (56, 63, -216).

- **Calendar** done (`engine/src/world/calendar.rs`, TFC's `Calendar`/`ICalendar`,
  `Month`, `Season`): calendar ticks (1000 an hour, 24 000 a day, 0 = midnight on
  January 1, 1000), 8-day months, 96-day years; a new game starts at 06:00 on June 1,
  1000 and a day lasts 24 real minutes, as TFC's defaults. The game owns it
  (`Game::calendar`, built from `platform::app::STEPS_PER_SECOND`); TFC's float tick
  rate is kept as an exact fraction (`carried`), so it never drifts. `TimeOfDay` is
  read off it (`daylight::TICKS_PER_DAY` is now the calendar's 24 000). Plants change a
  day at a time: `Calendar::plant_season` (the start of today) goes to
  `World::set_plant_season`, which, when it changes, marks dirty every loaded chunk
  that may hold a seasonal plant (`Chunk::has_seasonal_plants`, set in `Chunk::set` by
  `BlockId::seasonal`, never cleared). T fast-forwards (an hour a real second), Y skips
  a month. F3 shows the date and season. It's saved with the game (see **Saving**).
  Plant stages and leaf colours go by northern months everywhere; temperature doesn't (see
  **Weather**).

- **Wild crops** done (`worldgen/src/crops.rs`, TFC's `crops` list: 29 `<crop>_patch`
  features, `WildCropBlock` and its kinds). `plants_gen.py` also writes the `Crop` enum
  (kind, patch) and the engine's `CROP_LOOKS` ([crop][half][unripe, ripe]: TFC's
  `dead_crop` and `wild_crop` models; Minecraft's `block/crop` geometry written into the
  generator, as the cross is). `CropKind`: single, tall (`placeTwoHalves`: the top goes
  in over anything), flooded (rice: dry or in fresh water one deep, nothing wet above,
  holds the water) and spreading (pumpkin, melon: **left out for good**, the user's
  choice: their fruit is Minecraft's model and texture; their random numbers are still
  drawn). `TerrainBlock::Crop(crop, Half)`
  (single crops are `Half::Lower`), `Condition::WildCrop` (worldgen-replaceable, dry,
  on dirt) and `Condition::FloodedCrop`. TFC's quirk kept: the patch's climate is read
  at y -64 (no heightmap step), so never cooled for height. Run first among the land
  plants, own rng (`crop_rng`). Engine `BlockId::Crop` (`Model::Crop`: unripe and ripe
  looks, the mesher picks by `plants::crop_ripe`, June to October as TFC's config
  defaults; seasonal, so remeshed when the day turns), grass-tinted, textures in
  `engine/assets/textures/crop/`. Rare: 55 of 1600 chunks round the origin try any.
  Seed 42: green beans at chunk (14, -10), around (226, 64, -146); radishes at chunk
  (10, -8), around (160, 64, -118).

- **Berry bushes** done (`worldgen/src/berries.rs`, TFC's `berry_bushes` list, after the
  flowers, own rng `berry_rng`). `plants_gen.py` writes the `BerryBush` enum (kind,
  patch), the engine's `BUSH_LIFECYCLES` (TFC's `FruitBlocks` month tables, read from the
  Java), `BUSH_LOOKS` ([bush][stage][lifecycle]) and `CANE_LOOKS`
  ([spreading bush][facing][lifecycle]), and `Plant::replaceable`/`TallPlant::replaceable`
  (TFC's `single_block_replaceable` tag), which `features::worldgen_replaceable` (moved
  there from `crops.rs`) now uses: small flowers give way to bushes, as in TFC.
  Spreading bushes (blackberry, raspberry, blueberry, elderberry: `SpreadingBushFeature`)
  are worked out against the `Ground` at features time, a stack of 1-3 with canes, as
  per-block `Condition::SpreadingBush`/`Condition::Cane` placements at absolute y, checked
  again at apply (canSurvive; a cane needs its bush if that's in the chunk). Stationary
  bushes are random patches (`Condition::StationaryBush`: replaceable, dry, on soil);
  the cranberry goes on the bed under fresh water at any depth, holding it
  (`Condition::WaterloggedBush`). Climate read at the chunk's corner and y -64 (TFC's
  `tfc:climate` comes before `in_square`). `TerrainBlock::BerryBush(bush, stage)`,
  `Cane(bush, facing)`; engine `BlockId` the same, `Model::Bush { looks, bush }`, drawn by
  `plants::bush_lifecycle` (the month's lifecycle: TFC places them healthy and moves
  them a step a tick; here they're just there), seasonal. Untinted, textures TFC's
  (`engine/assets/textures/berry_bush/`, 60, no dead ones). Departures: random numbers
  drawn as TFC does, but against the terrain only (no trees, plants or boulders); past the
  chunk edge a stack stands on any solid block. Spreading bushes want open wet land
  (forest density 0-2), so none within 20 chunks of seed 42's origin. A spreading bush
  starts at the height of the world surface at the chunk's corner column (`heightmap`
  comes before `in_square`, which keeps y: TFC's quirk, kept; the same for fruit trees): a blackberry
  stack with canes at (394, 69, 426), chunk (24, 26); elderberries at chunk (29, 25);
  patches near the origin, e.g. cloudberries at (217, 65, -41), cranberries under the
  river at chunk (5, -12).

- **Fruit trees and bananas** done (`worldgen/src/fruit_trees.rs`, TFC's `fruit_trees`
  list, after the berry bushes, own rng `fruit_rng`). `plants_gen.py` writes `FruitTree`
  (8, tag order) with `patch()`, `BANANA_PATCH`, and for the engine
  `FRUIT_TREE_LIFECYCLES`/`BANANA_LIFECYCLES` (from `FruitBlocks.java`),
  `FRUIT_BRANCH_LOOKS` ([tree][core + 6 directions]: the multipart blockstate with the
  core's quads taken out of each direction's part), `FRUIT_LEAVES_LOOKS` (Minecraft's
  `block/leaves` written into the generator) and `BANANA_LOOKS` ([stage][lifecycle]).
  `grow_fruit_tree` simulates `FruitTreeFeature` plus the growing branch's first tick
  (300 days = 60 cycles, so it grows until its shape stops it), `GrowingFruitTreeBranchBlock`
  rule for rule against the `Ground` and its own blocks, TFC's double-branch bug kept
  (`couldBranchInDirection` restarts from `pos`); joins worked out at the end, so they
  cross chunk edges. One `Condition::FruitTree` placement per block (replaceable, dry).
  Bananas (`banana_stages`: 1-2 of stage 0, 1-2 of stage 1, one top) go in with
  `Condition::Always`, as TFC sets them unchecked. Blocks `FruitBranch(tree, Directions)`,
  `FruitLeaves(tree)`, `Banana(stage)` in both crates. Engine: `Model::Bush` became
  `Model::Seasonal { looks, year }` (bushes, canes, bananas; `plants::lifecycle_at`),
  `BushLifecycle` became `FruitLifecycle`; new `Model::SeasonalCube` (fruit leaves:
  `push_cube` now takes a `Part`, whose look gives the month's texture; they're
  `is_leaves`, so they dim sky light and hide buried faces) and `Model::Branch` (core +
  joined parts via `push_looks`, shared with `push_parts`). Textures TFC's
  (`engine/assets/textures/fruit_tree/`, 45). Seed 42: cherries at (128, 65, -32), peach
  at (139, 65, -13), plum at (307, 63, -148), olive at (184, 66, 34); bananas are rare (hot, wet, thinly
  wooded): one at (3823, 69, 3112).

- **The rest of `land_plants`** done. `worldgen/src/placement.rs`: Minecraft's placement
  modifiers as data (`Modifier`: heightmap, in_square, rarity, count, height_range,
  `tfc:carving_mask`, `tfc:climate` as `FeatureClimate` with every field and Java's NaN
  `Math.max`, `tfc:near_fluid`, the air/replaceable filters, and `RandomPatch` for a
  `random_patch` taken as a modifier), walked depth first as Java's lazy streams run
  (`place`), so `heightmap` before `in_square` keeps the corner's height by itself;
  `feature_rng(seed, name, chunk)` gives each feature its own numbers (FNV of its
  name). The proto keeps its carving mask (`TerrainChunk::carved`). `plants_gen.py`
  writes the features' placements from TFC's JSON (`modifier_rust`) and
  `LAND_FEATURES`/`FOREST_FEATURES` in tag order; `land_plants.rs` runs them
  (`LandFeature`), the first list before the crops, the second after the litter.
  **Column plants** (`vines.rs`, `ColumnPlant` + `KelpPart`, `TerrainBlock::ColumnPlant`):
  weeping (hanging vines, also in caves, spanish moss, lianas, flame vines) hang from
  leaves, logs or stone (`hangs_from`), twisting (tree ferns, cycads, arundo, also
  `arundo_forest` in bamboo forests) grow up from grass soil; one `Condition::Column
  { grows, first }` placement a cell, checked at apply (so vines hang from the trees),
  a body becoming the head where the column stops. **Creeping plants on land**
  (`clinging::place_creeping_feature`, TFC's `CreepingPlantFeature`: moss, reindeer
  lichen, morning glory, philodendron covers and the moss, ivy, morning glory,
  philodendron, reindeer lichen and two lichen patches): `CreepingPlant` gained them
  (`on_land`, `on_stone` for the lichens), same `Condition::Creeping` (replaceable cell,
  never waterlogged), clinging to sturdy faces but ice/snow (`land_creeping_ground`).
  **Jungle vines** (`place_jungle_vines`, `TerrainBlock::Vines(Directions)`,
  `Condition::Vines { outside }` then `VineBelow`: the first side of N, E, S, W with
  leaves or a whole face, copied down up to 13). **Saguaro** (`saguaro.rs`,
  `growRecursively` simulated against the `Ground` like the fruit trees; TFC's bug kept:
  `testDown` is given the saguaro's own state, so only `would_survive` checks the
  ground; `Saguaro(Directions)`, `SaguaroFruit`, `Condition::Saguaro`). **Salt licks**
  (`Groundcover::SaltLick`, `Condition::ForestGroundcover`). Departures: weeping and
  jungle vines draw their length every try (the trees they hang from aren't there when
  features are worked out); humus, rotten flesh and bones left out (Minecraft
  textures). Engine: `BlockId::ColumnPlant`, `Vines`, `Saguaro`, `SaguaroFruit`
  (`Model::Parts` for vines and saguaro, `plants::vine_parts`/`saguaro_parts`);
  `push_looks` now picks each part's stage of the year (`plant_stage`), and
  `seasonal()` looks inside parts (the morning glory flowers); the generator drops
  faces textured `tfc:block/empty`. Seed 42: arundo at (93, 65, -205); morning glory
  around (87, 67, -92); moss at (387, 70, 262); ivy at (1806, 81, 521); hanging vines
  in caves around (-234, 48, 4094) and jungle vines at (-241, 66, 4101); spanish moss
  at (4103, 70, 2196); cycads at (264, 65, 4879); lianas at (15, 34, 4464).

- **Volcanoes, step 1: the centred-feature noise** (`worldgen/src/volcano/`, TFC's
  `world/volcano` package; nothing wired into the terrain yet). The region side
  (hotspot chains, which cells become shield volcano biomes: `region/hotspots.rs`) was
  already ported; the shield volcanoes' heights are still stand-ins in
  `biome_noise::height_noise`. `volcano/cells.rs`: TFC's own `Cellular2D`, bit for bit
  (FastNoiseLite's hash and its MIT-licensed `RandVecs2D` table, credited in the file;
  `cell.noise` with a float's precision, `diamond_angle`, `hash_double`). Not
  `crate::cellular`, which is our own grid for the region generator. `rng::Xoroshiro`
  is Minecraft's `XoroshiroRandomSource` (TFC's `Seed.next()`, used by the tuff ring's
  `everywhereNoise`). `volcano/mod.rs`: `centred_feature(biome)` (TFCBiomes' settings),
  the `CentredSampler` trait (`height`, `easing`, `centre`, `variant`, `centre_biome`)
  and its five samplers: `CinderCones`, `Tuyas`, `TuffRings`, `Atolls`,
  `Stratovolcanoes` (picks a `VolcanoVariant`; its height is `height_in` until
  `VolcanoVariants` is ported), and `CentredFeatures::height` (TFC's
  `adjustHeightForVolcanic`: the highest any kind gives). Biomes come in through a
  quart lookup. Java floats are kept where TFC has them (`jf`, the float easing). Cinder
  cones on active shield volcanoes and rift valleys start from those biomes' heights
  (both ported since). Checked against TFC's own classes compiled in the scratchpad with
  Minecraft 1.21.1's `Mth` (from the local NeoForge server jar): cells exactly, heights
  to 1e-5 (the simplex noise differs from Java's in a float's last bit);
  `cells_match_tfcs_to_the_bit`, `heights_match_tfcs` and
  `xoroshiro_matches_minecrafts` pin those numbers.

- **Volcanoes, step 2: shield volcano heights, and the centred features in the
  terrain.** `biome_noise.rs` ports TFC's `activeShieldVolcano`, `dormant`, `extinct`,
  `glaciated`, `sunken` and `ancientShieldVolcano`, `shieldVolcanoIceSheetSurface`,
  `shieldVolcanoGlacierSurface` and `lavaFlow` (each a profile over a hotspot layer,
  `*_shield_profile`, plus a warped ridge surface, `volcano_surface`), in place of the
  stand-ins. Departure: the hotspot layers are the region's own (`region::hotspots`, now
  `active_hot_spots`, `dormant_hot_spots`, `extinct_hot_spots`, `ancient_hot_spots`,
  `hot_spot_intensity`, `plate_regions`), not TFC's bit for bit, since they placed the
  biomes; the icy ones' joints came later (see **Rift valleys and ice joints**).
  `ChunkGenerator::column` now applies `CentredFeatures::height` after rivers and shores
  (`centre_biome` caches the biome at each cell centre: a one-quart stack lookup is
  ~45 µs; no measurable cost per chunk). `shore::Column` has `pre_volcanic_height` and
  `surface_integrity_depth()` (TFC's, for its biome carving and 3D shore noise, neither
  ported at the time; the cenotes use it now). Seed 42: a cinder cone in canyons topping out
  106 high round (783, -380); an active shield volcano peaking at (-2400, 171, 3230); a dormant
  one around (-801, 134, 4496); a tuff ring around (-3456, 146, 8160).

- **Volcanoes, step 3: stratovolcano variants** (`worldgen/src/volcano/variants.rs`,
  TFC's `VolcanoVariants`, heights only): `VolcanoShapes` holds each variant's noises
  (Fuji, Crater Lake with its Wizard Island and lake, Tahoma with its inner cone and rim
  peaks, batholith domes, Kelimutu's two or three cratered cones) and gives `height`,
  `land_height` and `fluid_height` (Crater Lake's water) for a `VolcanoColumn`; the
  oceanic footprint lobes, circumferential erosion and TFC's quirks (Kelimutu's 73/74
  offsets) are kept, with Java's NaN-keeping `Math.max`/`min` (`java_max`/`java_min`).
  `Stratovolcanoes::height` now gives the cell's variant's height. Checked against TFC's
  own `VolcanoVariants` compiled in the scratchpad (surface code stripped by script, real
  `Mth` from the 1.21.1 server jar, whose static init needs the server's libraries on
  the classpath): every variant picked the same, heights to 9e-6
  (`variants::tests::heights_match_tfcs`). `getUnerodedHeight` waits for the surfaces.
  The variant maths is ~0.3 ms a chunk; chunks under a tall cone take ~10 ms longer
  (more rock to fill and carve). Seed 42: the nearest stratovolcano is a Fuji in
  volcanic oceanic mountains, peaking at (367, 190, 2196); batholiths at (898, 181,
  2568) and around (-266, 143, 3419).

- **Volcanoes, step 4: their surfaces** (`worldgen/src/volcanic_surface.rs`, TFC's
  `CinderCone`/`Tuya`/`TuffRings`/`Atoll`/`Stratovolcano`/`ShieldVolcano`/
  `IceSheetShieldVolcano` surface builders and `VolcanoVariants.buildSurface`).
  `VolcanicSurfaces::build` gives a column as `Layers` (a list of `Material`s from the top
  down, the local rock below), or `None` to leave it to `surface.rs`. The centred
  features come first, in TFC's order, whatever the column's biome; their biome is asked
  once a chunk, at its middle (`CentredFeatures::around` -> `ChunkFeatures`). A
  stratovolcano's shape plans its surface in `volcano/variants.rs`
  (`VolcanoShapes::surface` -> `SurfacePlan`, with `getUnerodedHeight`), no blocks there;
  the strata come from `cells::CellularLine` (TFC's `Cellular1D`, signed-distance bug
  kept). `SoilStates::single_soil`/`snowy` are the volcanic (andisol) and atoll
  (fluvisol) soil states. `fill.rs`: `ProtoColumn` keeps `pre_volcanic_height` and the
  biome's weight; `ColumnWater` has a `level` (first y above the water: sea level but in a
  **crater lake**, whose bed is under the noise's height, `ground_and_water`) and `lagoon`
  (fresh top layer in a whole atoll). Lake beds are put back after the noise caves.
  20 000 random stratovolcano columns matched TFC's own `buildSurface`, compiled in the
  scratchpad with blocks as strings (12 pinned in `stratovolcano_surfaces_match_tfcs`);
  the other builders were checked by reading. Departures: crater lakes only in cells that
  hold a volcano (TFC can leave a slab of water over plain mountains); the atolls' height
  noise has its own seed; blue ice is ice; no icebergs or river beds. Seed 42: crater lake
  at (-4940, 1320), Kelimutu (1589, 4630), batholith (881, 2576), atolls (-1774, 4562) and
  (113, 6272), with a lagoon, tuff ring round (-603, 4688), tuya (5193, -6921), lava flows
  round (-2400, 3230).

- **Beach height fixed**: `surface.rs`'s `coast_zone` counts a column's height as TFC does
  (one above the top block over sea level), so beaches stop one block lower than before.

- **Volcanoes, step 5: what lies on them** (`worldgen/src/volcanic_features.rs`, TFC's
  `cinder_cones`, `stratovolcanoes`, `tuyas`, `volcanic` (lava springs) and
  `shield_volcanoes` lists: 35 features in four tables, in TFC's order, after the forests
  and before the lakes; each with its own `feature_rng`). `NearCentre` is TFC's
  `tfc:volcano`/`tfc:tuya`/`tfc:stratovolcano` modifiers: the volcano's centre if it's in
  this chunk, or a spot within an easing of it, by variant and the cell's own hash (so one
  crater holds lava, the next spring water); Kelimutu's craters by the nearest one.
  **Craters** fill with lava or water through `lakes::fill_hollow` (`Filling { block,
  replaces_water, overfill }`, shared with the lakes; `Condition::Lake { replaces_water }`).
  **Fissures**: 1 to 3 shafts of lava or spring water down to the bottom of the world,
  walled in basalt, gems in the rock round them (`SoilChange::Gem`: diamond, emerald,
  sapphire, topaz). **Rivulets**: channels one deep that run downhill, beds of magma or
  sulfur (`Condition::Rivulet(RivuletBed)`). Patches of pumice and obsidian shards
  (`Groundcover`). **Lava springs** (`Condition::LavaSpring`; TFC's miscount kept: four
  rocks, one air and one neighbour that's neither). What earlier features in the chunk did
  is in `Earlier` (cut rivulets, filled craters). New blocks `TerrainBlock::Lava`,
  `RockForm::Magma` (only `Rock::IGNEOUS` rocks), minerals sapphire and topaz. Engine:
  `BlockId::Lava` (solid opaque cube, light 15), magma (light 6), `TextureId::Lava(frame)`
  (32 frames, animated in the shader as `WATER_LAVA` = 3 in the `FLAG_WATER_SHIFT` bits,
  untinted, 0.2 s a frame), `TextureId::Magma(rock)`. `every_shader_is_valid` runs the WGSL
  through naga. Departures: lava doesn't burn; magma shows its first frame; the rock
  over a spring isn't hardened. Cost: 1-5 ms more a chunk on a volcano.
  Seed 42: lava lake in a cinder cone at (774, -381), magma rivulets down its sides; a tuya
  with lava and many rivulets (5193, -6921); Kelimutu with lava (1612, 151, 4627); a Tahoma
  with lava over lava and spring water fissures (2390, -4969); a small sulfur-edged
  lava crater on Wizard Island, around (-4959, 1351); topaz in the cinder cone's rock at
  (775, 98, -382).

- **Ore deposits, biome-only veins, deep lava and geodes** done.
  **Vein lists** (`veins.rs`, `VeinList::in_biome`, from TFC's `worldgen/biome` files, now in
  the fetch script's checkout): the common list, kaolin, montane (again: TFC has those 11
  veins in both lists, so mountains roll them twice; kept), river gems (amethyst, opal, by
  lakes) and the ruby marble belt (collisional mountains). `Veins::place` takes the 3x3
  chunks' biomes (`ChunkGenerator::biomes_near`) and a closure for heights outside the chunk.
  `Follows::{Nothing, Surface, SurfaceNearby}` replaces `project`: measured from the first
  free block (it was one too low), and for coal, salt and the marble belt from a column up to
  15 blocks away, fixed per vein. `near_lava` (sulfur: lava at y -55 within 4 blocks, this
  chunk only). `Shape::Kaolin` with `kaolin_at` (red, pink, white by depth; grass to kaolin
  grass), only where the chunk's corner has 18 °C and 300 mm; blood lilies
  (`Plant::VEIN_INDICATORS`) grow over it. Three veins carry `RockForm::Deposit`.
  **Ore deposits** (`soil_discs::place_ore_deposits`, before the soil discs, sharing
  `fill_disc`): blobs in river and lake gravel and in the rock below. TFC's river biome isn't
  on our biome map: `ChunkGenerator::river_nearby` (within 10.24 blocks of a river's middle),
  only worked out once a deposit's rarity roll passes (up to 1 ms).
  **Deep lava**: everything open below y -54 (now the aquifers': see **Aquifers**). Adds around 3 s to
  the 20 s `far_chunks_are_unloaded` test; not the light it gives off (the same with that
  turned off). **Geodes** (`geode.rs`): written from how Minecraft's work (not open source).
  Engine: `BlockId::Kaolin`, `TextureId::Deposit` (specks over the rock's gravel) and four
  kaolin textures. Departures: ore deposits go in after the veins; no cave spikes in
  the lava; a geode can't see caves past its chunk's edge. Seed 42: copper, tin or such in the
  river bed at (90, 56, -152) and (57, 56, -177); geodes in chunks (-1, -2) and (-2, -1),
  around (0, -35, -14) and (-9, -32, -9); kaolin and blood lilies at (5821, 67, 5014); a
  marble belt with rubies at (6722, 154, -910); opal and amethyst by the lake at chunk
  (30, -18).

- **Rift valleys and ice joints** done (`biome_noise.rs`). `rift_valley` (TFC's
  `riftValley`, the rift valley and rift lake biomes and the cinder cones on them): `RiftShape`
  is the profile, `PlateEdge` where a column is beside the edge between two plates. Departure:
  the plates are the region generator's own (`region_plates`), since those placed the biomes.
  `glacial_surface_texture` (TFC's `glacialSurfaceTexture`): joints up to 10 deep, added to the
  heights of every ice sheet and icy shield volcano, but not to the heights the surfaces
  compare with, as in TFC. Both agree with TFC's own code, compiled in the scratchpad, to 5e-5
  over 3000 columns (`rift_valleys_and_ice_joints_match_tfcs`). Many rifts' middles are below
  the sea, so they're ocean ridge there. Seed 42: a rift valley around (8384, 63, 3648), its
  rim around (8320, 87, 3072); ice with joints round (2880, 90, -8832).

- **Glacial mountains and ice sheets** done. `biome_noise::GlacialCirques` (TFC's
  `glacialCirques` and `glacialCirquesIceSurfaceHeight`): U-shaped valleys where a slow noise
  is near 0, cellular cirques (bowls) and horns (peaks) between them, two steps of cliffs, and
  the glaciers' surface; `INLAND_CIRQUES` (39) lifts the ones inland. Every glaciated,
  glacially carved and ice sheet mountain uses it. `worldgen/src/ice_surface.rs` (TFC's
  `IceSheetSurfaceBuilder`, all 13 presets): snow, up to 35 of ice, then moraine (local gravel
  with some cobble, `Material::Moraine { rock: None }`), moraine banks where the ice runs out,
  bare ice on steep slopes; rock over or well under the ice gets an ordinary surface, or a
  volcanic peak's. `fill.rs` asks `VolcanicSurfaces`, then `IceSurfaces`,
  then `DrySurfaces`, `KarstSurfaces`, `FrostSurfaces`, then `SurfaceNoises` (`ice_surface::Built`: layers or an ordinary `Surface`). Checked against
  TFC's own code compiled in the scratchpad, 20 000 columns: heights to 6e-4, surfaces all the
  same (`glacial_mountains_match_tfcs`, `ice_surfaces_match_tfcs`). Departures: blue ice is
  ice; no subglacial lakes (`undergroundLakes`) or icebergs (`frozenOceanExtension`). 13 to
  17 ms a chunk for the proto, against 11 for plain land. Seed 42: glaciated mountains round
  (-11360, 145, -3840); carved ones with a flooded valley round (3120, 140, -3120); ice sheet
  round (2880, 86, -8800), its mountains (6640, 105, -7440); moraines round (-8300, 73, -8300).

- **Dry cliffs** done. `biome_noise.rs`: `stepped_canyons` (TFC's `stairCanyons`, `mesas`,
  `buttes`: one shape, wider valleys each time), `hoodoos`, `bowl_dolines` (also wanted by the
  karst) for the rocky plateau; `StairSteps` is TFC's `stairStepCliffs`, three tiers of cliffs.
  (TFC's `tableMountains` is used by no biome.) `worldgen/src/dry_surface.rs`
  (`BadlandsSurfaceBuilder`'s four presets, badlands and whorled canyons included, and
  `RockyPlateauSurfaceBuilder`): 16 strata of sandstone, shuffled per biome, others over karst
  and mafic rock (the rock at y 0, TFC's quirk); soil where it's level (`Material::Climate`,
  `SoilStates::block_or`: sand where it's dry); salt pans in the plateau's hollows.
  `rng::Xoroshiro` gained `fork`, `below` and `next_f32`. Checked against TFC's own code
  compiled in the scratchpad, 20 000 columns: heights to 4e-4, surfaces all the same
  (`dry_cliffs_match_tfcs`, `dry_surfaces_match_tfcs`). Departure: the shuffles have their own
  seed. 10 to 17 ms a chunk for the proto, against 11 for plain land. Seed 42: mesas and
  cenote canyons round (1564, 92, -128), buttes (1614, 91, 256), hoodoos (-9660, 88, -1216), stepped canyons
  (256, 70, 2112), whorled canyons (-9280, 95, -3520), rocky plateau (-9386, 120, 3084),
  badlands (2304, 72, -768).

- **Burren and shilin, and karst biomes placed** done. `biome_noise.rs`: `burren` (TFC's
  `burren`: limestone pavement cut by crevices) and `shilin` (`shilin`: ridges of bare rock over a
  flat floor), each over its biome's ordinary ground. `worldgen/src/karst_surface.rs`
  (`BurrenSurfaceBuilder`, `ShilinSurfaceBuilder`): bare rock and grass straight on it; bare
  walls with soil between them. Checked against TFC's own code compiled in the scratchpad, 20 000
  columns: heights to 3e-5, surfaces all the same (`karst_matches_tfcs`). The region generator
  never chose karst before: `region/biomes.rs` now does TFC's `KarstSurfaceRocks` and the karst
  branch of `ChooseBiomes` (`has_karst_surface`: the top rock by `sample_at_layer`;
  `karst_biome`: by rain, over 250 mm, and temperature). So about 3% of seed 42's chunks changed
  biome, dolines, cenotes and tower karst included. Every biome's feature lists were checked
  against TFC's: all the same. 12 to 20 ms a chunk for the proto, against 11 for plain land. Seed
  42: burren plains (6208, 70, -3008), badlands (7936, 71, -3008), with a river gorge (7680, 71,
  -1920), plateau (8064, 87, -3136), roches moutonnées (5760, 84, -6656); shilin hills (6208, 75,
  2176), highlands (6400, 81, 1792), plateau (6784, 79, 2176), plains (5184, 73, 7360).

- **Dolines and cenotes** done. Heights in `biome_noise.rs`: `bowl_dolines` for the six doline
  biomes, `mogote_plateau` and `tiankeng` for the two extreme ones. `worldgen/src/cenotes.rs`
  (TFC's `BiomeNoise.cenotes`): the first biome noise that's 3D. `Cenotes::column` is one biome's
  chambers and tunnels in a column, `Openness` (now in `hollow.rs`) blends them and takes off what shores
  (`ShoreBlend`), volcanoes (`Column::surface_integrity_depth`) and rivers
  (`RiverNoises::openings`) close, `Hollow` is the open cells. `ChunkGenerator::hollow` makes one;
  a hole open to the sky lowers the column's height to its floor (in `surface_columns` too, so
  neighbours agree), and `open_cells` opens the rest after the surface is laid, marks it carved
  and surfaces the floors inside. Holes fill with the column's water below sea level. Checked
  against TFC's own code compiled in the scratchpad: heights to 3e-3 over 20 000 columns, one cell
  in 553 860 different (`sinkholes_match_tfcs`, `cenotes_match_tfcs`). 13 to 17 ms a chunk for the proto. Seed 42:
  cenotes round (800, 62, -224), (3968, 62, 512) and (448, 62, -192); a dry plateau of them
  (6960, 88, 2272); a doline lake (1456, 62, -528), bowls (224, 66, -1056); tiankeng
  (7200, 110, 2464).

- **Tower karst** done, the last of the karst (`biome_noise.rs`): `fengcong_plains` (cones:
  tower karst plains), `fenglin_plains` (towers, the cones with two tiers of cliffs: hills, lake
  and bay) and `mogotes` (crowded round hills: canyons and highlands), all over `karst_hills`.
  Their surface is the rocky `normal` one, as before. Agrees with TFC's own code compiled in the
  scratchpad to 5e-5 over 20 000 columns (`tower_karst_matches_tfcs`). 12 to 16 ms a chunk for
  the proto. Seed 42: towers in the sea round (5976, 98, 8616), in a lake (8000, 106, 1872), over
  a river (8288, 90, 6288); cones (6992, 84, 3040); mogotes (8224, 94, 6352), (6944, 87, 2560).

- **Ocean ridges, patterned ground and stone circles** done: no biome's height is a stand-in any
  more. `biome_noise.rs`: `RidgeShape` (TFC's `oceanRidge`, given a `PlateEdge`) and `OceanRidges`
  (the same over `region_plates`, the region's own plates, as for rifts: was `rift_plates`): a rift
  36 under the sea between crests 12 under it, cut into shifted stretches by faults;
  `patterned_ground`, `inverted_patterned_ground`, `stone_circles`. `Coast::OceanRidge` in
  `surface.rs`: bare rock on the ridge, the mud getting thicker away from it (`ridge_floor`).
  `worldgen/src/frost_surface.rs` (`PatternedGroundSurfaceBuilder`, `StoneCirclesSurfaceBuilder`):
  mud in the cracks between polygons; cobble and moraine on the rings, sand and gravel between
  (`Material::SandAndGravel`, `SnowyCobble`). Checked against TFC's own code compiled in the
  scratchpad, 20 000 columns: heights to 6e-4, surfaces all the same (`ocean_ridges_match_tfcs`,
  `frost_patterns_match_tfcs`, `ridge_floors_match_tfcs`, `frost_surfaces_match_tfcs`). 10 to 21 ms
  a chunk for the proto. Seed 42: ridge crests (5768, 50, 5768) and (5384, 50, 5960); patterned
  ground (6536, 63, -6904), inverted (6344, 67, -7288) and, as pools, (-7288, 62, -7480); stone
  circles (-7864, 65, -7864).

- **Surface depths, dunes and river beds** done. `surface.rs`'s `lay` is TFC's
  `NormalSurfaceBuilder` (a `Soils` of five materials; depth by slope and height, up to 11 under
  water), used by nearly every builder, the sea floor's mud and the beaches included, in place of
  the fixed depths. `river_bed` (TFC's `RiverSurfaceBuilder`): gravel, grassy or sandy banks.
  Coastal dunes are in `dry_surface.rs` (`dunes`). `lay` was checked against TFC's own code.

- **Erosion and hardened rock** done (`worldgen/src/erosion.rs`, TFC's `ErosionFeature`, the
  first of every biome's): after the caves and deep lava, before the veins, loose ground over
  something open gets a hardened block under it, or is taken away if it's one thick with air over
  it (a column's `height` isn't lowered then); raw rock over something open is hardened.
  `RockForm::Hardened` is drawn as raw rock. Veins only go in raw rock (dikes go in both), so ore
  shows in caves' walls and floors, not their ceilings: that's TFC's. About 0.13 ms a chunk.
  **Cave air**: noise caves leave Minecraft's `cave_air` and carvers plain `air`, and TFC tells
  them apart, so cave spikes and columns only go in noise caves, and **cave loose rocks**
  (`loose_rocks::place_cave_rocks`) only in carved ones, at the chunk's corner column (TFC's
  quirk). Both are `TerrainBlock::Air` here; `generate_proto` keeps the
  noise caves' cells as a mask (`cave_air`) to tell them apart. TFC's `cave_guano_patch`
  never places (the same NaN climate check as rooted dirt's), so it's left out.
  Seed 42: cave rocks at (-32, 5, -32), (48, 20, 64).

- **Tidal flats, guano islands and atolls** done (`worldgen/src/tidal_flats.rs`): sea stacks
  (TFC's `SeaStacksFeature`, only over basalt, limestone, marble or rhyolite, so rare), tide pools
  (`TidePoolFeature`: hollows of cobble and salt water, with shells and the new
  `Groundcover::SeaUrchin`; `Condition::TidePool`), and the guano of islands and atolls. The
  atolls' corals are `coral::place_atoll_reefs` (the reefs' `grow_reefs` with its own salt, in a
  ring round the atoll: `volcanic_features::Spot::Ring`). Departures: they see the terrain, not
  the plants placed before them, and only its shape past the chunk's edge. Seed 42: tide pools
  (14, 62, -61) and (4, 62, -75); a sea stack (1998, 79, -1705); guano islands (-1064, 65, -117);
  atoll corals (-1702, 54, 4430), guano (-1673, 64, 4458).

- **Sea ice and icebergs** done (`worldgen/src/sea_ice.rs`, TFC's `placeSeaIce` and
  `frozenOceanExtension`), in columns TFC's shore and ocean builder has (`Built::Coast`, or a
  coast biome with no centred feature), where the warmest month (`warmest_month`) is 2 °C or
  less: solid ice under -0.5 °C, floes up to 1.5 °C, icebergs in deep water. `TerrainBlock::SeaIce`
  and `BlockId::SeaIce` (solid, TFC's `sea_ice.png`, opaque). Departures: packed ice is ice; a
  column's `height` stays its sea floor's. Seed 42: icebergs round (1520, 102, -9280) and
  (880, 101, -9280); floes (-960, 62, -10560).

  **Compared with TFC's own feature classes since** (compiled in the scratchpad over a made-up
  level, fed our blocks and our random numbers): erosion, sea stacks, tide pools, springs, hot
  springs with their fissures, and the sea's ice, all the same block for block (100 to 150 cases
  each, 200 000 columns of sea); rivulets too, but for water across a chunk's edge, which ours
  can't see. That found and fixed: a pillar up the middle of sea stacks (`Metaballs2D::contains`:
  0/0 is NaN), dry hot springs' fissures running through each other (`volcanic_features::Changed`),
  no ice in caves under deep icebergs (the sea now freezes after the noise caves), the floes'
  pattern (TFC's own now), and `hills` cutting seeds over 32 bits short instead of folding them.
  Only ported by reading, still: guano, atoll reefs, cave rocks, cave moss, bamboo, vents.

- **Aquifers and underground lakes** done (`worldgen/src/aquifer.rs`, TFC's `TFCAquifer`;
  `underground_lakes.rs`, its `undergroundLakes`, in 7 biomes). What a cave cell becomes comes from
  `Aquifers::contents`: air, water at its aquifer's level, sea level water, or lava (always below
  y -54); caves, carvers, cenotes and erosion all open cells through one `filling` closure in
  `generate_proto`. Where two levels meet, rock is kept between them. Checked against TFC's own
  code compiled in the scratchpad: 40 000 aquifer cells the same with the barrier noise at 0 (ours
  isn't Java's), 20 000 lake cells to 1.2e-6. Cave spikes and calcite stand in water and hold it.
  Seed 42 (TFC y): flooded caves (190, 41, 57), (175, 46, -65), (79, -14, 95); lava pools
  (-178, 10, 143); plateau lake caves (2191, 66, 911); mountain lake caves (7567, 67, -1521).

- **Springs, hot springs, ridges, cave moss and bamboo** done (compared with TFC's code: see
  **Sea ice and icebergs**). `springs.rs`: TFC's `SpringFeature`s in rock and ice
  (`Condition::Spring`), under `Step::UndergroundDecoration`. `hot_springs.rs`: full, dry and
  deep-sea lava ones, with fissures and gems (`volcanic_features::place_fissure`, shared).
  `ridge_features.rs`: magma rivulets and hydrothermal vents (`HydrothermalVent`, a new block).
  `cave_vegetation.rs`: mossy cobble, guano and dripping ceilings in warm caves; no cobwebs or
  hanging roots (Minecraft textures). `bamboo.rs`: green and golden, `Bamboo(kind, leaves)`,
  textures TFC's (`engine/assets/textures/bamboo/CREDITS.md`). Seed 42 (TFC y): golden bamboo
  (5091, 66, 4896), green (5344, 89, 6464); cave moss (4864, 8, 4875); vents (5577, 50, 5865),
  ridge magma (5505, 40, 5903); dry hot springs (196, 68, 389), (303, 71, 472).

- **Flowing water and lava** done, live in the engine. `world/flow.rs` has the rules (TFC's
  `MixingFluid` and `getNewFluidWithMixing`, and how Minecraft's `FlowingFluid` works) over a
  `Cells` trait, and the `FlowQueue`: a cell only gets a turn (`flow::tick`) when something beside
  it changed (`flow::disturbed`) or worldgen woke it (`TerrainChunk::wake_fluid`: springs, lakes,
  hot springs, cave water beside cave air). All other generated water keeps still until disturbed.
  Water moves a block every 5 ticks and 7 blocks on the flat, lava every 30 and 3; two still
  waters make a third. Water on still lava makes `Obsidian` (a new block), on flowing lava
  hardened rhyolite; lava falling on water makes hardened gabbro. Blocks: `FlowingWater(Fluid,
  level)`, `FlowingLava(level)`, level 1-7 or `liquid::FALLING`; still ones are `Water`/`Lava`.
  `World::tick_fluids` (called by `Game::update` 20 times a second) has a 3 ms budget; cells wait
  if light is being worked out near them, or if a chunk they'd look at isn't loaded (`held_back`,
  by that chunk). Editing light got cheaper for it: `after_edit` relights only what can have
  changed (`Passage`), over the 3x3 chunks' arrays (`NearLight`). Drawn by `mesher.rs`: `surface`
  (corner heights, sloping), `current` (flow direction, drawn as river water). Blocks can be placed
  into water and lava, and neither is targeted. F3's jobs line counts the cells flowing.
  Measured round seed 42's origin: 14 500 flowing cells in 1089 chunks, 1.7 s of main-thread time
  over the whole load, worst tick 11 ms (`flowing_cost`, an ignored test).
  Departures: water mixes only with water; still lava is a whole, opaque block (no slope); still
  water is level up to its edge; washed-away plants drop nothing; lava doesn't burn; nothing
  pushes the player; what's flowing when a chunk unloads is
  saved and starts again a tick after it loads.
  Seed 42 (y as F3 shows it, engine y): water (223, 76, 161), (95, 79, 174), (66, 44, 79); lava
  (-171, 67, 119), (-171, 74, 143); both (-234, 74, 177).

- **Rivers' and shores' 3D noise** done. `worldgen/src/hollow.rs` (TFC's
  `calculateNoiseAtHeight`) adds up everything that opens cells under a column's height:
  `Opened` (biomes: cenotes, underground lakes), `shore::ShoreCarving` (sea stacks, terraces'
  and setback cliffs, the notches and round pools of embayments and rocky shores; classic and
  dune shores let the biomes' through), volcanoes (`surface_integrity_depth`), then
  `river_carve::RiverCarving` (`Tunnel`s through mountains, `SlotCanyon`s' undercut walls, and
  `Valley`s, which keep a boat's way clear where the ground ends up over the bed, as under a
  volcano). `Openness::hollow` gives the column's `Hollow`, opened as before
  (`ChunkGenerator::hollow`, `open_cells`). **TFC's bug, kept**: the rivers' sum is added to what
  came before, not put in its place, so away from rivers everything counts twice and cenotes and
  underground lakes are bigger than they were here before. `shore::Column` keeps
  `pre_river_height` and the `ShoreColumn`. River water flows in tunnels (`column_water`). Floors
  under a coast's overhang get the material of the column's top (`SurfaceNoises::floor`).
  Checked against TFC's own `ShoreNoise` and `RiverNoise` compiled in the scratchpad: 1.9
  million cells, none different, heights to 3e-4 (`shores_and_rivers_match_tfcs`). That
  showed up a wrong domain warp, fixed: `OpenSimplex2D::new` sets one octave, as TFC's does (the
  library's 3 only matter to warps). About 1 ms more a chunk. Not looked at in the running game yet. Seed 42 (TFC y): sea
  stacks (222, 80, 1791), (655, 67, 2879); undercut canyons (830, 65, 351), embayments
  (-1095, 64, -177), (-51, 64, 2239); river tunnels (8064, 62, 46), (6176, 62, -1234); terraces
  (5535, 66, -1345), (7567, 84, 3455); setback cliffs (4101, 80, -3281); rocky shores
  (3994, 68, -1873).

- **Meshing only the sections that changed** done. `ChunkStore::dirty` keeps a `SectionMask` per
  chunk and `versions` a number per section; an edit or a light change marks the sections whose
  mesh reads a changed cell (`light::sections_affected_by`: one cell past the section's edge counts
  too), and a finished job only loses the sections that have changed since. `MeshInput` copies just
  the layers of the sections to be meshed (`for_sections`). One section: 0.05 ms of copying on the
  main thread and 1 ms on a worker, against 0.6-0.8 and 5 for a whole chunk (`remeshing_cost`, an
  ignored test).

  A section's mesh may read one cell past the section and no more, whatever the input holds
  (`buried_leaf_face` didn't, and crashed the game when leaves crossed a section's edge:
  `a_section_needs_only_its_own_layers_and_one_either_side` guards it now).

- **Saving** done (the user's choice: only what differs from the generated world). The folder is
  `$XDG_DATA_HOME` or `~/.local/share` (`%APPDATA%` on Windows) + `/voxel/world`; delete it for a
  fresh world. `world.json` (`game/save.rs`): seed, calendar, camera, hotbar slot. Blocks
  (`world/save.rs`): files of 32x32 chunks holding each changed cell and each cell whose liquid has
  yet to flow (`ChunkChanges`), with blocks by their serde name in a palette per file, so adding or
  reordering blocks doesn't break a save, but **renaming** one does. Saved every 30 s and on exit, on
  a writer thread (temporary file, then rename); a file that can't be read is put aside as `.bad`.
  The store notes changed cells in `after_edit`; a generation worker puts them back
  (`Chunk::restore`). Catch: a change to worldgen moves the land under old edits. Seed 42's origin:
  15 100 changed cells (nearly all flowing water), 95 KiB, at most 2.7 ms on the main thread.

- **Load times** cut. `GenScheduler` keeps a chunk's proto until it's finished or forgotten (it
  used to generate 2297 for 1225 chunks), and light regions copy whole rows
  (`LightRegion::copy_in`/`copy_out`). 1089 chunks, release, 60 fps (`loading_cost`, an ignored
  test): all in after 10.5 s (was 15.8), lit and meshed after 16.7 s (was 21.7); from a save, 12.1 s
  (was 18.7), as the water has already flowed. What was left was the generating itself: see the
  cache below.

- **Generated chunks are cached** (`world/cache.rs`), in `cache/` in the save's folder: a zlib file a
  chunk (8 KB; 0.7 ms to make, 0.3 ms to read, on the workers), as worldgen made it, the player's
  changes put on top as before. `GenScheduler::submit` reads a chunk that's there instead of
  generating it or its neighbours; one that can't be read is generated. It can be deleted at any
  time. The folder's name holds the seed and a fingerprint of worldgen's `src`, `assets` and
  `Cargo.lock` (from `worldgen/build.rs`) and the engine's `terrain.rs`: **any** edit to those, a
  comment too, starts a new one and deletes the old. If something else comes to decide what's in a
  generated chunk, add it to `cache::fingerprint`. Over 1 GiB, the oldest go when a game starts.
  From a save (`loading_cost`): all in after 6.1 s (10.9 without), lit and meshed after 9.6 s (12.0).

- **Weather** done. `world/climate.rs` (TFC's `OverworldClimateModel`, pure): temperature by year,
  day and height, rainfall by season, and spells of rain, all worked out from the seed and the
  calendar, nothing kept. The same as TFC's own code, compiled in the scratchpad, at 20 000 moments
  (rain exactly, temperature to 2e-4 °C; `the_weather_matches_tfcs` pins 11). `game/weather.rs`
  (TFC's `ClimateRenderCache`): 20 times a second, how far it's clouded over and which columns near
  the camera have rain or snow falling (0.4 ms a tick when raining), as a `WeatherSnapshot`; it also
  greys and dims the sky. `render/precipitation.rs`: an instanced sheet a column, TFC's textures.
  `block.wgsl` colours grass, evergreens and water by this month's temperature and groundwater
  (`temperature_now`, `groundwater_now`; keep them the same as `climate.rs`), so a vertex's climate
  is now the year's averages with base groundwater as its fourth. F3's "Now:" line shows it.
  Departures: colours leave out the swing from day to day; no wind, thunder, fog or sound; snow
  doesn't lie and water doesn't freeze. Seed 42, at (200, 150, -120): rain on 8 June 1000, 11:00;
  snow on 8 January 1002, 12:00.

- **Block breaking takes time** done, as Minecraft's. `blocks/hardness.rs`: `BlockId::break_cost`
  gives a `BreakCost { material, seconds }` (bare-hand time, near Minecraft's; rock is slow, as
  TFC wants a tool; `None` for air and liquids), and a `Tool` holds a speed per `Material`
  (Plant, Soil, Wood, Leaves, Ice, Stone): time = seconds / speed, so tiers are
  `Tool::HAND.with_speed(Material::Stone, 4.0)` (not built anywhere yet: `Game::tool` is the
  hand; blocks listed at 0 seconds break on the click). `game/breaking.rs`: `Breaking::update` is
  the pure state machine (hold the button on one block; aiming elsewhere, letting go or the
  block changing heals the cracks; a 0.25 s delay after a break unless freshly clicked;
  `Game::break_armed` stops holding on from the click that grabbed the mouse from starting).
  Cracks: `FrameSnapshot::crack` (`Crack { cell, stage }`, 10 stages), `render/crack.rs` +
  `shaders/crack.wgsl` draw them on the block's own faces (see **Outline and cracks**),
  alpha-blended, from `ui/crack.rs`'s geometry; the pictures are ours (`engine/gen/destroy_gen.py` ->
  `textures/destroy.png`, a 16x160 strip: Minecraft's `destroy_stage_*` aren't open source).
  Departures: no sound or tool damage; no "right tool" rule beyond the speeds.

- **Snow, ice and icicles** done (`engine/src/world/weathering.rs`, TFC **1.20's**
  `EnvironmentHelpers.tickChunk` and the random ticks of its snow, ice and icicles; 1.21 only
  lays one layer of snow, 1.20 piles up to 7). Pure over a `Cells` trait; `World::tick_weather`
  runs it 20 times a second on chunks within 8 of the player, 3 ms budget. Blocks
  `SnowLayers(1..=7)` (engine-only; worldgen's `Snow` is still the full block), `FrozenWater`
  (the weather's ice: worldgen's `Ice` never thaws) and `SnowyKrummholz`. What a pile or ice
  covered (plant, its water, what was above) is in `Chunk::buried`, a sparse list like
  `waterlogged`; `set` drops it except snow to snow. Saves are version 2 (buried after the
  waking cells; version 1 still loads). `World::remove_block` takes snow off a layer at a time.
  Grass under snow shows `grass_snowy_side.png` (`SNOWY_GRASS` in `Part::texture`; duff
  doesn't). Departures: no catch-up for weather that fell while a chunk was out of reach (1.21
  has one for its single layer); icicles
  don't fall when their support is broken. `weather_cost` (ignored test) measures it.
- **No hot springs under lakes**: a hot spring's pool cell with fresh water over it becomes
  fresh water once everything's placed (`features::drown_pools`; a departure, the user's).
- **Spring water** is tinted TFC's `0x4ECBD7` (`FLAG_SPRING`, vertex flag bit 26).

- **Particles** done (`engine/src/game/particles/`: `mod.rs` moves them a game tick at a time,
  Minecraft's `Particle`; `kinds.rs` how each starts, from TFC's particle classes; `spawn.rs`
  Minecraft's `animateTick` sampling, 667 spots within 16 and within 32 a tick, with TFC's
  blocks' rules). Falling leaves (autumn or wind), blossom off flowering fruit trees, snow
  shaken off leaves, leaves knocked loose, wind streaks, steam and bubbles on spring water,
  river foam, vent smoke, lava sparks, drips (ceilings under water and lava, icicles, rain
  through leaves), butterflies and moths by flowers, and bits off a block being broken. See-only:
  nothing saves them, at most 4096, ~0.07 ms a tick. `render/particles.rs`: one instanced draw of
  camera-facing squares; `particles.wgsl` is compiled **after `block.wgsl`** so a leaf takes
  its tree's colour from the same functions (changes to those affect both). Wind is new
  (`Weather::wind`, TFC's `getWind` without the sea's prevailing winds). Departures:
  butterflies by the clock's hour; lava sparks, drips and break bits are ours (Minecraft's
  aren't open source), as are the bubble, drop and smoke pictures; no bubble pop; particles
  stop only at opaque blocks; rain doesn't slant with the wind.

- **Frame unlock**: F4 switches vsync (`Fifo`) off and on (`AutoNoVsync`); F3 says which. The
  view still only moves 60 times a second (the fixed step), however many frames are drawn.

- **Outline and cracks** follow the block's mesh. `mesher::block_shape` runs the mesher's own
  per-block code (`push_block`) on the block alone (`ChunkStore::lone_input`) and gives its
  faces as `ShapeQuad`s (`World::shape`, in `FrameSnapshot`), so a new model needs nothing
  here. The outline (`ui/outline.rs`) is each face's edges, drawn in to the visible pixels of
  its texture (`TextureData::opaque_bounds`); the cracks lie on the faces, laid over the cell,
  and skip the texture's see-through pixels. Both are drawn as if a touch nearer (in their
  shaders) rather than made bigger. The raycast still targets the whole cell.

- **Items, drops and gamemodes** done (`engine/src/game/items/`; an item is a `BlockId`).
  `Hotbar`: nine `ItemStack`s of up to 64; a new game starts with nothing. Survival: breaking
  drops items, placing uses them up. **Creative** (G, saved): blocks break at once (the 0.25 s delay when holding stays), no drops, double-tap Space
flies, stacks don't run out,
  middle click picks the block looked at. A switch shows a fading message over the hotbar (`game/status.rs`, `ui/status.rs`; `TextRenderer`
draws up to `LABELS` labels). Q throws
  one of the selected stack, left Ctrl+Q all of it. `drops.rs`: JSON rules, first match wins,
  a block no rule matches drops itself; the built-in ones (`engine/assets/drops.json`) follow
  TFC's `loot_table/blocks` for a bare hand (so plants give nothing), and a player's own
  `voxel/drops.json` (beside `world/`, read at start) goes in front. Format in the module
  doc. Blocks are named by `blocks/name.rs` (`Rock/Granite/Raw`, from how `BlockId`
  serialises; F3 shows it), so renaming a variant breaks drop tables as it does saves.
  `dropped.rs`: items fall, float, merge, are picked up and go after five minutes, at 20 Hz;
  saved in `world.json`. Drawn by `render/items.rs` + `items.wgsl` (compiled after
  `block.wgsl`, using its fragment shader): `mesher::item_mesh` shrinks the block's own
  mesh. **Hotbar icons** are the same meshes (`items::hotbar_icons`): cubes and models seen from
  a corner, plants (`mesher::is_flat`) straight on, small models blown up to fill the slot,
  drawn by a second `ItemRenderer` with a pixel camera in a pass of their own (depth cleared),
  stack numbers over them. The item pipeline's layout must have the chunk origin's group 1,
  even unused: left empty (`None`), items drawn after the chunks didn't show. Departures: no items TFC has that
  aren't blocks (clay balls, flint, seeds, food, saplings), so clay gives the clay block;
  blocks washed away by water or left without support drop nothing.

- **Under water and lava**: `World::submerged_in` says whether the eye is below the drawn
  surface of its cell; the game then sends a close, coloured fog (`underwater_fog`,
  `FogSnapshot::submerged`), dimmed by the light at the eye, and the renderer draws no
  sky. Values are ours. Still water's surface is drawn under solid blocks too (it sits
  2/16 below them). Caves wake the water beside and above their air, not only their own
  (`fill::wake_cave_fluids`): lake water cut into from below used to stand round pockets of
  air. Saved chunks keep their old list of waking water.

- **What needs ground** (`BlockId::rests_on`): sticks, pinecones, twigs, loose rocks, small
  ore, groundcover, fallen leaves, snow layers and ground plants can only be placed over a
  solid block (floating plants: over water), and break (dropping, in survival) when the
  player takes that block away. Not checked: hanging, clinging and column plants.

- **Piles** (`BlockId::piled_with`, TFC's `LooseRockBlock` and `FallenLeavesBlock`): using a
  loose rock or fallen leaves on the same kind adds to it (three stones; seven layers, the
  eighth a leaf block). What flowing water or a thaw leaves with nothing to rest on goes,
  dropping nothing (`flow::drop_unsupported`). Loose things and plants put into still fresh
  or salt water stand in it. A dry spike, stick or rock that water has flowed round keeps a
  dry cell, as in Minecraft.

- **Tooltip** (`Game::tooltip`, `ui/tooltip.rs`): a box at the top for the block looked at:
  its 3D icon, name (`blocks/display.rs`, worked out from the file name), a tick or cross
  for whether the drop table can give anything (`DropTable::gives`), and a small icon of
  the tool in hand only if the block needs one and it qualifies (`items::needed_tool`,
  `None` until there are tools). The name is `TextRenderer`'s one `Label`. There
  are no tools yet, so the answer doesn't depend on what's held.

- **Collisions and walking** done. `blocks/collision.rs`: `BlockId::collision_boxes`
  (TFC's `getCollisionShape`s: leaves, loose things and most plants are walked through; snow
  piles are a layer lower than drawn; spikes, krummholz, branches, saguaro, bamboo, tree ferns and
  cycads are posts or pipes). `game/physics.rs`: `move_body` sweeps a box an axis at a time, steps
  up 0.6, and treats unloaded cells as solid. `game/player.rs`: Minecraft 1.13+ movement: sprint
  (left Ctrl or double-tap W), crouch (Shift: 1.5 tall, won't walk off edges), swimming (sprint in
  water lies flat, steers by look, crawls through 1-block gaps; Space climbs out), and in creative a
  double tap of Space flies (30 blocks/s, through blocks: a departure, for looking round). River
  water carries the player and dropped items at `RIVER_SPEED` 5 blocks/s (departure: TFC pushes
  gently) and there's no sprinting in it. `Camera` is the eye; `world.json` keeps the standing eye
  and `flying`.
  Departures: powder snow is solid; bamboo isn't offset; no snow slab on krummholz. Not yet:
  TFC's slowing (`ISlowEntities`: leaves, fallen leaves, vines...), cactus hurting, fall damage,
  flowing (non-river) water pushing, the raycast against boxes.

## Worldgen still to do

Every biome's heights, surfaces and 3D noise are ported. Left out for good (the user's choice: TFC
draws them with Minecraft's textures): `forest_plants`' humus, rotten flesh and bones, the caves'
cobwebs and hanging roots. (`underground_flood_fill_lake` is in no biome's list: skip.)

## Engine still to do

- The user has had a quick look at the flowing water in the game and it works; the flowing lava
  hasn't been looked at yet.
- Load times: with chunks cached, what's left is lighting and meshing on the workers (about 9.6 s to
  everything lit and meshed). Raising the insert, generation or light limits in `world/mod.rs` was
  tried and doesn't help.
- Offered, not asked for: catching up on snow for chunks just coming into reach (TFC 1.21's
  `tickCatchUp`).
- Particles haven't been looked at in the running game yet, nor the snow or ice.

Ore indicators under water are placed waterlogged, as in TFC.
