//! Builds chunk meshes on worker threads. Jobs carry a copy of everything the mesher
//! reads, so workers never touch the world; results come back through a channel and
//! are collected on the main thread.

use std::{
    collections::HashMap,
    sync::mpsc::{Receiver, Sender, channel},
};

use crate::{
    appearance::make_vertex, chunk::ChunkPos, mesh::MeshData, mesh_input::MeshInput,
    mesher::build_chunk_mesh,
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
    /// The geometry. Empty if the chunk has no visible faces.
    pub mesh: MeshData,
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
            let mesh = build_chunk_mesh(&job.input, make_vertex);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::BlockId;
    use std::time::{Duration, Instant};

    /// A job whose chunk is empty apart from one stone block, so it meshes to six faces.
    fn job_at(pos: ChunkPos, version: u64) -> MeshJob {
        let mut input = MeshInput::new();
        input.set(5, 5, 5, BlockId::Stone, 0);
        MeshJob {
            pos,
            version,
            input,
        }
    }

    /// Polls until `count` results have arrived, or panics after a few seconds. Never
    /// asks for more than are still missing.
    fn wait_for(scheduler: &mut MeshScheduler, count: usize) -> Vec<MeshResult> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut results = Vec::new();
        while results.len() < count {
            assert!(Instant::now() < deadline, "timed out waiting for mesh jobs");
            results.extend(scheduler.poll(count - results.len()));
            std::thread::sleep(Duration::from_millis(1));
        }
        results
    }

    #[test]
    fn a_new_scheduler_has_nothing_in_flight_or_finished() {
        let mut s = MeshScheduler::new();
        assert_eq!(s.in_flight_count(), 0);
        assert!(!s.is_in_flight([0, 0, 0]));
        assert!(s.poll(8).is_empty());
    }

    #[test]
    fn a_chunk_stays_in_flight_until_its_result_is_polled() {
        let mut s = MeshScheduler::new();
        s.submit(job_at([1, 0, 2], 0));
        assert!(s.is_in_flight([1, 0, 2]));
        assert!(!s.is_in_flight([2, 0, 1]), "only the submitted chunk");
        assert_eq!(s.in_flight_count(), 1);

        wait_for(&mut s, 1);
        assert!(!s.is_in_flight([1, 0, 2]));
        assert_eq!(s.in_flight_count(), 0);
    }

    #[test]
    fn the_result_carries_its_chunk_version_and_mesh() {
        let mut s = MeshScheduler::new();
        s.submit(job_at([3, 0, -4], 17));

        let r = &wait_for(&mut s, 1)[0];
        assert_eq!(r.pos, [3, 0, -4]);
        assert_eq!(r.version, 17, "the version comes back untouched");
        assert_eq!(r.mesh.vertices.len(), 6 * 4, "one block, six faces");
        assert_eq!(r.mesh.indices.len(), 6 * 6);
    }

    #[test]
    fn an_empty_chunk_comes_back_with_an_empty_mesh() {
        let mut s = MeshScheduler::new();
        s.submit(MeshJob {
            pos: [0, 0, 0],
            version: 0,
            input: MeshInput::new(),
        });
        let r = &wait_for(&mut s, 1)[0];
        assert!(r.mesh.vertices.is_empty() && r.mesh.indices.is_empty());
    }

    #[test]
    fn several_chunks_each_get_their_own_result() {
        let mut s = MeshScheduler::new();
        let jobs = [([0, 0, 0], 1), ([1, 0, 0], 2), ([0, 0, 1], 3)];
        for (pos, version) in jobs {
            s.submit(job_at(pos, version));
        }
        assert_eq!(s.in_flight_count(), 3);

        let mut got: Vec<_> = wait_for(&mut s, 3)
            .iter()
            .map(|r| (r.pos, r.version))
            .collect();
        got.sort();
        let mut expected = jobs.to_vec();
        expected.sort();
        assert_eq!(got, expected, "each result matches its own job's version");
    }

    #[test]
    fn poll_takes_at_most_max_and_leaves_the_rest_in_flight() {
        let mut s = MeshScheduler::new();
        let jobs = [[0, 0, 0], [1, 0, 0], [2, 0, 0]];
        for pos in jobs {
            s.submit(job_at(pos, 0));
        }

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = 0;
        while seen < jobs.len() {
            assert!(Instant::now() < deadline, "timed out waiting for mesh jobs");
            let got = s.poll(1);
            assert!(got.len() <= 1, "poll(1) returned {}", got.len());
            seen += got.len();
            assert_eq!(
                s.in_flight_count(),
                jobs.len() - seen,
                "unpolled jobs stay in flight"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
