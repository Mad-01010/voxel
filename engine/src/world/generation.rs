//! Generates chunks on rayon's thread pool, and hands them back to the main thread.
//!
//! A chunk takes two kinds of job, because surface features (trees, plants) can reach
//! into the chunks next to the one they start in (see `worldgen::features`):
//!
//! 1. **Proto** jobs: generate a chunk's terrain up to its caves (`generate_proto`),
//!    and work out its features (`features`), as a list of block placements that may
//!    land in its neighbours.
//! 2. **Finish** jobs: once a chunk's proto and the features of all 9 chunks around it
//!    are in, apply the features that land in it (`finish`), then turn it into an
//!    engine chunk.
//!
//! The scheduler keeps what it's worked out between jobs:
//! - **Features** for every chunk it's generated, until [`GenScheduler::forget`] drops
//!   the far ones. Each chunk's features are used by 9 finishes (its own and its 8
//!   neighbours'), so neighbouring chunks share them instead of each redoing them. The
//!   lists are small (empty, for now); the protos are not.
//! - **Protos** only while that chunk is waiting to be finished. If it's wanted again
//!   later, its proto job runs again: it gives the same answer.
//!
//! The world is one chunk tall: only chunks at y = 0 have terrain (as in
//! `world::generate_chunk`). Anything submitted at another height comes back as an
//! empty chunk, without running a job. So inside, chunks are keyed by column, `(x, z)`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use worldgen::features::{Placements, neighbourhood};
use worldgen::fill::{ChunkGenerator, TerrainChunk};

use crate::{
    world::chunk::{Chunk, ChunkPos},
    world::chunk_from_terrain,
};

/// A chunk on the y = 0 layer, `(x, z)` in chunks.
type Column = (i32, i32);

/// A generated chunk, ready to insert.
pub struct GenResult {
    pub pos: ChunkPos,
    pub chunk: Chunk,
}

/// What comes back from a job.
enum Done {
    /// A chunk's proto and its features.
    Proto {
        column: Column,
        proto: TerrainChunk,
        features: Placements,
    },
    /// A finished chunk.
    Finished(GenResult),
}

/// Generates chunks off the main thread. See the module docs.
pub struct GenScheduler {
    generator: Arc<ChunkGenerator>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    /// Chunks submitted and not yet in a finish job.
    waiting: HashSet<Column>,
    /// Chunks in a finish job.
    finishing: HashSet<Column>,
    /// Finished chunks not yet handed out by `poll`, oldest first.
    ready: Vec<GenResult>,
    /// Chunks with a proto job running.
    proto_jobs: HashSet<Column>,
    /// The protos of waiting chunks.
    protos: HashMap<Column, Arc<TerrainChunk>>,
    /// Every chunk's features, until forgotten.
    features: HashMap<Column, Arc<Placements>>,
    /// How many proto jobs have been started, ever (for tests and stats).
    protos_started: usize,
}

impl GenScheduler {
    pub fn new(generator: Arc<ChunkGenerator>) -> Self {
        let (tx, rx) = channel();
        Self {
            generator,
            tx,
            rx,
            waiting: HashSet::new(),
            finishing: HashSet::new(),
            ready: Vec::new(),
            proto_jobs: HashSet::new(),
            protos: HashMap::new(),
            features: HashMap::new(),
            protos_started: 0,
        }
    }

    /// How many chunks have been submitted and not yet handed back by `poll`.
    pub fn in_flight_count(&self) -> usize {
        self.waiting.len() + self.finishing.len() + self.ready.len()
    }

    /// Whether a chunk has been submitted and not yet handed back by `poll`.
    pub fn is_in_flight(&self, pos: ChunkPos) -> bool {
        let column = (pos[0], pos[2]);
        let on_layer =
            pos[1] == 0 && (self.waiting.contains(&column) || self.finishing.contains(&column));
        on_layer || self.ready.iter().any(|r| r.pos == pos)
    }

    /// How many proto jobs have been started, ever.
    pub fn protos_started(&self) -> usize {
        self.protos_started
    }

    /// How many protos and feature lists are being kept.
    pub fn cached(&self) -> (usize, usize) {
        (self.protos.len(), self.features.len())
    }

    /// Starts generating a chunk. It comes back from [`GenScheduler::poll`] when done.
    ///
    /// Panics if it's already in flight.
    pub fn submit(&mut self, pos: ChunkPos) {
        assert!(!self.is_in_flight(pos), "chunk {pos:?} submitted twice");
        if pos[1] != 0 {
            // Above or below the world: nothing to generate.
            self.ready.push(GenResult {
                pos,
                chunk: Chunk::new(),
            });
            return;
        }
        let home = (pos[0], pos[2]);
        self.waiting.insert(home);
        for around in neighbourhood(home.0, home.1) {
            let missing = !self.features.contains_key(&around)
                || (around == home && !self.protos.contains_key(&home));
            if missing {
                self.start_proto(around);
            }
        }
        self.try_finish(home);
    }

    /// Hands back up to `max` finished chunks, oldest first, after taking in whatever
    /// jobs have finished since last time (and starting the finishes they allow).
    pub fn poll(&mut self, max: usize) -> Vec<GenResult> {
        while let Ok(done) = self.rx.try_recv() {
            match done {
                Done::Proto {
                    column,
                    proto,
                    features,
                } => self.proto_done(column, proto, features),
                Done::Finished(result) => {
                    self.finishing.remove(&(result.pos[0], result.pos[2]));
                    self.ready.push(result);
                }
            }
        }
        let take = max.min(self.ready.len());
        self.ready.drain(..take).collect()
    }

    /// Drops the features kept for chunks that `keep` says no to (by `x, z`), unless a
    /// waiting chunk still needs them. Call it now and then with the chunks near the
    /// camera, a little past where chunks unload, so walking back and forth over the
    /// edge doesn't keep redoing them.
    pub fn forget(&mut self, keep: impl Fn(i32, i32) -> bool) {
        let needed: HashSet<Column> = self
            .waiting
            .iter()
            .flat_map(|&(x, z)| neighbourhood(x, z))
            .collect();
        self.features
            .retain(|&(x, z), _| keep(x, z) || needed.contains(&(x, z)));
    }

    /// Starts a proto job for a chunk, unless one's running.
    fn start_proto(&mut self, column: Column) {
        if !self.proto_jobs.insert(column) {
            return;
        }
        self.protos_started += 1;
        let generator = Arc::clone(&self.generator);
        let tx = self.tx.clone();
        rayon::spawn(move || {
            let (x, z) = column;
            let proto = generator.generate_proto(x, z);
            let features = generator.features(&proto, x, z);
            // The scheduler may have been dropped; then nobody wants this.
            let _ = tx.send(Done::Proto {
                column,
                proto,
                features,
            });
        });
    }

    /// Takes in a chunk's proto and features, then starts any finishes they complete.
    fn proto_done(&mut self, done: Column, proto: TerrainChunk, features: Placements) {
        self.proto_jobs.remove(&done);
        self.features.insert(done, Arc::new(features));
        if self.waiting.contains(&done) {
            self.protos.insert(done, Arc::new(proto));
        }
        for around in neighbourhood(done.0, done.1) {
            self.try_finish(around);
        }
    }

    /// Starts finishing a waiting chunk, if its proto and all 9 feature lists around it
    /// are in. Afterwards the proto isn't needed: it's dropped.
    fn try_finish(&mut self, home: Column) {
        if !self.waiting.contains(&home) || !self.protos.contains_key(&home) {
            return;
        }
        let Some(origins) = neighbourhood(home.0, home.1)
            .iter()
            .map(|around| self.features.get(around).cloned())
            .collect::<Option<Vec<Arc<Placements>>>>()
        else {
            return;
        };
        let proto = self.protos.remove(&home).expect("checked above");
        self.waiting.remove(&home);
        self.finishing.insert(home);
        let tx = self.tx.clone();
        rayon::spawn(move || {
            let lists: Vec<&Placements> = origins.iter().map(Arc::as_ref).collect();
            let terrain =
                ChunkGenerator::finish(Arc::unwrap_or_clone(proto), home.0, home.1, &lists);
            let chunk = chunk_from_terrain(&terrain);
            let _ = tx.send(Done::Finished(GenResult {
                pos: [home.0, 0, home.1],
                chunk,
            }));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::chunk::{BlockId, CHUNK_X, CHUNK_Y, CHUNK_Z};
    use crate::world::generate_chunk;
    use std::time::{Duration, Instant};

    fn scheduler() -> GenScheduler {
        GenScheduler::new(Arc::new(ChunkGenerator::new(42)))
    }

    /// Whether two chunks hold the same blocks everywhere.
    fn same(a: &Chunk, b: &Chunk) -> bool {
        (0..CHUNK_Z)
            .all(|z| (0..CHUNK_Y).all(|y| (0..CHUNK_X).all(|x| a.get(x, y, z) == b.get(x, y, z))))
    }

    /// Polls until `count` chunks have come back (or panics after a while).
    fn wait_for(scheduler: &mut GenScheduler, count: usize) -> Vec<GenResult> {
        let start = Instant::now();
        let mut results = Vec::new();
        while results.len() < count {
            assert!(start.elapsed() < Duration::from_secs(60), "timed out");
            results.extend(scheduler.poll(usize::MAX));
            std::thread::sleep(Duration::from_millis(5));
        }
        results
    }

    #[test]
    fn a_chunk_comes_back_as_generated() {
        let mut s = scheduler();
        s.submit([3, 0, -2]);
        let results = wait_for(&mut s, 1);
        assert_eq!(results[0].pos, [3, 0, -2]);
        assert!(same(
            &results[0].chunk,
            &generate_chunk(&ChunkGenerator::new(42), [3, 0, -2])
        ));
    }

    #[test]
    fn a_chunk_is_in_flight_until_polled() {
        let mut s = scheduler();
        s.submit([0, 0, 0]);
        assert!(s.is_in_flight([0, 0, 0]));
        assert!(!s.is_in_flight([0, 1, 0]), "same column, different chunk");
        assert_eq!(s.in_flight_count(), 1);
        wait_for(&mut s, 1);
        assert!(!s.is_in_flight([0, 0, 0]));
        assert_eq!(s.in_flight_count(), 0);
    }

    #[test]
    fn poll_hands_back_at_most_max() {
        let mut s = scheduler();
        for x in 0..3 {
            s.submit([x, 0, 0]);
        }
        // Let poll take every finished chunk in, but hand none out.
        let start = Instant::now();
        while s.ready.len() < 3 {
            assert!(start.elapsed() < Duration::from_secs(60), "timed out");
            s.poll(0);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(s.poll(2).len(), 2);
        assert_eq!(s.poll(2).len(), 1);
    }

    #[test]
    fn polling_with_nothing_submitted_gives_nothing() {
        assert!(scheduler().poll(10).is_empty());
    }

    #[test]
    #[should_panic(expected = "submitted twice")]
    fn submitting_twice_panics() {
        let mut s = scheduler();
        s.submit([0, 0, 0]);
        s.submit([0, 0, 0]);
    }

    #[test]
    fn chunks_off_the_y0_layer_are_empty_and_need_no_jobs() {
        let mut s = scheduler();
        s.submit([0, 1, 0]);
        assert!(s.is_in_flight([0, 1, 0]));
        let results = s.poll(10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].chunk.get(5, 5, 5), Some(BlockId::Air));
        assert_eq!(s.protos_started(), 0);
    }

    #[test]
    fn neighbours_share_their_features() {
        // A 3x3 block of chunks needs the 5x5 around it: 25 proto jobs, not 9 * 9.
        let mut s = scheduler();
        for x in 0..3 {
            for z in 0..3 {
                s.submit([x, 0, z]);
            }
        }
        wait_for(&mut s, 9);
        assert_eq!(s.protos_started(), 25);
    }

    #[test]
    fn protos_are_dropped_once_finished() {
        let mut s = scheduler();
        s.submit([0, 0, 0]);
        wait_for(&mut s, 1);
        // Neighbours' protos come back too, but only their features are kept.
        let start = Instant::now();
        while s.cached().1 < 9 {
            assert!(start.elapsed() < Duration::from_secs(60), "timed out");
            s.poll(0);
        }
        assert_eq!(s.cached(), (0, 9));
    }

    #[test]
    fn forgotten_features_are_worked_out_again() {
        let mut s = scheduler();
        s.submit([0, 0, 0]);
        wait_for(&mut s, 1);
        s.forget(|_, _| false);
        assert_eq!(s.cached(), (0, 0));
        s.submit([0, 0, 0]);
        wait_for(&mut s, 1);
        assert_eq!(s.protos_started(), 18);
    }

    #[test]
    fn features_a_waiting_chunk_needs_are_kept() {
        let mut s = scheduler();
        s.submit([0, 0, 0]);
        wait_for(&mut s, 1);
        s.submit([1, 0, 0]);
        s.forget(|_, _| false);
        // Chunks 0 and 1 share 6 neighbours: those stay for chunk 1's finish.
        assert_eq!(s.cached().1, 6);
        wait_for(&mut s, 1);
    }
}
