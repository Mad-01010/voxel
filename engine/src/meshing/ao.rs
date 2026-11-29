use crate::meshing::mesh::Face;

/// Calculates the ambient occlusion (AO) level for a voxel mesh vertex.
///
/// Uses the occupancy of the two adjacent side blocks and the diagonal
/// corner block to determine how much ambient light reaches the vertex.
///
/// If both side blocks are occupied the vertex gets full occlusion.
/// * `side1`: `true` if the side is occupied.
/// * `side2`: `true` if the side is occupied.
/// * `corner`: `true` if the corner is occupied.
///
/// Returns an AO level from `0` (fully occluded) to `3` (fully exposed).
pub fn vertex_ao(side1: bool, side2: bool, corner: bool) -> u8 {
    if side1 && side2 {
        0
    } else {
        3 - (side1 as u8 + side2 as u8 + corner as u8)
    }
}

/// Calculates the block-space offsets used to sample ambient occlusion
/// around each corner of a voxel face.
///
/// For each side of the face's four corners, determines the two adjacent side
/// positions and the diagonal corner position relative to the
/// face's neighbouring block. The offsets are oriented according to the face's
/// normal and the direction the corner extends alongs its tangent axes.
///
/// * `face`: The face `[f32; 3]` to calculate the offsets for.
///
/// Returns an array of four sets of three ofssets, each containing:
/// - `side1` - The first adjacent side block.
/// - `side2` - The second adjacent side block.
/// - `corner` - The diagonal block adjacent to both sides.
pub fn ao_offsets(face: Face) -> [[[isize; 3]; 3]; 4] {
    let n = face.normal_offset();
    let mut normal_axis = 0;
    for (axis, &val) in n.iter().enumerate() {
        if val != 0 {
            normal_axis = axis;
            break;
        }
    }
    let tangent_axes: [usize; 2] = if normal_axis == 0 {
        [1, 2]
    } else if normal_axis == 1 {
        [0, 2]
    } else {
        [0, 1]
    };

    let mut result = [[[0; 3]; 3]; 4];

    for (i, corner) in face.corners().into_iter().enumerate() {
        let axis0 = tangent_axes[0];
        let axis1 = tangent_axes[1];

        let lean0: isize = if corner[axis0] > 0.5 { 1 } else { -1 };
        let lean1: isize = if corner[axis1] > 0.5 { 1 } else { -1 };

        let mut side1 = n;
        side1[axis0] = lean0;

        let mut side2 = n;
        side2[axis1] = lean1;

        let mut diag_corner = n;
        diag_corner[axis0] = lean0;
        diag_corner[axis1] = lean1;

        result[i] = [side1, side2, diag_corner];
    }
    result
}

/// Determines whether a face's triangulation diagonal should be flipped
/// based on its vertex and ambient occlusion levels.
///
/// Compares the sum of the AO values at opposite corners (0, 2) against
/// the other diagonal (1, 3). Flipping the diagonal helps avoid visual
/// artefacts by choosing the triangulation that better preserves the AO
/// gradient.
///
/// * `ao`: An array of AO values for a face.
///
/// Returns `true` if the diagonal should be flipped, otherwise `false`.
pub fn should_flip(ao: [u8; 4]) -> bool {
    ao[0] + ao[2] > ao[1] + ao[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_solid_is_darkest_whether_or_not_the_corner_is() {
        assert_eq!(vertex_ao(true, true, false), 0);
        assert_eq!(vertex_ao(true, true, true), 0);
    }

    #[test]
    fn a_side_and_the_corner_is_1() {
        assert_eq!(vertex_ao(true, false, true), 1);
        assert_eq!(vertex_ao(false, true, true), 1);
    }

    #[test]
    fn one_side_alone_or_the_corner_alone_is_2() {
        assert_eq!(vertex_ao(true, false, false), 2);
        assert_eq!(vertex_ao(false, true, false), 2);
        assert_eq!(vertex_ao(false, false, true), 2);
    }

    #[test]
    fn nothing_in_the_way_is_fully_lit() {
        assert_eq!(vertex_ao(false, false, false), 3);
    }

    #[test]
    fn top_face_corner_0_reads_the_expected_blocks() {
        let [a, b, corner] = ao_offsets(Face::PosY)[0];
        let mut sides = [a, b];
        sides.sort();
        assert_eq!(sides, [[-1, 1, 0], [0, 1, 1]]);
        assert_eq!(corner, [-1, 1, 1]);
    }

    #[test]
    fn offsets_follow_the_corner_on_every_face() {
        for face in Face::ALL {
            let n = face.normal_offset();
            let normal_axis = (0..3).position(|a| n[a] != 0).unwrap();
            let tangent_axes: Vec<usize> = (0..3).filter(|a| *a != normal_axis).collect();

            for (i, c) in face.corners().iter().enumerate() {
                let toward = |axis: usize| if c[axis] > 0.5 { 1isize } else { -1isize };
                let [s1, s2, diag] = ao_offsets(face)[i];
                let ctx = format!("{face:?} corner {i}");

                for o in [s1, s2, diag] {
                    assert_eq!(
                        o[normal_axis], n[normal_axis],
                        "{ctx}: not in front of the face"
                    );
                }

                for &axis in &tangent_axes {
                    assert_eq!(
                        diag[axis],
                        toward(axis),
                        "{ctx}: diagonal leans the wrong way"
                    );
                }

                let leaning = |o: [isize; 3]| -> Vec<usize> {
                    tangent_axes
                        .iter()
                        .copied()
                        .filter(|&a| o[a] != 0)
                        .collect()
                };
                for o in [s1, s2] {
                    let axes = leaning(o);
                    assert_eq!(axes.len(), 1, "{ctx}: a side must lean on exactly one axis");
                    assert_eq!(
                        o[axes[0]],
                        toward(axes[0]),
                        "{ctx}: side leans the wrong way"
                    );
                }
                assert_ne!(
                    leaning(s1),
                    leaning(s2),
                    "{ctx}: both sides use the same axis"
                );
            }
        }
    }

    #[test]
    fn a_lone_dark_corner_gets_the_diagonal_through_it() {
        assert!(!should_flip([0, 3, 3, 3]));
        assert!(should_flip([3, 0, 3, 3]));
        assert!(!should_flip([3, 3, 0, 3]));
        assert!(should_flip([3, 3, 3, 0]));
    }

    #[test]
    fn a_dark_diagonal_is_split_by_the_other_one() {
        // Both dark corners on one diagonal: triangulate along the *other* diagonal,
        // so each triangle gets one dark corner instead of a dark crease down the middle.
        assert!(!should_flip([0, 3, 0, 3]));
        assert!(should_flip([3, 0, 3, 0]));
    }

    #[test]
    fn a_plain_gradient_needs_no_flip() {
        assert!(!should_flip([3, 3, 3, 3]));
        assert!(!should_flip([0, 0, 3, 3]));
    }
}
