//! The SQLite database in which the native UI keeps its state: entries of text by
//! key. What they mean is up to the UI. A UI writes through a [`BackgroundStore`],
//! as writing waits for the disk (and for other processes writing).

use plexure_core::{SCHEMA_VERSION, SETTINGS_KEY};
use plexure_ui::Store;
use rusqlite::{Connection, ErrorCode, TransactionBehavior};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

pub struct StateDb {
    connection: Connection,
    /// Whether writing failed before, to only say so once.
    failed: bool,
}

/// `$XDG_STATE_HOME/plexure/state.sqlite3`, where `$XDG_STATE_HOME` is by default
/// `~/.local/state`. Like the XDG specification says, relative paths are ignored.
fn path_from(state_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |value: Option<OsString>| value.map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute(state_home).or_else(|| absolute(home).map(|h| h.join(".local/state")))?;
    Some(base.join("plexure/state.sqlite3"))
}

/// Brings the database to the current schema, discarding everything it holds but
/// the settings if it has another version.
fn prepare(connection: &mut Connection) -> rusqlite::Result<()> {
    // Another Plexure may be writing.
    connection.busy_timeout(Duration::from_secs(2))?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: u32 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version != SCHEMA_VERSION {
        // None where there is no such table or entry, or it is not text.
        let settings: Option<String> = transaction
            .query_row(
                "SELECT value FROM entries WHERE key = ?1",
                [SETTINGS_KEY],
                |row| row.get(0),
            )
            .ok();
        let objects = transaction
            .prepare(
                "SELECT type, name FROM sqlite_schema
                 WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%'",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<(String, String)>>>()?;
        for (kind, name) in objects {
            let name = name.replace('"', "\"\"");
            transaction.execute_batch(&format!("DROP {kind} IF EXISTS \"{name}\""))?;
        }
        transaction.execute_batch(
            "CREATE TABLE entries (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)",
        )?;
        if let Some(settings) = settings {
            transaction.execute(
                "INSERT INTO entries (key, value) VALUES (?1, ?2)",
                [SETTINGS_KEY, &settings],
            )?;
        }
        transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    transaction.commit()
}

fn connect(path: &Path) -> rusqlite::Result<Connection> {
    let mut connection = Connection::open(path)?;
    prepare(&mut connection)?;
    Ok(connection)
}

impl StateDb {
    /// Where the database belongs; `None` without a home directory.
    pub fn default_path() -> Option<PathBuf> {
        path_from(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"))
    }

    /// Opens the database at `path`, creating it (and its directory) if needed. One
    /// of another schema version, or that is damaged, is started over.
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let connection = match connect(path) {
            Err(e)
                if matches!(
                    e.sqlite_error_code(),
                    Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
                ) =>
            {
                std::fs::remove_file(path).map_err(|e| e.to_string())?;
                connect(path)
            }
            connected => connected,
        };
        Ok(Self {
            connection: connection.map_err(|e| e.to_string())?,
            failed: false,
        })
    }

    pub fn load(&self) -> Result<BTreeMap<String, String>, String> {
        let load = || {
            self.connection
                .prepare("SELECT key, value FROM entries")?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()
        };
        load().map_err(|e: rusqlite::Error| e.to_string())
    }

    fn put(&mut self, entries: &[(String, String)]) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction()?;
        for (key, value) in entries {
            transaction.execute(
                "INSERT INTO entries (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = ?2",
                [key, value],
            )?;
        }
        transaction.commit()
    }
}

impl Store for StateDb {
    fn write(&mut self, entries: &[(String, String)]) {
        if let Err(e) = self.put(entries)
            && !std::mem::replace(&mut self.failed, true)
        {
            eprintln!("warning: cannot save the state: {e}");
        }
    }
}

/// Writes to a store on a thread of its own, so that writing never blocks. Dropping
/// it waits until everything has been written.
pub struct BackgroundStore {
    entries: Option<Sender<Vec<(String, String)>>>,
    thread: Option<JoinHandle<()>>,
}

impl BackgroundStore {
    pub fn new(mut store: impl Store + Send + 'static) -> Self {
        let (entries, queue) = channel::<Vec<(String, String)>>();
        let thread = std::thread::spawn(move || {
            while let Ok(first) = queue.recv() {
                // What queued up while writing: only the latest of each is needed.
                let latest: BTreeMap<String, String> = first
                    .into_iter()
                    .chain(queue.try_iter().flatten())
                    .collect();
                store.write(&latest.into_iter().collect::<Vec<_>>());
            }
        });
        Self {
            entries: Some(entries),
            thread: Some(thread),
        }
    }
}

impl Store for BackgroundStore {
    fn write(&mut self, entries: &[(String, String)]) {
        if let Some(queue) = &self.entries {
            // Fails only if the thread panicked, which it has said.
            let _ = queue.send(entries.to_vec());
        }
    }
}

impl Drop for BackgroundStore {
    fn drop(&mut self) {
        // Ends the thread once it has written what is queued.
        self.entries = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path in a fresh directory.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("plexure-db-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("nested/state.sqlite3")
    }

    fn entry(key: &str, value: &str) -> (String, String) {
        (key.into(), value.into())
    }

    fn contents(path: &Path) -> Vec<(String, String)> {
        let db = StateDb::open(path).unwrap();
        db.load().unwrap().into_iter().collect()
    }

    #[test]
    fn follows_the_xdg_specification() {
        let path = |state: Option<&str>, home: Option<&str>| {
            path_from(state.map(Into::into), home.map(Into::into))
        };
        let expected = |p: &str| Some(PathBuf::from(p));
        assert_eq!(
            path(Some("/s"), Some("/h")),
            expected("/s/plexure/state.sqlite3")
        );
        for state in [None, Some(""), Some("relative")] {
            assert_eq!(
                path(state, Some("/h")),
                expected("/h/.local/state/plexure/state.sqlite3")
            );
        }
        assert_eq!(path(None, None), None);
    }

    #[test]
    fn keeps_entries() {
        let path = scratch("keeps");
        let mut db = StateDb::open(&path).unwrap();
        assert!(db.load().unwrap().is_empty());
        db.write(&[entry("a", "1"), entry("b", "2")]);
        db.write(&[entry("a", "3")]);
        drop(db);
        assert_eq!(contents(&path), [entry("a", "3"), entry("b", "2")]);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// Says what it was asked to write, once it is allowed to.
    struct Slow {
        allowed: std::sync::mpsc::Receiver<()>,
        written: Sender<Vec<(String, String)>>,
    }

    impl Store for Slow {
        fn write(&mut self, entries: &[(String, String)]) {
            let _ = self.allowed.recv();
            self.written.send(entries.to_vec()).unwrap();
        }
    }

    #[test]
    fn writing_in_the_background_does_not_block_and_loses_nothing() {
        let (allow, allowed) = channel();
        let (written, writes) = channel();
        let mut store = BackgroundStore::new(Slow { allowed, written });
        // None of these wait for the store, which cannot write yet.
        store.write(&[entry("a", "1")]);
        store.write(&[entry("a", "2"), entry("b", "1")]);
        store.write(&[entry("a", "3")]);
        assert!(writes.try_recv().is_err());
        drop(allow);
        drop(store);
        // Everything is written by now, the latest of each last.
        let all: BTreeMap<String, String> = writes.try_iter().flatten().collect();
        assert_eq!(
            all.into_iter().collect::<Vec<_>>(),
            [entry("a", "3"), entry("b", "1")]
        );
    }

    #[test]
    fn another_version_keeps_the_settings_and_nothing_else() {
        let path = scratch("settings");
        let settings = entry(SETTINGS_KEY, "{}");
        StateDb::open(&path)
            .unwrap()
            .write(&[entry("a", "1"), settings.clone()]);
        for version in [SCHEMA_VERSION + 1, 0] {
            Connection::open(&path)
                .unwrap()
                .pragma_update(None, "user_version", version)
                .unwrap();
            assert_eq!(contents(&path), std::slice::from_ref(&settings));
            StateDb::open(&path).unwrap().write(&[entry("a", "1")]);
        }
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn another_version_without_settings_is_discarded_entirely() {
        let path = scratch("version");
        StateDb::open(&path).unwrap().write(&[entry("a", "1")]);
        for version in [SCHEMA_VERSION + 1, 0] {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch("CREATE TABLE IF NOT EXISTS other (x)")
                .unwrap();
            connection
                .pragma_update(None, "user_version", version)
                .unwrap();
            drop(connection);
            assert!(contents(&path).is_empty());
            let tables: u32 = Connection::open(&path)
                .unwrap()
                .query_row(
                    "SELECT count(*) FROM sqlite_schema WHERE type = 'table'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(tables, 1);
            StateDb::open(&path).unwrap().write(&[entry("a", "1")]);
        }
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_damaged_database_is_started_over() {
        let path = scratch("damaged");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            "this is not a database, but long enough to be noticed",
        )
        .unwrap();
        assert!(contents(&path).is_empty());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
