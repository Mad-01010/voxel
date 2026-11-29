use crate::world::chunk::BlockId;
use crate::world::light::MAX_LIGHT;
use crate::meshing::mesh::Face;
use crate::meshing::mesher::CornerLight;
use crate::blocks::plants;
use crate::render::texture::TextureId;
use crate::render::vertex::Vertex;
use worldgen::{
    plants::{GrassHeight, GrassSpecies, Plant},
    rock::RockForm,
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
/// How far a seasonal tree's autumn row (0 to 255) is shifted up in `Vertex::flags`.
/// The shader reads it back as `(flags >> FLAG_AUTUMN_SHIFT) & 255`.
pub const FLAG_AUTUMN_SHIFT: u32 = 16;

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
}

/// What a face is part of: its block, and for a block drawn with several textures (a
/// plant), which of them the face shows and whether it's tinted. Every other block
/// picks its texture by face alone, so a plain `BlockId` converts with texture 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub block: BlockId,
    /// Which of the block's textures: for a plant, an index into its
    /// [`plants::PlantLook::textures`].
    pub texture: u8,
    /// Whether the face takes the block's tint (a model face's `tintindex`).
    pub tinted: bool,
}

impl From<BlockId> for Part {
    fn from(block: BlockId) -> Self {
        Part {
            block,
            texture: 0,
            tinted: false,
        }
    }
}

/// How one face of a plant looks: one of its textures, tinted by its colour map if the
/// face is tinted and the plant has one.
///
/// * `plant`: The plant.
/// * `texture`: Which of its textures.
/// * `tinted`: Whether the face is tinted.
pub fn plant_look(plant: Plant, texture: u8, tinted: bool) -> FaceLook {
    let look = plants::look(plant);
    let id = TextureId::Plant(look.textures[texture as usize]);
    match look.colour {
        Some(colour) if tinted => FaceLook::tinted(id, colour),
        _ => FaceLook::plain(id),
    }
}

/// How a face looks, for a face that's part of `part`: [`plant_look`] for plants, else
/// [`face_look`].
pub fn part_look(part: Part, face: Face) -> Option<FaceLook> {
    match part.block {
        BlockId::Plant(plant) => Some(plant_look(plant, part.texture, part.tinted)),
        block => face_look(block, face),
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
        BlockId::Dirt => FaceLook::plain(TextureId::Dirt),
        BlockId::Grass => match face {
            Face::PosY => FaceLook::tinted(TextureId::GrassTop, ColourMap::Grass),
            Face::NegY => FaceLook::plain(TextureId::Dirt),
            _ => FaceLook {
                base: TextureId::Dirt,
                overlay: Some(TextureId::GrassSideOverlay),
                decal: false,
                tint_base: false,
                tint_overlay: true,
                solid_far: false,
                colour: ColourMap::Grass,
            },
        },
        BlockId::Lamp => FaceLook::plain(TextureId::Lamp),
        BlockId::Sand => FaceLook::plain(TextureId::Sand),
        BlockId::Gravel => FaceLook::plain(TextureId::Gravel),
        BlockId::Water => FaceLook::plain(TextureId::Water),
        BlockId::Snow => FaceLook::plain(TextureId::Snow),
        BlockId::Ice => FaceLook::plain(TextureId::Ice),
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
        BlockId::Mud => FaceLook::plain(TextureId::Mud),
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
        BlockId::Rock(rock, RockForm::Raw) => FaceLook::plain(TextureId::RawRock(rock)),
        BlockId::Rock(rock, RockForm::Gravel) => FaceLook::plain(TextureId::RockGravel(rock)),
        BlockId::Rock(rock, RockForm::Ore(ore)) => {
            FaceLook::decal(TextureId::RawRock(rock), TextureId::Ore(ore))
        }
        BlockId::Rock(rock, RockForm::Spike(_) | RockForm::Loose(_)) => {
            FaceLook::plain(TextureId::RawRock(rock))
        }
        BlockId::Rock(rock, RockForm::MossyLoose(_)) => {
            FaceLook::plain(TextureId::MossyCobble(rock))
        }
        // TFC draws pinecones with the stick texture too.
        BlockId::Stick(_) | BlockId::Pinecone => FaceLook::plain(TextureId::Stick),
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
        // first, untinted.
        BlockId::Plant(plant) => plant_look(plant, 0, false),
    })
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
    let look = part_look(part.into(), face).expect("the mesher never asks for faces of air");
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
    if let ColourMap::Seasonal(row) = look.colour {
        flags |= (row as u32) << FLAG_AUTUMN_SHIFT;
    }

    Vertex::new(
        position,
        uv,
        look.base.layer(),
        look.overlay.unwrap_or(look.base).layer(),
        [climate.temperature, climate.rainfall, climate.rain_variance],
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
        let plant = Plant::KangarooPaw;
        let look = plants::look(plant);
        assert!(look.colour.is_some());
        let tinted = plant_look(plant, 0, true);
        assert!(tinted.tint_base);
        assert_eq!(tinted.base, TextureId::Plant(look.textures[0]));
        assert!(!plant_look(plant, 0, false).tint_base);
        // An untinted plant ignores the face's tint.
        assert!(!plant_look(Plant::Poppy, 0, true).tint_base);
        let v = make_vertex(
            [0.0; 3],
            Face::PosY,
            [0.0; 2],
            Part {
                block: BlockId::Plant(plant),
                texture: 1,
                tinted: false,
            },
            LIT,
            MILD,
        );
        assert_eq!(v.layer(), TextureId::Plant(look.textures[1]).layer());
    }

    #[test]
    fn air_has_no_look() {
        for face in Face::ALL {
            assert!(face_look(BlockId::Air, face).is_none());
        }
    }

    #[test]
    fn grass_top_is_tinted_and_bottom_is_plain_dirt() {
        let top = face_look(BlockId::Grass, Face::PosY).unwrap();
        assert_eq!(top.base, TextureId::GrassTop);
        assert!(top.tint_base);

        let bottom = face_look(BlockId::Grass, Face::NegY).unwrap();
        assert_eq!(bottom.base, TextureId::Dirt);
        assert!(!bottom.tint_base && bottom.overlay.is_none());
    }

    #[test]
    fn grass_sides_tint_only_the_overlay() {
        for face in [Face::PosX, Face::NegX, Face::PosZ, Face::NegZ] {
            let look = face_look(BlockId::Grass, face).unwrap();
            assert!(look.overlay.is_some());
            assert!(look.tint_overlay && !look.tint_base);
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
    fn a_rock_shows_its_own_texture_untinted() {
        use worldgen::rock::Rock;
        for (form, texture) in [
            (RockForm::Raw, TextureId::RawRock(Rock::Granite)),
            (RockForm::Gravel, TextureId::RockGravel(Rock::Granite)),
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
        let [t, r, v] = birch.climate();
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
    fn the_flag_fields_dont_overlap() {
        // Flag bits 0-4, face 5-7, colour map 8-9, autumn row 16-23.
        assert!(FLAG_SOLID_FAR < 1 << FLAG_FACE_SHIFT);
        assert!(FLAG_FACE_SHIFT + 3 <= FLAG_COLOUR_SHIFT);
        assert!(FLAG_COLOUR_SHIFT + 2 <= FLAG_AUTUMN_SHIFT);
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
        let v = make_vertex([0.0; 3], Face::PosY, [0.0; 2], BlockId::Grass, LIT, MILD);
        assert_eq!(v.flags & 0b1111, FLAG_TINT_BASE); // grass top: tinted base
        assert_eq!((v.flags >> FLAG_FACE_SHIFT) & 0b111, Face::PosY as u32);
    }

    #[test]
    fn every_face_survives_the_round_trip_through_flags() {
        for face in Face::ALL {
            let v = make_vertex([0.0; 3], face, [0.0; 2], BlockId::Grass, LIT, MILD);
            assert_eq!(
                (v.flags >> FLAG_FACE_SHIFT) & 0b111,
                face as u32,
                "{face:?}"
            );
        }
    }

    #[test]
    fn grass_side_vertex_has_a_tinted_overlay_on_dirt() {
        let v = make_vertex([0.0; 3], Face::PosX, [0.0; 2], BlockId::Grass, LIT, MILD);
        assert_eq!(v.flags & 0b1111, FLAG_TINT_OVERLAY | FLAG_HAS_OVERLAY);
        assert_eq!(v.layer(), TextureId::Dirt.layer());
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
}
