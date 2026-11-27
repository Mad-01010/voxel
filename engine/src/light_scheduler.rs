//! Runs relights on worker threads. Same shape as the mesh scheduler, with one extra
//! rule: two relights whose regions overlap must never run at the same time.
//!
//! A job doesn't copy the world: it holds shared handles to the chunks around it, and
//! the worker does all the copying. The main thread's share of a relight is cloning a
//! few `Arc`s to start it and swapping a few in when it's done.

use std::{
    collections::HashSet,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
};

use crate::{
    chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z, Chunk, ChunkPos},
    light::{ChunkLight, LightGrid, LightRegion, chunks_affected_by, relight_region},
    world::split_world_pos,
};

/// One chunk as a relight sees it: its blocks and its light, shared with the world.
///
/// Cloning one is two reference-count bumps, not a copy. The world copies a chunk only
/// if it edits it while a job still holds it (see `Arc::make_mut`).
#[derive(Clone)]
pub struct ChunkSnapshot {
    /// The chunk's blocks.
    pub blocks: Arc<Chunk>,
    /// The chunk's block and sky light when the job started.
    pub light: Arc<ChunkLight>,
}

/// Everything a relight needs: the chunk to light, and the 3x3 chunks around it.
pub struct LightJob {
    /// The chunk to light.
    pub pos: ChunkPos,
    /// The 3x3 chunks around `pos` on x and z (the world is one chunk high), indexed by
    /// [`neighbour_index`]. `None` where a chunk isn't loaded.
    pub neighbours: [Option<ChunkSnapshot>; 9],
}

/// A finished relight: new light for the chunks it changed, and which meshes went stale.
pub struct LightResult {
    /// The chunk that was lit.
    pub pos: ChunkPos,
    /// Fresh light for every chunk whose light changed. Chunks the relight didn't
    /// change are left out, so the world keeps what it has for them.
    pub lights: Vec<(ChunkPos, ChunkLight)>,
    /// Every chunk whose mesh reads a changed cell, whether or not it's still loaded.
    pub affected: Vec<ChunkPos>,
}

/// Where the neighbour at offset (`dx`, `dz`) from a job's centre sits in
/// [`LightJob::neighbours`].
///
/// * `dx`, `dz`: The offset, each -1, 0 or 1.
pub fn neighbour_index(dx: i32, dz: i32) -> usize {
    debug_assert!((-1..=1).contains(&dx) && (-1..=1).contains(&dz));
    ((dx + 1) + 3 * (dz + 1)) as usize
}

/// The world position of a chunk's minimum corner.
fn chunk_origin(pos: ChunkPos) -> [i32; 3] {
    [
        pos[0] * CHUNK_X as i32,
        pos[1] * CHUNK_Y as i32,
        pos[2] * CHUNK_Z as i32,
    ]
}

/// Copies the snapshot into a flat region for the flood fill: opacity, block light and
/// sky light of all nine chunks. Chunks that weren't loaded stay opaque and dark.
///
/// * `center`: The job's centre chunk.
/// * `neighbours`: The 3x3 chunks around it, as in [`LightJob::neighbours`].
pub fn build_region(center: ChunkPos, neighbours: &[Option<ChunkSnapshot>; 9]) -> LightRegion {
    let mut region = LightRegion::new(chunk_origin([center[0] - 1, center[1], center[2] - 1]));
    for dz in -1..=1 {
        for dx in -1..=1 {
            let Some(snapshot) = &neighbours[neighbour_index(dx, dz)] else {
                continue;
            };
            let base = chunk_origin([center[0] + dx, center[1], center[2] + dz]);
            for z in 0..CHUNK_Z {
                for y in 0..CHUNK_Y {
                    for x in 0..CHUNK_X {
                        let world = [base[0] + x as i32, base[1] + y as i32, base[2] + z as i32];
                        let opaque = snapshot.blocks.get(x, y, z).is_none_or(|b| b.is_opaque());
                        // set_cell resets sky to 0, so sky is set after it.
                        region.set_cell(world, opaque, snapshot.light.get(x, y, z).unwrap());
                        region.set_sky_light(world, snapshot.light.get_sky(x, y, z).unwrap());
                    }
                }
            }
        }
    }
    region
}

/// The light sources in a chunk, as world position and level.
///
/// * `pos`: The chunk's position.
/// * `chunk`: Its blocks.
pub fn emitters_in(pos: ChunkPos, chunk: &Chunk) -> Vec<([i32; 3], u8)> {
    let origin = chunk_origin(pos);
    let mut emitters = Vec::new();
    for z in 0..CHUNK_Z {
        for y in 0..CHUNK_Y {
            for x in 0..CHUNK_X {
                let level = chunk.get(x, y, z).map_or(0, |b| b.emission());
                if level > 0 {
                    emitters.push((
                        [
                            origin[0] + x as i32,
                            origin[1] + y as i32,
                            origin[2] + z as i32,
                        ],
                        level,
                    ));
                }
            }
        }
    }
    emitters
}

/// Copies the region's light out into a fresh [`ChunkLight`] for each loaded chunk
/// that has a changed cell in it.
///
/// * `region`: The region after the relight.
/// * `center`: The job's centre chunk.
/// * `neighbours`: The snapshot the region was built from, to know which were loaded.
/// * `changed`: Every position whose light changed.
pub fn split_region(
    region: &LightRegion,
    center: ChunkPos,
    neighbours: &[Option<ChunkSnapshot>; 9],
    changed: &[[i32; 3]],
) -> Vec<(ChunkPos, ChunkLight)> {
    let touched: HashSet<ChunkPos> = changed.iter().map(|&p| split_world_pos(p).0).collect();

    let mut lights = Vec::new();
    for dz in -1..=1 {
        for dx in -1..=1 {
            let pos = [center[0] + dx, center[1], center[2] + dz];
            if neighbours[neighbour_index(dx, dz)].is_none() || !touched.contains(&pos) {
                continue;
            }
            let base = chunk_origin(pos);
            let mut light = ChunkLight::new();
            for z in 0..CHUNK_Z {
                for y in 0..CHUNK_Y {
                    for x in 0..CHUNK_X {
                        let world = [base[0] + x as i32, base[1] + y as i32, base[2] + z as i32];
                        light.set(x, y, z, region.block_light(world));
                        light.set_sky(x, y, z, region.sky_light(world));
                    }
                }
            }
            lights.push((pos, light));
        }
    }
    lights
}

/// Every chunk whose mesh reads one of the changed cells, each listed once.
///
/// * `changed`: The positions whose light changed.
pub fn affected_chunks(changed: &[[i32; 3]]) -> Vec<ChunkPos> {
    let mut affected: HashSet<ChunkPos> = HashSet::new();
    for &p in changed {
        affected.extend(chunks_affected_by(p));
    }
    affected.into_iter().collect()
}

/// The whole relight, start to finish: what a worker runs. Pure, so it can also be
/// called directly (the tests do).
///
/// * `job`: The relight to run.
pub fn run_light_job(job: LightJob) -> LightResult {
    let LightJob { pos, neighbours } = job;
    let mut region = build_region(pos, &neighbours);
    let emitters = match &neighbours[neighbour_index(0, 0)] {
        Some(centre) => emitters_in(pos, &centre.blocks),
        None => Vec::new(),
    };
    let changed = relight_region(&mut region, pos, &emitters);
    LightResult {
        pos,
        lights: split_region(&region, pos, &neighbours, &changed),
        affected: affected_chunks(&changed),
    }
}

/// Starts relights on worker threads and collects the results.
///
/// Tracks which jobs are running so that no two overlapping ones run at once: each
/// works on its own snapshot, so overlapping jobs would each miss the other's light,
/// and nothing would ever put it right.
pub struct LightScheduler {
    /// Workers send finished results back through this.
    tx: Sender<LightResult>,
    /// The main thread collects them from here.
    rx: Receiver<LightResult>,
    /// The chunks being lit right now. A chunk stays in here until its result has
    /// been polled, not just until the worker finishes.
    in_flight: HashSet<ChunkPos>,
}

/// Whether two relights would touch the same chunks.
///
/// A region is the 3x3 chunks around its centre, so two overlap when their centres
/// are within 2 chunks of each other on every axis.
///
/// * `a`, `b`: The two centre chunks.
fn overlaps(a: ChunkPos, b: ChunkPos) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= 2)
}

impl LightScheduler {
    /// Creates a scheduler with nothing in flight.
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            in_flight: HashSet::new(),
        }
    }

    /// Whether a relight is running whose region overlaps the one around `pos`.
    ///
    /// Gate on this before submitting a relight, before meshing (a mesh reads light
    /// from the chunks around it), and before editing a block (the edit's light could
    /// be overwritten by the running job's older snapshot).
    ///
    /// * `pos`: The chunk about to be lit, meshed or edited.
    pub fn conflicts(&self, pos: ChunkPos) -> bool {
        self.in_flight.iter().any(|p| overlaps(*p, pos))
    }

    /// How many relights are in flight, including finished ones not yet polled.
    #[allow(dead_code)]
    pub fn in_flight_count(&self) -> usize {
        self.in_flight.len()
    }

    /// Starts a relight on a worker thread.
    ///
    /// The result arrives through [`LightScheduler::poll`]. If the scheduler has been
    /// dropped by the time the worker finishes, the result is discarded. A panic in
    /// the worker aborts the process (rayon's default): better than a chunk stuck in
    /// flight forever.
    ///
    /// * `job`: The relight to run.
    ///
    /// # Panics
    ///
    /// Panics if the job overlaps one already in flight. The caller must have checked
    /// [`LightScheduler::conflicts`]: overlapping jobs would race, and the light they
    /// miss is never recomputed, so this fails loudly instead of letting it happen
    /// quietly.
    pub fn submit(&mut self, job: LightJob) {
        assert!(
            !self.conflicts(job.pos),
            "relight for {:?} submitted while an overlapping one is in flight",
            job.pos
        );
        self.in_flight.insert(job.pos);
        let tx = self.tx.clone();
        rayon::spawn(move || {
            let _ = tx.send(run_light_job(job));
        });
    }

    /// Collects finished relights, without waiting for any that are still running.
    ///
    /// A job stays "in flight" until its result is polled, so apply each one to the
    /// world before submitting anything nearby.
    ///
    /// * `max`: The most results to take this call. Any others stay queued, and their
    ///   jobs stay in flight, until a later call.
    ///
    /// Returns the finished results, at most `max` of them, in the order they
    /// finished.
    pub fn poll(&mut self, max: usize) -> Vec<LightResult> {
        let mut results = Vec::new();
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

impl Default for LightScheduler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chunk::BlockId, light::MAX_LIGHT};
    use std::time::{Duration, Instant};

    // ---- helpers ----

    fn snapshot(blocks: Chunk) -> ChunkSnapshot {
        ChunkSnapshot {
            blocks: Arc::new(blocks),
            light: Arc::new(ChunkLight::new()),
        }
    }

    /// All nine neighbours loaded, open and dark.
    fn open_neighbours() -> [Option<ChunkSnapshot>; 9] {
        std::array::from_fn(|_| Some(snapshot(Chunk::new())))
    }

    /// A chunk with one lamp, 5 blocks in on every axis.
    fn lamp_chunk() -> Chunk {
        let mut c = Chunk::new();
        c.set(5, 5, 5, BlockId::Lamp);
        c
    }

    /// A relight of `pos`: its own chunk holds a lamp, its eight neighbours are open.
    fn job_at(pos: ChunkPos) -> LightJob {
        let mut neighbours = open_neighbours();
        neighbours[neighbour_index(0, 0)] = Some(snapshot(lamp_chunk()));
        LightJob { pos, neighbours }
    }

    /// Polls until `count` results have arrived, or panics after a few seconds.
    fn wait_for(scheduler: &mut LightScheduler, count: usize) -> Vec<LightResult> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut results = Vec::new();
        while results.len() < count {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for light jobs"
            );
            results.extend(scheduler.poll(count - results.len()));
            std::thread::sleep(Duration::from_millis(1));
        }
        results
    }

    // ---- the pure pieces ----

    #[test]
    fn neighbour_index_gives_each_offset_its_own_slot() {
        let mut seen = [false; 9];
        for dz in -1..=1 {
            for dx in -1..=1 {
                let i = neighbour_index(dx, dz);
                assert!(!seen[i], "({dx}, {dz}) -> {i} is taken");
                seen[i] = true;
            }
        }
        assert_eq!(neighbour_index(0, 0), 4, "the centre is in the middle");
    }

    #[test]
    fn build_region_copies_each_neighbour_into_its_place() {
        let mut neighbours: [Option<ChunkSnapshot>; 9] = Default::default();
        let mut blocks = Chunk::new();
        blocks.set(15, 7, 0, BlockId::Stone);
        let mut light = ChunkLight::new();
        light.set(3, 7, 9, 11);
        light.set_sky(3, 7, 9, 4);
        // The (-1, +1) corner neighbour of chunk [2, 0, 5].
        neighbours[neighbour_index(-1, 1)] = Some(ChunkSnapshot {
            blocks: Arc::new(blocks),
            light: Arc::new(light),
        });

        let region = build_region([2, 0, 5], &neighbours);
        let base = chunk_origin([1, 0, 6]);
        let at = |x: i32, y: i32, z: i32| [base[0] + x, base[1] + y, base[2] + z];
        assert!(region.is_opaque(at(15, 7, 0)));
        assert!(!region.is_opaque(at(14, 7, 0)));
        assert_eq!(region.block_light(at(3, 7, 9)), 11);
        assert_eq!(region.sky_light(at(3, 7, 9)), 4);
        // A neighbour that isn't loaded is opaque and dark.
        let centre = chunk_origin([2, 0, 5]);
        assert!(region.is_opaque([centre[0] + 1, 5, centre[2] + 1]));
    }

    #[test]
    fn emitters_are_listed_in_world_coordinates() {
        assert_eq!(
            emitters_in([-1, 0, 2], &lamp_chunk()),
            vec![(
                [-(CHUNK_X as i32) + 5, 5, 2 * CHUNK_Z as i32 + 5],
                MAX_LIGHT
            )]
        );
        assert!(emitters_in([0, 0, 0], &Chunk::new()).is_empty());
    }

    #[test]
    fn split_region_returns_only_loaded_chunks_with_changes() {
        let mut neighbours = open_neighbours();
        neighbours[neighbour_index(1, 0)] = None; // not loaded
        let mut region = build_region([0, 0, 0], &neighbours);
        region.set_block_light([3, 4, 5], 9);

        let lights = split_region(&region, [0, 0, 0], &neighbours, &[[3, 4, 5]]);
        assert_eq!(lights.len(), 1, "only the centre had a change");
        let (pos, light) = &lights[0];
        assert_eq!(*pos, [0, 0, 0]);
        assert_eq!(light.get(3, 4, 5), Some(9));
        assert_eq!(light.get(4, 4, 5), Some(0));
    }

    #[test]
    fn affected_chunks_lists_each_chunk_once_including_across_borders() {
        let mut affected = affected_chunks(&[[3, 4, 5], [4, 4, 5], [0, 4, 5]]);
        affected.sort();
        assert_eq!(affected, vec![[-1, 0, 0], [0, 0, 0]]);
        assert!(affected_chunks(&[]).is_empty());
    }

    #[test]
    fn a_relight_returns_new_light_for_every_chunk_it_reached() {
        let pos = [0, 0, 0];
        let result = run_light_job(job_at(pos));
        assert_eq!(result.pos, pos);

        let centre = &result
            .lights
            .iter()
            .find(|(p, _)| *p == pos)
            .expect("centre lit")
            .1;
        assert_eq!(centre.get(5, 5, 5), Some(MAX_LIGHT));
        assert_eq!(centre.get(6, 5, 5), Some(MAX_LIGHT - 1));
        assert_eq!(centre.get_sky(9, 0, 9), Some(MAX_LIGHT), "sky light too");

        // The lamp is 6 blocks from the -x and -z faces, so its light reaches those
        // neighbours; sky light spills sideways into all of them.
        assert_eq!(result.lights.len(), 9);
        assert!(result.affected.contains(&[-1, 0, 0]));
        assert!(result.affected.contains(&pos));
    }

    #[test]
    fn a_relight_never_changes_the_snapshot_it_was_given() {
        // The world's own light must stay as it was until the result is applied.
        let job = job_at([0, 0, 0]);
        let held = job.neighbours[neighbour_index(0, 0)].clone().unwrap();
        run_light_job(job);
        assert_eq!(held.light.get(6, 5, 5), Some(0));
        assert_eq!(held.light.get_sky(5, 0, 5), Some(0));
    }

    // ---- the scheduler ----

    #[test]
    fn regions_overlap_within_two_chunks_and_not_beyond() {
        assert!(overlaps([0, 0, 0], [0, 0, 0]));
        assert!(overlaps([0, 0, 0], [2, 2, 2]));
        assert!(overlaps([0, 0, 0], [-2, 0, 1]));
        assert!(!overlaps([0, 0, 0], [3, 0, 0]));
        assert!(!overlaps([0, 0, 0], [0, 0, -3]));
        assert!(!overlaps([0, 0, 0], [2, 2, 3])); // one far axis is enough
    }

    #[test]
    fn overlap_is_symmetric() {
        for b in [[2, 0, -1], [3, 0, 0], [-3, 1, 2]] {
            assert_eq!(overlaps([0, 0, 0], b), overlaps(b, [0, 0, 0]), "{b:?}");
        }
    }

    #[test]
    fn a_job_blocks_nearby_chunks_until_its_result_is_polled() {
        let mut s = LightScheduler::new();
        assert!(!s.conflicts([0, 0, 0]));

        s.submit(job_at([0, 0, 0]));
        assert_eq!(s.in_flight_count(), 1);
        assert!(s.conflicts([0, 0, 0]));
        assert!(s.conflicts([2, 0, 0])); // regions overlap
        assert!(!s.conflicts([3, 0, 0])); // far enough to run alongside

        wait_for(&mut s, 1);
        assert_eq!(s.in_flight_count(), 0);
        assert!(!s.conflicts([0, 0, 0]));
    }

    #[test]
    fn a_threaded_relight_gives_the_same_result_as_running_it_directly() {
        let mut s = LightScheduler::new();
        s.submit(job_at([0, 0, 0]));
        let threaded = wait_for(&mut s, 1).pop().unwrap();
        let direct = run_light_job(job_at([0, 0, 0]));

        let mut a = threaded.affected.clone();
        let mut b = direct.affected.clone();
        a.sort();
        b.sort();
        assert_eq!(a, b);
        assert_eq!(threaded.lights.len(), direct.lights.len());
    }

    #[test]
    fn distant_jobs_run_side_by_side_and_each_gets_its_own_result() {
        let mut s = LightScheduler::new();
        s.submit(job_at([0, 0, 0]));
        s.submit(job_at([10, 0, 0])); // nowhere near the first
        assert_eq!(s.in_flight_count(), 2);

        let results = wait_for(&mut s, 2);
        let positions: HashSet<ChunkPos> = results.iter().map(|r| r.pos).collect();
        assert_eq!(positions, HashSet::from([[0, 0, 0], [10, 0, 0]]));
        assert_eq!(s.in_flight_count(), 0);
    }

    #[test]
    fn poll_takes_at_most_max_and_leaves_the_rest_in_flight() {
        let mut s = LightScheduler::new();
        let jobs = [[0, 0, 0], [10, 0, 0], [20, 0, 0]];
        for pos in jobs {
            s.submit(job_at(pos));
        }

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = 0;
        while seen < jobs.len() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for light jobs"
            );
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

    #[test]
    fn poll_with_no_limit_is_fine() {
        // The game polls with usize::MAX to take everything that's ready.
        let mut s = LightScheduler::new();
        assert!(s.poll(usize::MAX).is_empty());
    }

    #[test]
    #[should_panic(expected = "overlapping")]
    fn submitting_an_overlapping_job_is_a_bug_and_panics() {
        let mut s = LightScheduler::new();
        s.submit(job_at([0, 0, 0]));
        s.submit(job_at([1, 0, 0]));
    }
}
