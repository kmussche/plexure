//! Determines the commit this is built from, for `plexure_core::commit::COMMIT`.
//!
//! The nix builds set `$PLEXURE_COMMIT`; otherwise git is asked.

use std::env;
use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=PLEXURE_COMMIT");
    println!("cargo:rerun-if-changed=build.rs");
    let commit = env::var("PLEXURE_COMMIT").ok().or_else(git_head);
    println!(
        "cargo:rustc-env=PLEXURE_COMMIT={}",
        commit.as_deref().unwrap_or("unknown")
    );
}

/// The commit checked out in the repository this is part of, if there is one.
fn git_head() -> Option<String> {
    let git = Path::new(&env::var_os("CARGO_MANIFEST_DIR")?).join("../../.git");
    // A path that does not exist would make cargo run this on every build.
    for file in ["HEAD", "logs/HEAD"] {
        let path = git.join(file);
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    let output = Command::new("git")
        .arg("--git-dir")
        .arg(&git)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    let commit = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !commit.is_empty()).then_some(commit)
}
