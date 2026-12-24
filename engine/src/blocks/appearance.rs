use crate::blocks::BlockId;
use crate::blocks::plants;
use crate::meshing::mesh::Face;
use crate::meshing::mesher::CornerLight;
use crate::render::texture::TextureId;
use crate::render::vertex::Vertex;
use crate::world::light::MAX_LIGHT;
use worldgen::{
    fluid::Fluid,
    plants::{GrassHeight, GrassSpecies},
    rock::{Rock, RockForm},
    soil::{Kaolin, Soil, SoilBlock},
    surface::ColumnClimate,
    wood::{Axis, WoodPart},
};

/// Flag bit: multiply the base texture by the tint colour.
///
/// The `FLAG_*` constants are packed into `Vertex::flags` and must match the
/// constants of the same name in `shader.wgsl`.
pub const FLAG_TINT_BASE: u32 = 1;
/// Flag bit: multiply the overlay texture by the tint colour (grass sides).
pub const FLAG_TINT_OVERLAY: u32 = 2;
/// Flag bit: the overlay is the grass-side mask, picking between the base and the
/// tinted grass top.
pub const FLAG_HAS_OVERLAY: u32 = 4;
/// Flag bit: the overlay is a decal, drawn over the base by its own alpha (ores on
/// rock).
pub const FLAG_DECAL: u32 = 8;
/// Flag bit: far enough away that its texture's holes are smaller than a couple of
/// pixels, draw it solid instead of cutting the holes out (leaves). Up close the holes
/// are cut as usual. Stops distant canopies sparkling as their holes flicker.
pub const FLAG_SOLID_FAR: u32 = 16;
/// How far the face index is shifted up in `Vertex::flags`, above the five flag bits.
/// The shader reads it back as `(flags >> FLAG_FACE_SHIFT) & 7` to pick the face's
/// brightness.
pub const FLAG_FACE_SHIFT: u32 = 5;
/// How far the [`ColourMap`] is shifted up in `Vertex::flags`: two bits, above the face.
/// The shader reads it back as `(flags >> FLAG_COLOUR_SHIFT) & 3`.
pub const FLAG_COLOUR_SHIFT: u32 = 8;
/// How far a face's water flow is shifted up in `Vertex::flags`: five bits, above the
/// colour map, holding the index of its [`worldgen::flow::Flow`] (16 for none: anything
/// that isn't flowing water). The shader reads it back as `(flags >> FLAG_FLOW_SHIFT) &
/// 31` to turn a river's surface texture along the flow.
pub const FLAG_FLOW_SHIFT: u32 = 10;
/// How far a seasonal tree's autumn row (0 to 255) is shifted up in `Vertex::flags`.
/// The shader reads it back as `(flags >> FLAG_AUTUMN_SHIFT) & 255`.
pub const FLAG_AUTUMN_SHIFT: u32 = 16;
/// How far a face's water animation is shifted up in `Vertex::flags`: two bits, above
/// the autumn row. 0 for anything that isn't animated; [`WATER_STILL`], [`WATER_FLOWING`] or
/// [`WATER_LAVA`] for a face drawn with that animation. The shader reads it back as
/// `(flags >> FLAG_WATER_SHIFT) & 3`, adds the frame to the layer, and tints water faces
/// from TFC's water colour map.
pub const FLAG_WATER_SHIFT: u32 = 24;
/// A face of still water's animation (see [`FLAG_WATER_SHIFT`]).
pub const WATER_STILL: u32 = 1;
/// A face of flowing water's animation (see [`FLAG_WATER_SHIFT`]).
pub const WATER_FLOWING: u32 = 2;
/// A face of lava's animation (see [`FLAG_WATER_SHIFT`]): animated like water, but not
/// tinted.
pub const WATER_LAVA: u32 = 3;
/// Flag bit, above the water animation: a face of spring water (hot springs), which the
/// shader tints TFC's fixed turquoise in place of the water colour map's colour (TFC's
/// `ClientEventHandler`, 0x4ECBD7).
pub const FLAG_SPRING: u32 = 1 << 26;

// The fields packed into `Vertex::flags` mustn't overlap: flag bits 0-4, face 5-7,
// colour map 8-9, flow 10-14, autumn row 16-23, water 24-25, spring 26. A `const` item is evaluated while compiling, so a
// change that makes them overlap fails the build rather than a test.
const _: () = {
    assert!(FLAG_SOLID_FAR < 1 << FLAG_FACE_SHIFT);
    assert!(FLAG_FACE_SHIFT + 3 <= FLAG_COLOUR_SHIFT);
    assert!(FLAG_COLOUR_SHIFT + 2 <= FLAG_FLOW_SHIFT);
    assert!(FLAG_FLOW_SHIFT + 5 <= FLAG_AUTUMN_SHIFT);
    assert!(FLAG_AUTUMN_SHIFT + 8 <= FLAG_WATER_SHIFT);
    assert!(1 << (FLAG_WATER_SHIFT + 2) <= FLAG_SPRING);
};

/// Where a tinted face's colour comes from: one of TFC's colour maps, looked up in the
/// shader from the climate the vertex carries (temperature, rainfall, how seasonal the
/// rain is) and, for leaves that change, the time of year.
///
/// The number of each is its index in the shader, and its layer in the colour map
/// texture (but `Seasonal` reads two layers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColourMap {
    /// Grass blocks (TFC's `grass.png`, by temperature and rainfall).
    Grass,
    /// Tufts of grass (`tall_grass.png`, likewise).
    TallGrass,
    /// Conifers' needles (`foliage.png`, likewise): the same all year.
    Evergreen,
    /// Leaves that change with the seasons: green through spring and summer, the
    /// species' own colours in autumn (its row of `foliage_fall.png`), brown in winter.
    /// Carries the row: [`worldgen::wood::Wood::autumn_index`].
    Seasonal(u8),
}

impl ColourMap {
    /// The number the shader knows it by.
    fn index(self) -> u32 {
        match self {
            ColourMap::Grass => 0,
            ColourMap::TallGrass => 1,
            ColourMap::Evergreen => 2,
            ColourMap::Seasonal(_) => 3,
        }
    }
}

/// How one face of one kind of block is textured.
pub struct FaceLook {
    /// The texture drawn across the whole face.
    pub base: TextureId,
    /// A second texture over the base, if any: the grass-side mask, or a decal.
    pub overlay: Option<TextureId>,
    /// Whether the overlay is a decal drawn over the base by its alpha (an ore on rock),
    /// rather than the grass-side mask.
    pub decal: bool,
    /// Whether the base texture is multiplied by the tint colour.
    pub tint_base: bool,
    /// Whether the overlay texture is multiplied by the tint colour.
    pub tint_overlay: bool,
    /// Whether it's drawn solid from far away (see [`FLAG_SOLID_FAR`]).
    pub solid_far: bool,
    /// Where the tint colour comes from, for whichever textures are tinted.
    pub colour: ColourMap,
}

impl FaceLook {
    /// A single untinted texture with no overlay.
    ///
    /// * `texture`: The texture for the whole face.
    const fn plain(texture: TextureId) -> Self {
        Self {
            base: texture,
            overlay: None,
            decal: false,
            tint_base: false,
            tint_overlay: false,
            solid_far: false,
            colour: ColourMap::Grass,
        }
    }

    /// An untinted texture with an untinted decal drawn over it.
    ///
    /// * `texture`: The texture for the whole face.
    /// * `decal`: The texture drawn over it, by its alpha.
    const fn decal(texture: TextureId, decal: TextureId) -> Self {
        Self {
            base: texture,
            overlay: Some(decal),
            decal: true,
            tint_base: false,
            tint_overlay: false,
            solid_far: false,
            colour: ColourMap::Grass,
        }
    }

    /// A single texture multiplied by a tint colour, with no overlay.
    ///
    /// * `texture`: The texture for the whole face, usually a grayscale one.
    /// * `colour`: Where its colour comes from.
    const fn tinted(texture: TextureId, colour: ColourMap) -> Self {
        Self {
            base: texture,
            overlay: None,
            decal: false,
            tint_base: true,
            tint_overlay: false,
            solid_far: false,
            colour,
        }
    }

    /// A face of water: an animated grey texture, tinted. The shader takes a water
    /// face's tint from TFC's water colour map ([`FLAG_WATER_SHIFT`]), whatever
    /// `colour` says (its two bits are all taken).
    ///
    /// * `flowing`: Whether it shows flowing water's frames, not still water's.
    const fn water(flowing: bool) -> Self {
        let texture = if flowing {
            TextureId::WaterFlow(0)
        } else {
            TextureId::WaterStill(0)
        };
        Self::tinted(texture, ColourMap::Grass)
    }
}

/// What a face is part of: its block, and for a block drawn with several textures (a
/// plant), which of them the face shows and whether it's tinted. Every other block
/// picks its texture by face alone, so a plain `BlockId` converts with texture 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub block: BlockId,
    /// For a plant, the look the face comes from. A plant drawn in parts
    /// ([`plants::PlantParts`]) has a look per part, so the block alone can't say which.
    pub look: Option<&'static plants::PlantLook>,
    /// Which of the block's textures: for a plant, an index into its look's
    /// [`plants::PlantLook::textures`].
    pub texture: u8,
    /// Whether the face takes the block's tint (a model face's `tintindex`).
    pub tinted: bool,
}

impl From<BlockId> for Part {
    fn from(block: BlockId) -> Self {
        Part {
            block,
            look: block.plant_look(),
            texture: 0,
            tinted: false,
        }
    }
}

/// How one face of a plant (or half a tall plant) looks: one of its textures, tinted by
/// its colour map if the face is tinted and the plant has one.
///
/// * `look`: The plant's look ([`BlockId::plant_look`]).
/// * `texture`: Which of its textures.
/// * `tinted`: Whether the face is tinted.
pub fn plant_look(look: &plants::PlantLook, texture: u8, tinted: bool) -> FaceLook {
    let id = TextureId::Plant(look.textures[texture as usize]);
    match look.colour {
        Some(colour) if tinted => FaceLook::tinted(id, colour),
        _ => FaceLook::plain(id),
    }
}

/// How a face looks, for a face that's part of `part`: [`plant_look`] for plants (from
/// the part's look), else [`face_look`].
pub fn part_look(part: Part, face: Face) -> Option<FaceLook> {
    let side = !matches!(face, Face::PosY | Face::NegY);
    match part.look {
        // Grass under snow: the snow's edge down its sides, in place of the grass's.
        None if part.texture == SNOWY_GRASS && side => {
            let look = face_look(part.block, face)?;
            Some(FaceLook {
                overlay: Some(TextureId::GrassSnowySide),
                decal: true,
                tint_overlay: false,
                ..look
            })
        }
        // Half of some tall plants has no model, so no textures: what [`face_look`] says
        // stands for it.
        Some(look) if usize::from(part.texture) < look.textures.len() => {
            Some(plant_look(look, part.texture, part.tinted))
        }
        _ => face_look(part.block, face),
    }
}

/// [`Part::texture`] of a grassy block with snow on it: its sides show the snow (TFC's
/// `snowy` grass).
pub const SNOWY_GRASS: u8 = 1;

/// The texture of a soil block without grass: its dirt, coarse dirt, clay or mud (the
/// sides of mud: see [`mud_end_texture`] for its top and bottom).
///
/// * `block`: Dirt, coarse dirt, clay or mud (grassy and duff blocks give their dirt or
///   clay's).
/// * `soil`: Which soil.
fn soil_texture(block: SoilBlock, soil: Soil) -> TextureId {
    match block.bare() {
        SoilBlock::CoarseDirt => TextureId::CoarseDirt(soil),
        SoilBlock::Clay => TextureId::Clay(soil),
        SoilBlock::Mud => TextureId::Mud(soil),
        SoilBlock::RootedDirt => TextureId::RootedDirt(soil),
        SoilBlock::MuddyRoots => TextureId::MuddyRootsSide(soil),
        _ => TextureId::Dirt(soil),
    }
}

/// The texture on the top and bottom of a soil's mud. TFC's fluvisol and podzol mud are
/// columns (`cube_column`) with their own end texture; every other soil's mud is the
/// same all round (`cube_all`).
///
/// * `soil`: Which soil.
fn mud_end_texture(soil: Soil) -> TextureId {
    match soil {
        Soil::Fluvisol => TextureId::FluvisolMudTop,
        Soil::Podzol => TextureId::PodzolMudTop,
        _ => TextureId::Mud(soil),
    }
}

/// The texture on the top and bottom of a soil's rooted dirt: like its mud, fluvisol's
/// and podzol's are columns with their own end texture, the rest the same all round.
///
/// * `soil`: Which soil.
fn rooted_dirt_end_texture(soil: Soil) -> TextureId {
    match soil {
        Soil::Fluvisol => TextureId::RootedFluvisolTop,
        Soil::Podzol => TextureId::RootedPodzolTop,
        _ => TextureId::RootedDirt(soil),
    }
}

/// How a face of a grassy block looks: grass is what's under it (dirt, clay or peat)
/// with the tinted grass top and a grass skirt down the sides (TFC's `grass_top`,
/// `grass_side` and `grass_bottom` models, which its grasses, clay grasses and peat grass
/// all use).
///
/// * `under`: The texture of what the grass grows on.
/// * `face`: Which face.
fn grass_look(under: TextureId, face: Face) -> FaceLook {
    match face {
        Face::PosY => FaceLook::tinted(TextureId::GrassTop, ColourMap::Grass),
        Face::NegY => FaceLook::plain(under),
        _ => FaceLook {
            base: under,
            overlay: Some(TextureId::GrassSideOverlay),
            decal: false,
            tint_base: false,
            tint_overlay: true,
            solid_far: false,
            colour: ColourMap::Grass,
        },
    }
}

/// How a face of duff or clay duff looks: the soil under it, with the litter on top and
/// its edge drawn over the sides, untinted (TFC's `duff_top`, `duff_side` and `duff_bottom`
/// models). TFC's snowy duff comes from the weather, so isn't drawn.
///
/// * `under`: The texture of the soil under the litter (dirt or clay).
/// * `face`: Which face.
fn duff_look(under: TextureId, face: Face) -> FaceLook {
    match face {
        Face::PosY => FaceLook::plain(TextureId::DuffTop),
        Face::NegY => FaceLook::plain(under),
        // A decal, drawn over the soil by its alpha (grass's overlay is a mask instead).
        _ => FaceLook::decal(under, TextureId::DuffSide),
    }
}

/// Looks up how a block's face should be textured.
///
/// Most blocks look the same on every face. Grass is the exception: the top is a
/// tinted grass texture, the bottom is plain dirt, and the four sides are dirt with
/// a tinted grass-skirt overlay. Ores are their rock's raw texture with the ore drawn
/// over it as a decal, as TFC's ore model does.
///
/// * `block`: The block the face belongs to.
/// * `face`: Which of the block's six faces.
///
/// Returns `None` for `Air`, which has no faces to draw.
#[allow(dead_code)]
pub fn face_look(block: BlockId, face: Face) -> Option<FaceLook> {
    Some(match block {
        BlockId::Air => return None,
        BlockId::Stone => FaceLook::plain(TextureId::Stone),
        BlockId::Soil(block, soil) if block.is_grassy() => {
            grass_look(soil_texture(block.without_grass(), soil), face)
        }
        BlockId::Soil(block @ (SoilBlock::Duff | SoilBlock::ClayDuff), soil) => {
            duff_look(soil_texture(block, soil), face)
        }
        BlockId::PeatGrass => grass_look(TextureId::Peat, face),
        BlockId::Peat => FaceLook::plain(TextureId::Peat),
        BlockId::Kaolin(kaolin) => match kaolin {
            Kaolin::Grass => grass_look(TextureId::KaolinUnderGrass, face),
            Kaolin::Red => FaceLook::plain(TextureId::RedKaolin),
            Kaolin::Pink => FaceLook::plain(TextureId::PinkKaolin),
            Kaolin::White => FaceLook::plain(TextureId::WhiteKaolin),
        },
        BlockId::Soil(SoilBlock::Mud, soil) if matches!(face, Face::PosY | Face::NegY) => {
            FaceLook::plain(mud_end_texture(soil))
        }
        BlockId::Soil(SoilBlock::RootedDirt, soil) if matches!(face, Face::PosY | Face::NegY) => {
            FaceLook::plain(rooted_dirt_end_texture(soil))
        }
        // A column (TFC's `cube_column`), standing up as worldgen places it.
        BlockId::Soil(SoilBlock::MuddyRoots, soil) => FaceLook::plain(match face {
            Face::PosY | Face::NegY => TextureId::MuddyRootsTop(soil),
            _ => TextureId::MuddyRootsSide(soil),
        }),
        BlockId::Soil(block, soil) => FaceLook::plain(soil_texture(block, soil)),
        BlockId::Lamp => FaceLook::plain(TextureId::Lamp),
        BlockId::Sand => FaceLook::plain(TextureId::Sand),
        BlockId::Gravel => FaceLook::plain(TextureId::Gravel),
        // As Minecraft's `LiquidBlockRenderer` draws water (TFC's river water too): the
        // still texture on top and underneath, the flowing one on the sides; a top
        // that flows (a river's) shows the flowing one, turned along the flow by the
        // shader.
        BlockId::Water(fluid) => match face {
            Face::PosY => FaceLook::water(fluid.flow() != worldgen::flow::Flow::None),
            Face::NegY => FaceLook::water(false),
            _ => FaceLook::water(true),
        },
        // Powder snow borrows the snow texture: see `BlockId::PowderSnow`.
        BlockId::Snow | BlockId::PowderSnow => FaceLook::plain(TextureId::Snow),
        BlockId::Ice | BlockId::FrozenWater => FaceLook::plain(TextureId::Ice),
        BlockId::SnowLayers(_) => FaceLook::plain(TextureId::Snow),
        BlockId::SeaIce => FaceLook::plain(TextureId::SeaIce),
        BlockId::HydrothermalVent => FaceLook::plain(match face {
            Face::PosY => TextureId::VentTop,
            _ => TextureId::VentSide,
        }),
        BlockId::YellowSand => FaceLook::plain(TextureId::YellowSand),
        BlockId::RedSand => FaceLook::plain(TextureId::RedSand),
        BlockId::BrownSand => FaceLook::plain(TextureId::BrownSand),
        BlockId::WhiteSand => FaceLook::plain(TextureId::WhiteSand),
        BlockId::PinkSand => FaceLook::plain(TextureId::PinkSand),
        BlockId::BlackSand => FaceLook::plain(TextureId::BlackSand),
        BlockId::GreenSand => FaceLook::plain(TextureId::GreenSand),
        // Sandstone uses its side texture on every face for now.
        BlockId::YellowSandstone => FaceLook::plain(TextureId::YellowSandstone),
        BlockId::RedSandstone => FaceLook::plain(TextureId::RedSandstone),
        BlockId::BrownSandstone => FaceLook::plain(TextureId::BrownSandstone),
        BlockId::WhiteSandstone => FaceLook::plain(TextureId::WhiteSandstone),
        BlockId::PinkSandstone => FaceLook::plain(TextureId::PinkSandstone),
        BlockId::BlackSandstone => FaceLook::plain(TextureId::BlackSandstone),
        BlockId::GreenSandstone => FaceLook::plain(TextureId::GreenSandstone),
        BlockId::DryMud => FaceLook::plain(TextureId::DryMud),
        BlockId::SaltedEarth => FaceLook::plain(TextureId::SaltedEarth),
        BlockId::TallGrass => FaceLook::tinted(TextureId::TallGrass, ColourMap::TallGrass),
        // Fountain grass has seed heads drawn untinted over its tinted blades, at every
        // height but the shortest (TFC's two-layer model).
        BlockId::ShortGrass(species, height) => {
            let blades =
                FaceLook::tinted(TextureId::ShortGrass(species, height), ColourMap::TallGrass);
            if species == GrassSpecies::FountainGrass && height != GrassHeight::Shortest {
                FaceLook {
                    overlay: Some(TextureId::FountainGrassSeeds),
                    decal: true,
                    ..blades
                }
            } else {
                blades
            }
        }
        BlockId::BituminousCoal => FaceLook::plain(TextureId::BituminousCoal),
        BlockId::Lignite => FaceLook::plain(TextureId::Lignite),
        // TFC draws its hardened rock with the raw rock's model.
        BlockId::Rock(rock, RockForm::Raw | RockForm::Hardened) => {
            FaceLook::plain(TextureId::RawRock(rock))
        }
        BlockId::Rock(rock, RockForm::Gravel) => FaceLook::plain(TextureId::RockGravel(rock)),
        // Only the igneous rocks have magma; worldgen makes no other, but a block of it can
        // be named, so it's drawn as the plain rock.
        BlockId::Rock(rock, RockForm::Magma) => FaceLook::plain(if Rock::IGNEOUS.contains(&rock) {
            TextureId::Magma(rock)
        } else {
            TextureId::RawRock(rock)
        }),
        // The mesher draws flowing water as river water going the way it runs: this is for
        // anything else that asks.
        BlockId::FlowingWater(..) => FaceLook::water(true),
        BlockId::Lava | BlockId::FlowingLava(_) => FaceLook::plain(TextureId::Lava(0)),
        BlockId::Obsidian => FaceLook::plain(TextureId::Obsidian),
        BlockId::Rock(rock, RockForm::Cobble) => FaceLook::plain(TextureId::Cobble(rock)),
        BlockId::Rock(rock, RockForm::MossyCobble | RockForm::MossyLoose(_)) => {
            FaceLook::plain(TextureId::MossyCobble(rock))
        }
        BlockId::Rock(rock, RockForm::Deposit(deposit)) => {
            FaceLook::decal(TextureId::RockGravel(rock), TextureId::Deposit(deposit))
        }
        BlockId::Rock(rock, RockForm::Ore(ore)) => {
            FaceLook::decal(TextureId::RawRock(rock), TextureId::Ore(ore))
        }
        BlockId::Rock(rock, RockForm::Spike(_) | RockForm::Loose(_)) => {
            FaceLook::plain(TextureId::RawRock(rock))
        }
        // TFC draws pinecones with the stick texture too.
        BlockId::Stick(_) | BlockId::Pinecone => FaceLook::plain(TextureId::Stick),
        BlockId::TreeRoots => FaceLook::plain(TextureId::TreeRoots),
        BlockId::SmallOre(metal) => FaceLook::plain(TextureId::SmallOre(metal)),
        BlockId::Calcite(_) => FaceLook::plain(TextureId::Calcite),
        // TFC draws icicles with the ice texture.
        BlockId::Icicle(_) => FaceLook::plain(TextureId::Ice),
        // A log shows its rings on the two faces its axis points through.
        BlockId::Wood(wood, WoodPart::Log(axis)) => {
            let end = matches!(
                (axis, face),
                (Axis::X, Face::PosX | Face::NegX)
                    | (Axis::Y, Face::PosY | Face::NegY)
                    | (Axis::Z, Face::PosZ | Face::NegZ)
            );
            FaceLook::plain(if end {
                TextureId::LogTop(wood)
            } else {
                TextureId::LogSide(wood)
            })
        }
        BlockId::Wood(wood, WoodPart::Bark) => FaceLook::plain(TextureId::LogSide(wood)),
        // Grayscale, coloured from TFC's foliage maps: evergreen for conifers, seasonal
        // (in the species' own autumn colours) for the rest.
        // Fallen leaves are the same leaves, lying on the ground.
        BlockId::Wood(wood, WoodPart::Leaves) | BlockId::FallenLeaves(wood, _) => {
            let colour = if wood.is_conifer() {
                ColourMap::Evergreen
            } else {
                ColourMap::Seasonal(wood.autumn_index())
            };
            FaceLook {
                solid_far: true,
                ..FaceLook::tinted(TextureId::Leaves(wood), colour)
            }
        }
        // Bark all round: TFC puts the rings on a twig's ends, but here a twig turns
        // randomly and its faces can't follow.
        BlockId::Wood(wood, WoodPart::Twig) => FaceLook::plain(TextureId::LogSide(wood)),
        // A plant's faces each pick their own texture (see `part_look`); this is its
        // first, untinted. One half of a tall plant can draw nothing at all, the other
        // drawing both cells (a tall grass from its lower half, cordgrass from its
        // upper): then it's the other half's first.
        BlockId::Plant(plant) => plant_look(plants::look(plant), 0, false),
        BlockId::TallPlant(plant, half) => {
            use worldgen::plants::Half;
            let look = plants::tall_look(plant, half);
            if look.textures.is_empty() {
                let other = match half {
                    Half::Lower => Half::Upper,
                    Half::Upper => Half::Lower,
                };
                plant_look(plants::tall_look(plant, other), 0, false)
            } else {
                plant_look(look, 0, false)
            }
        }
        BlockId::Krummholz(wood, tip) | BlockId::SnowyKrummholz(wood, tip) => {
            plant_look(plants::krummholz_look(wood, tip), 0, false)
        }
        // A crop's ripe look, its upper half's a tall crop's lower half's when it has
        // none of its own.
        BlockId::Crop(crop, half) => {
            let look = &plants::crop_looks(crop, half)[1];
            if look.textures.is_empty() {
                plant_look(
                    &plants::crop_looks(crop, worldgen::plants::Half::Lower)[1],
                    0,
                    false,
                )
            } else {
                plant_look(look, 0, false)
            }
        }
        // A bush in fruit, at its biggest whatever its stage; a cane shows its bush.
        BlockId::FruitBranch(tree, _) => plant_look(&plants::fruit_branch_looks(tree)[0], 0, false),
        BlockId::FruitLeaves(tree) => plant_look(
            &plants::fruit_leaves_looks(tree)[plants::FruitLifecycle::Healthy as usize],
            0,
            false,
        ),
        BlockId::Banana(stage) => plant_look(
            &plants::banana_looks(stage)[plants::FruitLifecycle::Healthy as usize],
            0,
            false,
        ),
        BlockId::BerryBush(bush, _) | BlockId::Cane(bush, _) => plant_look(
            &plants::bush_looks(bush, 2)[plants::FruitLifecycle::Fruiting as usize],
            0,
            false,
        ),
        BlockId::Kelp(kelp, part) => plant_look(plants::kelp_look(kelp, part), 0, false),
        BlockId::ColumnPlant(plant, part) => plant_look(plants::column_look(plant, part), 0, false),
        BlockId::Groundcover(item) => plant_look(plants::groundcover_look(item), 0, false),
        BlockId::Coral(coral, form) => plant_look(plants::coral_look(coral, form), 0, false),
        BlockId::CoralBlock(coral) => {
            FaceLook::plain(TextureId::Plant(plants::coral_block_texture(coral)))
        }
        // Plants drawn in parts: their first part's first texture (every part has one).
        BlockId::Creeping(..)
        | BlockId::Rotatable(..)
        | BlockId::GiantKelp(_)
        | BlockId::GiantKelpFlower(..)
        | BlockId::Vines(_)
        | BlockId::Saguaro(_) => {
            let crate::blocks::Model::Parts(parts) = block.model() else {
                unreachable!("these are drawn in parts");
            };
            // Jungle vines have no part underneath: the first part with a texture.
            let look = parts
                .open
                .iter()
                .find(|look| !look.textures.is_empty())
                .expect("a plant drawn in parts has a textured part");
            plant_look(look, 0, false)
        }
        BlockId::Bamboo(kind, leaves) => plant_look(plants::bamboo_look(kind, leaves), 0, false),
        BlockId::SaguaroFruit => plant_look(plants::saguaro_fruit_look(), 0, false),
    })
}

/// The flow a block's faces carry in their flags ([`FLAG_FLOW_SHIFT`]): river water's
/// flow, as its index; 16 (none) for anything else.
///
/// * `block`: The block the face belongs to.
fn flow(block: BlockId) -> u32 {
    let flow = match block {
        BlockId::Water(fluid) => fluid.flow(),
        _ => worldgen::flow::Flow::None,
    };
    flow as u32
}

/// Converts a light level from 0.0..=15.0 to a `Unorm8` byte (0..=255).
///
/// Rounded to the nearest byte, since smoothed light is fractional. Whole levels
/// land exactly on `level * 17`, because 17 divides 255.
///
/// * `level`: The light level, from `0.0` (dark) to `MAX_LIGHT` (full).
fn level_byte(level: f32) -> u8 {
    (level / MAX_LIGHT as f32 * 255.0).round() as u8
}

/// Builds one mesh vertex, packing a face corner's material and lighting into the
/// GPU vertex format.
///
/// The material comes from [`face_look`]: texture layers, the tint colour, and flag
/// bits (see the `FLAG_*` constants) along with the face index. The lighting is
/// packed into four `Unorm8` channels, which the shader reads as 0..1:
///
/// | channel | contents                     |
/// |---------|------------------------------|
/// | `x`     | sky light, scaled to 0..=255 |
/// | `y`     | block light, likewise        |
/// | `z`     | ambient occlusion, `ao * 85` |
/// | `w`     | unused                       |
///
/// * `position`: The corner's position, relative to its chunk.
/// * `face`: Which face of the block the corner belongs to.
/// * `uv`: The corner's texture coordinates.
/// * `part`: What the face is part of: its block (a `BlockId` converts), and for a
///   plant, which texture.
/// * `light`: The smoothed light and ambient occlusion at this corner.
/// * `climate`: The climate at this corner, which the shader colours tinted textures
///   by. Stored in the vertex's `climate`: temperature (°C), rainfall (mm), rain
///   variance (-1 to 1).
///
/// Returns the finished vertex.
///
/// # Panics
///
/// Panics if the block is `Air`: the mesher never emits faces for it. In debug builds
/// it also panics if `light.ao` is above 3, or `light.block` or `light.sky` is
/// outside `0.0..=MAX_LIGHT`.
pub fn make_vertex(
    position: [f32; 3],
    face: Face,
    uv: [f32; 2],
    part: impl Into<Part>,
    light: CornerLight,
    climate: ColumnClimate,
) -> Vertex {
    debug_assert!(light.ao <= 3);
    debug_assert!((0.0..=MAX_LIGHT as f32).contains(&light.block));
    debug_assert!((0.0..=MAX_LIGHT as f32).contains(&light.sky));
    let part = part.into();
    let look = part_look(part, face).expect("the mesher never asks for faces of air");
    let mut flags = 0;
    if look.tint_base {
        flags |= FLAG_TINT_BASE;
    }
    if look.tint_overlay {
        flags |= FLAG_TINT_OVERLAY;
    }
    if look.overlay.is_some() {
        flags |= if look.decal {
            FLAG_DECAL
        } else {
            FLAG_HAS_OVERLAY
        };
    }
    if look.solid_far {
        flags |= FLAG_SOLID_FAR;
    }
    flags |= (face as u32) << FLAG_FACE_SHIFT;
    flags |= look.colour.index() << FLAG_COLOUR_SHIFT;
    flags |= flow(part.block) << FLAG_FLOW_SHIFT;
    flags |= match look.base {
        TextureId::WaterStill(_) => WATER_STILL,
        TextureId::WaterFlow(_) => WATER_FLOWING,
        TextureId::Lava(_) => WATER_LAVA,
        _ => 0,
    } << FLAG_WATER_SHIFT;
    if matches!(
        part.block,
        BlockId::Water(Fluid::Spring) | BlockId::FlowingWater(Fluid::Spring, _)
    ) {
        flags |= FLAG_SPRING;
    }
    if let ColourMap::Seasonal(row) = look.colour {
        flags |= (row as u32) << FLAG_AUTUMN_SHIFT;
    }

    Vertex::new(
        position,
        uv,
        look.base.layer(),
        look.overlay.unwrap_or(look.base).layer(),
        // The year's averages: the shader works out this month's from them.
        [
            climate.temperature,
            climate.rainfall,
            climate.rain_variance,
            climate.base_groundwater,
        ],
        flags,
        // [sky, block, ao, unused], each a Unorm8.
        [
            level_byte(light.sky),
            level_byte(light.block),
            light.ao * 85,
            0,
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const MILD: ColumnClimate = ColumnClimate::MILD;

    #[test]
    fn a_plant_face_shows_its_own_texture_and_tint() {
        // Kangaroo paw mixes tinted and untinted planes (TFC's mixed_cross).
        use worldgen::plants::Plant;
        let plant = Plant::KangarooPaw;
        let look = plants::look(plant);
        assert!(look.colour.is_some());
        let tinted = plant_look(look, 0, true);
        assert!(tinted.tint_base);
        assert_eq!(tinted.base, TextureId::Plant(look.textures[0]));
        assert!(!plant_look(look, 0, false).tint_base);
        // An untinted plant ignores the face's tint.
        assert!(!plant_look(plants::look(Plant::Poppy), 0, true).tint_base);
        let v = make_vertex(
            [0.0; 3],
            Face::PosY,
            [0.0; 2],
            Part {
                block: BlockId::Plant(plant),
                look: Some(look),
                texture: 1,
                tinted: false,
            },
            LIT,
            MILD,
        );
        assert_eq!(v.layer(), TextureId::Plant(look.textures[1]).layer());
    }

    #[test]
    fn river_water_carries_its_flow_and_nothing_else_does() {
        use worldgen::{flow::Flow, fluid::Fluid};
        let flow_of = |block| {
            let v = make_vertex([0.0; 3], Face::PosY, [0.0; 2], block, LIT, MILD);
            (v.flags >> FLAG_FLOW_SHIFT) & 31
        };
        assert_eq!(
            flow_of(BlockId::Water(Fluid::River(Flow::Sw))),
            Flow::Sw as u32
        );
        assert_eq!(flow_of(BlockId::Water(Fluid::River(Flow::E))), 0);
        assert_eq!(flow_of(BlockId::Water(Fluid::Fresh)), 16);
        assert_eq!(flow_of(BlockId::Stone), 16);
    }

    #[test]
    fn water_shows_still_frames_on_top_and_flowing_ones_on_its_sides() {
        use worldgen::{flow::Flow, fluid::Fluid};
        let water_of = |block, face| {
            let v = make_vertex([0.0; 3], face, [0.0; 2], block, LIT, MILD);
            assert_eq!(v.flags & FLAG_TINT_BASE, FLAG_TINT_BASE, "water is tinted");
            (v.flags >> FLAG_WATER_SHIFT) & 3
        };
        let lake = BlockId::Water(Fluid::Fresh);
        let river = BlockId::Water(Fluid::River(Flow::N));
        assert_eq!(water_of(lake, Face::PosY), WATER_STILL);
        assert_eq!(water_of(lake, Face::NegY), WATER_STILL);
        assert_eq!(water_of(lake, Face::PosX), WATER_FLOWING);
        assert_eq!(water_of(river, Face::PosY), WATER_FLOWING);
        assert_eq!(water_of(river, Face::NegY), WATER_STILL);
        let stone = make_vertex([0.0; 3], Face::PosY, [0.0; 2], BlockId::Stone, LIT, MILD);
        assert_eq!((stone.flags >> FLAG_WATER_SHIFT) & 3, 0);
    }

    #[test]
    fn the_shader_knows_the_water_animations_by_the_same_numbers() {
        let shader = include_str!("../render/shaders/block.wgsl");
        for line in [
            format!("const FLAG_WATER_SHIFT: u32 = {FLAG_WATER_SHIFT}u;"),
            format!("const WATER_STILL: u32 = {WATER_STILL}u;"),
            format!("const WATER_FLOWING: u32 = {WATER_FLOWING}u;"),
            format!("const WATER_LAVA: u32 = {WATER_LAVA}u;"),
            format!("const FLAG_SPRING: u32 = {FLAG_SPRING}u;"),
        ] {
            assert!(shader.contains(&line), "block.wgsl should have `{line}`");
        }
    }

    #[test]
    fn air_has_no_look() {
        for face in Face::ALL {
            assert!(face_look(BlockId::Air, face).is_none());
        }
    }

    #[test]
    fn grass_top_is_tinted_and_bottom_is_plain_dirt() {
        let top = face_look(BlockId::GRASS, Face::PosY).unwrap();
        assert_eq!(top.base, TextureId::GrassTop);
        assert!(top.tint_base);

        let bottom = face_look(BlockId::GRASS, Face::NegY).unwrap();
        assert_eq!(bottom.base, TextureId::Dirt(Soil::Entisol));
        assert!(!bottom.tint_base && bottom.overlay.is_none());
    }

    #[test]
    fn each_soil_block_shows_its_own_soils_texture() {
        for soil in Soil::ALL {
            for (block, texture) in [
                (SoilBlock::Dirt, TextureId::Dirt(soil)),
                (SoilBlock::CoarseDirt, TextureId::CoarseDirt(soil)),
                (SoilBlock::Clay, TextureId::Clay(soil)),
                (SoilBlock::Mud, TextureId::Mud(soil)),
            ] {
                let look = face_look(BlockId::Soil(block, soil), Face::PosX).unwrap();
                assert_eq!(look.base, texture);
                assert!(
                    look.overlay.is_none() && !look.tint_base,
                    "{block:?} {soil:?}"
                );
            }
            // Grass and clay grass show their dirt and clay under the grass skirt.
            let side = |block| face_look(BlockId::Soil(block, soil), Face::NegZ).unwrap();
            assert_eq!(side(SoilBlock::Grass).base, TextureId::Dirt(soil));
            assert_eq!(side(SoilBlock::ClayGrass).base, TextureId::Clay(soil));
            assert!(side(SoilBlock::ClayGrass).overlay.is_some());
        }
    }

    #[test]
    fn duff_is_litter_over_its_soil() {
        for soil in Soil::ALL {
            let look = |block, face| face_look(BlockId::Soil(block, soil), face).unwrap();
            for (block, under) in [
                (SoilBlock::Duff, TextureId::Dirt(soil)),
                (SoilBlock::ClayDuff, TextureId::Clay(soil)),
            ] {
                let top = look(block, Face::PosY);
                assert_eq!((top.base, top.overlay), (TextureId::DuffTop, None));
                assert_eq!(look(block, Face::NegY).base, under);
                let side = look(block, Face::PosX);
                assert_eq!(side.base, under);
                assert_eq!(side.overlay, Some(TextureId::DuffSide));
                assert!(side.decal, "the litter's edge is drawn by its alpha");
                assert!(!side.tint_base && !side.tint_overlay && !top.tint_base);
            }
        }
    }

    #[test]
    fn rooted_dirt_is_its_own_texture_and_muddy_roots_a_column() {
        for soil in Soil::ALL {
            let look = |block, face| face_look(BlockId::Soil(block, soil), face).unwrap();
            assert_eq!(
                look(SoilBlock::RootedDirt, Face::PosX).base,
                TextureId::RootedDirt(soil)
            );
            let end = look(SoilBlock::RootedDirt, Face::PosY).base;
            match soil {
                Soil::Fluvisol => assert_eq!(end, TextureId::RootedFluvisolTop),
                Soil::Podzol => assert_eq!(end, TextureId::RootedPodzolTop),
                _ => assert_eq!(end, TextureId::RootedDirt(soil)),
            }
            for face in [Face::PosY, Face::NegY] {
                let top = look(SoilBlock::MuddyRoots, face);
                assert_eq!(top.base, TextureId::MuddyRootsTop(soil));
            }
            let side = look(SoilBlock::MuddyRoots, Face::NegZ);
            assert_eq!(
                (side.base, side.overlay),
                (TextureId::MuddyRootsSide(soil), None)
            );
        }
    }

    #[test]
    fn tree_roots_are_a_see_through_cube_that_holds_water() {
        let roots = BlockId::TreeRoots;
        assert_eq!(
            roots.render_layer(),
            Some(crate::blocks::RenderLayer::Cutout)
        );
        assert!(matches!(roots.model(), crate::blocks::Model::Cube));
        assert!(roots.can_hold_fluid() && !roots.is_opaque());
        assert_eq!(
            face_look(roots, Face::PosY).unwrap().base,
            TextureId::TreeRoots
        );
    }

    #[test]
    fn peat_grass_is_grass_over_peat() {
        let look = |face| face_look(BlockId::PeatGrass, face).unwrap();
        let top = look(Face::PosY);
        assert_eq!(top.base, TextureId::GrassTop);
        assert!(top.tint_base);
        assert_eq!(look(Face::NegY).base, TextureId::Peat);
        let side = look(Face::PosX);
        assert_eq!(side.base, TextureId::Peat);
        assert_eq!(side.overlay, Some(TextureId::GrassSideOverlay));
        assert!(side.tint_overlay && !side.tint_base);
        assert_eq!(
            face_look(BlockId::Peat, Face::PosY).unwrap().base,
            TextureId::Peat
        );
    }

    #[test]
    fn fluvisol_and_podzol_mud_have_their_own_ends() {
        let look = |soil, face| {
            face_look(BlockId::Soil(SoilBlock::Mud, soil), face)
                .unwrap()
                .base
        };
        for face in [Face::PosY, Face::NegY] {
            assert_eq!(look(Soil::Fluvisol, face), TextureId::FluvisolMudTop);
            assert_eq!(look(Soil::Podzol, face), TextureId::PodzolMudTop);
            assert_eq!(look(Soil::Oxisol, face), TextureId::Mud(Soil::Oxisol));
        }
        assert_eq!(
            look(Soil::Fluvisol, Face::PosX),
            TextureId::Mud(Soil::Fluvisol)
        );
        assert_eq!(look(Soil::Podzol, Face::NegZ), TextureId::Mud(Soil::Podzol));
    }

    #[test]
    fn grass_sides_tint_only_the_overlay() {
        for face in [Face::PosX, Face::NegX, Face::PosZ, Face::NegZ] {
            let look = face_look(BlockId::GRASS, face).unwrap();
            assert!(look.overlay.is_some());
            assert!(look.tint_overlay && !look.tint_base);
        }
    }

    #[test]
    fn a_bare_block_as_a_part_has_a_look_too() {
        // As the particles ask: a tall plant's empty half used to index out of bounds.
        for block in BlockId::all().filter(|&b| b != BlockId::Air) {
            assert!(part_look(block.into(), Face::PosY).is_some(), "{block:?}");
        }
    }

    #[test]
    fn every_block_but_air_has_a_look_for_every_face() {
        for block in BlockId::all().filter(|&b| b != BlockId::Air) {
            for face in Face::ALL {
                assert!(face_look(block, face).is_some(), "{block:?} {face:?}");
            }
        }
    }

    #[test]
    fn a_small_ore_piece_shows_its_metals_texture_untinted() {
        use worldgen::ore::Metal;
        for metal in Metal::ALL {
            let look = face_look(BlockId::SmallOre(metal), Face::PosY).unwrap();
            assert_eq!(look.base, TextureId::SmallOre(metal));
            assert!(look.overlay.is_none() && !look.tint_base, "{metal:?}");
        }
    }

    #[test]
    fn a_rock_shows_its_own_texture_untinted() {
        use worldgen::rock::Rock;
        for (form, texture) in [
            (RockForm::Raw, TextureId::RawRock(Rock::Granite)),
            (RockForm::Hardened, TextureId::RawRock(Rock::Granite)),
            (RockForm::Gravel, TextureId::RockGravel(Rock::Granite)),
            (RockForm::Cobble, TextureId::Cobble(Rock::Granite)),
            (RockForm::MossyCobble, TextureId::MossyCobble(Rock::Granite)),
        ] {
            let block = BlockId::Rock(Rock::Granite, form);
            for face in Face::ALL {
                let look = face_look(block, face).unwrap();
                assert_eq!(look.base, texture);
                assert!(
                    look.overlay.is_none() && !look.tint_base,
                    "{block:?} {face:?}"
                );
            }
        }
    }

    #[test]
    fn lava_is_animated_and_magma_shows_its_rocks_own_if_it_has_one() {
        use worldgen::rock::Rock;
        let look = |block| face_look(block, Face::PosY).unwrap();
        let lava = look(BlockId::Lava);
        assert_eq!(lava.base, TextureId::Lava(0));
        assert!(!lava.tint_base);
        let magma = |rock| look(BlockId::Rock(rock, RockForm::Magma)).base;
        assert_eq!(magma(Rock::Basalt), TextureId::Magma(Rock::Basalt));
        assert_eq!(magma(Rock::Chalk), TextureId::RawRock(Rock::Chalk));
    }

    #[test]
    fn a_deposit_is_its_rocks_gravel_with_the_metals_specks_over_it() {
        use worldgen::{ore::Deposit, rock::Rock};
        for deposit in Deposit::ALL {
            let block = BlockId::Rock(Rock::Shale, RockForm::Deposit(deposit));
            let look = face_look(block, Face::PosX).unwrap();
            assert_eq!(look.base, TextureId::RockGravel(Rock::Shale));
            assert_eq!(look.overlay, Some(TextureId::Deposit(deposit)));
            assert!(look.decal);
        }
    }

    #[test]
    fn kaolin_grass_is_grass_over_its_own_clay() {
        let look = |face| face_look(BlockId::Kaolin(Kaolin::Grass), face).unwrap();
        assert_eq!(look(Face::PosY).base, TextureId::GrassTop);
        assert_eq!(look(Face::NegY).base, TextureId::KaolinUnderGrass);
        assert_eq!(look(Face::PosX).overlay, Some(TextureId::GrassSideOverlay));
        let red = face_look(BlockId::Kaolin(Kaolin::Red), Face::PosY).unwrap();
        assert_eq!(red.base, TextureId::RedKaolin);
    }

    #[test]
    fn an_ore_is_its_rock_with_the_ore_drawn_over_it() {
        use worldgen::ore::{Grade, Metal, Ore};
        use worldgen::rock::Rock;
        let ore = Ore::Graded(Metal::Hematite, Grade::Rich);
        let block = BlockId::Rock(Rock::Basalt, RockForm::Ore(ore));
        for face in Face::ALL {
            let look = face_look(block, face).unwrap();
            assert_eq!(look.base, TextureId::RawRock(Rock::Basalt));
            assert_eq!(look.overlay, Some(TextureId::Ore(ore)));
            assert!(look.decal && !look.tint_base && !look.tint_overlay);
        }
        let v = make_vertex([0.0; 3], Face::PosX, [0.0; 2], block, LIT, MILD);
        assert_eq!(v.flags & 0b1111, FLAG_DECAL, "a decal, not the grass mask");
        assert_eq!(v.layer(), TextureId::RawRock(Rock::Basalt).layer());
        assert_eq!(v.overlay_layer(), TextureId::Ore(ore).layer());
    }

    #[test]
    fn tall_grass_is_tinted_like_the_grass_top() {
        let look = face_look(BlockId::TallGrass, Face::PosY).unwrap();
        assert_eq!(look.base, TextureId::TallGrass);
        assert!(look.tint_base);
    }

    #[test]
    fn logs_show_their_rings_on_the_ends_their_axis_points_through() {
        use worldgen::wood::Wood;
        let log = |axis| BlockId::Wood(Wood::Oak, WoodPart::Log(axis));
        let base = |block, face| face_look(block, face).unwrap().base;
        assert_eq!(base(log(Axis::Y), Face::PosY), TextureId::LogTop(Wood::Oak));
        assert_eq!(
            base(log(Axis::Y), Face::PosX),
            TextureId::LogSide(Wood::Oak)
        );
        assert_eq!(base(log(Axis::X), Face::NegX), TextureId::LogTop(Wood::Oak));
        assert_eq!(
            base(log(Axis::X), Face::PosY),
            TextureId::LogSide(Wood::Oak)
        );
        assert_eq!(base(log(Axis::Z), Face::PosZ), TextureId::LogTop(Wood::Oak));
        let leaves = face_look(BlockId::Wood(Wood::Pine, WoodPart::Leaves), Face::PosY).unwrap();
        assert_eq!(
            (leaves.base, leaves.tint_base),
            (TextureId::Leaves(Wood::Pine), true)
        );
        assert!(leaves.solid_far, "leaves go solid at a distance");
        assert_eq!(leaves.colour, ColourMap::Evergreen, "pine is a conifer");
        let maple = face_look(BlockId::Wood(Wood::Maple, WoodPart::Leaves), Face::PosX).unwrap();
        assert_eq!(
            maple.colour,
            ColourMap::Seasonal(Wood::Maple.autumn_index())
        );
        let v = make_vertex(
            [0.0; 3],
            Face::PosY,
            [0.0; 2],
            BlockId::Wood(Wood::Pine, WoodPart::Leaves),
            CornerLight {
                ao: 3,
                block: 0.0,
                sky: 15.0,
            },
            MILD,
        );
        assert_eq!(v.flags & FLAG_SOLID_FAR, FLAG_SOLID_FAR);
        assert!(!face_look(log(Axis::Y), Face::PosY).unwrap().solid_far);
    }

    #[test]
    fn vertices_carry_their_climate_and_colour_map() {
        use worldgen::wood::Wood;
        let climate = ColumnClimate {
            temperature: -3.5,
            rainfall: 410.0,
            rain_variance: -0.25,
            base_groundwater: 120.0,
        };
        let light = CornerLight {
            ao: 3,
            block: 0.0,
            sky: 15.0,
        };
        let birch = make_vertex(
            [0.0; 3],
            Face::NegZ,
            [0.0; 2],
            BlockId::Wood(Wood::Birch, WoodPart::Leaves),
            light,
            climate,
        );
        let [t, r, v, base] = birch.climate();
        assert!((base - 120.0).abs() <= 1.0, "{base}");
        assert!(
            (t + 3.5).abs() < 0.2 && (r - 410.0).abs() < 1.0 && (v + 0.25).abs() < 0.01,
            "{:?}",
            birch.climate()
        );
        assert_eq!((birch.flags >> FLAG_COLOUR_SHIFT) & 3, 3, "seasonal");
        assert_eq!(
            (birch.flags >> FLAG_AUTUMN_SHIFT) & 255,
            145,
            "birch's autumn row"
        );
        assert_eq!(
            (birch.flags >> FLAG_FACE_SHIFT) & 7,
            Face::NegZ as u32,
            "the face survives"
        );
        let tuft = make_vertex(
            [0.0; 3],
            Face::PosY,
            [0.0; 2],
            BlockId::TallGrass,
            light,
            climate,
        );
        assert_eq!((tuft.flags >> FLAG_COLOUR_SHIFT) & 3, 1);
        assert_eq!(tuft.flags >> FLAG_AUTUMN_SHIFT, 0);
    }

    #[test]
    fn face_index_matches_position_in_all() {
        // The shader's brightness table is indexed by this, in this order.
        for (i, face) in Face::ALL.iter().enumerate() {
            assert_eq!(*face as u32, i as u32);
        }
    }

    // The shader reads `flags` bit by bit, so the layout itself is part of the contract.
    #[test]
    fn flag_bits_are_distinct_and_below_the_face_index() {
        let flags = [
            FLAG_TINT_BASE,
            FLAG_TINT_OVERLAY,
            FLAG_HAS_OVERLAY,
            FLAG_DECAL,
            FLAG_SOLID_FAR,
        ];
        for (i, a) in flags.iter().enumerate() {
            assert_eq!(a.count_ones(), 1, "flag {a} should be a single bit");
            assert!(
                *a < 1 << FLAG_FACE_SHIFT,
                "flag {a} overlaps the face index"
            );
            for b in &flags[i + 1..] {
                assert_eq!(a & b, 0, "flags {a} and {b} share a bit");
            }
        }
        assert!(
            Face::ALL.len() <= 8,
            "the face index only has 3 bits (the shader masks with & 7)"
        );
    }

    const LIT: CornerLight = CornerLight {
        ao: 3,
        block: 0.0,
        sky: 0.0,
    };

    fn light(ao: u8, block: f32, sky: f32) -> CornerLight {
        CornerLight { ao, block, sky }
    }

    fn vertex_with(light: CornerLight) -> Vertex {
        make_vertex([0.0; 3], Face::PosY, [0.0; 2], BlockId::Stone, light, MILD)
    }

    #[test]
    fn make_vertex_packs_the_face_without_disturbing_material_flags() {
        let v = make_vertex([0.0; 3], Face::PosY, [0.0; 2], BlockId::GRASS, LIT, MILD);
        assert_eq!(v.flags & 0b1111, FLAG_TINT_BASE); // grass top: tinted base
        assert_eq!((v.flags >> FLAG_FACE_SHIFT) & 0b111, Face::PosY as u32);
    }

    #[test]
    fn every_face_survives_the_round_trip_through_flags() {
        for face in Face::ALL {
            let v = make_vertex([0.0; 3], face, [0.0; 2], BlockId::GRASS, LIT, MILD);
            assert_eq!(
                (v.flags >> FLAG_FACE_SHIFT) & 0b111,
                face as u32,
                "{face:?}"
            );
        }
    }

    #[test]
    fn grass_side_vertex_has_a_tinted_overlay_on_dirt() {
        let v = make_vertex([0.0; 3], Face::PosX, [0.0; 2], BlockId::GRASS, LIT, MILD);
        assert_eq!(v.flags & 0b1111, FLAG_TINT_OVERLAY | FLAG_HAS_OVERLAY);
        assert_eq!(v.layer(), TextureId::Dirt(Soil::Entisol).layer());
        assert_eq!(v.overlay_layer(), TextureId::GrassSideOverlay.layer());
    }

    #[test]
    fn plain_block_vertex_has_no_flags_and_reuses_its_base_as_overlay() {
        let v = make_vertex(
            [1.0, 2.0, 3.0],
            Face::NegZ,
            [0.5, 1.0],
            BlockId::Stone,
            LIT,
            MILD,
        );
        assert_eq!(v.flags & 0b1111, 0);
        assert_eq!(v.layer(), TextureId::Stone.layer());
        assert_eq!(
            v.overlay_layer(),
            v.layer(),
            "no overlay: the shader samples the base twice"
        );
        assert_eq!(
            (v.position(), v.uv()),
            ([1.0, 2.0, 3.0], [0.5, 1.0]),
            "passed through (packed, but these are exact)"
        );
    }

    #[test]
    #[should_panic(expected = "never asks for faces of air")]
    fn make_vertex_refuses_air() {
        make_vertex([0.0; 3], Face::PosY, [0.0; 2], BlockId::Air, LIT, MILD);
    }

    // The shader reads these bytes as 0..1, so the scale factors are part of the contract.
    #[test]
    fn make_vertex_scales_every_channel_to_the_full_byte_range() {
        let dark = vertex_with(light(0, 0.0, 0.0));
        assert_eq!(dark.light, [0, 0, 0, 0]);

        let bright = vertex_with(light(3, 15.0, 15.0));
        assert_eq!(bright.light, [255, 255, 255, 0]);
    }

    #[test]
    fn make_vertex_keeps_sky_block_and_ao_in_their_own_channels() {
        let v = vertex_with(light(2, 9.0, 4.0));
        assert_eq!(v.light[0], 4 * 17); // sky light: channel x
        assert_eq!(v.light[1], 9 * 17); // block light: channel y
        assert_eq!(v.light[2], 2 * 85); // ao: channel z
        assert_eq!(v.light[3], 0); // unused
    }

    #[test]
    fn every_whole_light_level_maps_to_exactly_level_times_17() {
        // 17 divides 255, so whole levels land exactly on a byte and come out of
        // the shader as n / 15.
        for level in 0..=MAX_LIGHT {
            let v = vertex_with(light(3, level as f32, level as f32));
            assert_eq!(v.light[0], level * 17, "sky level {level}");
            assert_eq!(v.light[1], level * 17, "block level {level}");
        }
    }

    #[test]
    fn fractional_light_rounds_to_the_nearest_byte() {
        let v = vertex_with(light(3, 7.5, 7.5));
        assert_eq!(v.light[0], 128); // 127.5 -> 128
        assert_eq!(v.light[1], 128);

        let v = vertex_with(light(3, 0.02, 0.02));
        assert_eq!(v.light[0], 0); // below half a step
        assert_eq!(v.light[1], 0);
    }

    #[test]
    fn brighter_light_never_packs_to_a_smaller_byte() {
        let mut previous = (0, 0);
        for step in 0..=150 {
            let level = step as f32 / 10.0; // 0.0, 0.1, ... 15.0
            let v = vertex_with(light(3, level, level));
            assert!(v.light[0] >= previous.0, "sky level {level}");
            assert!(v.light[1] >= previous.1, "block level {level}");
            previous = (v.light[0], v.light[1]);
        }
    }
    #[test]
    fn only_spring_water_is_marked_for_its_own_colour() {
        let flags = |block: BlockId| {
            make_vertex(
                [0.0; 3],
                Face::PosY,
                [0.0; 2],
                block,
                CornerLight {
                    ao: 3,
                    block: 0.0,
                    sky: 15.0,
                },
                MILD,
            )
            .flags
                & FLAG_SPRING
        };
        assert_ne!(flags(BlockId::Water(Fluid::Spring)), 0);
        assert_ne!(flags(BlockId::FlowingWater(Fluid::Spring, 3)), 0);
        assert_eq!(flags(BlockId::Water(Fluid::Fresh)), 0);
        assert_eq!(flags(BlockId::Water(Fluid::Salt)), 0);
    }
}
