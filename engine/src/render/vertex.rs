//! Vertex type and its GPU layout.
//!
//! A vertex is packed small (28 bytes), since chunk meshes are most of what's in video
//! memory: positions and texture coordinates as 16-bit numbers, the climate as 8-bit
//! ones. [`Vertex::new`] packs; the shader unpacks (see `vs_main`), and the accessors
//! here unpack too, for tests.

use bytemuck::{Pod, Zeroable};

use crate::world::visibility::{SECTION_HEIGHT, SECTIONS};

/// Positions are stored in 1/2048ths of a block within each 16-block section (section
/// index in `position[3]`). Fine enough to preserve TFC's smallest sub-pixel offsets
/// (down to 0.01 texels, e.g. morning glory's 0.05 and anemones' 0.01) instead of
/// snapping them onto the solid block face behind them.
pub const POSITION_SCALE: f32 = 2048.0;
/// Added to section-local positions before packing, in blocks, so models overhanging
/// below 0 (e.g. arrowhead roots at -1.0, rotated plants) don't go negative.
/// With `POSITION_SCALE = 2048.0`, a `u16` covers `[-4.0, 27.9995]` blocks, giving
/// ample room around a 16×16×16 section.
pub const POSITION_OFFSET: f32 = 4.0;
/// The coldest and warmest temperatures a vertex can carry, °C. Climate is packed into
/// 256 steps (0.31 °C each), finer than TFC's colour maps look it up.
pub const TEMPERATURE_RANGE: (f32, f32) = (-40.0, 40.0);
/// The most rainfall a vertex can carry, mm.
pub const MAX_RAINFALL: f32 = 500.0;
/// Texture coordinates are stored in 4096ths: every sixteenth of a texture (and every
/// 256th) is exact, so model faces land exactly on texel edges.
pub const UV_SCALE: f32 = 4096.0;

// Every field is a multiple of 4 bytes, so there's no padding: 28 bytes in total.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    /// x, y, z in [`POSITION_SCALE`]ths of a block inside the section, offset by
    /// [`POSITION_OFFSET`]; the fourth is the vertical section index (`0..SECTIONS`),
    /// shifting `y` by `position[3] * SECTION_HEIGHT`.
    pub position: [u16; 4],
    /// u, v in [`UV_SCALE`]ths: 0 to 4096 for 0 to 1.
    pub uv: [u16; 2],
    /// The base texture's layer, then the overlay's (which must be a VALID layer even
    /// when unused).
    pub layers: [u16; 2],
    /// The climate here, each 0 to 255: temperature across [`TEMPERATURE_RANGE`],
    /// rainfall up to [`MAX_RAINFALL`], rain variance from -1 to 1, and the groundwater rivers
    /// add, up to [`MAX_RAINFALL`] too.
    /// The shader looks tinted faces' colours up from it (see `ColourMap`).
    pub climate: [u8; 4],
    pub flags: u32,
    /// [sky, block, ao, unused], each 0 to 255.
    pub light: [u8; 4],
}

/// `value` in `0.0..=1.0` as `0..=max`, rounded to the nearest step.
fn unorm(value: f32, max: f32) -> f32 {
    (value.clamp(0.0, 1.0) * max).round()
}

impl Vertex {
    /// Packs a vertex.
    ///
    /// * `position`: In chunk coordinates, blocks.
    /// * `uv`: Texture coordinates, 0 to 1.
    /// * `layer`, `overlay_layer`: Texture array layers.
    /// * `climate`: The year's averages: temperature at sea level (°C), rainfall (mm), rain
    ///   variance (-1 to 1), and the groundwater rivers add (mm).
    /// * `flags`: See the `FLAG_*` constants in `appearance.rs`.
    /// * `light`: Sky, block, ao, unused: each 0 to 255.
    pub fn new(
        position: [f32; 3],
        uv: [f32; 2],
        layer: u32,
        overlay_layer: u32,
        climate: [f32; 4],
        flags: u32,
        light: [u8; 4],
    ) -> Vertex {
        let section = (position[1] / SECTION_HEIGHT as f32)
            .floor()
            .clamp(0.0, (SECTIONS - 1) as f32) as u16;
        let local_y = position[1] - (section as usize * SECTION_HEIGHT) as f32;
        let pos = |v: f32| {
            ((v + POSITION_OFFSET) * POSITION_SCALE)
                .round()
                .clamp(0.0, u16::MAX as f32) as u16
        };
        let (cold, warm) = TEMPERATURE_RANGE;
        Vertex {
            position: [pos(position[0]), pos(local_y), pos(position[2]), section],
            uv: uv.map(|v| (v * UV_SCALE).round().clamp(0.0, u16::MAX as f32) as u16),
            layers: [layer as u16, overlay_layer as u16],
            climate: [
                unorm((climate[0] - cold) / (warm - cold), 255.0) as u8,
                unorm(climate[1] / MAX_RAINFALL, 255.0) as u8,
                unorm((climate[2] + 1.0) / 2.0, 255.0) as u8,
                unorm(climate[3] / MAX_RAINFALL, 255.0) as u8,
            ],
            flags,
            light,
        }
    }

    /// The position, unpacked: chunk coordinates, in blocks.
    #[cfg(test)]
    pub fn position(&self) -> [f32; 3] {
        let mut p = [0, 1, 2].map(|i| self.position[i] as f32 / POSITION_SCALE - POSITION_OFFSET);
        p[1] += (self.position[3] as usize * SECTION_HEIGHT) as f32;
        p
    }

    /// The texture coordinates, unpacked: 0 to 1.
    #[cfg(test)]
    pub fn uv(&self) -> [f32; 2] {
        self.uv.map(|v| v as f32 / UV_SCALE)
    }

    /// The base texture's layer.
    #[cfg(test)]
    pub fn layer(&self) -> u32 {
        self.layers[0] as u32
    }

    /// The overlay texture's layer.
    #[cfg(test)]
    pub fn overlay_layer(&self) -> u32 {
        self.layers[1] as u32
    }

    /// The climate, unpacked: temperature (°C), rainfall (mm), rain variance, base groundwater
    /// (mm).
    #[cfg(test)]
    pub fn climate(&self) -> [f32; 4] {
        let [t, r, v, g] = self.climate.map(|c| c as f32 / 255.0);
        let (cold, warm) = TEMPERATURE_RANGE;
        [
            cold + t * (warm - cold),
            r * MAX_RAINFALL,
            v * 2.0 - 1.0,
            g * MAX_RAINFALL,
        ]
    }

    // ---- GPU layout ----

    // The order here must match the field order above, and the shader's @location numbers.
    const ATTRIBS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
        0 => Uint16x4,  // position
        1 => Uint16x2,  // uv
        2 => Uint16x2,  // layers
        3 => Unorm8x4,  // climate
        4 => Uint32,    // flags
        5 => Unorm8x4,  // light
    ];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn vertex_is_28_bytes() {
        assert_eq!(size_of::<Vertex>(), 28);
    }

    // Catches a reordered field or attribute: the silent-failure case.
    #[test]
    fn attribute_offsets_match_the_struct_layout() {
        let offsets: Vec<u64> = Vertex::ATTRIBS.iter().map(|a| a.offset).collect();
        assert_eq!(
            offsets,
            vec![
                offset_of!(Vertex, position) as u64,
                offset_of!(Vertex, uv) as u64,
                offset_of!(Vertex, layers) as u64,
                offset_of!(Vertex, climate) as u64,
                offset_of!(Vertex, flags) as u64,
                offset_of!(Vertex, light) as u64,
            ]
        );
    }
}

#[cfg(test)]
mod packing_tests {
    use super::*;

    fn close(a: f32, b: f32, within: f32) -> bool {
        (a - b).abs() <= within
    }

    #[test]
    fn positions_round_trip_across_the_whole_chunk() {
        for p in [
            [0.0, 0.0, 0.0],
            [16.0, 384.0, 16.0],
            [7.5, 63.0625, 0.25],
            [-0.0625, 100.0, 16.0625],
        ] {
            let v = Vertex::new(p, [0.0; 2], 0, 0, [0.0; 4], 0, [0; 4]);
            let back = v.position();
            for i in 0..3 {
                assert!(
                    close(back[i], p[i], 0.5 / POSITION_SCALE),
                    "{p:?} -> {back:?}"
                );
            }
        }
        // Sixteenths are exact.
        let v = Vertex::new([3.0625, 70.5, 9.9375], [0.0; 2], 0, 0, [0.0; 4], 0, [0; 4]);
        assert_eq!(v.position(), [3.0625, 70.5, 9.9375]);
    }

    #[test]
    fn sub_pixel_offsets_stay_distinct_across_the_chunk_height() {
        // Offsets in blocks from TFC's creeping plants: host face, anemones/mussels
        // (0.01 px), morning glory/moss (0.05 px), barnacles/lichen (0.10 px),
        // and morning glory's middle (1.0 px) vs layer1 (1.1 px).
        let offsets = [
            0.0,
            0.01 / 16.0,
            0.05 / 16.0,
            0.10 / 16.0,
            1.0 / 16.0,
            1.1 / 16.0,
        ];
        for base_y in [0.0, 63.0, 127.0, 383.0] {
            let packed: Vec<f32> = offsets
                .iter()
                .map(|&dy| {
                    Vertex::new([4.0, base_y + dy, 4.0], [0.0; 2], 0, 0, [0.0; 4], 0, [0; 4])
                        .position()[1]
                })
                .collect();
            for pair in packed.windows(2) {
                assert!(pair[1] > pair[0], "base_y {base_y}: {packed:?}");
            }
        }
        // Overhangs below 0 and above 384 still round-trip cleanly.
        for y in [-1.0, 385.0] {
            let back = Vertex::new([0.0, y, 0.0], [0.0; 2], 0, 0, [0.0; 4], 0, [0; 4]).position();
            assert!(close(back[1], y, 0.5 / POSITION_SCALE), "{y} -> {back:?}");
        }
    }

    #[test]
    fn uvs_layers_and_climate_round_trip() {
        let v = Vertex::new(
            [0.0; 3],
            [0.25, 1.0],
            202,
            7,
            [-3.5, 410.0, -0.25, 120.0],
            0b1011,
            [1, 2, 3, 0],
        );
        assert_eq!(v.uv(), [0.25, 1.0], "sixteenths are exact");
        assert_eq!((v.layer(), v.overlay_layer()), (202, 7));
        let [t, r, var, base] = v.climate();
        assert!((base - 120.0).abs() <= 1.0, "{base}");
        assert!(
            close(t, -3.5, 0.16) && close(r, 410.0, 1.0) && close(var, -0.25, 0.004),
            "{:?}",
            v.climate()
        );
        assert_eq!((v.flags, v.light), (0b1011, [1, 2, 3, 0]));
    }

    #[test]
    fn climate_outside_the_range_is_clamped_not_wrapped() {
        let v = Vertex::new(
            [0.0; 3],
            [0.0; 2],
            0,
            0,
            [-60.0, 900.0, 3.0, -5.0],
            0,
            [0; 4],
        );
        assert_eq!(v.climate, [0, 255, 255, 0]);
    }
}
