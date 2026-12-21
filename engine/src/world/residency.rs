//! Which sections should have meshes on the GPU, and which do: the bookkeeping that
//! turns cave culling's answer ([`crate::world::visibility::visible_sections`]) into mesh
//! jobs and removals.
//!
//! A section is *wanted* while the search from the camera keeps reaching it. One that
//! stops being reached isn't dropped at once: it stays wanted until the camera has
//! moved into a new section [`KEEP_MOVES`] times without the search reaching it again.
//! Walking back and forth over a section boundary then doesn't throw meshes away and
//! build them again.
//!
//! Plain bookkeeping on positions and masks: it doesn't touch chunks, threads or wgpu,
//! and the world drives it.

use std::collections::HashMap;

use crate::{
    meshing::{SectionMask, mesh::ChunkMesh, sections_in},
    world::{
        chunk::ChunkPos,
        snapshot::MeshUpdate,
        visibility::{SECTIONS, SectionPos},
    },
};

/// How many times the camera can move into a new section before a section the search
/// no longer reaches is dropped.
pub const KEEP_MOVES: u32 = 8;

/// The chunk a section is in.
fn chunk_of([x, _, z]: SectionPos) -> ChunkPos {
    [x, 0, z]
}

/// What's wanted, meshed and drawn, per chunk.
#[derive(Default)]
pub struct Residency {
    /// For each chunk with sections the search has reached lately, the move each of its
    /// sections was last reached on (0 if never).
    last_reached: HashMap<ChunkPos, [u32; SECTIONS]>,
    /// The sections of each chunk whose mesh has been built from the chunk as it is now
    /// (or is being built: see [`Residency::submitted`]), empty ones included.
    meshed: HashMap<ChunkPos, SectionMask>,
    /// The sections of each chunk the renderer has a mesh for, as far as the updates
    /// handed out go. Always within `meshed`, except while a dirty section's new mesh is
    /// on its way (the old one is drawn until then).
    drawn: HashMap<ChunkPos, SectionMask>,
    /// How many times the camera has moved into a new section: the clock the drop delay
    /// is counted on.
    moves: u32,
    /// The camera's section, the store's visibility epoch and whether everything was
    /// wanted, at the last search, or `None` before the first.
    searched: Option<(SectionPos, u64, bool)>,
}

impl Residency {
    /// Nothing wanted, meshed or drawn yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the search needs running again: the camera has moved into another
    /// section, the world's visibility has changed, or culling has been turned on or
    /// off, since the last one.
    ///
    /// * `camera`: The camera's section now.
    /// * `epoch`: The store's visibility epoch now.
    /// * `see_all`: Whether every section is wanted, without a search.
    pub fn search_due(&self, camera: SectionPos, epoch: u64, see_all: bool) -> bool {
        self.searched != Some((camera, epoch, see_all))
    }

    /// Takes in a search's answer, and drops what's no longer wanted.
    ///
    /// * `camera`: The camera's section the search ran from.
    /// * `epoch`: The store's visibility epoch it ran with.
    /// * `see_all`: Whether culling was off, so `reached` is every section in reach.
    /// * `reached`: The sections it reached.
    ///
    /// Returns removals for sections the renderer has that are no longer wanted.
    pub fn record_search(
        &mut self,
        camera: SectionPos,
        epoch: u64,
        see_all: bool,
        reached: &[SectionPos],
    ) -> Vec<MeshUpdate> {
        if self.searched.map(|(c, ..)| c) != Some(camera) {
            self.moves += 1;
        }
        self.searched = Some((camera, epoch, see_all));
        for &pos in reached {
            self.last_reached.entry(chunk_of(pos)).or_default()[pos[1] as usize] = self.moves;
        }
        let moves = self.moves;
        self.last_reached
            .retain(|_, stamps| stamps.iter().any(|&s| s != 0 && moves - s < KEEP_MOVES));

        let mut removals = Vec::new();
        let chunks: Vec<ChunkPos> = self
            .meshed
            .keys()
            .chain(self.drawn.keys())
            .copied()
            .collect();
        for chunk in chunks {
            let wanted = self.wanted(chunk);
            let gone = self.drawn.get(&chunk).copied().unwrap_or(0) & !wanted;
            for section in sections_in(gone) {
                removals.push(MeshUpdate::removed([chunk[0], section as i32, chunk[2]]));
            }
            mask_retain(&mut self.drawn, chunk, wanted);
            mask_retain(&mut self.meshed, chunk, wanted);
        }
        removals
    }

    /// The sections of a chunk that should have meshes.
    ///
    /// * `chunk`: The chunk.
    pub fn wanted(&self, chunk: ChunkPos) -> SectionMask {
        let Some(stamps) = self.last_reached.get(&chunk) else {
            return 0;
        };
        let mut mask = 0;
        for (section, &stamp) in stamps.iter().enumerate() {
            if stamp != 0 && self.moves - stamp < KEEP_MOVES {
                mask |= 1 << section;
            }
        }
        mask
    }

    /// The sections of a chunk that need a mesh job: the wanted ones whose mesh is out of
    /// date, or that aren't meshed yet.
    ///
    /// * `chunk`: The chunk.
    /// * `dirty`: The sections that have changed since they were meshed.
    pub fn to_mesh(&self, chunk: ChunkPos, dirty: SectionMask) -> SectionMask {
        let current = self.meshed.get(&chunk).copied().unwrap_or(0) & !dirty;
        self.wanted(chunk) & !current
    }

    /// The chunks with wanted sections that aren't meshed yet.
    pub fn needing_meshes(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.last_reached
            .keys()
            .copied()
            .filter(|&chunk| self.to_mesh(chunk, 0) != 0)
    }

    /// Notes that a mesh job has been started (or, for `sections` 0, that a dirty chunk
    /// with nothing wanted has been dealt with).
    ///
    /// * `chunk`: The chunk.
    /// * `sections`: The sections the job builds.
    /// * `dirty`: The sections that had changed: their old meshes aren't current any more.
    pub fn submitted(&mut self, chunk: ChunkPos, sections: SectionMask, dirty: SectionMask) {
        let old = self.meshed.get(&chunk).copied().unwrap_or(0) & !dirty;
        set_mask(&mut self.meshed, chunk, old | sections);
    }

    /// Takes in a finished, up-to-date mesh job.
    ///
    /// * `chunk`: The chunk.
    /// * `meshes`: Each section built, and its mesh.
    ///
    /// Returns the updates for the renderer: each section still wanted gets its new
    /// mesh, or a removal if it's now empty and the renderer had one. Sections no
    /// longer wanted are left out.
    pub fn finished(
        &mut self,
        chunk: ChunkPos,
        meshes: Vec<(usize, ChunkMesh)>,
    ) -> Vec<MeshUpdate> {
        let wanted = self.wanted(chunk);
        let mut drawn = self.drawn.get(&chunk).copied().unwrap_or(0);
        let mut updates = Vec::new();
        for (section, mesh) in meshes {
            let bit = 1 << section;
            if wanted & bit == 0 {
                continue;
            }
            let update = MeshUpdate::from_mesh([chunk[0], section as i32, chunk[2]], mesh);
            if update.is_removal() {
                if drawn & bit == 0 {
                    continue;
                }
                drawn &= !bit;
            } else {
                drawn |= bit;
            }
            updates.push(update);
        }
        set_mask(&mut self.drawn, chunk, drawn);
        updates
    }

    /// Forgets an unloaded chunk.
    ///
    /// * `chunk`: The chunk.
    ///
    /// Returns removals for every section of it the renderer has.
    pub fn unloaded(&mut self, chunk: ChunkPos) -> Vec<MeshUpdate> {
        self.last_reached.remove(&chunk);
        self.meshed.remove(&chunk);
        let drawn = self.drawn.remove(&chunk).unwrap_or(0);
        sections_in(drawn)
            .map(|section| MeshUpdate::removed([chunk[0], section as i32, chunk[2]]))
            .collect()
    }

    /// Every section the renderer has a mesh for.
    pub fn drawn_sections(&self) -> impl Iterator<Item = SectionPos> + '_ {
        self.drawn.iter().flat_map(|(&[x, _, z], &mask)| {
            sections_in(mask).map(move |section| [x, section as i32, z])
        })
    }

    /// How many sections the renderer has a mesh for.
    pub fn drawn_count(&self) -> usize {
        self.drawn.values().map(|m| m.count_ones() as usize).sum()
    }
}

/// Sets a chunk's mask in a map, leaving no entry for an empty one.
fn set_mask(map: &mut HashMap<ChunkPos, SectionMask>, chunk: ChunkPos, mask: SectionMask) {
    if mask == 0 {
        map.remove(&chunk);
    } else {
        map.insert(chunk, mask);
    }
}

/// Keeps only the sections in `keep` of a chunk's mask in a map.
fn mask_retain(map: &mut HashMap<ChunkPos, SectionMask>, chunk: ChunkPos, keep: SectionMask) {
    let mask = map.get(&chunk).copied().unwrap_or(0) & keep;
    set_mask(map, chunk, mask);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshing::mesh::MeshData;

    /// A mesh with something in it.
    fn some_mesh() -> ChunkMesh {
        let mut opaque = MeshData::default();
        opaque.vertices.push(bytemuck::Zeroable::zeroed());
        ChunkMesh {
            opaque,
            translucent: MeshData::default(),
        }
    }

    /// The sections an update list removes and replaces.
    fn removed(updates: &[MeshUpdate]) -> Vec<SectionPos> {
        updates
            .iter()
            .filter(|u| u.is_removal())
            .map(|u| u.pos)
            .collect()
    }

    #[test]
    fn a_search_is_due_when_the_camera_moves_the_world_changes_or_culling_toggles() {
        let mut r = Residency::new();
        assert!(r.search_due([0, 5, 0], 1, false));
        r.record_search([0, 5, 0], 1, false, &[]);
        assert!(!r.search_due([0, 5, 0], 1, false));
        assert!(r.search_due([0, 6, 0], 1, false));
        assert!(r.search_due([0, 5, 0], 2, false));
        assert!(r.search_due([0, 5, 0], 1, true), "culling turned off");
    }

    #[test]
    fn reached_sections_are_wanted_and_meshed_once() {
        let mut r = Residency::new();
        r.record_search([0, 5, 0], 1, false, &[[0, 5, 0], [0, 4, 0], [1, 5, 0]]);
        assert_eq!(r.wanted([0, 0, 0]), 0b11_0000);
        assert_eq!(r.wanted([1, 0, 0]), 0b10_0000);
        let mut needing: Vec<_> = r.needing_meshes().collect();
        needing.sort();
        assert_eq!(needing, vec![[0, 0, 0], [1, 0, 0]]);

        r.submitted([0, 0, 0], 0b11_0000, 0);
        assert_eq!(r.to_mesh([0, 0, 0], 0), 0);
        assert_eq!(
            r.to_mesh([0, 0, 0], 0b1010_0000),
            0b10_0000,
            "a changed section is meshed again, if it's wanted"
        );
    }

    #[test]
    fn only_sections_with_something_to_draw_are_drawn() {
        let mut r = Residency::new();
        r.record_search([0, 5, 0], 1, false, &[[0, 5, 0], [0, 4, 0]]);
        r.submitted([0, 0, 0], 0b11_0000, 0);
        let updates = r.finished([0, 0, 0], vec![(4, some_mesh()), (5, ChunkMesh::default())]);
        assert_eq!(
            updates.len(),
            1,
            "an empty section the renderer never had needs no update"
        );
        assert_eq!(r.drawn_sections().collect::<Vec<_>>(), vec![[0, 4, 0]]);

        // The chunk changes and section 4 is now empty: the renderer is told.
        r.submitted([0, 0, 0], 0b11_0000, 0b11_0000);
        let updates = r.finished(
            [0, 0, 0],
            vec![(4, ChunkMesh::default()), (5, ChunkMesh::default())],
        );
        assert_eq!(removed(&updates), vec![[0, 4, 0]]);
        assert_eq!(r.drawn_count(), 0);
    }

    #[test]
    fn sections_out_of_sight_are_kept_for_a_few_moves_then_dropped() {
        let mut r = Residency::new();
        r.record_search([0, 5, 0], 1, false, &[[0, 5, 0], [3, 5, 0]]);
        r.submitted([3, 0, 0], 1 << 5, 0);
        r.finished([3, 0, 0], vec![(5, some_mesh())]);

        // The camera moves away into sections that don't reach [3, 5, 0] any more.
        for step in 1..KEEP_MOVES {
            let updates = r.record_search([0, 5, step as i32], 1, false, &[[0, 5, step as i32]]);
            assert!(updates.is_empty(), "still kept after {step} moves");
        }
        let updates = r.record_search([0, 5, 100], 1, false, &[[0, 5, 100]]);
        assert_eq!(removed(&updates), vec![[3, 5, 0]]);
        assert_eq!(r.wanted([3, 0, 0]), 0);
        assert_eq!(r.to_mesh([3, 0, 0], 0), 0);
    }

    #[test]
    fn a_search_that_reaches_a_section_again_keeps_it() {
        let mut r = Residency::new();
        r.record_search([0, 5, 0], 1, false, &[[0, 5, 0], [3, 5, 0]]);
        // Back and forth over a boundary, reaching it every other move.
        for step in 0..3 * KEEP_MOVES {
            let reached: &[SectionPos] = if step % 2 == 0 {
                &[[0, 6, 0]]
            } else {
                &[[0, 5, 0], [3, 5, 0]]
            };
            let camera = reached[0];
            r.record_search(camera, 1, false, reached);
            assert_eq!(r.wanted([3, 0, 0]), 1 << 5);
        }
    }

    #[test]
    fn a_job_for_a_section_no_longer_wanted_is_thrown_away() {
        let mut r = Residency::new();
        r.record_search([0, 5, 0], 1, false, &[[0, 5, 0]]);
        r.submitted([0, 0, 0], 1 << 5, 0);
        // Results carry a section the job wasn't asked for (as if wanted at the time).
        let updates = r.finished([0, 0, 0], vec![(5, some_mesh()), (9, some_mesh())]);
        assert_eq!(
            updates.iter().map(|u| u.pos).collect::<Vec<_>>(),
            vec![[0, 5, 0]]
        );
    }

    #[test]
    fn unloading_a_chunk_removes_its_drawn_sections() {
        let mut r = Residency::new();
        r.record_search([0, 5, 0], 1, false, &[[0, 5, 0], [0, 6, 0]]);
        r.submitted([0, 0, 0], 0b110_0000, 0);
        r.finished([0, 0, 0], vec![(5, some_mesh()), (6, some_mesh())]);
        let mut gone = removed(&r.unloaded([0, 0, 0]));
        gone.sort();
        assert_eq!(gone, vec![[0, 5, 0], [0, 6, 0]]);
        assert_eq!(r.drawn_count(), 0);
        assert_eq!(r.wanted([0, 0, 0]), 0);
    }
}
