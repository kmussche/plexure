//! Locates the license notices of the dependencies (for the "About" window).
//!
//! Order of preference:
//! 1. `$PLEXURE_LICENSES` (set by the nix build),
//! 2. `<workspace>/target/third-party-licenses.txt` (produced by `build-licenses` in
//!    the dev shell),
//! 3. a note that they were not generated.

use std::path::PathBuf;
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-env-changed=PLEXURE_LICENSES");
    println!("cargo:rerun-if-changed=build.rs");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dev = manifest_dir.join("../../target/third-party-licenses.txt");
    println!("cargo:rerun-if-changed={}", dev.display());

    let path = match env::var_os("PLEXURE_LICENSES") {
        Some(path) => PathBuf::from(path),
        None if dev.exists() => fs::canonicalize(dev).unwrap(),
        None => {
            let path = PathBuf::from(env::var("OUT_DIR").unwrap()).join("licenses.txt");
            fs::write(
                &path,
                "Third-party software in plexure\n\nThe license notices were not generated in \
                 this build. Run `build-licenses` and rebuild.\n",
            )
            .unwrap();
            path
        }
    };
    println!("cargo:rustc-env=PLEXURE_LICENSES_FILE={}", path.display());
}
