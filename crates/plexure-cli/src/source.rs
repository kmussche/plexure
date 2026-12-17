//! The Python file the graph comes from, and how to run a worker for it.

use plexure_core::files;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// A Python file defining nodes, or nothing (an empty graph), and the directory
/// other files can be chosen from.
#[derive(Clone, Debug, Default)]
pub struct Source {
    path: Option<PathBuf>,
    root: PathBuf,
    /// Interpreter that runs the worker.
    python: OsString,
    /// Extra environment of the worker.
    env: Vec<(OsString, OsString)>,
    /// The database of results given by the user, for all files.
    database: Option<PathBuf>,
    /// The data storage given by the user, for all files.
    data_storage: Option<PathBuf>,
    /// How many runs of node functions there are at once at the most, if the
    /// command line says: no UI changes it.
    max_runs: Option<usize>,
    /// Set to start every worker when it is needed, without a spare.
    no_spare: bool,
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// Identifies a version of the source file and the modules it imports, to detect
/// changes: a file which is missing has `None`, so that deleting one counts.
pub type Fingerprint = Vec<(PathBuf, Option<(SystemTime, u64)>)>;

impl Source {
    /// Files are imported with `$PLEXURE_PYTHON`, default `python3`, which must be
    /// able to `import plexure`. The root is the current directory, the
    /// database of results `$PLEXURE_DATABASE` and the data storage
    /// `$PLEXURE_DATA_STORAGE`, if those are set.
    pub fn new(path: Option<PathBuf>) -> Self {
        let given = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        Self {
            path,
            root: ".".into(),
            python: std::env::var_os("PLEXURE_PYTHON").unwrap_or_else(|| "python3".into()),
            env: Vec::new(),
            database: given("PLEXURE_DATABASE"),
            data_storage: given("PLEXURE_DATA_STORAGE"),
            max_runs: None,
            no_spare: false,
        }
    }

    /// Keeps no spare worker which has the libraries imported ahead, if `off`.
    pub fn without_spare(mut self, off: bool) -> Self {
        self.no_spare |= off;
        self
    }

    /// Whether a spare worker is kept.
    pub fn spare(&self) -> bool {
        !self.no_spare
    }

    /// Keeps results in this database instead, if one is given.
    pub fn with_database(mut self, database: Option<PathBuf>) -> Self {
        self.database = database.or(self.database);
        self
    }

    pub fn database(&self) -> Option<&Path> {
        self.database.as_deref()
    }

    /// Keeps the files of results in this directory instead, if one is given.
    pub fn with_data_storage(mut self, directory: Option<PathBuf>) -> Self {
        self.data_storage = directory.or(self.data_storage);
        self
    }

    /// Fixes how many runs of node functions are underway at once at the most
    /// (at least one), whatever a UI chooses.
    pub fn with_max_runs(mut self, max: Option<usize>) -> Self {
        self.max_runs = max.map(|n| n.max(1)).or(self.max_runs);
        self
    }

    /// What `--max-runs` says.
    pub fn max_runs(&self) -> Option<usize> {
        self.max_runs
    }

    pub fn data_storage(&self) -> Option<&Path> {
        self.data_storage.as_deref()
    }

    /// Offers the files below this directory instead.
    pub fn with_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.root = root.into();
        self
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

    /// Fails if the file is not an existing Python file or the root not a
    /// directory, so typos are reported right away (later on, a missing file just
    /// shows up as a load error in the UI, as editors may briefly remove a file
    /// when saving it).
    pub fn check(&self) -> Result<(), String> {
        if !self.root.is_dir() {
            return Err(format!("{} is not a directory", self.root.display()));
        }
        match &self.path {
            Some(p) if p.extension().is_none_or(|e| e != "py") => {
                Err(format!("{} is not a Python file (*.py)", p.display()))
            }
            Some(p) if !p.exists() => Err(format!("cannot read {}: no such file", p.display())),
            _ => Ok(()),
        }
    }

    /// The same with the file at `relative` below the root.
    pub fn open(&self, relative: &str) -> Result<Self, String> {
        let path = files::resolve(&self.root, relative)?;
        if path.extension().is_none_or(|e| e != "py") {
            return Err(format!("`{relative}` is not a Python file (*.py)"));
        }
        Ok(Self {
            path: Some(path),
            ..self.clone()
        })
    }

    /// Offers the files below `directory` from now on; the chosen file stays.
    pub fn set_root(&mut self, directory: &str) -> Result<(), String> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let path = files::folder_path(&self.root, home.as_deref(), directory);
        if !path.is_dir() {
            return Err(format!("{} is not a directory", path.display()));
        }
        self.root = path;
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The root, as shown to the user.
    pub fn root_name(&self) -> String {
        let root = std::path::absolute(&self.root).unwrap_or_else(|_| self.root.clone());
        // `components` drops what `.` leaves at the end.
        let root: PathBuf = root.components().collect();
        root.display().to_string()
    }

    /// The file, as shown to the user: relative to the root if it is below it.
    pub fn file_name(&self) -> Option<String> {
        Some(self.name_of(&self.file()?))
    }

    /// Where the file is.
    pub fn file(&self) -> Option<PathBuf> {
        Some(absolute(self.path.as_ref()?))
    }

    /// How the file at `path` (see [`Self::file`]) is shown to the user.
    pub fn name_of(&self, path: &Path) -> String {
        let shown = path.strip_prefix(absolute(&self.root)).unwrap_or(path);
        shown.display().to_string()
    }

    /// Without a file.
    pub fn without_file(&self) -> Self {
        Self {
            path: None,
            ..self.clone()
        }
    }

    /// Changes whenever the source file or one of `files` (the modules it
    /// imported, as the worker said) is modified or removed. The script comes
    /// first; empty without a script.
    pub fn fingerprint(&self, files: &[PathBuf]) -> Fingerprint {
        let Some(script) = &self.path else {
            return Vec::new();
        };
        let same = |a: &Path, b: &Path| a == b || a.canonicalize().ok() == b.canonicalize().ok();
        let mut all: Vec<PathBuf> = vec![absolute(script)];
        for file in files {
            if !all.iter().any(|known| same(known, file)) {
                all.push(file.clone());
            }
        }
        all.into_iter()
            .map(|path| {
                let stamp = std::fs::metadata(&path)
                    .ok()
                    .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
                (path, stamp)
            })
            .collect()
    }

    /// Whether the script itself can be read.
    pub fn exists(&self) -> bool {
        self.fingerprint(&[])
            .first()
            .is_some_and(|(_, stamp)| stamp.is_some())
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
