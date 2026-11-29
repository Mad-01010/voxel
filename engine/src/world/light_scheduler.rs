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
    world::chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z, Chunk, ChunkPos},
    world::light::{ChunkLight, LightGrid, LightRegion, chunks_affected_by, relight_region},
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

/// Copies the snapshot into a flat region for the flood fill: opacity, sky dimming,
/// block light and sky light of all nine chunks. Chunks that weren't loaded stay opaque and dark.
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
                        let block = snapshot.blocks.get(x, y, z);
                        let opaque = block.is_none_or(|b| b.is_opaque());
                        // set_cell resets sky to 0, so sky is set after it.
                        region.set_cell(world, opaque, snapshot.light.get(x, y, z).unwrap());
                        region.set_sky_light(world, snapshot.light.get_sky(x, y, z).unwrap());
                        region.set_dims_sky(world, block.is_some_and(|b| b.dims_sky()));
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
