//! Runs relights on worker threads. Same shape as the mesh scheduler, with one extra
//! rule: two relights whose regions overlap must never run at the same time.
//!
//! A job doesn't copy the world: it holds shared handles to the chunks around it, and
//! the worker does all the copying. The main thread's share of a relight is cloning a
//! few `Arc`s to start it and swapping a few in when it's done.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
};

use crate::{
    meshing::SectionMask,
    world::chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z, Chunk, ChunkPos},
    world::light::{ChunkLight, LightRegion, relight_region, sections_affected_by},
    world::visibility::SECTION_HEIGHT,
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
    /// Every section whose mesh reads a changed cell, by chunk, whether or not it's still
    /// loaded.
    pub affected: Vec<(ChunkPos, SectionMask)>,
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
    for (place, snapshot) in neighbours.iter().enumerate() {
        if let Some(snapshot) = snapshot {
            region.copy_in([place % 3, place / 3], &snapshot.blocks, &snapshot.light);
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
    chunk
        .blocks()
        .filter(|(_, block)| block.emission() > 0)
        .map(|(local, block)| {
            let world = std::array::from_fn(|i| origin[i] + local[i] as i32);
            (world, block.emission())
        })
        .collect()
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
    // Which of the nine chunks have one, by place, as in `neighbours`.
    let corner = chunk_origin([center[0] - 1, center[1], center[2] - 1]);
    let mut touched = [false; 9];
    for p in changed {
        let place = |axis: usize, size: usize| (p[axis] - corner[axis]) as usize / size;
        touched[place(0, CHUNK_X) + 3 * place(2, CHUNK_Z)] = true;
    }
    (0..9)
        .filter(|&place| touched[place] && neighbours[place].is_some())
        .map(|place| {
            let (dx, dz) = (place % 3, place / 3);
            let pos = [
                center[0] + dx as i32 - 1,
                center[1],
                center[2] + dz as i32 - 1,
            ];
            (pos, region.copy_out([dx, dz]))
        })
        .collect()
}

/// Every section whose mesh reads one of the changed cells, each chunk listed once.
///
/// * `changed`: The positions that changed, or whose light did.
pub fn affected_sections(changed: &[[i32; 3]]) -> Vec<(ChunkPos, SectionMask)> {
    // A relight changes tens of thousands of cells, but which sections read a cell only depends
    // on its section and on which of that section's sides it's against. So one cell stands for
    // all those like it, and only a few dozen are looked into.
    let stand_in = |p: [i32; 3]| {
        p.map(|c| match c.rem_euclid(16) {
            0 | 15 => c,
            _ => c.div_euclid(16) * 16 + 1,
        })
    };
    const { assert!(CHUNK_X == 16 && SECTION_HEIGHT == 16 && CHUNK_Z == 16) };
    let mut seen = HashSet::new();
    let mut last = None;
    let mut affected: HashMap<ChunkPos, SectionMask> = HashMap::new();
    for &p in changed {
        let cell = stand_in(p);
        // Neighbours in the list are usually alike: cheaper to see than to look up.
        if last == Some(cell) || !seen.insert(cell) {
            continue;
        }
        last = Some(cell);
        for (chunk, sections) in sections_affected_by(cell) {
            *affected.entry(chunk).or_default() |= sections;
        }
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
        affected: affected_sections(&changed),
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
    use crate::world::{generate_chunk, store::ChunkStore};
    use crate::world::{light::LightGrid, split_world_pos};
    use worldgen::fill::ChunkGenerator;

    #[test]
    fn a_region_copies_its_chunks_in_and_out_cell_for_cell() {
        // Sea (with waterlogged ore) and land, and a corner that isn't loaded.
        let generator = ChunkGenerator::new(42);
        let center = [-6, 0, -5];
        let mut store = ChunkStore::new();
        for (dx, dz) in [(0, 0), (1, 0), (0, 1), (-1, -1)] {
            let pos = [center[0] + dx, 0, center[2] + dz];
            store.insert_chunk(pos, generate_chunk(&generator, pos));
            store.relight_after_insert(pos);
        }
        let job = store.light_job(center).unwrap();
        let region = build_region(center, &job.neighbours);
        let held = store.chunk(center).unwrap().waterlogged().count();
        assert!(held > 0);
        for x in center[0] * 16 - 17..center[0] * 16 + 33 {
            for z in center[2] * 16 - 17..center[2] * 16 + 33 {
                for y in (0..384).step_by(3).chain(120..128) {
                    let p = [x, y, z];
                    let cell = |grid: &dyn Fn([i32; 3]) -> (bool, bool, u8, u8)| grid(p);
                    let ours = cell(&|p| {
                        (
                            region.is_opaque(p),
                            region.dims_sky(p),
                            region.block_light(p),
                            region.sky_light(p),
                        )
                    });
                    let theirs = cell(&|p| {
                        (
                            store.is_opaque(p),
                            store.dims_sky(p),
                            store.block_light(p),
                            store.sky_light(p),
                        )
                    });
                    assert_eq!(ours, theirs, "{p:?}");
                }
            }
        }
        // Out again: only the chunks that are there and have a change in them.
        let inside = chunk_origin(center);
        let gone = [inside[0] + 16, 5, inside[2] - 1];
        let lights = split_region(&region, center, &job.neighbours, &[inside, gone]);
        assert_eq!(lights.len(), 1);
        let (pos, light) = &lights[0];
        assert_eq!(*pos, center);
        for (local, _) in store.chunk(center).unwrap().blocks() {
            let [x, y, z] = local;
            let p = std::array::from_fn(|i| inside[i] + local[i] as i32);
            assert_eq!(light.get(x, y, z), Some(store.block_light(p)));
            assert_eq!(light.get_sky(x, y, z), Some(store.sky_light(p)));
        }
    }

    #[test]
    fn many_changes_affect_what_each_does_by_itself() {
        // Every cell of a chunk's column of sections near an edge, and some far off.
        let cells: Vec<[i32; 3]> = (-17..17)
            .flat_map(|x| (0..384).map(move |y| [x, y, (x * 7 + y) % 40 - 20]))
            .collect();
        let mut one_by_one: HashMap<ChunkPos, SectionMask> = HashMap::new();
        for &p in &cells {
            assert_eq!(split_world_pos(p).0[1], 0);
            for (chunk, sections) in sections_affected_by(p) {
                *one_by_one.entry(chunk).or_default() |= sections;
            }
        }
        let together: HashMap<_, _> = affected_sections(&cells).into_iter().collect();
        assert_eq!(together, one_by_one);
    }
}
