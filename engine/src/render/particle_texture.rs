//! The particles' textures, by name: which layer of the particle texture array each is, and
//! how much of the 16x16 layer it fills. The pictures themselves are loaded by
//! [`crate::render::particles`].
//!
//! Plain data: the game picks a particle's picture from here, so it mustn't depend on the GPU.

/// How many kinds of butterfly there are (TFC's `Butterfly`).
pub const BUTTERFLIES: u8 = 8;
/// How many kinds of moth (TFC's `Moth`).
pub const MOTHS: u8 = 6;
/// How many frames a butterfly's or moth's wingbeat has.
pub const WING_FRAMES: u8 = 4;
/// How many layers the particle texture array has.
pub const LAYERS: u32 = FIRST_BUTTERFLY + (BUTTERFLIES + MOTHS) as u32 * WING_FRAMES as u32;

const FIRST_LEAF: u32 = 12;
const FIRST_SNOWFLAKE: u32 = FIRST_LEAF + 3;
const STEAM: u32 = FIRST_SNOWFLAKE + 4;
const FIRST_FOAM: u32 = STEAM + 1;
const BUBBLE: u32 = FIRST_FOAM + 3;
const SPARK: u32 = BUBBLE + 1;
const WIND: u32 = SPARK + 1;
const DROP: u32 = WIND + 1;
const FIRST_SMOKE: u32 = DROP + 1;
const FIRST_BUTTERFLY: u32 = FIRST_SMOKE + 4;

/// One particle picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleTexture {
    /// A falling leaf, 0 to 11.
    FallingLeaf(u8),
    /// A bigger leaf, knocked loose, 0 to 2.
    Leaf(u8),
    /// A snowflake, 0 to 3.
    Snowflake(u8),
    /// A wisp of steam.
    Steam,
    /// Foam on a river, 0 to 2.
    Foam(u8),
    /// A bubble.
    Bubble,
    /// A spark off lava.
    Spark,
    /// A streak of wind.
    Wind,
    /// A drop of liquid.
    Drop,
    /// Smoke from a vent, breaking up from 0 to 3.
    Smoke(u8),
    /// A butterfly: which kind, and which frame of its wingbeat.
    Butterfly(u8, u8),
    /// A moth, likewise.
    Moth(u8, u8),
}

impl ParticleTexture {
    /// Its layer in the particle texture array.
    pub fn layer(self) -> u32 {
        let wings = |kind: u8, frame: u8| u32::from(kind * WING_FRAMES + frame);
        match self {
            Self::FallingLeaf(n) => u32::from(n),
            Self::Leaf(n) => FIRST_LEAF + u32::from(n),
            Self::Snowflake(n) => FIRST_SNOWFLAKE + u32::from(n),
            Self::Steam => STEAM,
            Self::Foam(n) => FIRST_FOAM + u32::from(n),
            Self::Bubble => BUBBLE,
            Self::Spark => SPARK,
            Self::Wind => WIND,
            Self::Drop => DROP,
            Self::Smoke(n) => FIRST_SMOKE + u32::from(n),
            Self::Butterfly(kind, frame) => FIRST_BUTTERFLY + wings(kind, frame),
            Self::Moth(kind, frame) => FIRST_BUTTERFLY + wings(BUTTERFLIES + kind, frame),
        }
    }

    /// How many texels across its picture is. It sits in the top-left of its layer.
    pub fn texels(self) -> u32 {
        match self {
            Self::FallingLeaf(_) => 3,
            Self::Foam(_) | Self::Bubble | Self::Drop => 8,
            _ => 16,
        }
    }
}
