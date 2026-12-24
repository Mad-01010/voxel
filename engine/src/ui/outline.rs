//! The wireframe drawn around the targeted block: the edges of the faces it's drawn with,
//! drawn in to the pixels that show. Pure geometry: no wgpu.

use std::collections::HashSet;

use crate::world::snapshot::ShapeQuad;

/// How finely two ends are told apart when dropping an edge that's there already: this many
/// steps to a block.
const EDGE_STEPS: f32 = 1024.0;

/// A face with its corners drawn in to the visible part of its texture, so a short plant's
/// outline is short, though the face it's on is a whole block high.
///
/// * `quad`: The face.
/// * `bounds`: The rectangle round a texture layer's visible pixels, as
///   `[u_min, v_min, u_max, v_max]`.
///
/// Returns its corners, or `None` if nothing of it shows.
fn trimmed(quad: &ShapeQuad, bounds: &impl Fn(u32) -> [f32; 4]) -> Option<[[f32; 3]; 4]> {
    let mut shown = bounds(quad.layer);
    if let Some(decal) = quad.decal {
        let over = bounds(decal);
        shown = [
            shown[0].min(over[0]),
            shown[1].min(over[1]),
            shown[2].max(over[2]),
            shown[3].max(over[3]),
        ];
    }
    // As much in from the left as from the right: a plant's plane is two faces back to back,
    // one showing the texture mirrored, and they should come to the same rectangle.
    let (left, right) = (shown[0], shown[2]);
    shown[0] = left.min(1.0 - right);
    shown[2] = right.max(1.0 - left);
    // What the face shows of the texture, cut down to where there's something to see.
    let range = |axis: usize| {
        let values = quad.uvs.map(|uv| uv[axis]);
        let low = values.into_iter().fold(f32::MAX, f32::min);
        let high = values.into_iter().fold(f32::MIN, f32::max);
        (low.max(shown[axis]), high.min(shown[axis + 2]))
    };
    let (u, v) = (range(0), range(1));
    if u.0 >= u.1 || v.0 >= v.1 {
        return None;
    }
    // A face's position goes evenly with its texture coordinates, along the two edges from
    // its first corner: solve for how far along each a new pair of coordinates is.
    let [first, next, _, last] = quad.uvs;
    let a = [next[0] - first[0], next[1] - first[1]];
    let b = [last[0] - first[0], last[1] - first[1]];
    let across = a[0] * b[1] - a[1] * b[0];
    if across.abs() < 1e-6 {
        // The texture is squashed to a line on it: nothing to solve.
        return Some(quad.corners);
    }
    Some(std::array::from_fn(|corner| {
        let d = [
            quad.uvs[corner][0].clamp(u.0, u.1) - first[0],
            quad.uvs[corner][1].clamp(v.0, v.1) - first[1],
        ];
        let along_a = (d[0] * b[1] - d[1] * b[0]) / across;
        let along_b = (a[0] * d[1] - a[1] * d[0]) / across;
        std::array::from_fn(|i| {
            let p = quad.corners[0][i];
            p + along_a * (quad.corners[1][i] - p) + along_b * (quad.corners[3][i] - p)
        })
    }))
}

/// Builds the lines for a block's outline: every edge of every face once.
///
/// * `shape`: The block's faces.
/// * `bounds`: The rectangle round a texture layer's visible pixels, as
///   `[u_min, v_min, u_max, v_max]`.
///
/// Returns vertices in world space, in pairs, ready for a line-list draw.
pub fn outline_vertices(shape: &[ShapeQuad], bounds: impl Fn(u32) -> [f32; 4]) -> Vec<[f32; 3]> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for corners in shape.iter().filter_map(|quad| trimmed(quad, &bounds)) {
        for i in 0..4 {
            let (from, to) = (corners[i], corners[(i + 1) % 4]);
            let key = |p: [f32; 3]| p.map(|v| (v * EDGE_STEPS).round() as i64);
            let (a, b) = (key(from), key(to));
            if a != b && seen.insert((a.min(b), a.max(b))) {
                out.extend([from, to]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An upright face a whole block square, facing +z, showing the whole of layer 0.
    fn face() -> ShapeQuad {
        ShapeQuad {
            corners: [
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
            uvs: [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
            layer: 0,
            decal: None,
        }
    }

    fn whole(_: u32) -> [f32; 4] {
        [0.0, 0.0, 1.0, 1.0]
    }

    #[test]
    fn an_edge_two_faces_share_is_drawn_once() {
        let mut beside = face();
        beside.corners = beside.corners.map(|[x, y, z]| [x + 1.0, y, z]);
        assert_eq!(outline_vertices(&[face()], whole).len(), 8);
        assert_eq!(outline_vertices(&[face(), beside], whole).len(), 14);
        assert_eq!(outline_vertices(&[face(), face()], whole).len(), 8);
    }

    #[test]
    fn a_face_is_drawn_in_to_what_shows_on_it() {
        // The middle half across, the bottom quarter: a small tuft.
        let tuft = |_| [0.25, 0.75, 0.75, 1.0];
        let lines = outline_vertices(&[face()], tuft);
        for axis in [0, 1] {
            let low = lines.iter().map(|p| p[axis]).fold(f32::MAX, f32::min);
            let high = lines.iter().map(|p| p[axis]).fold(f32::MIN, f32::max);
            assert_eq!((low, high), [(0.25, 0.75), (0.0, 0.25)][axis]);
        }
    }

    #[test]
    fn a_face_showing_nothing_has_no_outline() {
        assert!(outline_vertices(&[face()], |_| [1.0, 1.0, 0.0, 0.0]).is_empty());
    }

    #[test]
    fn the_two_sides_of_a_plane_share_one_outline() {
        let mut back = face();
        back.uvs = back.uvs.map(|[u, v]| [1.0 - u, v]);
        // More on the left of the picture than on the right.
        let lopsided = |_| [0.125, 0.0, 0.5, 1.0];
        assert_eq!(outline_vertices(&[face(), back], lopsided).len(), 8);
    }

    #[test]
    fn a_decal_counts_as_showing() {
        let mut quad = face();
        quad.decal = Some(1);
        let lines = outline_vertices(&[quad], |layer| {
            if layer == 1 {
                [0.0, 0.0, 1.0, 1.0]
            } else {
                [0.0, 0.5, 1.0, 1.0]
            }
        });
        assert!(lines.iter().any(|p| p[1] == 1.0));
    }
}
