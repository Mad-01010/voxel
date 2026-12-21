//! The box the cracks are drawn on while a block is being broken. Pure geometry: no wgpu.

/// How far the box sits outside the block, so it doesn't z-fight with the block's faces.
const EXPAND: f32 = 0.003;

/// One corner of the box.
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct CrackVertex {
    /// Where, in world space.
    pub position: [f32; 3],
    /// Where on the crack picture, 0 to 1 each way.
    pub uv: [f32; 2],
    /// Which crack picture.
    pub layer: u32,
}

/// The six corners of a face's two triangles, as steps along its two axes.
const CORNERS: [[f32; 2]; 6] = [
    [0.0, 0.0],
    [1.0, 0.0],
    [0.0, 1.0],
    [0.0, 1.0],
    [1.0, 0.0],
    [1.0, 1.0],
];

/// Builds the triangles for the box round a block: six faces, each with the whole crack
/// picture on it, so a block is cracked the same way on every side.
///
/// * `block`: The block's position, in world coordinates.
/// * `stage`: Which crack picture goes on it.
///
/// Returns 36 vertices in world space, ready for a triangle-list draw.
pub fn crack_vertices(block: [i32; 3], stage: u8) -> [CrackVertex; 36] {
    let lo = block.map(|c| c as f32 - EXPAND);
    let size = 1.0 + 2.0 * EXPAND;
    let mut out = [CrackVertex {
        position: [0.0; 3],
        uv: [0.0; 2],
        layer: stage as u32,
    }; 36];
    let mut n = 0;
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for far in [0.0, 1.0] {
            for [du, dv] in CORNERS {
                let mut position = lo;
                position[axis] += far * size;
                position[u] += du * size;
                position[v] += dv * size;
                out[n].position = position;
                out[n].uv = [du, dv];
                n += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_encloses_the_block_by_a_hair() {
        let vertices = crack_vertices([-1, 0, 2], 3);
        for axis in 0..3 {
            let min = vertices
                .iter()
                .map(|v| v.position[axis])
                .fold(f32::MAX, f32::min);
            let max = vertices
                .iter()
                .map(|v| v.position[axis])
                .fold(f32::MIN, f32::max);
            let cell = [-1, 0, 2][axis] as f32;
            assert!(min < cell && min > cell - 0.01, "axis {axis}: {min}");
            assert!(max > cell + 1.0 && max < cell + 1.01, "axis {axis}: {max}");
        }
    }

    #[test]
    fn each_face_lies_flat_and_covers_its_picture() {
        let vertices = crack_vertices([0, 0, 0], 0);
        for face in vertices.chunks(6) {
            let flat =
                (0..3).filter(|&a| face.iter().all(|v| v.position[a] == face[0].position[a]));
            assert_eq!(flat.count(), 1, "{face:?}");
            for corner in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]] {
                assert!(
                    face.iter().any(|v| v.uv == corner),
                    "{corner:?} in {face:?}"
                );
            }
        }
    }

    #[test]
    fn every_vertex_carries_the_stage() {
        assert!(crack_vertices([5, 5, 5], 7).iter().all(|v| v.layer == 7));
    }

    #[test]
    fn the_vertex_is_tightly_packed() {
        assert_eq!(std::mem::size_of::<CrackVertex>(), 24);
    }
}
