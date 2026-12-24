//! Which parts of the world can be seen from where the camera is: Minecraft's cave
//! culling. The world is cut into sections, 16 blocks cubed (a chunk is a column of
//! [`SECTIONS`]). For each section, [`SectionVisibility`] says which of its six faces
//! are joined by open space inside it (Minecraft's `VisGraph`). A search outwards from
//! the camera's section ([`visible_sections`], Minecraft's `SectionOcclusionGraph`)
//! then only passes from one section to the next where it could see through, and
//! never turns back towards the camera. Caves sealed off from the camera, and most of
//! those behind a hill, are never reached, so they needn't be meshed, uploaded or
//! drawn.
//!
//! The answer errs on the side of showing too much: a section is reached if a line of
//! sight *might* pass through it, not only if one does.
//!
//! Depends on chunks and blocks only: nothing here knows about meshing or wgpu.

use std::collections::VecDeque;

use crate::{
    blocks::BlockId,
    meshing::mesh::Face,
    world::chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z, Chunk},
};

/// How tall a section is, in blocks: as wide as a chunk, so sections are cubes.
pub const SECTION_HEIGHT: usize = 16;
/// How many sections a chunk is cut into, bottom to top.
pub const SECTIONS: usize = CHUNK_Y / SECTION_HEIGHT;

/// Where a section is: its chunk's x and z, and which section of the chunk, counting up
/// from 0 at the bottom of the world.
pub type SectionPos = [i32; 3];

/// Under this many solid cells, a section is treated as see-through between every pair
/// of faces without looking closer (Minecraft's `VisGraph` does the same below 256).
const FEW_SOLID: usize = 256;

/// Which faces of a section are joined by open space inside it: a line of sight could
/// come in through one and leave through the other. One bitmask per face, in
/// [`Face::ALL`] order, of the faces it joins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SectionVisibility {
    links: [u8; 6],
}

impl SectionVisibility {
    /// Every face joined to every other: an open section.
    pub const ALL: SectionVisibility = SectionVisibility { links: [0x3f; 6] };
    /// No face joined to any: a solid section.
    pub const NONE: SectionVisibility = SectionVisibility { links: [0; 6] };

    /// Whether a line of sight can come in through face `from` and leave through face
    /// `to` (Minecraft's `VisibilitySet.visibilityBetween`).
    ///
    /// * `from`, `to`: The two faces.
    pub fn joins(self, from: Face, to: Face) -> bool {
        self.links[from as usize] & (1 << to as usize) != 0
    }

    /// Joins every pair of the faces in `faces`, a bitmask in [`Face::ALL`] order.
    fn join_all(&mut self, faces: u8) {
        for (face, links) in self.links.iter_mut().enumerate() {
            if faces & (1 << face) != 0 {
                *links |= faces;
            }
        }
    }

    /// Works out a section's visibility from its blocks (Minecraft's
    /// `VisGraph.resolve`). Open cells are those that aren't opaque
    /// ([`BlockId::is_opaque`]): air, water, plants, leaves. Each group of open cells
    /// joined face to face is flood-filled, and the faces of the section it touches
    /// are all joined to each other.
    ///
    /// * `chunk`: The chunk.
    /// * `section`: Which of its sections, 0 at the bottom.
    pub fn of(chunk: &Chunk, section: usize) -> SectionVisibility {
        const S: usize = SECTION_HEIGHT;
        let y0 = section * S;
        let index = |x: usize, y: usize, z: usize| x + S * (y + S * z);
        let open = |x: usize, y: usize, z: usize| {
            !chunk.get(x, y0 + y, z).unwrap_or(BlockId::Air).is_opaque()
        };

        let mut solid = 0;
        let mut seen = vec![false; S * S * S];
        for z in 0..S {
            for y in 0..S {
                for x in 0..S {
                    if !open(x, y, z) {
                        seen[index(x, y, z)] = true;
                        solid += 1;
                    }
                }
            }
        }
        if solid < FEW_SOLID {
            return SectionVisibility::ALL;
        }

        let mut visibility = SectionVisibility::NONE;
        let mut stack = Vec::new();
        // Only groups that touch the edge can join faces, so the fills start there.
        for z in 0..S {
            for y in 0..S {
                for x in 0..S {
                    let edge = [x, y, z].iter().any(|&c| c == 0 || c == S - 1);
                    if !edge || seen[index(x, y, z)] {
                        continue;
                    }
                    let mut faces = 0u8;
                    seen[index(x, y, z)] = true;
                    stack.push([x, y, z]);
                    while let Some([cx, cy, cz]) = stack.pop() {
                        for face in Face::ALL {
                            let [dx, dy, dz] = face.normal_offset();
                            let next = [
                                cx.checked_add_signed(dx),
                                cy.checked_add_signed(dy),
                                cz.checked_add_signed(dz),
                            ];
                            match next {
                                [Some(nx), Some(ny), Some(nz)] if nx < S && ny < S && nz < S => {
                                    if !seen[index(nx, ny, nz)] {
                                        seen[index(nx, ny, nz)] = true;
                                        stack.push([nx, ny, nz]);
                                    }
                                }
                                // Stepping out of the section: this group touches that face.
                                _ => faces |= 1 << face as usize,
                            }
                        }
                    }
                    visibility.join_all(faces);
                }
            }
        }
        visibility
    }

    /// Every section of a chunk's visibility, bottom to top.
    ///
    /// * `chunk`: The chunk.
    pub fn of_chunk(chunk: &Chunk) -> [SectionVisibility; SECTIONS] {
        debug_assert_eq!((CHUNK_X, CHUNK_Z), (SECTION_HEIGHT, SECTION_HEIGHT));
        std::array::from_fn(|section| SectionVisibility::of(chunk, section))
    }
}

/// The face on the other side: the way back.
fn opposite(face: Face) -> Face {
    // Face::ALL pairs them: PosX, NegX, PosY, NegY, PosZ, NegZ.
    Face::ALL[face as usize ^ 1]
}

/// One step through the sections.
#[derive(Clone, Copy)]
struct Step {
    /// The section reached.
    pos: SectionPos,
    /// The way the search moved to get in, or `None` for the camera's own section.
    came: Option<Face>,
    /// Every way the search has moved on the path here, as a bitmask in [`Face::ALL`]
    /// order: it never moves the opposite way to one of these.
    went: u8,
}

/// The sections that might be seen from the camera's section, nearest first
/// (Minecraft's `SectionOcclusionGraph`, without its frustum test: everything round
/// the camera, whichever way it looks, so turning doesn't change the answer).
///
/// A breadth-first search from the camera's section. From each section reached, it
/// moves on to each neighbour that:
/// - isn't the opposite way to any step taken so far on the path here (so the search
///   only ever moves away from the camera, and can't come back round a wall),
/// - can be seen into: the section it's leaving joins the face it came in by to the
///   face it would leave by ([`SectionVisibility::joins`]); from the camera's own
///   section, every way is open,
/// - is in the world, within `radius` chunks of the camera across, and loaded (`vis`
///   gives its chunk's visibility).
///
/// A section is reached even if it's solid: its faces towards the open section it was
/// reached from show. Each section is reached once, by the first path to it.
///
/// * `camera`: The camera's section. Above or below the world, the search starts from
///   the nearest section in it.
/// * `radius`: How far it goes, in chunks across (x and z): a square.
/// * `vis`: A chunk's visibility, by its x and z in chunks, or `None` if it isn't
///   loaded. Called once for each chunk in the square.
pub fn visible_sections(
    camera: SectionPos,
    radius: i32,
    vis: impl Fn(i32, i32) -> Option<[SectionVisibility; SECTIONS]>,
) -> Vec<SectionPos> {
    let side = (2 * radius + 1) as usize;
    let [cx, _, cz] = camera;
    // The square of chunks round the camera, copied out once, so the search itself only
    // indexes flat arrays.
    let chunks: Vec<Option<[SectionVisibility; SECTIONS]>> = (0..side * side)
        .map(|i| {
            vis(
                cx - radius + (i % side) as i32,
                cz - radius + (i / side) as i32,
            )
        })
        .collect();
    // Where a section is in `chunks` and `reached`, or `None` if it's out of reach.
    let index = |[x, y, z]: SectionPos| -> Option<usize> {
        let (dx, dz) = (x - cx + radius, z - cz + radius);
        let inside = (0..side as i32).contains(&dx)
            && (0..side as i32).contains(&dz)
            && (0..SECTIONS as i32).contains(&y);
        inside.then(|| (dx as usize + side * dz as usize) * SECTIONS + y as usize)
    };
    let section_vis = |i: usize| chunks[i / SECTIONS].map(|c| c[i % SECTIONS]);

    let start = [cx, camera[1].clamp(0, SECTIONS as i32 - 1), cz];
    let mut found = Vec::new();
    let mut reached = vec![false; side * side * SECTIONS];
    let mut queue = VecDeque::new();
    let start_index = index(start).expect("the camera's section is in reach");
    if section_vis(start_index).is_some() {
        reached[start_index] = true;
        queue.push_back(Step {
            pos: start,
            came: None,
            went: 0,
        });
    }
    while let Some(step) = queue.pop_front() {
        found.push(step.pos);
        let here = section_vis(index(step.pos).unwrap()).expect("only loaded sections are queued");
        for face in Face::ALL {
            if step.went & (1 << opposite(face) as usize) != 0 {
                continue;
            }
            if let Some(came) = step.came
                && !here.joins(opposite(came), face)
            {
                continue;
            }
            let [dx, dy, dz] = face.normal_offset();
            let next = [
                step.pos[0] + dx as i32,
                step.pos[1] + dy as i32,
                step.pos[2] + dz as i32,
            ];
            let Some(i) = index(next) else { continue };
            if reached[i] || section_vis(i).is_none() {
                continue;
            }
            reached[i] = true;
            queue.push_back(Step {
                pos: next,
                came: Some(face),
                went: step.went | (1 << face as usize),
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chunk of stone from y 0 up to (not including) `top`, air above.
    fn ground(top: usize) -> Chunk {
        let mut chunk = Chunk::new();
        for z in 0..CHUNK_Z {
            for y in 0..top {
                for x in 0..CHUNK_X {
                    chunk.set(x, y, z, BlockId::Stone);
                }
            }
        }
        chunk
    }

    #[test]
    fn air_and_solid_rock_are_all_open_and_all_closed() {
        let chunk = ground(32);
        assert_eq!(SectionVisibility::of(&chunk, 0), SectionVisibility::NONE);
        assert_eq!(SectionVisibility::of(&chunk, 1), SectionVisibility::NONE);
        assert_eq!(SectionVisibility::of(&chunk, 2), SectionVisibility::ALL);
    }

    #[test]
    fn a_tunnel_joins_only_its_two_ends() {
        // Solid stone with a tunnel along x through the middle of section 0.
        let mut chunk = ground(16);
        for x in 0..CHUNK_X {
            chunk.set(x, 8, 8, BlockId::Air);
        }
        let vis = SectionVisibility::of(&chunk, 0);
        assert!(vis.joins(Face::NegX, Face::PosX));
        assert!(vis.joins(Face::PosX, Face::NegX));
        assert!(!vis.joins(Face::NegX, Face::PosY));
        assert!(!vis.joins(Face::PosZ, Face::NegZ));
    }

    #[test]
    fn a_sealed_cave_joins_nothing() {
        let mut chunk = ground(16);
        for x in 4..12 {
            for y in 4..12 {
                chunk.set(x, y, 6, BlockId::Air);
            }
        }
        assert_eq!(SectionVisibility::of(&chunk, 0), SectionVisibility::NONE);
    }

    #[test]
    fn a_half_filled_section_joins_its_open_faces() {
        // Stone in the bottom half of section 0: the top and the four sides' upper
        // halves are joined; the bottom isn't.
        let chunk = ground(8);
        let vis = SectionVisibility::of(&chunk, 0);
        assert!(vis.joins(Face::PosY, Face::PosX));
        assert!(vis.joins(Face::NegZ, Face::PosZ));
        assert!(!vis.joins(Face::PosY, Face::NegY));
    }

    #[test]
    fn opposites_pair_up() {
        for face in Face::ALL {
            assert_ne!(opposite(face), face);
            assert_eq!(opposite(opposite(face)), face);
            let [x, y, z] = face.normal_offset();
            assert_eq!(opposite(face).normal_offset(), [-x, -y, -z]);
        }
    }

    /// Turns a per-section visibility (all of a chunk's sections `None`, or none of
    /// them) into the per-chunk one the search takes.
    fn by_chunk(
        f: impl Fn(SectionPos) -> Option<SectionVisibility>,
    ) -> impl Fn(i32, i32) -> Option<[SectionVisibility; SECTIONS]> {
        move |x, z| {
            f([x, 0, z])?;
            Some(std::array::from_fn(|y| f([x, y as i32, z]).unwrap()))
        }
    }

    /// The visibility of a flat world: solid below section `ground`, open from it up.
    fn flat(ground: i32) -> impl Fn(i32, i32) -> Option<[SectionVisibility; SECTIONS]> {
        by_chunk(move |[_, y, _]| {
            Some(if y < ground {
                SectionVisibility::NONE
            } else {
                SectionVisibility::ALL
            })
        })
    }

    #[test]
    fn from_the_surface_the_solid_ground_is_reached_but_not_passed() {
        let found = visible_sections([0, 10, 0], 2, flat(8));
        // Every open section in reach, and the top layer of rock (whose faces show),
        // but nothing deeper.
        assert!(found.contains(&[2, 23, -2]));
        assert!(found.contains(&[1, 7, 1]));
        assert!(!found.iter().any(|p| p[1] < 7));
        assert_eq!(found[0], [0, 10, 0], "the camera's own section first");
        assert_eq!(found.len(), 25 * (24 - 7));
    }

    #[test]
    fn inside_solid_rock_only_the_neighbours_are_reached() {
        // The camera's own section is always open; the six around it are reached, and
        // nothing past them.
        let found = visible_sections([0, 3, 0], 5, flat(8));
        assert_eq!(found.len(), 7);
    }

    #[test]
    fn a_cave_is_reached_only_through_an_opening() {
        // Ground below section 8; a cave at section 5 under (0, 0), reachable only by a
        // shaft through sections 6 and 7 of that column.
        let vis = |opening: bool| {
            by_chunk(move |[x, y, z]: SectionPos| {
                let open = y >= 8 || ([x, z] == [0, 0] && (y == 5 || (opening && y >= 6)));
                Some(if open {
                    SectionVisibility::ALL
                } else {
                    SectionVisibility::NONE
                })
            })
        };
        let sealed = visible_sections([3, 12, 0], 4, vis(false));
        assert!(!sealed.contains(&[0, 5, 0]));
        let open = visible_sections([3, 12, 0], 4, vis(true));
        assert!(open.contains(&[0, 5, 0]));
        // From the cave, the surface is reached back up the shaft.
        let from_below = visible_sections([0, 5, 0], 4, vis(true));
        assert!(from_below.contains(&[2, 12, 0]));
    }

    #[test]
    fn the_search_never_turns_back_towards_the_camera() {
        // A U-shaped tunnel: down from the camera's section, along, and back up. The
        // far arm is open, but reaching it means moving up after moving down.
        let vis = by_chunk(|[x, y, z]: SectionPos| {
            let open = z == 0 && ((x == 0 && y >= 3) || (y == 3 && x <= 2) || (x == 2 && y >= 3));
            Some(if open {
                SectionVisibility::ALL
            } else {
                SectionVisibility::NONE
            })
        });
        let found = visible_sections([0, 5, 0], 4, vis);
        assert!(found.contains(&[2, 3, 0]), "the bottom of the far arm");
        assert!(
            !found.contains(&[2, 5, 0]),
            "up the far arm is back towards the camera"
        );
    }

    #[test]
    fn unloaded_and_far_sections_are_left_out() {
        let found = visible_sections(
            [0, 10, 0],
            1,
            by_chunk(|[x, y, z]| {
                (x != 1 || z != 0).then_some(if y < 8 {
                    SectionVisibility::NONE
                } else {
                    SectionVisibility::ALL
                })
            }),
        );
        assert!(!found.iter().any(|p| p[0] == 1 && p[2] == 0));
        assert!(!found.iter().any(|p| p[0].abs() > 1 || p[2].abs() > 1));
    }
}
