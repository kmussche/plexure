//! Locates the built web bundle (for `plexure web` to embed).
//!
//! Order of preference:
//! 1. `$PLEXURE_WEB_DIST` (set by the nix build),
//! 2. `<workspace>/target/web-dist` (produced by `build-web` in the dev shell),
//! 3. a generated placeholder page explaining the bundle is missing.

use std::path::PathBuf;
use std::{env, fs};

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
                "<!doctype html><title>plexure</title><p>The plexure web bundle was not \
                 built. Run <code>build-web</code> and rebuild.</p>",
            )
            .unwrap();
            dir
        }
    };
    println!("cargo:rustc-env=PLEXURE_WEB_DIST={}", dist.display());
}
