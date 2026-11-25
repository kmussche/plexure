//! The Python file the graph comes from, and how to run a worker for it.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::time::SystemTime;

/// A Python file defining nodes, or nothing (an empty graph).
#[derive(Clone, Debug, Default)]
pub struct Source {
    path: Option<PathBuf>,
    /// Interpreter that runs the worker.
    python: OsString,
    /// Extra environment of the worker.
    env: Vec<(OsString, OsString)>,
}

/// Identifies a version of the source file, to detect changes.
pub type Fingerprint = Option<(SystemTime, u64)>;

impl Source {
    /// Files are imported with `$PLEXURE_PYTHON`, default `python3`, which must be
    /// able to `import plexure`.
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            python: std::env::var_os("PLEXURE_PYTHON").unwrap_or_else(|| "python3".into()),
            env: Vec::new(),
        }
    }

    /// Uses this interpreter instead.
    pub fn with_python(mut self, python: impl Into<OsString>) -> Self {
        self.python = python.into();
        self
    }

    /// Sets an environment variable for the worker.
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Fails if the argument is not an existing Python file, so typos are reported
    /// right away (later on, a missing file just shows up as a load error in the UI,
    /// as editors may briefly remove a file when saving it).
    pub fn check(&self) -> Result<(), String> {
        match &self.path {
            Some(p) if p.extension().is_none_or(|e| e != "py") => {
                Err(format!("{} is not a Python file (*.py)", p.display()))
            }
            Some(p) if !p.exists() => Err(format!("cannot read {}: no such file", p.display())),
            _ => Ok(()),
        }
    }

    /// Changes whenever the source file is modified.
    pub fn fingerprint(&self) -> Fingerprint {
        let meta = std::fs::metadata(self.path.as_ref()?).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }

    pub fn python(&self) -> String {
        self.python.to_string_lossy().into_owned()
    }

    /// The command running a worker for this source; `None` without a file.
    pub fn command(&self) -> Option<Command> {
        let path = self.path.as_ref()?;
        let mut command = Command::new(&self.python);
        command.args(["-m", "plexure._worker"]).arg(path);
        command.envs(self.env.iter().map(|(k, v)| (k, v)));
        Some(command)
    }
}
