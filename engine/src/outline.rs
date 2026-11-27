//! The wireframe drawn around the targeted block. Pure geometry: no wgpu.

/// How far the lines sit outside the block, so they don't z-fight with its faces.
const EDGE_EXPAND: f32 = 0.002;

/// Builds the lines for the wireframe box around a block.
///
/// The box is the block's unit cube, grown outward by [`EDGE_EXPAND`] on every side.
/// There are 12 edges, one line each, so the result is 24 vertices in pairs, ready
/// for a line-list draw.
///
/// * `block`: The block's position, in world coordinates.
///
/// Returns the vertices in world space, so they need no further transform other than
/// the camera's.
pub fn outline_vertices(block: [i32; 3]) -> [[f32; 3]; 24] {
    let lo = block.map(|c| c as f32 - EDGE_EXPAND);
    let hi = block.map(|c| c as f32 + 1.0 + EDGE_EXPAND);
    // Corner i: bit 0 picks x, bit 1 picks y, bit 2 picks z (0 = low, 1 = high).
    let corner = |i: usize| {
        [
            if i & 1 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 4 == 0 { lo[2] } else { hi[2] },
        ]
    };

    // An edge joins two corners that differ in exactly one bit.
    let mut out = [[0.0; 3]; 24];
    let mut n = 0;
    for a in 0..8usize {
        for bit in [1, 2, 4] {
            if a & bit == 0 {
                out[n] = corner(a);
                out[n + 1] = corner(a | bit);
                n += 2;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_edge_runs_along_exactly_one_axis() {
        let v = outline_vertices([3, 4, 5]);
        for edge in v.chunks(2) {
            let differing = (0..3).filter(|&a| edge[0][a] != edge[1][a]).count();
            assert_eq!(differing, 1, "{edge:?}");
        }
    }

    #[test]
    fn the_twelve_edges_are_all_different() {
        let v = outline_vertices([0, 0, 0]);
        let mut edges: Vec<[[f32; 3]; 2]> = v.chunks(2).map(|e| [e[0], e[1]]).collect();
        edges.sort_by(|a, b| a.partial_cmp(b).unwrap());
        edges.dedup();
        assert_eq!(edges.len(), 12);
    }

    #[test]
    fn the_box_encloses_the_block_by_a_hair() {
        let v = outline_vertices([-1, 0, 2]); // negative coordinate, on purpose
        for axis in 0..3 {
            let min = v.iter().map(|p| p[axis]).fold(f32::MAX, f32::min);
            let max = v.iter().map(|p| p[axis]).fold(f32::MIN, f32::max);
            let cell = [-1, 0, 2][axis] as f32;
            assert!(min < cell && min > cell - 0.01, "axis {axis}: {min}");
            assert!(max > cell + 1.0 && max < cell + 1.01, "axis {axis}: {max}");
        }
    }
}
