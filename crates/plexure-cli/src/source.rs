//! Where the graph comes from, and how to (re)load it.

use plexure_core::{Graph, LoadState};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Python snippet that runs a script and saves the global graph it built.
const RUN_SCRIPT: &str = "import runpy, sys, plexure; \
runpy.run_path(sys.argv[1], run_name='__plexure__'); plexure.save_graph(sys.argv[2])";

/// A graph JSON file, a Python script (`*.py`) defining nodes, or nothing (an empty
/// graph).
#[derive(Clone, Debug, Default)]
pub struct Source {
    path: Option<PathBuf>,
    /// Interpreter that runs scripts.
    python: OsString,
}

/// Identifies a version of the source file, to detect changes.
pub type Fingerprint = Option<(SystemTime, u64)>;

impl Source {
    /// Scripts run with `$PLEXURE_PYTHON`, default `python3`, which must be able to
    /// `import plexure`.
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            python: std::env::var_os("PLEXURE_PYTHON").unwrap_or_else(|| "python3".into()),
        }
    }

    /// Runs scripts with this interpreter instead.
    pub fn with_python(mut self, python: impl Into<OsString>) -> Self {
        self.python = python.into();
        self
    }

    /// Fails if the source file does not exist, so typos are reported right away
    /// (later on, a missing file just shows up as a load error in the UI, as editors
    /// may briefly remove a file when saving it).
    pub fn check_exists(&self) -> Result<(), String> {
        match &self.path {
            Some(p) if !p.exists() => Err(format!("cannot read {}: no such file", p.display())),
            _ => Ok(()),
        }
    }

    /// Changes whenever the source file is modified.
    pub fn fingerprint(&self) -> Fingerprint {
        let meta = std::fs::metadata(self.path.as_ref()?).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }

    /// Loads the graph. For a script, `Err` has its complete error output, e.g. the
    /// Python traceback.
    pub fn load(&self) -> Result<Graph, String> {
        match self.path.as_deref() {
            None => Ok(Graph::new()),
            Some(p) if p.extension().is_some_and(|e| e == "py") => {
                graph_from_script(&self.python, p)
            }
            Some(p) => load_json(p),
        }
    }

    /// Loads the graph and wraps the outcome as a [`LoadState`]: on failure it holds
    /// the error and the graph of `previous`.
    pub fn load_state(&self, previous: LoadState) -> LoadState {
        let version = previous.version + 1;
        match self.load() {
            Ok(graph) => LoadState {
                version,
                graph,
                error: None,
                ..previous
            },
            Err(error) => LoadState {
                version,
                error: Some(error),
                ..previous
            },
        }
    }
}

/// Runs a Python script with `python` and returns the graph it defined.
fn graph_from_script(python: &OsString, script: &Path) -> Result<Graph, String> {
    let dir = tempdir()?;
    let out = dir.join("graph.json");
    let output = std::process::Command::new(python)
        .args(["-c", RUN_SCRIPT])
        .arg(script)
        .arg(&out)
        .output()
        .map_err(|e| format!("cannot run {}: {e}", python.to_string_lossy()));
    let result = output.and_then(|output| {
        if output.status.success() {
            load_json(&out)
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(match stderr.trim() {
                "" => format!("{} failed ({})", script.display(), output.status),
                text => text.to_owned(),
            })
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// A fresh scratch directory.
fn tempdir() -> Result<PathBuf, String> {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("plexure-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn load_json(path: &Path) -> Result<Graph, String> {
    let json = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Graph::from_json(&json).map_err(|e| format!("{}: {e}", path.display()))
}
