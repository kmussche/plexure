//! Locates the built web bundle and compresses it, for `plexure web` to embed (in
//! `$PLEXURE_WEB_ASSETS`: the same files, each with gzipped content).
//!
//! Order of preference:
//! 1. `$PLEXURE_WEB_DIST` (set by the nix build),
//! 2. `<workspace>/target/web-dist` (produced by `build-web` in the dev shell),
//! 3. a generated placeholder page explaining the bundle is missing.

use flate2::Compression;
use flate2::write::GzEncoder;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Writes every file below `from` to the same place below `to`, gzipped.
fn compress(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            compress(&path, &target);
        } else {
            let mut gzip = GzEncoder::new(Vec::new(), Compression::best());
            gzip.write_all(&fs::read(&path).unwrap()).unwrap();
            fs::write(target, gzip.finish().unwrap()).unwrap();
        }
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=PLEXURE_WEB_DIST");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dev_dist = manifest_dir.join("../../target/web-dist");
    println!("cargo:rerun-if-changed={}", dev_dist.display());

    let dist = match env::var_os("PLEXURE_WEB_DIST") {
        Some(dir) => PathBuf::from(dir),
        None if dev_dist.join("index.html").exists() => fs::canonicalize(dev_dist).unwrap(),
        None => {
            let dir = PathBuf::from(env::var("OUT_DIR").unwrap()).join("web-placeholder");
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("index.html"),
                "<!doctype html><title>Plexure</title><p>The Plexure web bundle was not \
                 built. Run <code>build-web</code> and rebuild.</p>",
            )
            .unwrap();
            dir
        }
    };
    println!("cargo:rerun-if-changed={}", dist.display());
    let assets = PathBuf::from(env::var("OUT_DIR").unwrap()).join("web-assets");
    // Without what an earlier build had and this one has not.
    let _ = fs::remove_dir_all(&assets);
    compress(&dist, &assets);
    println!("cargo:rustc-env=PLEXURE_WEB_ASSETS={}", assets.display());
}
