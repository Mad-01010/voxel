//! Builds chunk meshes on worker threads. Jobs carry a copy of everything the mesher
//! reads, so workers never touch the world; results come back through a channel and
//! are collected on the main thread.

pub mod mesher;
pub mod mesh;
pub mod mesh_input;
pub mod ao;

use std::{
    collections::HashMap,
    sync::mpsc::{Receiver, Sender, channel},
};

use crate::{
    blocks::appearance::make_vertex, world::chunk::ChunkPos, meshing::mesh::ChunkMesh, meshing::mesh_input::MeshInput,
    meshing::mesher::build_chunk_mesh,
};

/// One chunk to mesh, with everything the worker needs, copied out of the world.
pub struct MeshJob {
    /// The chunk to mesh.
    pub pos: ChunkPos,
    /// The chunk's version when the copy was taken. Comes back with the result, so
    /// the game can tell whether the chunk has changed since and the mesh is stale.
    pub version: u64,
    /// The chunk plus a one-cell border of its neighbours.
    pub input: MeshInput,
}

/// A finished mesh, as it comes back from a worker.
pub struct MeshResult {
    /// The chunk that was meshed.
    pub pos: ChunkPos,
    /// The version the job was started with. Compare it with the world's current
    /// version for the chunk, and discard the result if they differ.
    pub version: u64,
    /// The geometry, opaque and translucent. Both empty if the chunk has no visible
    /// faces.
    pub mesh: ChunkMesh,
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
    /// The chunks being meshed right now, with the version each job started with. A
    /// chunk stays in here until its result has been polled, not just until the
    /// worker finishes.
    in_flight: HashMap<ChunkPos, u64>,
}

impl MeshScheduler {
    /// Creates a scheduler with nothing in flight.
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            in_flight: HashMap::new(),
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
        self.in_flight.contains_key(&pos)
    }

    /// Starts meshing a chunk on a worker thread.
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
        self.in_flight.insert(job.pos, job.version);
        let tx = self.tx.clone();
        rayon::spawn(move || {
            // Each vertex carries the climate where it is, for the shader to colour
            // grass and leaves by.
            let input = &job.input;
            let mesh = build_chunk_mesh(input, |position, face, uv, part, light| {
                make_vertex(position, face, uv, part, light, input.climate_at(position))
            });
            let _ = tx.send(MeshResult {
                pos: job.pos,
                version: job.version,
                mesh,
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
    /// finished. Some may be stale: check each one's `version` against the world's.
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
