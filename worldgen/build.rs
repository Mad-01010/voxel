//! Works out a fingerprint of everything that decides what the generator makes: this crate's
//! source and assets, and the versions of the libraries it's built with. It's compiled in as
//! `worldgen::FINGERPRINT`, so that whoever keeps generated chunks can tell when they're out of
//! date. (A build script runs before its crate is compiled, and only again when something it
//! names with `rerun-if-changed` has changed.)
//!
//! It can't tell a comment from code: any edit at all makes a new fingerprint.

use std::{fs, path::Path};

/// Adds bytes to a hash (64-bit FNV-1a: short, and the same on every machine).
///
/// * `hash`: The hash so far.
/// * `bytes`: What to add.
fn add(hash: &mut u64, bytes: &[u8]) {
    for &byte in bytes {
        *hash = (*hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
}

/// Adds a file, or everything in a folder, to a hash: names and contents.
///
/// * `hash`: The hash so far.
/// * `path`: The file or folder.
fn add_path(hash: &mut u64, path: &Path) {
    // The map-drawing programs don't make chunks.
    if path == Path::new("src/bin") {
        return;
    }
    add(hash, path.to_string_lossy().as_bytes());
    if path.is_dir() {
        let entries = fs::read_dir(path).expect("the folder can be read");
        let mut paths: Vec<_> = entries
            .map(|entry| entry.expect("the folder can be read").path())
            .collect();
        paths.sort(); // the system lists them in any order
        for path in paths {
            add_path(hash, &path);
        }
    } else {
        let contents = fs::read(path).expect("the file can be read");
        add(hash, &contents.len().to_le_bytes());
        add(hash, &contents);
    }
}

fn main() {
    let mut hash = 0xcbf2_9ce4_8422_2325;
    // Cargo runs this in the crate's folder. The lock file is the workspace's.
    for path in ["src", "assets", "../Cargo.lock"] {
        if Path::new(path).exists() {
            println!("cargo::rerun-if-changed={path}");
            add_path(&mut hash, Path::new(path));
        }
    }
    println!("cargo::rustc-env=WORLDGEN_FINGERPRINT={hash:016x}");
}
