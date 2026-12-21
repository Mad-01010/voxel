//! Builds chunk meshes on worker threads, a section (16 layers) at a time. Jobs carry a copy of everything the mesher
//! reads, so workers never touch the world; results come back through a channel and
//! are collected on the main thread.

pub mod ao;
pub mod mesh;
pub mod mesh_input;
pub mod mesher;

use std::{
    collections::HashSet,
    sync::mpsc::{Receiver, Sender, channel},
};

use crate::{
    blocks::appearance::make_vertex, meshing::mesh::ChunkMesh, meshing::mesh_input::MeshInput,
    meshing::mesher::build_section_mesh, world::chunk::ChunkPos, world::store::SectionVersions,
    world::visibility::SECTIONS,
};

/// A set of a chunk's sections: bit `s` stands for section `s` (0 at the bottom).
pub type SectionMask = u32;

/// The sections in a set, bottom first.
///
/// * `mask`: The set.
pub fn sections_in(mask: SectionMask) -> impl Iterator<Item = usize> {
    (0..SECTIONS).filter(move |s| mask & (1 << s) != 0)
}

/// Every section of a chunk.
pub const ALL_SECTIONS: SectionMask = (1 << SECTIONS) - 1;

/// Builds some of a chunk's sections: what a worker does.
///
/// * `input`: The chunk and its border, at least round those sections.
/// * `sections`: The sections.
///
/// Returns each one and its mesh, bottom first.
pub fn mesh_sections(input: &MeshInput, sections: SectionMask) -> Vec<(usize, ChunkMesh)> {
    sections_in(sections)
        .map(|section| {
            // Each vertex carries the climate where it is, for the shader to colour grass and
            // leaves by.
            let mesh = build_section_mesh(input, section, |position, face, uv, part, light| {
                make_vertex(position, face, uv, part, light, input.climate_at(position))
            });
            (section, mesh)
        })
        .collect()
}

/// One chunk to mesh, with everything the worker needs, copied out of the world.
pub struct MeshJob {
    /// The chunk to mesh.
    pub pos: ChunkPos,
    /// The chunk's sections' versions when the copy was taken. They come back with the
    /// result, so the world can tell which sections have changed since: their meshes are
    /// stale.
    pub versions: SectionVersions,
    /// Which of the chunk's sections to mesh.
    pub sections: SectionMask,
    /// Those sections of the chunk plus a one-cell border round them.
    pub input: MeshInput,
}

/// A finished mesh, as it comes back from a worker.
pub struct MeshResult {
    /// The chunk that was meshed.
    pub pos: ChunkPos,
    /// The sections' versions the job was started with. Compare each with the world's
    /// current one, and discard the section's mesh if they differ.
    pub versions: SectionVersions,
    /// Each section asked for and its geometry, opaque and translucent, bottom first.
    /// Both parts are empty for a section with no visible faces.
    pub meshes: Vec<(usize, ChunkMesh)>,
}

/// Starts mesh jobs on worker threads and collects the results.
///
/// Tracks which chunks are being meshed so the game can avoid starting a second job
/// for the same chunk and can cap how many run at once. It doesn't decide whether a
/// result is still wanted: that's the version check, made by the caller.
pub struct MeshScheduler {
    /// Workers send finished results back through this.
    tx: Sender<MeshResult>,
    /// The main thread collects them from here.
    rx: Receiver<MeshResult>,
    /// The chunks being meshed right now. A
    /// chunk stays in here until its result has been polled, not just until the
    /// worker finishes.
    in_flight: HashSet<ChunkPos>,
}

impl MeshScheduler {
    /// Creates a scheduler with nothing in flight.
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            in_flight: HashSet::new(),
        }
    }

    /// How many jobs are in flight, including finished ones not yet polled. Used to
    /// cap how many run at once.
    pub fn in_flight_count(&self) -> usize {
        self.in_flight.len()
    }

    /// Whether a job for this chunk is in flight, including a finished one not yet
    /// polled.
    ///
    /// * `pos`: The chunk to check.
    pub fn is_in_flight(&self, pos: ChunkPos) -> bool {
        self.in_flight.contains(&pos)
    }

    /// Starts meshing some of a chunk's sections on a worker thread.
    ///
    /// The result arrives through [`MeshScheduler::poll`]. If the scheduler has been
    /// dropped by the time the worker finishes, the result is discarded.
    ///
    /// The caller should check [`MeshScheduler::is_in_flight`] first. Unlike the
    /// light scheduler, this doesn't enforce it: submitting a chunk that's already
    /// being meshed would mark it as done as soon as the first result is polled,
    /// while the second job is still running.
    ///
    /// * `job`: The chunk to mesh.
    pub fn submit(&mut self, job: MeshJob) {
        self.in_flight.insert(job.pos);
        let tx = self.tx.clone();
        rayon::spawn(move || {
            let _ = tx.send(MeshResult {
                pos: job.pos,
                versions: job.versions,
                meshes: mesh_sections(&job.input, job.sections),
            });
        });
    }

    /// Collects finished meshes, without waiting for any that are still running.
    ///
    /// * `max`: The most results to take this call. Any others stay queued, and their
    ///   chunks stay in flight, until a later call. This is what spreads GPU uploads
    ///   across frames.
    ///
    /// Returns the finished results, at most `max` of them, in the order they
    /// finished. Some may be stale: check each one's `versions` against the world's.
    pub fn poll(&mut self, max: usize) -> Vec<MeshResult> {
        let mut results = Vec::with_capacity(max);
        while results.len() < max {
            match self.rx.try_recv() {
                Ok(result) => {
                    self.in_flight.remove(&result.pos);
                    results.push(result);
                }
                Err(_) => break,
            }
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_lists_its_sections_bottom_first() {
        assert_eq!(sections_in(0b1010_0001).collect::<Vec<_>>(), vec![0, 5, 7]);
        assert_eq!(sections_in((1 << SECTIONS) - 1).count(), SECTIONS);
        assert_eq!(sections_in(0).count(), 0);
    }
}
