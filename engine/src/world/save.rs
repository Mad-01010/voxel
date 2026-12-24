//! Keeps what has changed in each chunk since worldgen made it, and writes it to disk.
//!
//! **What's kept.** Never whole chunks, only their [`ChunkChanges`]: the cells edited or flowed
//! into, and the water and lava that had somewhere to go. A chunk nobody has touched takes
//! nothing. Loading one generates it again and puts its changes on top, so a world only comes
//! back the same with the same worldgen: change the generator, and old changes sit in new ground.
//!
//! **In memory.** Changes are kept for every region visited, whether or not the chunks are
//! loaded and whether or not there's a folder to write to (they're a few bytes a cell). So the
//! main thread reads a region's file once, the first time one of its chunks is asked for.
//!
//! **On disk.** A folder with a file for each region of 32 by 32 chunks that has changes:
//!
//! ```text
//! "VOXR", version: u32
//! names: u32 length, then a JSON list of every kind of cell in the file
//! chunks: u32 count, then for each:
//!     x, z: i32
//!     cells: u32 count, then (index in the chunk: u32, index in the names: u16) each
//!     waking: u32 count, then (index in the chunk: u32) each
//! ```
//!
//! Numbers are little-endian. Blocks go by *name* (`{"Rock":["Granite","Raw"]}`), as in
//! Minecraft's saves, so adding or reordering blocks in the code doesn't scramble old ones;
//! renaming or removing a block loses it (the cell keeps what worldgen put there).
//!
//! **Not losing anything.** Files are written on a thread of their own, to a temporary name and
//! then renamed over the old one, so a crash leaves either the old file or the new one. A file
//! that can't be read is put aside (`.bad`), never written over.
//!
//! This module must not depend on lighting, meshing or rendering.

use std::{
    collections::HashMap,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Sender, channel},
    },
    thread::JoinHandle,
};

use serde::{Deserialize, Serialize};
use worldgen::fluid::Fluid;

use crate::{
    blocks::BlockId,
    world::chunk::{Buried, CHUNK_X, CHUNK_Y, CHUNK_Z, ChunkChanges, ChunkPos},
};

/// Chunks along a region's side.
const REGION_CHUNKS: i32 = 32;
/// The first bytes of every region file.
const MAGIC: &[u8; 4] = b"VOXR";
/// The layout of a region file. Put it up by one when that changes.
const VERSION: u32 = 2;
/// The layout before snow and ice buried things: the same, without them. Still read.
const VERSION_WITHOUT_BURIED: u32 = 1;
/// The number written for "nothing above" a buried block.
const NO_NAME: u16 = u16::MAX;

/// A region's position, in regions: `(x, z)`.
type RegionPos = (i32, i32);

/// The chunks of a region that have changes.
type RegionChunks = HashMap<ChunkPos, Arc<ChunkChanges>>;

/// What's in a changed cell, as it's written: the block, and the water it holds if any.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Named(BlockId, Option<Fluid>);

/// One region's changes.
#[derive(Default)]
struct Region {
    /// Its chunks that have any.
    chunks: RegionChunks,
    /// Whether they've changed since they were last written.
    unsaved: bool,
    /// Whether its file is there but can't be read or put aside: it's left alone.
    locked: bool,
}

/// The changes to every chunk visited, and the folder they're written to. See the module docs.
pub struct Saves {
    /// Where the files go, or `None` to keep everything in memory.
    folder: Option<PathBuf>,
    /// Every region asked for so far.
    regions: HashMap<RegionPos, Region>,
    /// Writes the files.
    writer: Option<Writer>,
}

impl Saves {
    /// The changes saved in a folder.
    ///
    /// * `folder`: The folder (made when there's something to write), or `None` to keep changes
    ///   in memory only, for as long as this lives.
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            writer: folder.is_some().then(Writer::start),
            folder,
            regions: HashMap::new(),
        }
    }

    /// A chunk's changes, reading its region's file if this is the first chunk asked for in it.
    ///
    /// * `pos`: The chunk.
    ///
    /// Returns `None` if it has none.
    pub fn changes(&mut self, pos: ChunkPos) -> Option<Arc<ChunkChanges>> {
        self.region(pos).chunks.get(&pos).cloned()
    }

    /// Keeps a chunk's changes, in place of any it had. [`Saves::write`] puts them on disk.
    ///
    /// * `pos`: The chunk.
    /// * `changes`: Everything that differs from the chunk worldgen makes.
    pub fn keep(&mut self, pos: ChunkPos, changes: ChunkChanges) {
        let region = self.region(pos);
        let same = match region.chunks.get(&pos) {
            Some(kept) => **kept == changes,
            None => changes.is_empty(),
        };
        if !same {
            region.chunks.insert(pos, Arc::new(changes));
            region.unsaved = true;
        }
    }

    /// Starts writing every region that has changed since it was last written. The files are
    /// made and written on another thread; dropping this waits for them.
    pub fn write(&mut self) {
        let (Some(folder), Some(writer)) = (&self.folder, &self.writer) else {
            return;
        };
        for (&pos, region) in &mut self.regions {
            if region.unsaved && !region.locked {
                region.unsaved = false;
                // Only the `Arc`s are copied: the changes themselves are shared with the thread.
                let chunks = region.chunks.clone();
                writer.write(region_path(folder, pos), move || encode(&chunks));
            }
        }
    }

    /// Writes a small file of the game's own beside the regions, in the same way.
    ///
    /// * `name`: The file's name.
    /// * `contents`: What's in it.
    pub fn write_file(&self, name: &str, contents: Vec<u8>) {
        if let (Some(folder), Some(writer)) = (&self.folder, &self.writer) {
            writer.write(folder.join(name), move || contents);
        }
    }

    /// The region a chunk is in, read from its file the first time.
    ///
    /// * `pos`: The chunk.
    fn region(&mut self, pos: ChunkPos) -> &mut Region {
        let at = (
            pos[0].div_euclid(REGION_CHUNKS),
            pos[2].div_euclid(REGION_CHUNKS),
        );
        let folder = self.folder.as_deref();
        self.regions.entry(at).or_insert_with(|| {
            let Some(path) = folder.map(|folder| region_path(folder, at)) else {
                return Region::default();
            };
            match read_or_put_aside(&path, decode) {
                Ok(chunks) => Region {
                    chunks: chunks.unwrap_or_default(),
                    ..Region::default()
                },
                Err(_) => Region {
                    locked: true,
                    ..Region::default()
                },
            }
        })
    }
}

/// Reads a save file. One that can't be made sense of is renamed, so that nothing writes over
/// it, and reported.
///
/// * `path`: The file.
/// * `decode`: Makes sense of its bytes, or says what's wrong with them.
///
/// Returns `None` if there's no file or it was put aside, and the error if it's there but could
/// be neither read nor put aside.
pub fn read_or_put_aside<T>(
    path: &Path,
    decode: impl Fn(&[u8]) -> Result<T, String>,
) -> io::Result<Option<T>> {
    let problem = match fs::read(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => e.to_string(),
        Ok(bytes) => match decode(&bytes) {
            Ok(value) => return Ok(Some(value)),
            Err(problem) => problem,
        },
    };
    // `with_added_extension` keeps the old one: `r.0.0.vox.bad`.
    let aside = path.with_added_extension("bad");
    eprintln!("can't read {}: {problem}", path.display());
    // An earlier bad file is worth keeping too.
    if aside.exists() {
        eprintln!("  and {} is in the way: leaving both", aside.display());
        return Err(ErrorKind::AlreadyExists.into());
    }
    fs::rename(path, &aside)?;
    eprintln!("  put aside as {}", aside.display());
    Ok(None)
}

/// A region's file.
///
/// * `folder`: The save's folder.
/// * `pos`: The region.
fn region_path(folder: &Path, (x, z): RegionPos) -> PathBuf {
    folder.join(format!("r.{x}.{z}.vox"))
}

/// A region file's bytes.
///
/// * `chunks`: The region's changes.
fn encode(chunks: &RegionChunks) -> Vec<u8> {
    // In order, so that the same changes always make the same file.
    let mut chunks: Vec<_> = chunks.iter().collect();
    chunks.sort_by_key(|(pos, _)| **pos);

    let mut names: Vec<Named> = Vec::new();
    let mut numbers: HashMap<(BlockId, Option<Fluid>), u16> = HashMap::new();
    let mut body = Vec::new();
    let put = |out: &mut Vec<u8>, number: usize| out.extend((number as u32).to_le_bytes());
    put(&mut body, chunks.len());
    for (pos, changes) in chunks {
        body.extend(pos[0].to_le_bytes());
        body.extend(pos[2].to_le_bytes());
        put(&mut body, changes.cells.len());
        for &(index, block, held) in &changes.cells {
            let number = *numbers.entry((block, held)).or_insert_with(|| {
                names.push(Named(block, held));
                u16::try_from(names.len() - 1).expect("far fewer kinds of block than that")
            });
            body.extend(index.to_le_bytes());
            body.extend(number.to_le_bytes());
        }
        put(&mut body, changes.waking.len());
        for index in &changes.waking {
            body.extend(index.to_le_bytes());
        }
        put(&mut body, changes.buried.len());
        for &(index, buried) in &changes.buried {
            let mut number = |block, held| {
                *numbers.entry((block, held)).or_insert_with(|| {
                    names.push(Named(block, held));
                    u16::try_from(names.len() - 1).expect("far fewer kinds of block than that")
                })
            };
            let under = number(buried.block, buried.fluid);
            let above = buried.above.map_or(NO_NAME, |block| number(block, None));
            body.extend(index.to_le_bytes());
            body.extend(under.to_le_bytes());
            body.extend(above.to_le_bytes());
        }
    }

    let names = serde_json::to_vec(&names).expect("blocks are plain data");
    let mut file = Vec::with_capacity(12 + names.len() + body.len());
    file.extend(MAGIC);
    file.extend(VERSION.to_le_bytes());
    put(&mut file, names.len());
    file.extend(names);
    file.extend(body);
    file
}

/// Takes the parts of a file off its front, one at a time.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    /// The next `count` bytes, or an error if there aren't that many.
    ///
    /// * `count`: How many.
    fn bytes(&mut self, count: usize) -> Result<&'a [u8], String> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or("it's cut short")?;
        self.0 = rest;
        Ok(taken)
    }

    /// The next `N` bytes, as an array.
    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        Ok(self.bytes(N)?.try_into().expect("as many as asked for"))
    }

    /// The next number.
    fn number(&mut self) -> Result<u32, String> {
        self.array().map(u32::from_le_bytes)
    }

    /// The next cell's index in its chunk.
    fn cell(&mut self) -> Result<u32, String> {
        let index = self.number()?;
        if index as usize >= CHUNK_X * CHUNK_Y * CHUNK_Z {
            return Err(format!("there's no cell {index} in a chunk"));
        }
        Ok(index)
    }
}

/// Reads a region file: [`encode`] backwards. Cells of a block that no longer exists are left
/// out, and reported.
///
/// * `bytes`: The file.
///
/// Returns what's wrong with it if it can't be read.
fn decode(bytes: &[u8]) -> Result<RegionChunks, String> {
    let mut file = Reader(bytes);
    if &file.array::<4>()? != MAGIC {
        return Err("it isn't a region file".into());
    }
    let version = file.number()?;
    if version != VERSION && version != VERSION_WITHOUT_BURIED {
        return Err(format!("it's version {version}, not {VERSION}"));
    }
    let length = file.number()? as usize;
    // Any JSON first, then each name by itself, so one unknown block only loses that block.
    let names: Vec<serde_json::Value> =
        serde_json::from_slice(file.bytes(length)?).map_err(|e| e.to_string())?;
    let names: Vec<Option<Named>> = names
        .into_iter()
        .map(|name| {
            let text = name.to_string();
            serde_json::from_value(name)
                .inspect_err(|e| eprintln!("no such block as {text} any more: {e}"))
                .ok()
        })
        .collect();

    let mut chunks = RegionChunks::new();
    for _ in 0..file.number()? {
        let x = i32::from_le_bytes(file.array()?);
        let z = i32::from_le_bytes(file.array()?);
        let mut changes = ChunkChanges::default();
        for _ in 0..file.number()? {
            let index = file.cell()?;
            let number = u16::from_le_bytes(file.array()?);
            let name = names.get(usize::from(number)).ok_or("a cell has no name")?;
            if let &Some(Named(block, held)) = name {
                changes.cells.push((index, block, held));
            }
        }
        for _ in 0..file.number()? {
            changes.waking.push(file.cell()?);
        }
        let buried = if version == VERSION_WITHOUT_BURIED {
            0
        } else {
            file.number()?
        };
        for _ in 0..buried {
            let index = file.cell()?;
            let under = u16::from_le_bytes(file.array()?);
            let above = u16::from_le_bytes(file.array()?);
            let under = names.get(usize::from(under)).ok_or("a cell has no name")?;
            let above = if above == NO_NAME {
                None
            } else {
                *names.get(usize::from(above)).ok_or("a cell has no name")?
            };
            if let &Some(Named(block, fluid)) = under {
                let above = above.map(|Named(block, _)| block);
                changes.buried.push((
                    index,
                    Buried {
                        block,
                        fluid,
                        above,
                    },
                ));
            }
        }
        chunks.insert([x, 0, z], Arc::new(changes));
    }
    Ok(chunks)
}

/// A file to write: where, and what makes its bytes.
type Job = (PathBuf, Box<dyn FnOnce() -> Vec<u8> + Send>);

/// The thread that writes the files, one at a time and in the order they were asked for.
struct Writer {
    /// Where jobs are sent. `None` once it's being dropped: hanging up ends the thread.
    jobs: Option<Sender<Job>>,
    /// The thread.
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    /// Starts the thread.
    fn start() -> Self {
        let (jobs, inbox) = channel::<Job>();
        let thread = std::thread::spawn(move || {
            // Ends when the sender is dropped, after the jobs already sent.
            for (path, contents) in inbox {
                if let Err(e) = replace_file(&path, &contents()) {
                    eprintln!("can't save {}: {e}", path.display());
                }
            }
        });
        Self {
            jobs: Some(jobs),
            thread: Some(thread),
        }
    }

    /// Adds a file to the queue.
    ///
    /// * `path`: Where it goes.
    /// * `contents`: Makes its bytes, on the writer's thread.
    fn write(&self, path: PathBuf, contents: impl FnOnce() -> Vec<u8> + Send + 'static) {
        if let Some(jobs) = &self.jobs {
            // Fails only if the thread has panicked, which has been reported.
            let _ = jobs.send((path, Box::new(contents)));
        }
    }
}

impl Drop for Writer {
    /// Waits for every file asked for to be written.
    fn drop(&mut self) {
        drop(self.jobs.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Writes a file all at once: to a temporary name first, then over the old one, so there's
/// never half a file under its own name.
///
/// * `path`: The file. Its folder is made if it isn't there.
/// * `contents`: What goes in it.
fn replace_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = path.with_added_extension("tmp");
    let mut file = fs::File::create(&temporary)?;
    io::Write::write_all(&mut file, contents)?;
    // On the disk, not only handed to the system, before the old file goes.
    file.sync_all()?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use worldgen::{
        direction::Direction,
        plants::{Plant, TallPlant},
        rock::{Rock, RockForm},
        soil::{Soil, SoilBlock},
    };

    /// An empty folder for a test, taken away again afterwards.
    pub struct Folder(pub PathBuf);

    impl Folder {
        /// Makes one.
        ///
        /// * `name`: The test's own name for it.
        pub fn new(name: &str) -> Self {
            let name = format!("voxel-test-{}-{name}", std::process::id());
            let path = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn under(block: BlockId, fluid: Option<Fluid>, above: Option<BlockId>) -> Buried {
        Buried {
            block,
            fluid,
            above,
        }
    }

    fn changes() -> ChunkChanges {
        ChunkChanges {
            cells: vec![
                (0, BlockId::Air, None),
                (7, BlockId::Rock(Rock::Granite, RockForm::Raw), None),
                (8, BlockId::Soil(SoilBlock::Grass, Soil::Alfisol), None),
                (9, BlockId::FlowingWater(Fluid::Salt, 3), None),
                (10, BlockId::SnowLayers(3), None),
                (11, BlockId::FrozenWater, None),
                (4000, BlockId::Plant(Plant::ALL[3]), Some(Fluid::Fresh)),
                (98_303, BlockId::Air, None),
            ],
            buried: vec![
                (10, under(BlockId::TallGrass, None, None)),
                (
                    11,
                    under(
                        BlockId::Water(Fluid::Fresh),
                        None,
                        Some(BlockId::Plant(Plant::ALL[3])),
                    ),
                ),
            ],
            waking: vec![9, 77],
        }
    }

    #[test]
    fn changes_come_back_from_disk_as_they_were() {
        let folder = Folder::new("round-trip");
        // Either side of a region's edge, and of the origin.
        let places = [[0, 0, 0], [31, 0, 5], [32, 0, 5], [-1, 0, -33]];
        let mut saves = Saves::new(Some(folder.0.clone()));
        for pos in places {
            assert!(saves.changes(pos).is_none());
            saves.keep(pos, changes());
        }
        saves.write();
        drop(saves); // waits for the files
        let files = fs::read_dir(&folder.0).unwrap().count();
        assert_eq!(files, 3, "one a region, and no temporary ones");

        let mut saves = Saves::new(Some(folder.0.clone()));
        for pos in places {
            assert_eq!(*saves.changes(pos).unwrap(), changes());
        }
        assert!(saves.changes([1, 0, 0]).is_none());
    }

    #[test]
    fn a_save_from_before_snow_still_loads() {
        let old = ChunkChanges {
            buried: Vec::new(),
            ..changes()
        };
        let mut file = encode(&HashMap::from([([0, 0, 0], Arc::new(old.clone()))]));
        // Version 1 stopped after the waking cells: no count of buried ones.
        file[4..8].copy_from_slice(&VERSION_WITHOUT_BURIED.to_le_bytes());
        file.truncate(file.len() - 4);
        assert_eq!(*decode(&file).unwrap()[&[0, 0, 0]], old);
    }

    #[test]
    fn only_a_region_that_changed_is_written() {
        let folder = Folder::new("unsaved");
        let mut saves = Saves::new(Some(folder.0.clone()));
        saves.keep([0, 0, 0], changes());
        saves.keep([40, 0, 0], ChunkChanges::default());
        let unsaved = |saves: &Saves| saves.regions.values().filter(|r| r.unsaved).count();
        assert_eq!(
            unsaved(&saves),
            1,
            "no changes to a chunk are nothing to write"
        );
        saves.write();
        assert_eq!(unsaved(&saves), 0);
        saves.keep([0, 0, 0], changes());
        assert_eq!(unsaved(&saves), 0, "the same again");
        // Taking changes away is a change.
        saves.keep([0, 0, 0], ChunkChanges::default());
        assert_eq!(unsaved(&saves), 1);
    }

    #[test]
    fn a_file_that_makes_no_sense_is_put_aside_not_written_over() {
        let folder = Folder::new("bad");
        fs::create_dir_all(&folder.0).unwrap();
        let path = region_path(&folder.0, (0, 0));
        let whole = encode(&HashMap::from([([0, 0, 0], Arc::new(changes()))]));
        // Cut short anywhere, or from a later version, or something else altogether.
        let mut later = whole.clone();
        later[4] = 99;
        for bytes in [
            &whole[..whole.len() - 1],
            &whole[..3],
            &later,
            b"hello there",
        ] {
            assert!(decode(bytes).is_err());
        }
        fs::write(&path, &later).unwrap();

        let mut saves = Saves::new(Some(folder.0.clone()));
        assert!(saves.changes([0, 0, 0]).is_none());
        saves.keep([0, 0, 0], changes());
        saves.write();
        drop(saves);
        assert_eq!(fs::read(path.with_added_extension("bad")).unwrap(), later);
        assert_eq!(fs::read(&path).unwrap(), whole);

        // A second one has nowhere to go: it stays where it is.
        fs::write(&path, b"again").unwrap();
        let mut saves = Saves::new(Some(folder.0.clone()));
        saves.keep([0, 0, 0], changes());
        saves.write();
        drop(saves);
        assert_eq!(fs::read(&path).unwrap(), b"again");
        assert_eq!(fs::read(path.with_added_extension("bad")).unwrap(), later);
    }

    #[test]
    fn a_block_that_no_longer_exists_is_all_that_is_lost() {
        let file = encode(&HashMap::from([([0, 0, 0], Arc::new(changes()))]));
        let at = file.windows(7).position(|w| w == b"Granite").unwrap();
        let mut older = file.clone();
        older[at..at + 7].copy_from_slice(b"Grumble");
        let read = decode(&older).unwrap();
        let mut expected = changes();
        expected.cells.remove(1);
        assert_eq!(*read[&[0, 0, 0]], expected);
    }

    #[test]
    fn blocks_are_saved_by_name() {
        // What's in old files: a name that changes here is a block lost from them.
        for (block, name) in [
            (BlockId::Air, r#""Air""#),
            (
                BlockId::Rock(Rock::Granite, RockForm::Raw),
                r#"{"Rock":["Granite","Raw"]}"#,
            ),
            (
                BlockId::FlowingWater(Fluid::Fresh, 3),
                r#"{"FlowingWater":["Fresh",3]}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&block).unwrap(), name);
        }
        let blocks = Plant::ALL.iter().map(|&plant| BlockId::Plant(plant));
        let tall = TallPlant::ALL.iter().flat_map(|&plant| {
            worldgen::plants::Half::ALL.map(|half| BlockId::TallPlant(plant, half))
        });
        let facing = Direction::ALL.map(|facing| BlockId::GiantKelpFlower(facing, 2));
        for block in blocks.chain(tall).chain(facing) {
            let name = serde_json::to_string(&block).unwrap();
            assert_eq!(serde_json::from_str::<BlockId>(&name).unwrap(), block);
        }
    }
}
