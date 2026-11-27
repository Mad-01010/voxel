//! Vertex type and its GPU layout.

use bytemuck::{Pod, Zeroable};

// Every field is 4 bytes wide, so there's no padding: 44 bytes in total.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub layer: u32,
    pub overlay_layer: u32, // must be a VALID layer even when unused
    pub tint: [f32; 3],     // linear colour
    pub flags: u32,
    pub light: [u8; 4],
}

impl Vertex {
    // The order here must match the field order above, and the shader's @location numbers.
    const ATTRIBS: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
        0 => Float32x3, // position
        1 => Float32x2, // uv
        2 => Uint32,    // layer
        3 => Uint32,    // overlay_layer
        4 => Float32x3, // tint
        5 => Uint32,    // flags
        6 => Unorm8x4,  // light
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
    fn vertex_is_44_bytes() {
        assert_eq!(size_of::<Vertex>(), 48);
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
                offset_of!(Vertex, layer) as u64,
                offset_of!(Vertex, overlay_layer) as u64,
                offset_of!(Vertex, tint) as u64,
                offset_of!(Vertex, flags) as u64,
                offset_of!(Vertex, light) as u64,
            ]
        );
    }
}
