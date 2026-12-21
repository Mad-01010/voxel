//! Keeps generated chunks on disk, so a place visited before loads without being generated
//! again: reading a chunk takes a small part of the time making it does.
//!
//! **It's only a cache.** What's in it is what worldgen makes and nothing else (the player's
//! changes are in [`crate::world::save`], and go on top), so it can be deleted at any time, and
//! anything wrong with it only means generating a chunk after all. So unlike a save's, its files
//! aren't forced to the disk, and a bad one is simply replaced.
//!
//! **Out of date.** A chunk is only good for the seed and the generator that made it. Both are in
//! the name of the folder they go in, the generator as a fingerprint of its source
//! ([`worldgen::FINGERPRINT`]): change worldgen, and the next run starts a new folder and deletes
//! the old one.
//!
//! **On disk.** A file for each chunk, `x.z.chunk`, compressed with zlib (whose checksum catches
//! a damaged one). Inside:
//!
//! ```text
//! head: u32 length, then JSON (Head): the kinds of block in the chunk, its held water, what flows
//! blocks: a number into the kinds for each cell: every low byte, then, if there are more than
//!         256 kinds, every high byte
//! climates: four f32s a column, as 16 runs of 256 bytes: every first byte, every second byte...
//! ```
//!
//! **Splitting numbers into their bytes** is what makes the climates small: neighbouring columns'
//! differ only in their last digits, so the runs of high bytes are nearly all the same, and
//! compress to almost nothing.
//!
//! This module must not depend on lighting, meshing or rendering.

use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use serde::{Deserialize, Serialize};
use worldgen::{fluid::Fluid, surface::ColumnClimate};

use crate::{
    blocks::BlockId,
    world::chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z, Chunk},
};

/// The layout of a file. Put it up by one when that changes.
const VERSION: u32 = 1;
/// The most the cache takes up when a game starts, in bytes: past this the oldest files go.
const MAX_SIZE: u64 = 1 << 30;
/// Cells in a chunk.
const CELLS: usize = CHUNK_X * CHUNK_Y * CHUNK_Z;
/// Columns in a chunk.
const COLUMNS: usize = CHUNK_X * CHUNK_Z;
/// Bytes in a column's climate.
const CLIMATE_BYTES: usize = 16;

/// The start of a file.
#[derive(Serialize, Deserialize)]
struct Head {
    /// Every kind of block in the chunk.
    kinds: Vec<BlockId>,
    /// The cells holding water as well as a block.
    held: Vec<(u32, Fluid)>,
    /// The cells whose water or lava is to start flowing.
    waking: Vec<u32>,
}

/// A folder of generated chunks. See the module docs.
pub struct ChunkCache {
    /// Where the files go: the folder for this seed and this generator.
    folder: PathBuf,
    /// Whether a write has failed: that's only worth saying once.
    failed: AtomicBool,
}

impl ChunkCache {
    /// The chunks kept in a folder for a seed. Clears out what's of no more use on a thread of
    /// its own.
    ///
    /// * `folder`: The cache's folder (made when there's something to write). Nothing else should
    ///   be kept in it.
    /// * `seed`: The world's seed.
    pub fn new(folder: &Path, seed: u32) -> Self {
        let name = folder_name(seed, fingerprint());
        let (all, current) = (folder.to_path_buf(), name.clone());
        std::thread::spawn(move || tidy(&all, &current, MAX_SIZE));
        Self {
            folder: folder.join(name),
            failed: AtomicBool::new(false),
        }
    }

    /// Whether there's a file for a chunk. Takes a few microseconds.
    ///
    /// * `x`, `z`: The chunk.
    pub fn contains(&self, x: i32, z: i32) -> bool {
        self.path(x, z).exists()
    }

    /// Reads a chunk.
    ///
    /// * `x`, `z`: The chunk.
    ///
    /// Returns it as worldgen made it, or `None` if it isn't there or can't be read.
    pub fn read(&self, x: i32, z: i32) -> Option<Chunk> {
        decode(&fs::read(self.path(x, z)).ok()?)
    }

    /// Writes a chunk. If it can't, the chunk just isn't kept.
    ///
    /// * `x`, `z`: The chunk.
    /// * `contents`: Its file, from [`encode`].
    pub fn write(&self, x: i32, z: i32, contents: &[u8]) {
        let path = self.path(x, z);
        let write = || -> io::Result<()> {
            fs::create_dir_all(&self.folder)?;
            // Under another name until it's whole, so nothing reads half of it.
            let temporary = path.with_extension("tmp");
            fs::write(&temporary, contents)?;
            fs::rename(&temporary, &path)
        };
        if let Err(e) = write()
            && !self.failed.swap(true, Ordering::Relaxed)
        {
            eprintln!(
                "can't keep generated chunks in {}: {e}",
                self.folder.display()
            );
        }
    }

    /// A chunk's file.
    ///
    /// * `x`, `z`: The chunk.
    fn path(&self, x: i32, z: i32) -> PathBuf {
        self.folder.join(format!("{x}.{z}.chunk"))
    }
}

/// A fingerprint of everything that decides what's in the files: worldgen, the engine's own half
/// of the job (`terrain.rs`), and their layout.
fn fingerprint() -> u64 {
    let parts = [
        worldgen::FINGERPRINT,
        include_str!("terrain.rs"),
        &VERSION.to_string(),
    ];
    // 64-bit FNV-1a, as in worldgen's build script.
    let bytes = parts.iter().flat_map(|part| part.bytes());
    bytes.fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The name of the folder for a seed and a generator: `42-0123456789abcdef`.
fn folder_name(seed: u32, fingerprint: u64) -> String {
    format!("{seed}-{fingerprint:016x}")
}

/// Whether a folder's name is one [`folder_name`] gives.
fn is_folder_name(name: &str) -> bool {
    name.split_once('-').is_some_and(|(seed, print)| {
        seed.parse::<u32>().is_ok()
            && print.len() == 16
            && print.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Deletes the folders of other seeds and generators, and the oldest chunks if there are too
/// many. Whatever can't be deleted is left.
///
/// * `folder`: The cache's folder.
/// * `current`: The name of the folder in use.
/// * `max_size`: The most its files may add up to, in bytes.
fn tidy(folder: &Path, current: &str, max_size: u64) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let ours = name.to_str().is_some_and(is_folder_name);
        if ours && name != current {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    let files = fs::read_dir(folder.join(current)).into_iter().flatten();
    let mut files: Vec<(SystemTime, u64, PathBuf)> = files
        .flatten()
        .filter_map(|file| {
            let about = file.metadata().ok()?;
            Some((about.modified().ok()?, about.len(), file.path()))
        })
        .collect();
    let mut size: u64 = files.iter().map(|&(_, size, _)| size).sum();
    if size <= max_size {
        return;
    }
    files.sort();
    for (_, bytes, path) in files {
        // Well under, so it isn't over again straight away.
        if size <= max_size / 4 * 3 {
            break;
        }
        let _ = fs::remove_file(path);
        size -= bytes;
    }
}

/// A chunk's file.
///
/// * `chunk`: The chunk, as worldgen made it.
pub fn encode(chunk: &Chunk) -> Vec<u8> {
    // Cells mostly match the one before, so most need no looking up at all.
    let mut kinds: Vec<BlockId> = Vec::new();
    let mut numbers = std::collections::HashMap::new();
    let (mut low, mut high) = (Vec::with_capacity(CELLS), Vec::with_capacity(CELLS));
    let mut last = None;
    for (_, block) in chunk.blocks() {
        let number = match last {
            Some((same, number)) if same == block => number,
            _ => *numbers.entry(block).or_insert_with(|| {
                kinds.push(block);
                u16::try_from(kinds.len() - 1).expect("far fewer kinds of block than that")
            }),
        };
        last = Some((block, number));
        let [l, h] = number.to_le_bytes();
        low.push(l);
        high.push(h);
    }
    if kinds.len() <= 256 {
        high.clear();
    }
    let index = |[x, y, z]: [usize; 3]| Chunk::index(x, y, z) as u32;
    let head = Head {
        kinds,
        held: chunk.waterlogged().map(|(at, f)| (index(at), f)).collect(),
        waking: chunk.waking_fluids().map(index).collect(),
    };
    let head = serde_json::to_vec(&head).expect("blocks are plain data");

    let mut climates = vec![0; COLUMNS * CLIMATE_BYTES];
    for column in 0..COLUMNS {
        let c = chunk.climate(column % CHUNK_X, column / CHUNK_X);
        let numbers = [
            c.temperature,
            c.rainfall,
            c.rain_variance,
            c.base_groundwater,
        ];
        for (byte, value) in numbers.into_iter().flat_map(f32::to_le_bytes).enumerate() {
            climates[byte * COLUMNS + column] = value;
        }
    }

    let mut file = ZlibEncoder::new(Vec::new(), Compression::fast());
    let length = (head.len() as u32).to_le_bytes();
    for part in [&length[..], &head, &low, &high, &climates] {
        file.write_all(part).expect("writing to memory");
    }
    file.finish().expect("writing to memory")
}

/// Reads a chunk's file: [`encode`] backwards.
///
/// * `bytes`: The file.
///
/// Returns `None` if there's anything wrong with it.
fn decode(bytes: &[u8]) -> Option<Chunk> {
    let mut file = Vec::with_capacity(CELLS + COLUMNS * CLIMATE_BYTES + 4096);
    ZlibDecoder::new(bytes).read_to_end(&mut file).ok()?;
    let (length, rest) = file.split_first_chunk::<4>()?;
    let (head, rest) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
    let Head {
        kinds,
        held,
        waking,
    } = serde_json::from_slice(head).ok()?;
    let (low, rest) = rest.split_at_checked(CELLS)?;
    let (high, climates) = rest.split_at_checked(if kinds.len() > 256 { CELLS } else { 0 })?;
    if climates.len() != COLUMNS * CLIMATE_BYTES {
        return None;
    }
    let kind = |number: usize| kinds.get(number).copied();
    // Collecting `Option`s into an `Option<Vec>` stops at the first `None`.
    let blocks: Option<Vec<BlockId>> = if high.is_empty() {
        low.iter().map(|&l| kind(usize::from(l))).collect()
    } else {
        let numbers = low.iter().zip(high);
        numbers
            .map(|(&l, &h)| kind(usize::from(u16::from_le_bytes([l, h]))))
            .collect()
    };

    let mut chunk = Chunk::from_blocks(blocks?, &kinds);
    for column in 0..COLUMNS {
        let number = |which: usize| {
            f32::from_le_bytes(std::array::from_fn(|byte| {
                climates[(which * 4 + byte) * COLUMNS + column]
            }))
        };
        let climate = ColumnClimate {
            temperature: number(0),
            rainfall: number(1),
            rain_variance: number(2),
            base_groundwater: number(3),
        };
        chunk.set_climate(column % CHUNK_X, column / CHUNK_X, climate);
    }
    let in_chunk = |index: u32| ((index as usize) < CELLS).then(|| Chunk::position(index as usize));
    for (index, fluid) in held {
        let [x, y, z] = in_chunk(index)?;
        if !chunk.set_fluid(x, y, z, Some(fluid)) {
            return None;
        }
    }
    for index in waking {
        let [x, y, z] = in_chunk(index)?;
        chunk.wake_fluid(x, y, z);
    }
    Some(chunk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{generate_chunk, save::tests::Folder};
    use worldgen::fill::ChunkGenerator;

    /// What encoding and decoding a chunk gives back must be it, to the bit.
    fn assert_round_trips(chunk: &Chunk) {
        let read = decode(&encode(chunk)).expect("it can be read");
        assert!(read == *chunk);
    }

    #[test]
    fn generated_chunks_come_back_to_the_bit() {
        let generator = ChunkGenerator::new(42);
        // Sea with waterlogged ore, a river, springs and a cinder cone's lava.
        let (mut held, mut waking, mut seasonal) = (0, 0, 0);
        for pos in [
            [-6, 0, -5],
            [11, 0, -12],
            [10, 0, 6],
            [48, 0, -24],
            [13, 0, 10],
        ] {
            let chunk = generate_chunk(&generator, pos);
            held += chunk.waterlogged().count();
            waking += chunk.waking_fluids().count();
            seasonal += usize::from(chunk.has_seasonal_plants());
            assert_round_trips(&chunk);
        }
        assert!(
            held > 0 && waking > 0 && seasonal > 0,
            "nothing left untried"
        );
    }

    #[test]
    fn a_chunk_of_more_than_256_kinds_of_block_comes_back() {
        use worldgen::rock::{Rock, RockForm};
        use worldgen::wood::{Wood, WoodPart};
        assert_round_trips(&Chunk::new());
        let mut chunk = Chunk::new();
        let held = |fluid, level| BlockId::FlowingWater(fluid, level);
        let mut kinds = vec![BlockId::Wood(Wood::Oak, WoodPart::Leaves)];
        for flow in worldgen::flow::Flow::ALL {
            for level in 0..=15 {
                kinds.push(held(Fluid::River(flow), level));
            }
        }
        for form in [RockForm::Raw, RockForm::Gravel, RockForm::Cobble] {
            kinds.push(BlockId::Rock(Rock::Basalt, form));
        }
        assert!(kinds.len() > 256, "{}", kinds.len());
        for (i, &kind) in kinds.iter().enumerate() {
            chunk.set(i % 16, 100 + i / 16, 3, kind);
        }
        assert_round_trips(&chunk);
    }

    #[test]
    fn a_damaged_file_is_no_chunk() {
        let chunk = generate_chunk(&ChunkGenerator::new(42), [0, 0, 0]);
        let whole = encode(&chunk);
        assert!(decode(&whole).is_some());
        assert!(decode(&whole[..whole.len() - 1]).is_none(), "cut short");
        assert!(decode(b"").is_none());
        for at in (2..whole.len()).step_by(7) {
            let mut bad = whole.clone();
            bad[at] ^= 0x10;
            // (Compressed, a run that's copied from the wrong place may still copy the same bytes.)
            if let Some(read) = decode(&bad) {
                assert!(read == chunk, "byte {at} changed the chunk");
            }
        }
    }

    #[test]
    fn a_chunk_written_is_there_for_the_same_seed_only() {
        let folder = Folder::new("cache");
        let cache = ChunkCache::new(&folder.0, 42);
        assert!(!cache.contains(3, -4) && cache.read(3, -4).is_none());
        let mut chunk = Chunk::filled(BlockId::Stone);
        chunk.set(1, 2, 3, BlockId::Lamp);
        cache.write(3, -4, &encode(&chunk));
        assert!(cache.contains(3, -4));
        assert!(cache.read(3, -4).unwrap() == chunk);
        assert!(!cache.contains(-4, 3));
        assert!(!ChunkCache::new(&folder.0, 43).contains(3, -4));
    }

    #[test]
    fn tidying_deletes_other_generators_chunks_and_nothing_of_anyone_elses() {
        let folder = Folder::new("tidy");
        let (current, old) = (folder_name(42, 7), folder_name(42, 8));
        let mine = "my-screenshots".to_string();
        for name in [&current, &old, &mine] {
            fs::create_dir_all(folder.0.join(name)).unwrap();
            fs::write(folder.0.join(name).join("a"), b"hello").unwrap();
        }
        tidy(&folder.0, &current, 1000);
        let there = [&current, &old, &mine].map(|name| folder.0.join(name).join("a").exists());
        assert_eq!(there, [true, false, true]);
        tidy(&folder.0.join("nowhere"), &current, 1000); // nothing to do
    }

    #[test]
    fn tidying_keeps_the_newest_chunks_when_there_are_too_many() {
        let folder = Folder::new("full");
        let current = folder_name(42, 7);
        let path = |i: u64| folder.0.join(&current).join(format!("{i}.0.chunk"));
        fs::create_dir_all(folder.0.join(&current)).unwrap();
        for i in 0..10 {
            fs::write(path(i), [0; 100]).unwrap();
            let when = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000 * i);
            fs::File::options()
                .write(true)
                .open(path(i))
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
        tidy(&folder.0, &current, 1000);
        assert!((0..10).all(|i| path(i).exists()), "just fits");
        tidy(&folder.0, &current, 800);
        let left: Vec<u64> = (0..10).filter(|&i| path(i).exists()).collect();
        assert_eq!(left, [4, 5, 6, 7, 8, 9], "down to three quarters");
    }

    /// What a chunk costs to keep and to read back. Run it with
    /// `cargo test --release cache_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn cache_cost() {
        use std::time::Instant;
        let generator = ChunkGenerator::new(42);
        let chunks: Vec<Chunk> = (0..40)
            .map(|i| generate_chunk(&generator, [i % 8 * 5, 0, i / 8 * 5]))
            .collect();
        let start = Instant::now();
        let files: Vec<Vec<u8>> = chunks.iter().map(encode).collect();
        let encoding = start.elapsed() / 40;
        let start = Instant::now();
        assert!(files.iter().all(|file| decode(file).is_some()));
        let decoding = start.elapsed() / 40;
        let size = files.iter().map(Vec::len).sum::<usize>() / 40;
        println!("a chunk: {size} bytes, {encoding:?} to make, {decoding:?} to read");
    }
}
