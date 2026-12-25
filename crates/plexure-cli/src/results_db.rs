//! The SQLite database in which the results of `persist` nodes are kept: which file it
//! is, and reading and writing it. What goes into it is up to
//! [`plexure_core::database`]. The files of results which are not in it are
//! written by the Python worker; they are removed here, with their rows.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use plexure_core::annotations;
use plexure_core::database::{
    self, ARCHIVED, Bookkeeping, Cell, DISABLED_TABLE as DISABLED, FILES, FORMAT as FORMAT_COLUMN,
    Inventory, JOBS_TABLE as JOBS, METADATA_FORMATS, METADATA_TABLES, Mismatched,
    NOTES_TABLE as NOTES, RECENT_TABLE as RECENT, RESULT, RESULT_TABLES as TABLES, ResultType,
    SCOPES_TABLE as SCOPES, Shown, Stored, Table, TableAction, TableEntry, TableKind,
};
use plexure_core::journal::{JournalChange, Note};
use plexure_core::protocol::Files;
use plexure_core::{Database, Graph, Job, MetadataId, RecentValues, Results, SavedScopes};
use rusqlite::types::{ToSqlOutput, Value, ValueRef};
use rusqlite::{Connection, OptionalExtension, ToSql, TransactionBehavior, params_from_iter};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Tells a database of results from any other (`PRAGMA application_id`).
const APPLICATION: i64 = 0x706c_7872;
/// The format of what is in it (`PRAGMA user_version`).
const FORMAT: i64 = 1;

/// How long to wait for another program writing, while the session waits too.
const BUSY: Duration = Duration::from_millis(500);

/// Where the results of a script go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    /// The database file.
    pub path: PathBuf,
    /// What the script is called in table names: its path in its git repository,
    /// or else its full path.
    pub script: String,
    /// The directory for the files of results, or why there is none.
    pub data: Result<PathBuf, String>,
}

/// The git repository a file is in.
struct Repository {
    /// Where the file is in it.
    relative: String,
    /// The URL of its `origin` remote.
    origin: Option<String>,
}

fn repository(script: &Path) -> Option<Repository> {
    let (top, dot_git) = script.ancestors().skip(1).find_map(|dir| {
        let dot_git = dir.join(".git");
        dot_git.exists().then_some((dir, dot_git))
    })?;
    let relative = script.strip_prefix(top).ok()?;
    // Of a worktree or submodule, `.git` is a file saying where the directory is.
    let git_dir = match std::fs::read_to_string(&dot_git) {
        Ok(text) => top.join(text.strip_prefix("gitdir:")?.trim()),
        Err(_) => dot_git,
    };
    // Worktrees share the configuration of their repository.
    let common = std::fs::read_to_string(git_dir.join("commondir"))
        .map_or_else(|_| git_dir.clone(), |dir| git_dir.join(dir.trim()));
    let origin = std::fs::read_to_string(common.join("config"))
        .ok()
        .and_then(|config| database::origin_url(&config));
    Some(Repository {
        relative: relative.display().to_string(),
        origin,
    })
}

/// `$XDG_DATA_HOME/plexure`, where `$XDG_DATA_HOME` is by default
/// `~/.local/share`. Like the XDG specification says, relative paths are ignored.
fn directory(data_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |value: Option<OsString>| value.map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute(data_home).or_else(|| absolute(home).map(|h| h.join(".local/share")))?;
    Some(base.join("plexure"))
}

/// Where the results of the script at `script` go: into the database `explicit`
/// if that is given, else into a file below `directory` of its own. Clones of a
/// repository share one. Files go into `data` if that is given, else into a
/// directory below `directory` which belongs to the database.
fn locate_in(
    script: &Path,
    explicit: Option<&Path>,
    data: Option<&Path>,
    directory: Option<PathBuf>,
) -> Result<Location, String> {
    let full = script.canonicalize().unwrap_or_else(|_| script.to_owned());
    let repository = repository(&full);
    let name = repository
        .as_ref()
        .map_or_else(|| full.display().to_string(), |r| r.relative.clone());
    let absolute = |path: &Path| std::path::absolute(path).map_err(|e| e.to_string());
    let (path, identity) = match explicit {
        Some(path) => {
            let path = absolute(path)?;
            let identity = path.display().to_string();
            (Some(path), identity)
        }
        None => {
            let identity = match repository.as_ref().and_then(|r| r.origin.as_ref()) {
                Some(origin) => format!("{}:{name}", database::normalize_url(origin)),
                None => full.display().to_string(),
            };
            (None, identity)
        }
    };
    let file = database::file_name(&identity);
    let path = match path {
        Some(path) => path,
        None => directory
            .as_ref()
            .ok_or("there is no home directory for a database: give --database")?
            .join("db")
            .join(&file),
    };
    let data = match data {
        Some(data) => absolute(data),
        None => directory
            .map(|d| d.join("data").join(file.trim_end_matches(".sqlite3")))
            .ok_or_else(|| {
                "there is no home directory for data storage: give --data-storage".into()
            }),
    };
    Ok(Location {
        path,
        script: name,
        data,
    })
}

/// [`locate_in`] the data directory of the user.
pub fn locate(
    script: &Path,
    explicit: Option<&Path>,
    data: Option<&Path>,
) -> Result<Location, String> {
    let home = std::env::var_os("HOME");
    let directory = directory(std::env::var_os("XDG_DATA_HOME"), home);
    locate_in(script, explicit, data, directory)
}

/// A name in SQL.
fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

struct Sql<'a>(&'a Cell);

fn sql_value(cell: &Cell) -> ToSqlOutput<'_> {
    match cell {
        Cell::Int(number) => ToSqlOutput::Owned(Value::Integer(*number)),
        Cell::Real(number) => ToSqlOutput::Owned(Value::Real(*number)),
        Cell::Text(text) => ToSqlOutput::Borrowed(ValueRef::Text(text.as_bytes())),
        Cell::Null => ToSqlOutput::Owned(Value::Null),
    }
}

impl ToSql for Sql<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(sql_value(self.0))
    }
}

/// Which rows are for the values given as parameters.
fn matching(table: &Table) -> String {
    if table.columns.is_empty() {
        return String::new();
    }
    let columns: Vec<String> = table
        .columns
        .iter()
        // Where the value is none (see [`Column::optional`]), `=` finds nothing.
        .map(|c| {
            format!(
                "{} {} ?",
                quote(&c.name),
                if c.optional { "IS" } else { "=" }
            )
        })
        .collect();
    format!(" WHERE {}", columns.join(" AND "))
}

/// The columns `table` is made of, with their SQL types.
fn columns_of(table: &Table) -> Vec<(String, String)> {
    let results = table.result_columns().into_iter();
    table
        .columns
        .iter()
        .map(|c| (c.name.clone(), c.ty.sql()))
        .chain(results.map(|(name, ty)| (name.to_owned(), ty)))
        .map(|(name, ty)| (name, ty.to_owned()))
        .collect()
}

/// Makes `table`, which is not there, and notes its fingerprint.
fn create(transaction: &rusqlite::Transaction<'_>, table: &Table) -> rusqlite::Result<()> {
    let optional = |name: &String| table.columns.iter().any(|c| c.optional && c.name == *name);
    let mut definitions: Vec<String> = columns_of(table)
        .iter()
        .map(|(name, ty)| {
            let null = if optional(name) { "" } else { " NOT NULL" };
            format!("{} {ty}{null}", quote(name))
        })
        .collect();
    if !table.columns.is_empty() {
        let keys: Vec<String> = table.columns.iter().map(|c| quote(&c.name)).collect();
        definitions.push(format!("PRIMARY KEY ({})", keys.join(", ")));
    }
    let create = format!(
        "CREATE TABLE {} ({})",
        quote(&table.name),
        definitions.join(", ")
    );
    transaction.execute(&create, [])?;
    transaction.execute(
        &format!("INSERT OR REPLACE INTO {TABLES} (name, fingerprint) VALUES (?1, ?2)"),
        [&table.name, &table.fingerprint],
    )?;
    Ok(())
}

/// Why the table of a node cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrepareError {
    /// The database has a table of its name which no longer fits: other columns
    /// or another fingerprint. Clearing makes it again (see [`Results::replace`]).
    Mismatch(String),
    /// Anything else, such as a database which cannot be read.
    Other(String),
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Mismatch(why) | Self::Other(why) => f.write_str(why),
        }
    }
}

#[derive(Debug)]
pub struct SqliteResults {
    connection: Connection,
    /// The data storage.
    data: Option<PathBuf>,
}

/// Makes `connection` a database of results, if it is an empty one; fails if it is
/// something else, which is then left as it is.
fn initialize(connection: &mut Connection) -> Result<(), String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql)?;
    let number = |query: &str| transaction.query_row(query, [], |row| row.get::<_, i64>(0));
    let application = number("PRAGMA application_id").map_err(sql)?;
    let format = number("PRAGMA user_version").map_err(sql)?;
    let objects = number("SELECT count(*) FROM sqlite_schema").map_err(sql)?;
    if (application, format, objects) == (0, 0, 0) {
        transaction
            .execute_batch(&format!(
                "CREATE TABLE {TABLES} (name TEXT PRIMARY KEY NOT NULL, \
                 fingerprint TEXT NOT NULL);
                 PRAGMA application_id = {APPLICATION};
                 PRAGMA user_version = {FORMAT};"
            ))
            .map_err(sql)?;
        return transaction.commit().map_err(sql);
    }
    if application != APPLICATION {
        return Err("it is not a Plexure database of results".into());
    }
    if format != FORMAT {
        return Err("it was written by a Plexure with another format".into());
    }
    Ok(())
}

impl SqliteResults {
    /// Opens the database at `path`, creating it (and its directory) if needed.
    pub fn open(path: &Path) -> Result<Self, String> {
        let sql = |e: rusqlite::Error| e.to_string();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut connection = Connection::open(path).map_err(sql)?;
        connection.busy_timeout(BUSY).map_err(sql)?;
        initialize(&mut connection)?;
        // So that storing a result does not wait for the disk.
        connection
            .execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")
            .map_err(sql)?;
        Ok(Self {
            connection,
            data: None,
        })
    }

    /// Has the files of results in the data storage `data`.
    pub fn with_data(mut self, data: Option<PathBuf>) -> Self {
        self.data = data;
        self
    }

    /// Creates `table`, or checks that the one there is of the same columns and
    /// fingerprint.
    pub fn prepare(&mut self, table: &Table) -> Result<(), PrepareError> {
        let sql =
            |e: rusqlite::Error| PrepareError::Other(format!("cannot open the database: {e}"));
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let mut expected = columns_of(table);
        let mut found: Vec<(String, String)> = transaction
            .prepare("SELECT name, type FROM pragma_table_info(?1)")
            .map_err(sql)?
            .query_map([&table.name], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(sql)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql)?;
        if found.is_empty() {
            create(&transaction, table).map_err(sql)?;
        } else {
            expected.sort();
            found.sort();
            let change = "change the version of the node, or clear its stored results";
            if found != expected {
                return Err(PrepareError::Mismatch(format!(
                    "its table in the database has other columns: {change}"
                )));
            }
            let fingerprint: Option<String> = transaction
                .query_row(
                    &format!("SELECT fingerprint FROM {TABLES} WHERE name = ?1"),
                    [&table.name],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sql)?;
            if fingerprint.as_ref() != Some(&table.fingerprint) {
                return Err(PrepareError::Mismatch(format!(
                    "what is upstream of it changed since its table in the database was \
                     made (another fingerprint): {change}"
                )));
            }
        }
        transaction.commit().map_err(sql)
    }

    /// What the rows `where_` says, filled with `values`, hold.
    fn stored(&self, table: &Table, row: &[Cell]) -> rusqlite::Result<Vec<Option<Stored>>> {
        let object = table.result == ResultType::Object;
        let columns = if object {
            format!("{}, {}", quote(RESULT), quote(FORMAT_COLUMN))
        } else {
            quote(RESULT)
        };
        let condition = if row.is_empty() {
            String::new()
        } else {
            matching(table)
        };
        let query = format!("SELECT {columns} FROM {}{condition}", quote(&table.name));
        let mut statement = self.connection.prepare_cached(&query)?;
        let found = statement.query_map(params_from_iter(row.iter().map(Sql)), |found| {
            let result = found.get_ref(0)?;
            let text = |value: ValueRef<'_>| match value {
                ValueRef::Text(text) => std::str::from_utf8(text).ok().map(str::to_owned),
                _ => None,
            };
            if !object {
                return Ok(match result {
                    ValueRef::Integer(number) => Some(Cell::Int(number)),
                    ValueRef::Real(number) => Some(Cell::Real(number)),
                    ValueRef::Text(_) => text(result).map(Cell::Text),
                    ValueRef::Null | ValueRef::Blob(_) => None,
                }
                .map(Stored::Value));
            }
            Ok(match (text(found.get_ref(1)?).as_deref(), result) {
                (Some("file"), _) => text(result).map(Stored::File),
                (Some("json"), _) => text(result).map(Stored::Json),
                (Some("npy"), ValueRef::Blob(data)) => Some(Stored::Npy(BASE64.encode(data))),
                _ => None,
            })
        })?;
        found.collect()
    }

    /// The files the result for `row` was computed from.
    fn files_of(&self, table: &Table, row: &[Cell]) -> Result<Files, String> {
        if !table.files {
            return Ok(Files::new());
        }
        let query = format!(
            "SELECT {} FROM {}{}",
            quote(FILES),
            quote(&table.name),
            matching(table)
        );
        let text: String = self
            .connection
            .prepare_cached(&query)
            .and_then(|mut found| {
                found.query_row(params_from_iter(row.iter().map(Sql)), |row| row.get(0))
            })
            .map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| format!("the files of a stored result: {e}"))
    }

    fn insert(
        &mut self,
        table: &Table,
        row: &[Cell],
        result: &Stored,
        files: &Files,
    ) -> Result<(), String> {
        let name = quote(&table.name);
        let mut values: Vec<ToSqlOutput<'_>> = row.iter().map(sql_value).collect();
        let text = |text: &str| ToSqlOutput::Owned(Value::Text(text.to_owned()));
        // In the order of [`Table::result_columns`].
        match result {
            Stored::Value(cell) => values.push(sql_value(cell)),
            Stored::File(path) => values.extend([text("file"), text(path)]),
            Stored::Json(json) => values.extend([text("json"), text(json)]),
            Stored::Npy(data) => {
                let data = BASE64.decode(data).map_err(|e| e.to_string())?;
                values.extend([text("npy"), ToSqlOutput::Owned(Value::Blob(data))]);
            }
        }
        if table.files {
            let files = serde_json::to_string(files).map_err(|e| e.to_string())?;
            values.push(text(&files));
        }
        let columns: Vec<String> = table
            .columns
            .iter()
            .map(|c| quote(&c.name))
            .chain(
                table
                    .result_columns()
                    .into_iter()
                    .map(|(name, _)| quote(name)),
            )
            .collect();
        if columns.len() != values.len() {
            return Err("the result is not of the type of the table".into());
        }
        let places = vec!["?"; columns.len()].join(", ");
        let mut insert = || {
            let transaction = self.connection.transaction()?;
            transaction
                .prepare_cached(&format!("DELETE FROM {name}{}", matching(table)))?
                .execute(params_from_iter(row.iter().map(Sql)))?;
            transaction
                .prepare_cached(&format!(
                    "INSERT INTO {name} ({}) VALUES ({places})",
                    columns.join(", ")
                ))?
                .execute(params_from_iter(&values))?;
            transaction.commit()
        };
        insert().map_err(|e: rusqlite::Error| e.to_string())
    }

    /// Removes the files of `result`, as far as they are those of a result of
    /// `table` and can be removed.
    fn remove(&self, table: &Table, result: &Stored, keep: &[String]) {
        self.remove_in(&table.folder, result, keep);
    }

    /// Removes the files of `result`, as far as they are those of a result of the
    /// table whose files are in `folder` (see [`database::parts_in`]).
    fn remove_in(&self, folder: &str, result: &Stored, keep: &[String]) {
        let (Some(data), Ok(parts)) = (&self.data, database::parts_in(folder, result)) else {
            return;
        };
        for part in parts.iter().filter(|part| !keep.contains(part)) {
            let path = data.join(part);
            let removed = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            if let Err(error) = removed
                && error.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!("warning: cannot remove {}: {error}", path.display());
            }
        }
    }
}

impl SqliteResults {
    /// The values of `columns` of the rows, in the order of [`Results::read`].
    fn rows(
        &self,
        table: &Table,
        columns: &[&str],
        sort: Option<(usize, bool)>,
        offset: u64,
        limit: Option<u64>,
    ) -> rusqlite::Result<Vec<Vec<Option<Cell>>>> {
        let selected: Vec<String> = columns.iter().map(|c| quote(c)).collect();
        let chosen = sort.and_then(|(column, descending)| {
            let direction = if descending { " DESC" } else { "" };
            Some(format!(
                "{}{direction}",
                quote(&table.fields.get(column)?.column)
            ))
        });
        let order: Vec<String> = chosen
            .into_iter()
            .chain(table.columns.iter().map(|c| quote(&c.name)))
            .chain([quote(RESULT)])
            .collect();
        let query = format!(
            "SELECT {} FROM {} ORDER BY {} LIMIT ?1 OFFSET ?2",
            selected.join(", "),
            quote(&table.name),
            order.join(", ")
        );
        // A negative limit is none.
        let limit = limit.map_or(-1, |l| i64::try_from(l).unwrap_or(i64::MAX));
        let offset = i64::try_from(offset).unwrap_or(i64::MAX);
        let mut statement = self.connection.prepare_cached(&query)?;
        let rows = statement.query_map([limit, offset], |row| {
            (0..columns.len())
                .map(|i| {
                    Ok(match row.get_ref(i)? {
                        ValueRef::Integer(number) => Some(Cell::Int(number)),
                        ValueRef::Real(number) => Some(Cell::Real(number)),
                        ValueRef::Text(text) => std::str::from_utf8(text)
                            .ok()
                            .map(|t| Cell::Text(t.to_owned())),
                        ValueRef::Null => Some(Cell::Null),
                        ValueRef::Blob(_) => None,
                    })
                })
                .collect()
        })?;
        rows.collect()
    }
}

/// Rows without values which cannot be read.
fn complete(rows: rusqlite::Result<Vec<Vec<Option<Cell>>>>) -> Result<Vec<Vec<Cell>>, String> {
    rows.map_err(|e| e.to_string())?
        .into_iter()
        .map(|row| {
            let cells: Option<Vec<Cell>> = row.into_iter().collect();
            cells.ok_or_else(|| "a stored result cannot be read".into())
        })
        .collect()
}

/// The format of the tables of metadata, apart from that of the rest of the
/// database, so that a change of one does not make the other unusable.
const METADATA_FORMAT: i64 = 1;

/// What the difference between what a table was made for and what the model
/// needs now is, in words.
fn difference(stored: &str, expected: &str) -> String {
    let parse = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap_or_default();
    let (old, new) = (parse(stored), parse(expected));
    let columns = |value: &serde_json::Value| -> Vec<(String, String)> {
        let list = value["columns"].as_array().cloned().unwrap_or_default();
        list.iter()
            .map(|c| {
                (
                    c[0].as_str().unwrap_or("").to_owned(),
                    c[1].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect()
    };
    let (before, after) = (columns(&old), columns(&new));
    let plain = |name: &str| name.strip_prefix("f:").unwrap_or(name).to_owned();
    let mut found = Vec::new();
    let added: Vec<String> = after
        .iter()
        .filter(|(n, _)| !before.iter().any(|(m, _)| m == n))
        .map(|(n, _)| plain(n))
        .collect();
    let removed: Vec<String> = before
        .iter()
        .filter(|(n, _)| !after.iter().any(|(m, _)| m == n))
        .map(|(n, _)| plain(n))
        .collect();
    let retyped: Vec<String> = after
        .iter()
        .filter(|(n, t)| before.iter().any(|(m, u)| m == n && u != t))
        .map(|(n, _)| plain(n))
        .collect();
    if !added.is_empty() {
        found.push(format!("added: {}", added.join(", ")));
    }
    if !removed.is_empty() {
        found.push(format!("removed: {}", removed.join(", ")));
    }
    if !retyped.is_empty() {
        found.push(format!("another type: {}", retyped.join(", ")));
    }
    for (name, what) in [
        ("keys", "kept by"),
        ("many", "`many`"),
        ("batch", "batch of images"),
        ("region", "shape"),
    ] {
        if old[name] != new[name] {
            found.push(format!("{what}: {} became {}", old[name], new[name]));
        }
    }
    if found.is_empty() {
        "it is made for something else".to_owned()
    } else {
        found.join("; ")
    }
}

fn is_missing_table(error: &rusqlite::Error) -> bool {
    matches!(error, rusqlite::Error::SqliteFailure(_, Some(message)) if message.contains("no such table"))
}

/// A record read, and the integers which came after its id (of a draft).
type ReadRecord = (annotations::Row, Vec<Option<i64>>);

/// Column definitions, with `id` first, for a table of records and for one of
/// drafts.
fn record_columns(table: &annotations::Table, draft: bool) -> String {
    let id = format!(
        "{} INTEGER PRIMARY KEY AUTOINCREMENT",
        quote(annotations::ID)
    );
    let own = table.columns();
    let own = own.iter().map(|(name, ty)| format!("{} {ty}", quote(name)));
    let extra = [
        format!("{} INTEGER", quote(annotations::REPLACES)),
        format!("{} INTEGER NOT NULL DEFAULT 0", quote(annotations::DELETED)),
    ];
    let extra = extra.into_iter().filter(|_| draft);
    [id].into_iter()
        .chain(extra)
        .chain(own)
        .collect::<Vec<_>>()
        .join(", ")
}

impl SqliteResults {
    /// Whether the database has a table by this name.
    fn has_table(connection: &Connection, name: &str) -> rusqlite::Result<bool> {
        let query = "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1";
        connection
            .query_row(query, [name], |row| row.get::<_, i64>(0))
            .map(|n| n > 0)
    }

    /// Creates the tables of records and drafts of `table`, or checks that those
    /// there are what the model needs now. If they are not, nothing is changed:
    /// the records are left as they are, and the table cannot be used until the
    /// model is as it was, or [`Self::migrate_annotations`] or
    /// [`Self::archive_annotations`] is asked for.
    pub fn prepare_annotations(&mut self, table: &annotations::Table) -> Result<(), String> {
        let sql = |e: rusqlite::Error| format!("cannot open the database: {e}");
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        transaction
            .execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS {METADATA_FORMATS} (format INTEGER NOT NULL);
                 CREATE TABLE IF NOT EXISTS {METADATA_TABLES} \
                 (name TEXT PRIMARY KEY, definition TEXT NOT NULL);"
            ))
            .map_err(sql)?;
        let format: Option<i64> = transaction
            .query_row(
                &format!("SELECT format FROM {METADATA_FORMATS}"),
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?;
        match format {
            None => {
                let insert = format!("INSERT INTO {METADATA_FORMATS} (format) VALUES (?1)");
                transaction
                    .execute(&insert, [METADATA_FORMAT])
                    .map_err(sql)?;
            }
            Some(format) if format != METADATA_FORMAT => {
                return Err(format!(
                    "the metadata in the database is of format {format}, which this version of \
                     Plexure (format {METADATA_FORMAT}) cannot use; it is left as it is"
                ));
            }
            Some(_) => {}
        }
        let expected = table.definition();
        let stored: Option<String> = transaction
            .query_row(
                &format!("SELECT definition FROM {METADATA_TABLES} WHERE name = ?1"),
                [&table.name],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?;
        let drafts = table.drafts();
        match stored {
            None => {
                for name in [&table.name, &drafts] {
                    if Self::has_table(&transaction, name).map_err(sql)? {
                        return Err(format!(
                            "the database has a table `{name}` which Plexure did not make \
                             for this model; it is left as it is"
                        ));
                    }
                }
                let create = |name: &str, draft: bool| {
                    format!(
                        "CREATE TABLE {} ({})",
                        quote(name),
                        record_columns(table, draft)
                    )
                };
                transaction
                    .execute(&create(&table.name, false), [])
                    .map_err(sql)?;
                transaction
                    .execute(&create(&drafts, true), [])
                    .map_err(sql)?;
                if !table.many {
                    // At most one per key, and per image of a batch.
                    let mut keys: Vec<String> =
                        table.params.iter().map(|p| quote(&p.column.name)).collect();
                    keys.push(format!("COALESCE({}, -1)", quote(annotations::INDEX)));
                    let index = format!(
                        "CREATE UNIQUE INDEX {} ON {} ({})",
                        quote(&format!("{}@unique", table.name)),
                        quote(&table.name),
                        keys.join(", ")
                    );
                    transaction.execute(&index, []).map_err(sql)?;
                }
                let record =
                    format!("INSERT INTO {METADATA_TABLES} (name, definition) VALUES (?1, ?2)");
                transaction
                    .execute(&record, [&table.name, &expected])
                    .map_err(sql)?;
            }
            Some(stored) if stored == expected => {
                for name in [&table.name, &drafts] {
                    if !Self::has_table(&transaction, name).map_err(sql)? {
                        return Err(format!("the table `{name}` of its records is gone"));
                    }
                }
            }
            Some(stored) => {
                return Err(format!(
                    "the records in the database were made for another model ({}); they are \
                     left as they are. Restore the model, or run `plexure metadata migrate {}` \
                     to add new fields, or `plexure metadata archive {}` to put the old records \
                     aside and start anew",
                    difference(&stored, &expected),
                    table.model,
                    table.model,
                ));
            }
        }
        transaction.commit().map_err(sql)
    }

    /// Makes the tables of `table` those the model needs now, if all that
    /// changed is its fields: new ones get a column, with their default for the
    /// records there are, and those which are gone are left in the tables with
    /// their values; no record is changed. Says what was done.
    pub fn migrate_annotations(&mut self, table: &annotations::Table) -> Result<String, String> {
        let sql = |e: rusqlite::Error| e.to_string();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let stored: Option<String> = transaction
            .query_row(
                &format!("SELECT definition FROM {METADATA_TABLES} WHERE name = ?1"),
                [&table.name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let stored = stored.ok_or("there are no records of it in the database")?;
        let expected = table.definition();
        if stored == expected {
            return Ok("nothing to do: the records are made for this model".into());
        }
        let parse =
            |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap_or_default();
        let (old, new) = (parse(&stored), parse(&expected));
        let same = |name: &str| old[name] == new[name];
        if !(same("keys") && same("many") && same("batch") && same("region")) {
            return Err(format!(
                "it cannot be migrated ({}); `plexure metadata archive {}` puts the old records \
                 aside",
                difference(&stored, &expected),
                table.model
            ));
        }
        let columns = |value: &serde_json::Value| -> Vec<(String, String)> {
            let list = value["columns"].as_array().cloned().unwrap_or_default();
            list.iter()
                .map(|c| {
                    (
                        c[0].as_str().unwrap_or("").to_owned(),
                        c[1].as_str().unwrap_or("").to_owned(),
                    )
                })
                .collect()
        };
        let (before, after) = (columns(&old), columns(&new));
        let field = |name: &str| name.starts_with("f:");
        let changed = after
            .iter()
            .any(|(n, t)| before.iter().any(|(m, u)| m == n && u != t));
        let added: Vec<&(String, String)> = after
            .iter()
            .filter(|(n, _)| !before.iter().any(|(m, _)| m == n))
            .collect();
        let removed: Vec<&(String, String)> = before
            .iter()
            .filter(|(n, _)| !after.iter().any(|(m, _)| m == n))
            .collect();
        // A field which is gone is left in the tables, with its values.
        if changed || removed.iter().any(|(n, _)| !field(n)) || added.iter().any(|(n, _)| !field(n))
        {
            return Err(format!(
                "it cannot be migrated ({}); `plexure metadata archive {}` puts the old records \
                 aside",
                difference(&stored, &expected),
                table.model
            ));
        }
        for target in [&table.name, &table.drafts()] {
            // A field which was there before has its column still.
            let present: Vec<String> = transaction
                .prepare("SELECT name FROM pragma_table_info(?1)")
                .map_err(sql)?
                .query_map([target], |row| row.get(0))
                .map_err(sql)?
                .collect::<rusqlite::Result<_>>()
                .map_err(sql)?;
            for (name, ty) in &added {
                if present.contains(name) {
                    continue;
                }
                let add = format!(
                    "ALTER TABLE {} ADD COLUMN {} {ty}",
                    quote(target),
                    quote(name)
                );
                transaction.execute(&add, []).map_err(sql)?;
            }
        }
        transaction
            .execute(
                &format!("UPDATE {METADATA_TABLES} SET definition = ?2 WHERE name = ?1"),
                [&table.name, &expected],
            )
            .map_err(sql)?;
        transaction.commit().map_err(sql)?;
        let names = |list: &[&(String, String)]| -> String {
            let names: Vec<&str> = list
                .iter()
                .map(|(n, _)| n.trim_start_matches("f:"))
                .collect();
            names.join(", ")
        };
        let mut said = Vec::new();
        if !added.is_empty() {
            said.push(format!("added the fields {}", names(&added)));
        }
        if !removed.is_empty() {
            said.push(format!(
                "left out the fields {} (their values stay in the database)",
                names(&removed)
            ));
        }
        Ok(said.join("; "))
    }

    /// Puts the tables of `table` aside under names with the time, and forgets
    /// what they were made for, so that the model gets tables of its own. The
    /// records are kept in them. Says what the tables are called now.
    pub fn archive_annotations(&mut self, table: &annotations::Table) -> Result<String, String> {
        self.archive_named(&table.name, &table.drafts())
    }

    fn archive_named(&mut self, name: &str, drafts: &str) -> Result<String, String> {
        let sql = |e: rusqlite::Error| e.to_string();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let known: i64 = transaction
            .query_row(
                &format!("SELECT count(*) FROM {METADATA_TABLES} WHERE name = ?1"),
                [name],
                |row| row.get(0),
            )
            .map_err(sql)?;
        if known == 0 {
            return Err("there are no records of it in the database".into());
        }
        let stamp: String = transaction
            .query_row("SELECT strftime('%Y%m%dT%H%M%S', 'now')", [], |row| {
                row.get(0)
            })
            .map_err(sql)?;
        let mut renamed = Vec::new();
        for (old, kind) in [(name, ""), (drafts, "draft@")] {
            let mut new = format!("{name}{ARCHIVED}{kind}{stamp}");
            let mut number = 1;
            while Self::has_table(&transaction, &new).map_err(sql)? {
                number += 1;
                new = format!("{name}{ARCHIVED}{kind}{stamp}-{number}");
            }
            // An index is not renamed with its table, and its name is needed.
            let drop = format!("DROP INDEX IF EXISTS {}", quote(&format!("{old}@unique")));
            transaction.execute(&drop, []).map_err(sql)?;
            let rename = format!("ALTER TABLE {} RENAME TO {}", quote(old), quote(&new));
            transaction.execute(&rename, []).map_err(sql)?;
            renamed.push(new);
        }
        transaction
            .execute(
                &format!("DELETE FROM {METADATA_TABLES} WHERE name = ?1"),
                [name],
            )
            .map_err(sql)?;
        transaction.commit().map_err(sql)?;
        Ok(format!(
            "the records are now in `{}`, the drafts in `{}`",
            renamed[0], renamed[1]
        ))
    }

    /// The names of the tables of metadata the database has records for.
    pub fn stored_annotations(&self) -> Result<Vec<String>, String> {
        let query = format!("SELECT name FROM {METADATA_TABLES} ORDER BY name");
        let mut statement = match self.connection.prepare(&query) {
            Ok(statement) => statement,
            Err(error) if is_missing_table(&error) => return Ok(Vec::new()),
            Err(error) => return Err(error.to_string()),
        };
        let names = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        names
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }

    /// The columns to select of a table of records or drafts; `lead` are those
    /// before the columns of the model.
    fn record_query(table: &annotations::Table, name: &str, lead: &[&str]) -> String {
        let own = table.columns();
        let columns: Vec<String> = [annotations::ID]
            .into_iter()
            .chain(lead.iter().copied())
            .map(str::to_owned)
            .chain(own.into_iter().map(|(name, _)| name))
            .map(|name| quote(&name))
            .collect();
        format!(
            "SELECT {} FROM {} ORDER BY {}",
            columns.join(", "),
            quote(name),
            quote(annotations::ID)
        )
    }

    /// Reads what the query of [`Self::record_query`] selects, as rows; each is
    /// `None` if what it holds is not a record of the table. The record of a
    /// draft is given with `lead` extra columns before it.
    fn read_records(
        &self,
        table: &annotations::Table,
        query: &str,
        lead: usize,
    ) -> rusqlite::Result<Vec<Option<ReadRecord>>> {
        let mut statement = self.connection.prepare_cached(query)?;
        let params = table.params.len();
        let width = table.columns().len() + 1 + lead;
        let rows = statement.query_map([], |row| {
            let cell = |i: usize| -> rusqlite::Result<Option<Cell>> {
                Ok(match row.get_ref(i)? {
                    ValueRef::Integer(number) => Some(Cell::Int(number)),
                    ValueRef::Real(number) => Some(Cell::Real(number)),
                    ValueRef::Text(text) => std::str::from_utf8(text)
                        .ok()
                        .map(|t| Cell::Text(t.to_owned())),
                    ValueRef::Null | ValueRef::Blob(_) => None,
                })
            };
            let first = 1 + lead;
            let key = (0..params)
                .map(|i| cell(first + i))
                .collect::<rusqlite::Result<Option<Vec<Cell>>>>()?;
            let after = first + params;
            let index: Option<i64> = row.get(after)?;
            // Geometry, label, color and fields.
            let rest = (after + 1..width)
                .map(cell)
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let annotation = table.annotation_of(&rest);
            let extra = (1..first)
                .map(|i| row.get::<_, Option<i64>>(i))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let id = row.get(0)?;
            Ok(key.zip(annotation).map(|(key, (shape, values))| {
                let row = annotations::Row {
                    id,
                    key,
                    index: index.and_then(|i| u64::try_from(i).ok()),
                    shape,
                    values,
                };
                (row, extra)
            }))
        })?;
        rows.collect()
    }

    /// The values of the columns of the model for `row`, in the order of
    /// [`annotations::Table::columns`].
    fn record_values(
        table: &annotations::Table,
        row: &annotations::Row,
    ) -> Result<Vec<ToSqlOutput<'static>>, String> {
        let index = row.index.and_then(|i| i64::try_from(i).ok());
        let integer = |n: Option<i64>| ToSqlOutput::Owned(n.map_or(Value::Null, Value::Integer));
        let shape = table.cells(row.shape.as_ref(), &row.values)?;
        let owned = |cell: &Cell| {
            ToSqlOutput::Owned(match cell {
                Cell::Int(number) => Value::Integer(*number),
                Cell::Real(number) => Value::Real(*number),
                Cell::Text(text) => Value::Text(text.clone()),
                Cell::Null => Value::Null,
            })
        };
        let mut values: Vec<ToSqlOutput<'static>> = row.key.iter().map(owned).collect();
        values.push(integer(index));
        let null = ToSqlOutput::Owned(Value::Null);
        values.extend(
            shape
                .iter()
                .map(|c| c.as_ref().map_or_else(|| null.clone(), owned)),
        );
        Ok(values)
    }
}

impl Results for SqliteResults {
    fn annotations(&mut self, table: &annotations::Table) -> Result<Vec<annotations::Row>, String> {
        let query = Self::record_query(table, &table.name, &[]);
        let rows = self
            .read_records(table, &query, 0)
            .map_err(|e| e.to_string())?;
        // Others than Plexure may have written what is no record.
        Ok(rows.into_iter().flatten().map(|(row, _)| row).collect())
    }

    fn drafts(&mut self, table: &annotations::Table) -> Result<Vec<annotations::Draft>, String> {
        let lead = [annotations::REPLACES, annotations::DELETED];
        let query = Self::record_query(table, &table.drafts(), &lead);
        let rows = self
            .read_records(table, &query, 2)
            .map_err(|e| e.to_string())?;
        rows.into_iter()
            .map(|found| {
                let (mut row, extra) = found.ok_or("a draft cannot be read")?;
                let replaces = extra.first().copied().flatten();
                let deleted = extra.get(1).copied().flatten().unwrap_or(0) != 0;
                let id = row.id;
                row.id = annotations::Draft::seen_as(replaces, id);
                Ok(annotations::Draft {
                    id,
                    replaces,
                    deleted,
                    row,
                })
            })
            .collect()
    }

    fn put_draft(
        &mut self,
        table: &annotations::Table,
        draft: &annotations::Draft,
    ) -> Result<i64, String> {
        let integer = |n: Option<i64>| ToSqlOutput::Owned(n.map_or(Value::Null, Value::Integer));
        let mut values = vec![
            integer(draft.replaces),
            integer(Some(i64::from(draft.deleted))),
        ];
        values.extend(Self::record_values(table, &draft.row)?);
        let mut columns: Vec<String> = [annotations::REPLACES, annotations::DELETED]
            .iter()
            .map(|c| quote(c))
            .chain(table.columns().iter().map(|(name, _)| quote(name)))
            .collect();
        let updates: Vec<String> = columns
            .iter()
            .map(|c| format!("{c} = excluded.{c}"))
            .collect();
        let given = (draft.id != 0).then_some(draft.id);
        columns.push(quote(annotations::ID));
        values.push(integer(given));
        let places = vec!["?"; columns.len()].join(", ");
        // Updated, not replaced: columns of fields which are gone stay.
        let insert = format!(
            "INSERT INTO {} ({}) VALUES ({places}) ON CONFLICT ({}) DO UPDATE SET {}",
            quote(&table.drafts()),
            columns.join(", "),
            quote(annotations::ID),
            updates.join(", ")
        );
        self.connection
            .execute(&insert, params_from_iter(values))
            .map_err(|e| e.to_string())?;
        Ok(given.unwrap_or_else(|| self.connection.last_insert_rowid()))
    }

    fn remove_draft(&mut self, table: &annotations::Table, id: i64) -> Result<(), String> {
        let delete = format!(
            "DELETE FROM {} WHERE {} = ?1",
            quote(&table.drafts()),
            quote(annotations::ID)
        );
        self.connection
            .execute(&delete, [id])
            .map(drop)
            .map_err(|e| e.to_string())
    }

    fn save_drafts(&mut self, table: &annotations::Table) -> Result<Vec<annotations::Row>, String> {
        let drafts = self.drafts(table)?;
        {
            let sql = |e: rusqlite::Error| e.to_string();
            let transaction = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql)?;
            let columns: Vec<String> = table
                .columns()
                .iter()
                .map(|(name, _)| quote(name))
                .collect();
            let places = vec!["?"; columns.len()].join(", ");
            let insert = format!(
                "INSERT INTO {} ({}) VALUES ({places})",
                quote(&table.name),
                columns.join(", ")
            );
            let assignments: Vec<String> = columns.iter().map(|c| format!("{c} = ?")).collect();
            let update = format!(
                "UPDATE {} SET {} WHERE {} = ?",
                quote(&table.name),
                assignments.join(", "),
                quote(annotations::ID)
            );
            let delete = format!(
                "DELETE FROM {} WHERE {} = ?1",
                quote(&table.name),
                quote(annotations::ID)
            );
            for draft in &drafts {
                match (draft.replaces, draft.deleted) {
                    (Some(id), true) => {
                        let done = transaction.execute(&delete, [id]).map_err(sql)?;
                        if done != 1 {
                            return Err("a record which was to be removed is gone".into());
                        }
                    }
                    (Some(id), false) => {
                        let mut values = Self::record_values(table, &draft.row)?;
                        values.push(ToSqlOutput::Owned(Value::Integer(id)));
                        let done = transaction
                            .execute(&update, params_from_iter(values))
                            .map_err(sql)?;
                        if done != 1 {
                            return Err("a record which was changed is gone".into());
                        }
                    }
                    (None, _) => {
                        let values = Self::record_values(table, &draft.row)?;
                        transaction
                            .execute(&insert, params_from_iter(values))
                            .map_err(sql)?;
                    }
                }
            }
            transaction
                .execute(&format!("DELETE FROM {}", quote(&table.drafts())), [])
                .map_err(sql)?;
            transaction.commit().map_err(sql)?;
        }
        self.annotations(table)
    }

    fn revert_drafts(&mut self, table: &annotations::Table) -> Result<(), String> {
        let delete = format!("DELETE FROM {}", quote(&table.drafts()));
        self.connection
            .execute(&delete, [])
            .map(drop)
            .map_err(|e| e.to_string())
    }

    fn prepare_table(&mut self, table: &annotations::Table) -> Result<(), String> {
        self.prepare_annotations(table)
    }

    fn migrate_table(&mut self, table: &annotations::Table) -> Result<String, String> {
        self.migrate_annotations(table)
    }

    fn archive_table(&mut self, table: &annotations::Table) -> Result<String, String> {
        self.archive_annotations(table)
    }

    fn stored_tables(&mut self) -> Result<Vec<String>, String> {
        self.stored_annotations()
    }

    fn count(&mut self, table: &Table) -> Result<u64, String> {
        let query = format!("SELECT count(*) FROM {}", quote(&table.name));
        self.connection
            .query_row(&query, [], |row| row.get::<_, i64>(0))
            .map(|count| u64::try_from(count).unwrap_or_default())
            .map_err(|e| e.to_string())
    }

    fn read(
        &mut self,
        table: &Table,
        sort: Option<(usize, bool)>,
        offset: u64,
        limit: Option<u64>,
    ) -> Result<Vec<Vec<Cell>>, String> {
        let columns: Vec<&str> = table.fields.iter().map(|f| f.column.as_str()).collect();
        complete(self.rows(table, &columns, sort, offset, limit))
    }

    fn read_keys(
        &mut self,
        table: &Table,
        sort: Option<(usize, bool)>,
        offset: u64,
        limit: Option<u64>,
    ) -> Result<Vec<Vec<Cell>>, String> {
        let columns: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
        // A node without parameters and versions has one row, found by nothing.
        if columns.is_empty() {
            let rows = self.read(table, sort, offset, limit)?;
            return Ok(vec![Vec::new(); rows.len()]);
        }
        complete(self.rows(table, &columns, sort, offset, limit))
    }

    fn load(&mut self, table: &Table, row: &[Cell]) -> Result<Option<(Stored, Files)>, String> {
        let found = self.stored(table, row).map_err(|e| e.to_string())?;
        match found.into_iter().next() {
            None => Ok(None),
            Some(None) => Err("a stored result cannot be read".into()),
            Some(Some(result)) => {
                database::parts(table, &result)?;
                let files = self.files_of(table, row)?;
                Ok(Some((result, files)))
            }
        }
    }

    fn save(
        &mut self,
        table: &Table,
        row: &[Cell],
        result: &Stored,
        files: &Files,
    ) -> Result<(), String> {
        let old = match table.result {
            ResultType::Object => self.stored(table, row).map_err(|e| e.to_string())?,
            ResultType::Value(_) => Vec::new(),
        };
        self.insert(table, row, result, files)?;
        let kept = database::parts(table, result).unwrap_or_default();
        for old in old.into_iter().flatten() {
            self.remove(table, &old, &kept);
        }
        Ok(())
    }

    fn discard(&mut self, table: &Table, result: &Stored) {
        self.remove(table, result, &[]);
    }

    fn clear(&mut self, table: &Table) -> Result<(), String> {
        let old = match table.result {
            ResultType::Object => self.stored(table, &[]).map_err(|e| e.to_string())?,
            ResultType::Value(_) => Vec::new(),
        };
        let delete = format!("DELETE FROM {}", quote(&table.name));
        self.connection
            .execute(&delete, [])
            .map_err(|e| e.to_string())?;
        for old in old.into_iter().flatten() {
            self.remove(table, &old, &[]);
        }
        self.remove_folder(table);
        Ok(())
    }

    fn replace(&mut self, table: &Table) -> Result<u64, String> {
        let sql = |e: rusqlite::Error| e.to_string();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let name = quote(&table.name);
        // What its rows name; only what `table` may have is removed (see
        // `remove`), as the name of the table and so its folder are the same.
        let (rows, old) = named_results(&transaction, &table.name).map_err(sql)?;
        transaction
            .execute(&format!("DROP TABLE IF EXISTS {name}"), [])
            .map_err(sql)?;
        create(&transaction, table).map_err(sql)?;
        transaction.commit().map_err(sql)?;
        for old in &old {
            self.remove(table, old, &[]);
        }
        self.remove_folder(table);
        Ok(rows)
    }
}

impl SqliteResults {
    /// Removes the directory of the files of `table`, unless something else is in
    /// it.
    fn remove_folder(&self, table: &Table) {
        self.remove_folder_in(&table.folder);
    }

    fn remove_folder_in(&self, folder: &str) {
        if let Some(data) = &self.data {
            let _ = std::fs::remove_dir(data.join(folder));
        }
    }
}

impl SqliteResults {
    /// What the bookkeeping tables say.
    fn bookkeeping(connection: &Connection) -> rusqlite::Result<Bookkeeping> {
        let names = |table: &str| -> rusqlite::Result<BTreeSet<String>> {
            if !Self::has_table(connection, table)? {
                return Ok(BTreeSet::new());
            }
            let mut statement = connection.prepare(&format!("SELECT name FROM {table}"))?;
            let names = statement.query_map([], |row| row.get(0))?;
            names.collect()
        };
        Ok(Bookkeeping {
            results: names(TABLES)?,
            metadata: names(METADATA_TABLES)?,
        })
    }

    /// Every table of the database: what it is to the graph `shown` (see
    /// [`database::classify`]), how many rows it has and what the files of its
    /// results take. Ordered by kind, then name.
    pub fn inventory(&self, shown: Option<&Shown>) -> Result<Vec<TableEntry>, String> {
        let sql = |e: rusqlite::Error| e.to_string();
        let known = Self::bookkeeping(&self.connection).map_err(sql)?;
        let names: Vec<String> = self
            .connection
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .map_err(sql)?
            .query_map([], |row| row.get(0))
            .map_err(sql)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql)?;
        let mut tables = Vec::new();
        for name in names {
            let mut entry = database::classify(&name, &known, shown);
            let count = format!("SELECT count(*) FROM {}", quote(&name));
            // A virtual table of a module this SQLite does not have cannot be
            // counted.
            entry.rows = self
                .connection
                .query_row(&count, [], |row| row.get::<_, i64>(0))
                .map_or(0, |n| u64::try_from(n).unwrap_or_default());
            if entry.kind == TableKind::Results
                && let (Some(data), Some(folder)) = (&self.data, database::folder_of(&name))
            {
                entry.bytes = folder_size(&data.join(folder));
            }
            tables.push(entry);
        }
        tables.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
        Ok(tables)
    }

    /// Deletes the rows of other versions of the code from the table `name`, if
    /// [`database::check`] allows that (see [`Self::drop_table`]), and then their
    /// files. Says what was done.
    pub fn prune_table(
        &mut self,
        name: &str,
        shown: &Shown,
        others: &[Shown],
    ) -> Result<String, String> {
        let sql = |e: rusqlite::Error| e.to_string();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        if !Self::has_table(&transaction, name).map_err(sql)? {
            return Err(format!("the database has no table `{name}`"));
        }
        let known = Self::bookkeeping(&transaction).map_err(sql)?;
        let entry = database::classify(name, &known, Some(shown));
        database::check(&entry, TableAction::Prune, others)?;
        let (column, version) = shown.prunable.get(name).ok_or("it has no versions")?;
        let outdated = format!("FROM {} WHERE {} != ?1", quote(name), quote(column));
        // Only tables of files and other objects say how a result is stored.
        let objects = transaction
            .prepare("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2")
            .and_then(|mut found| found.exists([name, FORMAT_COLUMN]))
            .map_err(sql)?;
        let mut files = Vec::new();
        if objects {
            let query = format!(
                "SELECT {} {outdated} AND {} = 'file'",
                quote(RESULT),
                quote(FORMAT_COLUMN)
            );
            let mut statement = transaction.prepare(&query).map_err(sql)?;
            let paths = statement
                .query_map([version], |row| row.get::<_, String>(0))
                .map_err(sql)?;
            for path in paths {
                files.push(Stored::File(path.map_err(sql)?));
            }
        }
        let rows = transaction
            .execute(&format!("DELETE {outdated}"), [version])
            .map_err(sql)?;
        transaction.commit().map_err(sql)?;
        if let Some(folder) = database::folder_of(name) {
            for old in &files {
                self.remove_in(&folder, old, &[]);
            }
        }
        Ok(format!("deleted {rows} outdated rows of `{name}`"))
    }

    /// Deletes the table `name` if [`database::check`] allows that, in one step: a
    /// table of results with its bookkeeping and then the files its rows name (only
    /// those [`database::parts_in`] allows for its folder), or an archived copy of
    /// records. `shown` is the graph shown, `others` the other files the session
    /// keeps. Says what was done.
    pub fn drop_table(
        &mut self,
        name: &str,
        shown: Option<&Shown>,
        others: &[Shown],
    ) -> Result<String, String> {
        let sql = |e: rusqlite::Error| e.to_string();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        if !Self::has_table(&transaction, name).map_err(sql)? {
            return Err(format!("the database has no table `{name}`"));
        }
        let known = Self::bookkeeping(&transaction).map_err(sql)?;
        let entry = database::classify(name, &known, shown);
        database::check(&entry, TableAction::Drop, others)?;
        let results = entry.kind == TableKind::Results;
        let (rows, old) = if results {
            named_results(&transaction, name).map_err(sql)?
        } else {
            (entry.rows, Vec::new())
        };
        transaction
            .execute(&format!("DROP TABLE {}", quote(name)), [])
            .map_err(sql)?;
        if results {
            let forget = format!("DELETE FROM {TABLES} WHERE name = ?1");
            transaction.execute(&forget, [name]).map_err(sql)?;
        }
        transaction.commit().map_err(sql)?;
        if let Some(folder) = database::folder_of(name).filter(|_| results) {
            for old in &old {
                self.remove_in(&folder, old, &[]);
            }
            self.remove_folder_in(&folder);
            return Ok(format!(
                "deleted `{name}`, with its {rows} rows and their files"
            ));
        }
        Ok(format!("deleted `{name}`"))
    }

    /// Puts the table of metadata `name` and its drafts aside, if
    /// [`database::check`] allows that (see [`Self::drop_table`]); says where they
    /// are. Those the graph shown uses are for the engine to put aside, which then
    /// makes them again.
    pub fn archive_unused(
        &mut self,
        name: &str,
        shown: Option<&Shown>,
        others: &[Shown],
    ) -> Result<String, String> {
        let known = Self::bookkeeping(&self.connection).map_err(|e| e.to_string())?;
        let entry = database::classify(name, &known, shown);
        database::check(&entry, TableAction::Archive, others)?;
        if entry.usage == database::Usage::Current {
            return Err("the file shown uses it: archive its model instead".into());
        }
        self.archive_named(name, &format!("{name}@draft"))
    }
}

/// What the files below `path` take; `None` if it is no directory.
fn folder_size(path: &Path) -> Option<u64> {
    if !std::fs::symlink_metadata(path).ok()?.is_dir() {
        return None;
    }
    let mut total = 0_u64;
    let mut todo = vec![path.to_owned()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        // Links are not followed.
        for meta in entries
            .flatten()
            .filter_map(|e| e.metadata().ok().map(|m| (e, m)))
        {
            match meta {
                (entry, meta) if meta.is_dir() => todo.push(entry.path()),
                (_, meta) => total = total.saturating_add(meta.len()),
            }
        }
    }
    Some(total)
}

/// What the database at `path` has, with the files of results in `data`, as
/// [`SqliteResults::inventory`] says; nothing is made if it is not there.
pub fn inventory(
    path: &Path,
    data: Option<&Path>,
    shown: Option<&Shown>,
) -> Result<Inventory, String> {
    let mut inventory = Inventory {
        path: path.display().to_string(),
        data: data.map(|d| d.display().to_string()),
        ..Inventory::default()
    };
    if !path.exists() {
        return Ok(inventory);
    }
    let results = SqliteResults::open(path)?.with_data(data.map(Path::to_owned));
    inventory.tables = results.inventory(shown)?;
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    inventory.bytes = [path.as_os_str(), &wal]
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    Ok(inventory)
}

/// How many rows the table `name` has (none if it is not there), and the results
/// of files they name: of a table of results as it may have been made by another
/// version of Plexure, so its columns are read first.
fn named_results(
    transaction: &rusqlite::Transaction<'_>,
    name: &str,
) -> rusqlite::Result<(u64, Vec<Stored>)> {
    let columns: Vec<String> = transaction
        .prepare("SELECT name FROM pragma_table_info(?1)")?
        .query_map([name], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut old = Vec::new();
    if columns.is_empty() {
        return Ok((0, old));
    }
    let name = quote(name);
    let count: i64 = transaction.query_row(&format!("SELECT count(*) FROM {name}"), [], |row| {
        row.get(0)
    })?;
    let has = |column: &str| columns.iter().any(|c| c == column);
    if has(RESULT) && has(FORMAT_COLUMN) {
        let query = format!(
            "SELECT {}, {} FROM {name}",
            quote(FORMAT_COLUMN),
            quote(RESULT)
        );
        let mut statement = transaction.prepare(&query)?;
        let found = statement.query_map([], |row| {
            let text = |i| -> rusqlite::Result<Option<String>> {
                Ok(match row.get_ref(i)? {
                    ValueRef::Text(text) => std::str::from_utf8(text).ok().map(str::to_owned),
                    _ => None,
                })
            };
            Ok(match (text(0)?.as_deref(), text(1)?) {
                (Some("file"), Some(path)) => Some(Stored::File(path)),
                (Some("json"), Some(json)) => Some(Stored::Json(json)),
                _ => None,
            })
        })?;
        for result in found {
            old.extend(result?);
        }
    }
    Ok((u64::try_from(count).unwrap_or_default(), old))
}

/// Nothing is read or written without tables.
#[derive(Debug)]
struct Unusable;

impl Results for Unusable {
    fn annotations(&mut self, _: &annotations::Table) -> Result<Vec<annotations::Row>, String> {
        Ok(Vec::new())
    }

    fn drafts(&mut self, _: &annotations::Table) -> Result<Vec<annotations::Draft>, String> {
        Ok(Vec::new())
    }

    fn put_draft(&mut self, _: &annotations::Table, _: &annotations::Draft) -> Result<i64, String> {
        Err("there is no database".into())
    }

    fn remove_draft(&mut self, _: &annotations::Table, _: i64) -> Result<(), String> {
        Err("there is no database".into())
    }

    fn save_drafts(&mut self, _: &annotations::Table) -> Result<Vec<annotations::Row>, String> {
        Err("there is no database".into())
    }

    fn revert_drafts(&mut self, _: &annotations::Table) -> Result<(), String> {
        Err("there is no database".into())
    }

    fn count(&mut self, _: &Table) -> Result<u64, String> {
        Ok(0)
    }

    fn read(
        &mut self,
        _: &Table,
        _: Option<(usize, bool)>,
        _: u64,
        _: Option<u64>,
    ) -> Result<Vec<Vec<Cell>>, String> {
        Ok(Vec::new())
    }

    fn read_keys(
        &mut self,
        _: &Table,
        _: Option<(usize, bool)>,
        _: u64,
        _: Option<u64>,
    ) -> Result<Vec<Vec<Cell>>, String> {
        Ok(Vec::new())
    }

    fn load(&mut self, _: &Table, _: &[Cell]) -> Result<Option<(Stored, Files)>, String> {
        Ok(None)
    }

    fn save(&mut self, _: &Table, _: &[Cell], _: &Stored, _: &Files) -> Result<(), String> {
        Ok(())
    }

    fn discard(&mut self, _: &Table, _: &Stored) {}

    fn clear(&mut self, _: &Table) -> Result<(), String> {
        Ok(())
    }
}

/// A database which was opened for a graph, and where it is.
#[derive(Debug)]
pub struct Opened {
    pub database: Database,
    /// Its file.
    pub path: Option<PathBuf>,
    /// The data storage, if results go into it.
    pub data: Option<PathBuf>,
}

/// The database of the graph from the script at `script`, which is `explicit` if
/// that is given, as is the data storage with `data`; `None` without `persist` nodes
/// and annotations, for which nothing is created.
pub fn open(
    graph: &Graph,
    script: &Path,
    explicit: Option<&Path>,
    data: Option<&Path>,
) -> Option<Opened> {
    let nodes: Vec<_> = graph.nodes().iter().filter(|n| n.storage.persist).collect();
    let layers: Vec<MetadataId> = graph.metadata().iter().map(|t| t.id).collect();
    if nodes.is_empty() && layers.is_empty() {
        return None;
    }
    let location = locate(script, explicit, data);
    let path = location.as_ref().ok().map(|l| l.path.clone());
    let data = location.as_ref().ok().map(|l| l.data.clone());
    let opened = location.and_then(|location| {
        let results = SqliteResults::open(&location.path)
            .map_err(|e| format!("cannot open the database {}: {e}", location.path.display()))?;
        let results = results.with_data(location.data.ok());
        Ok((results, location.script))
    });
    // Why nodes keep nothing is said of each: what is wrong with itself first.
    let name = match &opened {
        Ok((_, script)) => script.clone(),
        Err(_) => script.display().to_string(),
    };
    let mut results = opened.map(|(results, _)| results);
    let mut stores_files = false;
    let mut mismatched = BTreeMap::new();
    let tables = nodes
        .iter()
        .map(|node| {
            let table = database::table(graph, node.id, &name).and_then(|table| {
                let results = results.as_mut().map_err(|error| error.clone())?;
                let prepared = results.prepare(&table);
                if let Err(PrepareError::Other(why)) = prepared {
                    return Err(why);
                }
                // Also of a table which clearing makes again.
                if table.result == ResultType::Object {
                    if let Some(Err(error)) = &data {
                        return Err(prepared.err().map_or(error.clone(), |e| e.to_string()));
                    }
                    stores_files = true;
                }
                match prepared {
                    Ok(()) => Ok(table),
                    Err(PrepareError::Other(why)) => Err(why),
                    // Counted now, so that the user is told how many rows clearing
                    // removes without asking the database.
                    Err(PrepareError::Mismatch(why)) => {
                        let rows = results.count(&table).unwrap_or_default();
                        mismatched.insert(node.id, Mismatched { table, rows });
                        Err(why)
                    }
                }
            });
            (node.id, table)
        })
        .collect();
    let mut annotations = BTreeMap::new();
    let mut disabled = BTreeMap::new();
    for id in layers {
        let table = annotations::table(graph, id, &name);
        let usable = table.clone().and_then(|table| {
            match &mut results {
                Ok(results) => results.prepare_annotations(&table)?,
                Err(error) => return Err(error.clone()),
            }
            Ok(table)
        });
        // What cannot be used is kept to say what it is, for the commands which
        // migrate or put aside what is in the database.
        if let (Err(_), Ok(table)) = (&usable, table) {
            disabled.insert(id, table);
        }
        annotations.insert(id, usable);
    }
    let results: Box<dyn Results> = match results {
        Ok(results) => Box::new(results),
        Err(_) => Box::new(Unusable),
    };
    let data = data.and_then(Result::ok).filter(|_| stores_files);
    Some(Opened {
        database: Database {
            results,
            tables,
            mismatched,
            annotations,
            disabled,
            data: data.clone(),
        },
        path,
        data,
    })
}

// The table of the values used for parameters with `keep_recent` (`RECENT`) is
// made when first written to, and no other table is touched, so it needs no other
// [`FORMAT`].

/// The recent values of a script, in its database of results. The database is
/// only opened once something is asked of it, and only made once something is
/// to be written, as most parameters keep nothing.
#[derive(Debug)]
pub struct SqliteRecent {
    location: Location,
    connection: Option<Connection>,
}

impl SqliteRecent {
    fn new(location: Location) -> Self {
        Self {
            location,
            connection: None,
        }
    }

    fn connection(&mut self) -> Result<&mut Connection, String> {
        let connection = match self.connection.take() {
            Some(connection) => connection,
            None => {
                let sql = |e: rusqlite::Error| e.to_string();
                let results = SqliteResults::open(&self.location.path)?;
                results
                    .connection
                    .execute_batch(&format!(
                        "CREATE TABLE IF NOT EXISTS {RECENT} (script TEXT NOT NULL, \
                         parameter TEXT NOT NULL, type TEXT NOT NULL, value TEXT NOT NULL, \
                         used INTEGER NOT NULL, PRIMARY KEY (script, parameter, type, value))"
                    ))
                    .map_err(sql)?;
                results.connection
            }
        };
        Ok(self.connection.insert(connection))
    }
}

impl RecentValues for SqliteRecent {
    fn values(&mut self, label: &str, ty: &str) -> Result<Vec<String>, String> {
        if self.connection.is_none() && !self.location.path.exists() {
            return Ok(Vec::new());
        }
        let script = self.location.script.clone();
        let sql = |e: rusqlite::Error| e.to_string();
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT value FROM {RECENT} \
                 WHERE script = ?1 AND parameter = ?2 AND type = ?3 ORDER BY used DESC"
            ))
            .map_err(sql)?;
        let rows = statement
            .query_map([script.as_str(), label, ty], |row| row.get(0))
            .map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }

    fn used(&mut self, label: &str, ty: &str, value: &str, keep: u32) -> Result<(), String> {
        let script = self.location.script.clone();
        let sql = |e: rusqlite::Error| e.to_string();
        let transaction = self
            .connection()?
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let key = [script.as_str(), label, ty];
        // Counted rather than timed, so that the order is that of use.
        transaction
            .execute(
                &format!(
                    "INSERT OR REPLACE INTO {RECENT} (script, parameter, type, value, used) \
                     VALUES (?1, ?2, ?3, ?4, (SELECT coalesce(max(used), 0) + 1 FROM {RECENT}))"
                ),
                [key[0], key[1], key[2], value],
            )
            .map_err(sql)?;
        transaction
            .execute(
                &format!(
                    "DELETE FROM {RECENT} WHERE script = ?1 AND parameter = ?2 AND type = ?3 \
                     AND value NOT IN (SELECT value FROM {RECENT} \
                     WHERE script = ?1 AND parameter = ?2 AND type = ?3 \
                     ORDER BY used DESC LIMIT {keep})"
                ),
                key,
            )
            .map_err(sql)?;
        transaction.commit().map_err(sql)
    }

    fn forget(&mut self, label: &str, ty: &str, value: &str) -> Result<(), String> {
        let script = self.location.script.clone();
        self.connection()?
            .execute(
                &format!(
                    "DELETE FROM {RECENT} \
                     WHERE script = ?1 AND parameter = ?2 AND type = ?3 AND value = ?4"
                ),
                [script.as_str(), label, ty, value],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Where the recent values of the script at `script` are kept, in the database
/// [`open`] would use; `None` if there is nowhere.
pub fn recent(script: &Path, explicit: Option<&Path>) -> Option<SqliteRecent> {
    locate(script, explicit, None).ok().map(SqliteRecent::new)
}

// The jobs of a script (`JOBS`) are kept in the same database, as JSON by id. The
// table is made when the first one is saved, so a script without `persist`
// nodes gets a database for them too; like `RECENT` it needs no format.

fn jobs_connection(location: &Location, create: bool) -> Result<Option<Connection>, String> {
    if !create && !location.path.exists() {
        return Ok(None);
    }
    let sql = |e: rusqlite::Error| e.to_string();
    let results = SqliteResults::open(&location.path)?;
    results
        .connection
        .execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {JOBS} (script TEXT NOT NULL, id INTEGER NOT NULL, \
             job TEXT NOT NULL, PRIMARY KEY (script, id))"
        ))
        .map_err(sql)?;
    Ok(Some(results.connection))
}

/// The jobs saved for the script of `location`, by id. Those which do not read
/// (another version wrote them) are left out, with a message on stderr.
pub fn load_jobs(location: &Location) -> Result<Vec<Job>, String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let Some(connection) = jobs_connection(location, false)? else {
        return Ok(Vec::new());
    };
    let mut statement = connection
        .prepare(&format!("SELECT job FROM {JOBS} WHERE script = ?1 ORDER BY id"))
        .map_err(sql)?;
    let rows = statement
        .query_map([location.script.as_str()], |row| row.get::<_, String>(0))
        .map_err(sql)?;
    let mut jobs = Vec::new();
    for text in rows {
        match serde_json::from_str::<Job>(&text.map_err(sql)?) {
            Ok(job) => jobs.push(job),
            Err(e) => eprintln!("warning: a saved job cannot be read: {e}"),
        }
    }
    Ok(jobs)
}

/// Saves `job` for the script of `location`, replacing the one of its id.
pub fn save_job(location: &Location, job: &Job) -> Result<(), String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let text = serde_json::to_string(job).map_err(|e| e.to_string())?;
    let connection = jobs_connection(location, true)?.ok_or("no database")?;
    connection
        .execute(
            &format!("INSERT OR REPLACE INTO {JOBS} (script, id, job) VALUES (?1, ?2, ?3)"),
            rusqlite::params![location.script, job.id as i64, text],
        )
        .map(|_| ())
        .map_err(sql)
}

/// Forgets the saved job `id` of the script of `location`.
pub fn delete_job(location: &Location, id: u64) -> Result<(), String> {
    let Some(connection) = jobs_connection(location, false)? else {
        return Ok(());
    };
    connection
        .execute(
            &format!("DELETE FROM {JOBS} WHERE script = ?1 AND id = ?2"),
            rusqlite::params![location.script, id as i64],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// The scopes of a script (`SCOPES`) are kept in the same database, as one JSON
// document by script. The table is made when the first tree which is not
// the one a session makes itself is saved; like `JOBS` it needs no format.

/// The scopes saved for the script of `location`; `None` if there are none.
/// Nothing is made by looking. A document which does not read (another
/// version wrote it) is left out, with a message on stderr.
pub fn load_scopes(location: &Location) -> Result<Option<SavedScopes>, String> {
    if !location.path.exists() {
        return Ok(None);
    }
    let sql = |e: rusqlite::Error| e.to_string();
    let results = SqliteResults::open(&location.path)?;
    let connection = results.connection;
    let exists: Option<String> = connection
        .query_row(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name = ?1",
            [SCOPES],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql)?;
    if exists.is_none() {
        return Ok(None);
    }
    let text: Option<String> = connection
        .query_row(
            &format!("SELECT scopes FROM {SCOPES} WHERE script = ?1"),
            [location.script.as_str()],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql)?;
    Ok(text.and_then(|text| match serde_json::from_str(&text) {
        Ok(scopes) => Some(scopes),
        Err(e) => {
            eprintln!("warning: the saved scopes cannot be read: {e}");
            None
        }
    }))
}

/// Saves the scopes of the script of `location`, replacing those there were.
pub fn save_scopes(location: &Location, scopes: &SavedScopes) -> Result<(), String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let text = serde_json::to_string(scopes).map_err(|e| e.to_string())?;
    let results = SqliteResults::open(&location.path)?;
    results
        .connection
        .execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {SCOPES} (script TEXT NOT NULL PRIMARY KEY, \
             scopes TEXT NOT NULL)"
        ))
        .map_err(sql)?;
    results
        .connection
        .execute(
            &format!("INSERT OR REPLACE INTO {SCOPES} (script, scopes) VALUES (?1, ?2)"),
            rusqlite::params![location.script, text],
        )
        .map(|_| ())
        .map_err(sql)
}

// The notes written on the results of a script (`NOTES`) are kept in the same
// database, as JSON by id. The table is made when the first one is written;
// like `JOBS` it needs no format.

fn notes_connection(location: &Location, create: bool) -> Result<Option<Connection>, String> {
    if !create && !location.path.exists() {
        return Ok(None);
    }
    let sql = |e: rusqlite::Error| e.to_string();
    let results = SqliteResults::open(&location.path)?;
    if create {
        results
            .connection
            .execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS {NOTES} (id INTEGER PRIMARY KEY AUTOINCREMENT, \
                 script TEXT NOT NULL, note TEXT NOT NULL)"
            ))
            .map_err(sql)?;
    } else {
        let exists: Option<String> = results
            .connection
            .query_row(
                "SELECT name FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                [NOTES],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?;
        if exists.is_none() {
            return Ok(None);
        }
    }
    Ok(Some(results.connection))
}

/// The notes of the script of `location`, the newest first. Those which do not
/// read are left out, with a message on stderr. Nothing is made by looking.
pub fn load_notes(location: &Location) -> Result<Vec<Note>, String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let Some(connection) = notes_connection(location, false)? else {
        return Ok(Vec::new());
    };
    let mut statement = connection
        .prepare(&format!("SELECT id, note FROM {NOTES} WHERE script = ?1"))
        .map_err(sql)?;
    let rows = statement
        .query_map([location.script.as_str()], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sql)?;
    let mut notes = Vec::new();
    for row in rows {
        let (id, text) = row.map_err(sql)?;
        match serde_json::from_str::<Note>(&text) {
            Ok(note) => notes.push(Note {
                id: id as u64,
                ..note
            }),
            Err(e) => eprintln!("warning: a note cannot be read: {e}"),
        }
    }
    notes.sort_by_key(|n| std::cmp::Reverse((n.created_ms, n.id)));
    Ok(notes)
}

/// Does `change` to the notes of the script of `location`. A new note is made
/// at `now_ms`.
pub fn change_notes(location: &Location, change: JournalChange, now_ms: i64) -> Result<(), String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let json = |note: &Note| serde_json::to_string(note).map_err(|e| e.to_string());
    let create = matches!(change, JournalChange::Add(_));
    let gone = || "the note is not there any more".to_owned();
    let Some(mut connection) = notes_connection(location, create)? else {
        return Err(gone());
    };
    let script = location.script.as_str();
    match change {
        JournalChange::Add(note) => {
            let note = Note {
                id: 0,
                created_ms: now_ms,
                ..note
            };
            connection
                .execute(
                    &format!("INSERT INTO {NOTES} (script, note) VALUES (?1, ?2)"),
                    rusqlite::params![script, json(&note)?],
                )
                .map_err(sql)?;
        }
        JournalChange::Edit { id, text } => {
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql)?;
            let old: Option<String> = transaction
                .query_row(
                    &format!("SELECT note FROM {NOTES} WHERE script = ?1 AND id = ?2"),
                    rusqlite::params![script, id as i64],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sql)?;
            let mut note: Note =
                serde_json::from_str(&old.ok_or_else(gone)?).map_err(|e| e.to_string())?;
            note.text = text;
            transaction
                .execute(
                    &format!("UPDATE {NOTES} SET note = ?3 WHERE script = ?1 AND id = ?2"),
                    rusqlite::params![script, id as i64, json(&note)?],
                )
                .map_err(sql)?;
            transaction.commit().map_err(sql)?;
        }
        JournalChange::Delete { id } => {
            connection
                .execute(
                    &format!("DELETE FROM {NOTES} WHERE script = ?1 AND id = ?2"),
                    rusqlite::params![script, id as i64],
                )
                .map_err(sql)?;
        }
    }
    Ok(())
}

/// The names of the nodes switched off of the script of `location`, one row
/// each. Nothing is made by looking.
pub fn load_disabled(location: &Location) -> Result<BTreeSet<String>, String> {
    if !location.path.exists() {
        return Ok(BTreeSet::new());
    }
    let sql = |e: rusqlite::Error| e.to_string();
    let results = SqliteResults::open(&location.path)?;
    let connection = results.connection;
    let exists: Option<String> = connection
        .query_row(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name = ?1",
            [DISABLED],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql)?;
    if exists.is_none() {
        return Ok(BTreeSet::new());
    }
    let mut query = connection
        .prepare(&format!("SELECT node FROM {DISABLED} WHERE script = ?1"))
        .map_err(sql)?;
    let names = query
        .query_map([location.script.as_str()], |row| row.get(0))
        .map_err(sql)?;
    names.collect::<Result<_, _>>().map_err(sql)
}

/// Saves which nodes of the script of `location` are switched off.
pub fn save_disabled(location: &Location, names: &BTreeSet<String>) -> Result<(), String> {
    let sql = |e: rusqlite::Error| e.to_string();
    let mut results = SqliteResults::open(&location.path)?;
    let transaction = results.connection.transaction().map_err(sql)?;
    transaction
        .execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {DISABLED} (script TEXT NOT NULL, \
             node TEXT NOT NULL, PRIMARY KEY (script, node))"
        ))
        .map_err(sql)?;
    transaction
        .execute(
            &format!("DELETE FROM {DISABLED} WHERE script = ?1"),
            [location.script.as_str()],
        )
        .map_err(sql)?;
    for name in names {
        transaction
            .execute(
                &format!("INSERT INTO {DISABLED} (script, node) VALUES (?1, ?2)"),
                rusqlite::params![location.script, name],
            )
            .map_err(sql)?;
    }
    transaction.commit().map_err(sql)
}

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::GraphBuilder;
    use plexure_core::cache::Key;
    use plexure_core::graph::{LayerField, ParamKey, ShapeKind};
    use plexure_core::{Binding, Input, NodeId, ResultKind, Shape, Storage};

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("plexure-results-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn recent_values_are_kept_by_script_and_parameter() {
        let dir = scratch("recent");
        let path = dir.join("db.sqlite3");
        let of = |script: &str| {
            SqliteRecent::new(Location {
                path: path.clone(),
                script: script.into(),
                data: Err("none".into()),
            })
        };
        let mut recent = of("a.py");
        // Reading makes nothing.
        assert!(recent.values("p", "str").unwrap().is_empty());
        assert!(!path.exists());
        for value in ["1", "2", "3", "1"] {
            recent.used("p", "str", value, 2).unwrap();
        }
        assert_eq!(recent.values("p", "str").unwrap(), ["1", "3"]);
        assert!(recent.values("q", "str").unwrap().is_empty());
        assert!(recent.values("p", "pathlib.Path").unwrap().is_empty());
        assert!(of("b.py").values("p", "str").unwrap().is_empty());
        recent.forget("p", "str", "1").unwrap();
        assert_eq!(of("a.py").values("p", "str").unwrap(), ["3"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn jobs_are_kept_by_script_in_a_table_made_when_one_is_saved() {
        let dir = scratch("jobs");
        let path = dir.join("db.sqlite3");
        let at = |script: &str| Location {
            path: path.clone(),
            script: script.into(),
            data: Err("none".into()),
        };
        let job = |id: u64, name: &str| Job {
            id,
            name: name.into(),
            targets: vec!["f".into()],
            automatic: true,
            ..Job::default()
        };
        assert!(load_jobs(&at("a.py")).unwrap().is_empty());
        assert!(!path.exists(), "reading makes nothing");
        save_job(&at("a.py"), &job(1, "one")).unwrap();
        save_job(&at("a.py"), &job(2, "two")).unwrap();
        save_job(&at("b.py"), &job(1, "other")).unwrap();
        save_job(&at("a.py"), &job(1, "renamed")).unwrap();
        let names = |script: &str| -> Vec<String> {
            load_jobs(&at(script)).unwrap().into_iter().map(|j| j.name).collect()
        };
        assert_eq!(names("a.py"), ["renamed", "two"]);
        assert_eq!(names("b.py"), ["other"]);
        delete_job(&at("a.py"), 1).unwrap();
        assert_eq!(names("a.py"), ["two"]);
        // The table is bookkeeping of the database.
        let listed = inventory(&path, None, None).unwrap();
        let entry = listed.tables.iter().find(|t| t.name == JOBS).unwrap();
        assert_eq!(entry.kind, TableKind::Internal);
        assert!(entry.actions().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn scopes_are_kept_by_script_in_a_table_made_when_they_are_saved() {
        use plexure_core::ScopeTree;
        let dir = scratch("scopes");
        let path = dir.join("db.sqlite3");
        let at = |script: &str| Location {
            path: path.clone(),
            script: script.into(),
            data: Err("none".into()),
        };
        assert_eq!(load_scopes(&at("a.py")).unwrap(), None);
        assert!(!path.exists(), "reading makes nothing");
        let mut tree = ScopeTree::default();
        let default = tree.ensure_default();
        tree.create(Some(default), "tuning").unwrap();
        let deleted = tree.create(None, "gone").unwrap();
        tree.delete(deleted, &[]).unwrap();
        tree.set_value(default, ("method".into(), "str".into()), "fft".into())
            .unwrap();
        save_scopes(&at("a.py"), &tree.saved()).unwrap();
        assert_eq!(load_scopes(&at("b.py")).unwrap(), None);
        let mut other = ScopeTree::default();
        other.create(None, "Other").unwrap();
        save_scopes(&at("b.py"), &other.saved()).unwrap();
        let saved = load_scopes(&at("a.py")).unwrap().unwrap();
        assert_eq!(saved, tree.saved());
        // The id of what was deleted is not given again.
        let mut back = ScopeTree::from_saved(saved);
        assert!(back.create(None, "new").unwrap() > deleted);
        // The table is bookkeeping of the database.
        let listed = inventory(&path, None, None).unwrap();
        let entry = listed.tables.iter().find(|t| t.name == SCOPES).unwrap();
        assert_eq!(entry.kind, TableKind::Internal);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn int(n: i64) -> Stored {
        Stored::Value(Cell::Int(n))
    }

    fn text(text: &str) -> Stored {
        Stored::Value(Cell::Text(text.into()))
    }

    /// A node `f(x: float) -> returns`.
    fn graph(returns: &str, input: &str) -> Graph {
        let mut g = GraphBuilder::new();
        let x = Input {
            name: input.into(),
            ty: "float".into(),
            binding: Binding::Implicit,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        };
        let f = g.add_node("F", None, vec![x], returns).unwrap();
        g.nodes[f.0].storage = Storage {
            persist: true,
            version: Some("1".into()),
            ..Storage::default()
        };
        g.build().unwrap()
    }

    fn row(table: &Table, graph: &Graph, text: &str) -> Vec<Cell> {
        let key = Key::of(graph, NodeId(0), |_| Some(text.to_owned())).unwrap();
        table.row(&key).unwrap()
    }

    #[test]
    fn keeps_results_and_replaces_and_clears_them() {
        let dir = scratch("keeps");
        let path = dir.join("nested/results.sqlite3");
        let graph = graph("int", "x");
        let table = database::table(&graph, NodeId(0), "s\"cript.py").unwrap();
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare(&table).unwrap();
        let one = row(&table, &graph, "1");
        assert_eq!(
            results
                .load(&table, &one)
                .map(|found| found.map(|(result, _)| result)),
            Ok(None)
        );
        results.save(&table, &one, &int(10), &Files::new()).unwrap();
        results
            .save(&table, &row(&table, &graph, "2"), &int(20), &Files::new())
            .unwrap();
        results.save(&table, &one, &int(11), &Files::new()).unwrap();
        drop(results);

        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare(&table).unwrap();
        assert_eq!(
            results
                .load(&table, &one)
                .map(|found| found.map(|(result, _)| result)),
            Ok(Some(int(11)))
        );
        results.clear(&table).unwrap();
        assert_eq!(
            results
                .load(&table, &row(&table, &graph, "2"))
                .map(|found| found.map(|(result, _)| result)),
            Ok(None)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `total(v)`, stored, with `v` from `quick(q)` or `exact(e)` by `method`.
    fn either() -> Graph {
        use plexure_core::graph::{Branch, BranchSource, Conditional};
        let mut g = GraphBuilder::new();
        let method = g.add_parameter("str", Some("method".into()));
        let q = g.add_parameter("int", Some("q".into()));
        let e = g.add_parameter("int", Some("e".into()));
        let input = |name: &str, binding| Input {
            name: name.into(),
            ty: "int".into(),
            binding,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        };
        let one = |p| vec![input("n", Binding::Parameter { parameter: p })];
        let quick = g.add_node("quick", None, one(q), "int").unwrap();
        let exact = g.add_node("exact", None, one(e), "int").unwrap();
        let branch = |label: &str, node| Branch {
            label: label.into(),
            source: BranchSource::Node { node },
        };
        let by = Binding::Conditional(Conditional {
            condition: Some(method),
            by_node: None,
            branches: vec![branch("quick", quick), branch("exact", exact)],
            optional: false,
            chosen: None,
        });
        let total = g
            .add_node("total", None, vec![input("v", by)], "int")
            .unwrap();
        g.nodes[total.0].storage = Storage {
            persist: true,
            version: Some("1".into()),
            ..Storage::default()
        };
        g.build().unwrap()
    }

    #[test]
    fn results_of_other_branches_are_kept_apart_with_empty_cells() {
        let dir = scratch("branches");
        let path = dir.join("r.sqlite3");
        let graph = either();
        let total = NodeId(2);
        let table = database::table(&graph, total, "a.py").unwrap();
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare(&table).unwrap();
        let row = |branch: usize, method: &str, n: &str| {
            let graph = graph.choose(&[(total, 0, Some(branch))]);
            let text = |p: ParamKey| match p {
                ParamKey::Explicit { parameter } if parameter.0 == 0 => Some(method.to_owned()),
                _ => Some(n.to_owned()),
            };
            table.row(&Key::of(&graph, total, text).unwrap()).unwrap()
        };
        let (quick, exact) = (row(0, "quick", "7"), row(1, "exact", "7"));
        assert!(quick.contains(&Cell::Null) && exact.contains(&Cell::Null));
        assert_ne!(quick, exact);
        results
            .save(&table, &quick, &int(1), &Files::new())
            .unwrap();
        results
            .save(&table, &exact, &int(2), &Files::new())
            .unwrap();
        // Empty cells are found as well, and replaced, not added.
        results
            .save(&table, &quick, &int(3), &Files::new())
            .unwrap();
        assert_eq!(results.count(&table), Ok(2));
        assert_eq!(
            results
                .load(&table, &quick)
                .map(|found| found.map(|(result, _)| result)),
            Ok(Some(int(3)))
        );
        assert_eq!(
            results
                .load(&table, &exact)
                .map(|found| found.map(|(result, _)| result)),
            Ok(Some(int(2)))
        );
        assert_eq!(
            results
                .load(&table, &row(0, "quick", "8"))
                .map(|found| found.map(|(result, _)| result)),
            Ok(None)
        );
        // Another choice of the same values is another result.
        assert_eq!(
            results
                .load(&table, &row(1, "quick", "7"))
                .map(|found| found.map(|(result, _)| result)),
            Ok(None)
        );
        // Read back with the empty cells, in the order of the columns.
        let keys = results.read_keys(&table, None, 0, None).unwrap();
        assert_eq!(keys.len(), 2);
        assert!(keys.contains(&quick) && keys.contains(&exact));
        let rows = results.read(&table, None, 0, None).unwrap();
        assert!(rows.iter().any(|r| r[..3] == quick[..]));
        drop(results);
        // The table is found again as it was made, and the columns which a
        // choice leaves out may be empty.
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare(&table).unwrap();
        assert_eq!(
            results
                .load(&table, &exact)
                .map(|found| found.map(|(result, _)| result)),
            Ok(Some(int(2)))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn another_conditional_binding_is_another_fingerprint() {
        let dir = scratch("branch_fingerprint");
        let graph = either();
        let total = NodeId(2);
        let table = database::table(&graph, total, "a.py").unwrap();
        let mut results = SqliteResults::open(&dir.join("r.sqlite3")).unwrap();
        results.prepare(&table).unwrap();
        let mut other = graph.to_builder();
        let Binding::Conditional(c) = &mut other.nodes[total.0].inputs[0].binding else {
            panic!()
        };
        c.branches[0].label = "fast".into();
        let other = other.build().unwrap();
        let again = database::table(&other, total, "a.py").unwrap();
        let error = results.prepare(&again).unwrap_err();
        assert!(
            matches!(&error, PrepareError::Mismatch(why) if why.contains("fingerprint")),
            "{error}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rows_are_counted_and_read_in_order() {
        let dir = scratch("read");
        let graph = graph("int", "x");
        let table = database::table(&graph, NodeId(0), "a.py").unwrap();
        let mut results = SqliteResults::open(&dir.join("r.sqlite3")).unwrap();
        results.prepare(&table).unwrap();
        assert_eq!(results.count(&table), Ok(0));
        assert_eq!(results.read(&table, None, 0, None), Ok(vec![]));
        for (x, result) in [("3", 1), ("1", 3), ("2", 2)] {
            results
                .save(&table, &row(&table, &graph, x), &int(result), &Files::new())
                .unwrap();
        }
        assert_eq!(results.count(&table), Ok(3));
        let line = |x: f64, result| vec![Cell::Real(x), Cell::Int(result)];
        assert_eq!(
            results.read(&table, None, 0, None),
            Ok(vec![line(1.0, 3), line(2.0, 2), line(3.0, 1)])
        );
        // By the result, one row of the middle.
        assert_eq!(
            results.read(&table, Some((1, false)), 1, Some(1)),
            Ok(vec![line(2.0, 2)])
        );
        assert_eq!(
            results.read(&table, Some((1, true)), 0, Some(1)),
            Ok(vec![line(1.0, 3)])
        );
        // What the same rows are found by.
        assert_eq!(
            results.read_keys(&table, Some((1, true)), 0, Some(2)),
            Ok(vec![vec![Cell::Real(1.0)], vec![Cell::Real(2.0)]])
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn files_are_removed_with_their_rows() {
        let dir = scratch("files");
        let data = dir.join("data");
        let mut graph = graph("numpy.ndarray", "x").to_builder();
        graph.nodes[0].stored_as = Some(ResultKind::Array);
        let graph = graph.build().unwrap();
        let table = database::table(&graph, NodeId(0), "a.py").unwrap();
        let mut results = SqliteResults::open(&dir.join("r.sqlite3"))
            .unwrap()
            .with_data(Some(data.clone()));
        results.prepare(&table).unwrap();
        results.prepare(&table).unwrap();
        std::fs::create_dir_all(data.join(&table.folder)).unwrap();
        // A file, or a directory with two.
        let write = |n: u8, directory: bool| {
            let id = format!("{n:032x}");
            let path = if directory {
                let own = data.join(&table.folder).join(&id);
                std::fs::create_dir_all(&own).unwrap();
                std::fs::write(own.join("0.npy"), "").unwrap();
                format!("{}/{id}/value.json", table.folder)
            } else {
                format!("{}/{id}.npy", table.folder)
            };
            std::fs::write(data.join(&path), "").unwrap();
            path
        };
        let exists = |path: &str| data.join(path).exists();
        let one = row(&table, &graph, "1");
        let two = row(&table, &graph, "2");

        let first = write(1, false);
        results
            .save(&table, &one, &Stored::File(first.clone()), &Files::new())
            .unwrap();
        let loaded = results
            .load(&table, &one)
            .map(|found| found.map(|(result, _)| result));
        assert_eq!(loaded, Ok(Some(Stored::File(first.clone()))));
        // Replaced by a directory, which is replaced by what is in the row.
        let second = write(2, true);
        results
            .save(&table, &one, &Stored::File(second.clone()), &Files::new())
            .unwrap();
        assert!(!exists(&first) && exists(&second));
        let npy = Stored::Npy("AAEC/w==".into());
        results.save(&table, &one, &npy, &Files::new()).unwrap();
        assert!(!exists(&second));
        assert_eq!(
            results
                .load(&table, &one)
                .map(|found| found.map(|(result, _)| result)),
            Ok(Some(npy))
        );
        // JSON in the row with files of its own.
        let third = write(3, true);
        let embedded = third.replace("value.json", "0.npy");
        let json = Stored::Json(format!(
            r#"[{{"$plexure": "array", "file": "{embedded}"}}]"#
        ));
        results.save(&table, &one, &json, &Files::new()).unwrap();
        assert_eq!(
            results
                .load(&table, &one)
                .map(|found| found.map(|(result, _)| result)),
            Ok(Some(json))
        );
        let fourth = write(4, false);
        results
            .save(&table, &two, &Stored::File(fourth.clone()), &Files::new())
            .unwrap();
        let dropped = write(5, false);
        results.discard(&table, &Stored::File(dropped.clone()));
        assert!(!exists(&dropped) && exists(&embedded) && exists(&fourth));
        results.clear(&table).unwrap();
        assert!(!exists(&embedded) && !exists(&fourth));
        assert!(!data.join(&table.folder).exists());

        // What is not of a result is neither read nor removed.
        std::fs::write(dir.join("mine"), "").unwrap();
        let outside = Stored::File("../mine".into());
        results.save(&table, &one, &outside, &Files::new()).unwrap();
        assert!(
            results
                .load(&table, &one)
                .map(|found| found.map(|(result, _)| result))
                .unwrap_err()
                .contains("not its own")
        );
        results.clear(&table).unwrap();
        results.discard(&table, &outside);
        assert!(dir.join("mine").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_node_without_parameters_has_one_result() {
        let dir = scratch("single");
        let mut graph = graph("str", "x").to_builder();
        graph.nodes[0].inputs.clear();
        let graph = graph.build().unwrap();
        let table = database::table(&graph, NodeId(0), "a.py").unwrap();
        let mut results = SqliteResults::open(&dir.join("r.sqlite3")).unwrap();
        results.prepare(&table).unwrap();
        for text in ["a", "b"] {
            results
                .save(&table, &[], &self::text(text), &Files::new())
                .unwrap();
        }
        assert_eq!(
            results
                .load(&table, &[])
                .map(|found| found.map(|(result, _)| result)),
            Ok(Some(text("b")))
        );
        let count: i64 = results
            .connection
            .query_row(
                &format!("SELECT count(*) FROM {}", quote(&table.name)),
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_table_of_something_else_is_not_used() {
        let dir = scratch("mismatch");
        let path = dir.join("r.sqlite3");
        let mut results = SqliteResults::open(&path).unwrap();
        let prepare = |results: &mut SqliteResults, graph: &Graph| {
            results.prepare(&database::table(graph, NodeId(0), "a.py").unwrap())
        };
        prepare(&mut results, &graph("int", "x")).unwrap();
        prepare(&mut results, &graph("int", "x")).unwrap();
        let columns = prepare(&mut results, &graph("float", "x")).unwrap_err();
        assert!(
            matches!(&columns, PrepareError::Mismatch(why) if why.contains("other columns")),
            "{columns}"
        );
        assert!(columns.to_string().contains("or clear its stored results"));
        // The same columns, but made of something else.
        let mut other = graph("int", "x").to_builder();
        let unfillable = Input {
            name: "y".into(),
            ty: "list".into(),
            binding: Binding::Implicit,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        };
        other.nodes[0].inputs.push(unfillable);
        let fingerprint = prepare(&mut results, &other.clone().build().unwrap()).unwrap_err();
        assert!(
            matches!(&fingerprint, PrepareError::Mismatch(why) if why.contains("fingerprint")),
            "{fingerprint}"
        );
        // Another version has a table of its own.
        other.nodes[0].storage.version = Some("2".into());
        prepare(&mut results, &other.build().unwrap()).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `F(x, ...) -> numpy.ndarray`, stored, with the inputs `more` too.
    fn arrays(more: &[&str]) -> Graph {
        let mut g = graph("numpy.ndarray", "x").to_builder();
        g.nodes[0].stored_as = Some(ResultKind::Array);
        for name in more {
            g.nodes[0].inputs.push(Input {
                name: (*name).into(),
                ty: "float".into(),
                binding: Binding::Implicit,
                default: None,
                choices: None,
                transform: None,
                overrides: Vec::new(),
            });
        }
        g.build().unwrap()
    }

    #[test]
    fn clearing_a_table_with_other_columns_makes_it_again_without_its_files() {
        let dir = scratch("replace");
        let script = dir.join("s.py");
        std::fs::write(&script, "").unwrap();
        let (path, data) = (dir.join("r.sqlite3"), dir.join("data"));
        let opened = |graph: &Graph| {
            open(graph, &script, Some(&path), Some(&data))
                .unwrap()
                .database
        };
        let before = arrays(&[]);
        let mut database = opened(&before);
        let table = database.tables[&NodeId(0)].clone().unwrap();
        let folder = data.join(&table.folder);
        std::fs::create_dir_all(&folder).unwrap();
        let id = |n: u8| format!("{n:032x}");
        // A file, a directory, and what is no result of this table.
        let file = format!("{}/{}.npy", table.folder, id(1));
        std::fs::write(data.join(&file), "").unwrap();
        let own = format!("{}/{}", table.folder, id(2));
        std::fs::create_dir_all(data.join(&own)).unwrap();
        std::fs::write(data.join(&own).join("0.npy"), "").unwrap();
        let other = format!("other@1-0123456789abcdef/{}.npy", id(3));
        std::fs::create_dir_all(data.join(&other).parent().unwrap()).unwrap();
        std::fs::write(data.join(&other), "").unwrap();
        std::fs::write(dir.join("mine"), "").unwrap();
        let unnamed = folder.join("notes.txt");
        std::fs::write(&unnamed, "").unwrap();
        let json = format!(r#"[{{"$plexure": "array", "file": "{own}/0.npy"}}]"#);
        let rows = [
            Stored::File(file.clone()),
            Stored::Json(json),
            Stored::File(other.clone()),
            Stored::File("../mine".into()),
            Stored::Npy("AA==".into()),
        ];
        for (x, result) in rows.iter().enumerate() {
            let row = row(&table, &before, &x.to_string());
            database
                .results
                .save(&table, &row, result, &Files::new())
                .unwrap();
        }
        drop(database);

        let after = arrays(&["y"]);
        let mut database = opened(&after);
        let why = database.tables[&NodeId(0)].clone().unwrap_err();
        assert!(why.contains("other columns"), "{why}");
        let mismatched = database.mismatched.remove(&NodeId(0)).unwrap();
        assert_eq!(mismatched.rows, 5);
        // Where the files of the new table are to go.
        assert_eq!(database.data.as_deref(), Some(data.as_path()));
        assert_eq!(database.results.replace(&mismatched.table), Ok(5));
        assert!(!data.join(&file).exists() && !data.join(&own).exists());
        // Only what is of a result of this table is removed.
        assert!(data.join(&other).exists() && dir.join("mine").exists());
        assert!(unnamed.exists());
        assert_eq!(database.results.count(&mismatched.table), Ok(0));
        let new = row(&mismatched.table, &after, "1");
        assert_eq!(new.len(), 2);
        let npy = Stored::Npy("AQ==".into());
        database
            .results
            .save(&mismatched.table, &new, &npy, &Files::new())
            .unwrap();
        drop(database);
        // It is the table of the node now.
        let database = opened(&after);
        assert!(database.mismatched.is_empty());
        let mut table = database.tables[&NodeId(0)].clone().unwrap();
        let mut results = database.results;
        assert_eq!(
            results
                .load(&table, &new)
                .map(|found| found.map(|(result, _)| result)),
            Ok(Some(npy))
        );
        // Without files, the folder goes too.
        std::fs::remove_file(&unnamed).unwrap();
        table.fingerprint = "other".into();
        assert_eq!(results.replace(&table), Ok(1));
        assert!(!folder.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// [`arrays`] of `version`.
    fn arrays_of(version: &str) -> Graph {
        let mut g = arrays(&[]).to_builder();
        g.nodes[0].storage.version = Some(version.into());
        g.build().unwrap()
    }

    #[test]
    fn the_inventory_has_every_table_and_old_versions_are_deleted_with_their_files() {
        let dir = scratch("inventory");
        let script = dir.join("s.py");
        std::fs::write(&script, "").unwrap();
        let (path, data) = (dir.join("r.sqlite3"), dir.join("data"));
        let name = locate(&script, Some(&path), Some(&data)).unwrap().script;
        let opened = |graph: &Graph| {
            open(graph, &script, Some(&path), Some(&data))
                .unwrap()
                .database
        };
        let (old, new) = (arrays_of("1"), arrays_of("2"));
        let mut database = opened(&old);
        let table = database.tables[&NodeId(0)].clone().unwrap();
        let folder = data.join(&table.folder);
        std::fs::create_dir_all(&folder).unwrap();
        let id = |n: u8| format!("{n:032x}");
        // Its own files, and what is no result of this table.
        let file = format!("{}/{}.npy", table.folder, id(1));
        std::fs::write(data.join(&file), "0123456789").unwrap();
        let own = format!("{}/{}", table.folder, id(2));
        std::fs::create_dir_all(data.join(&own)).unwrap();
        std::fs::write(data.join(&own).join("0.npy"), "abc").unwrap();
        let other = format!("other@1-0123456789abcdef/{}.npy", id(3));
        std::fs::create_dir_all(data.join(&other).parent().unwrap()).unwrap();
        std::fs::write(data.join(&other), "").unwrap();
        std::fs::write(dir.join("mine"), "").unwrap();
        let json = format!(r#"[{{"$plexure": "array", "file": "{own}/0.npy"}}]"#);
        let rows = [
            Stored::File(file.clone()),
            Stored::Json(json),
            Stored::File(other.clone()),
            Stored::File("../mine".into()),
        ];
        for (x, result) in rows.iter().enumerate() {
            let row = row(&table, &old, &x.to_string());
            database
                .results
                .save(&table, &row, result, &Files::new())
                .unwrap();
        }
        drop(database);
        let database = opened(&new);
        let current = database.tables[&NodeId(0)].clone().unwrap();
        drop(database);

        let shown = Shown::of(&new, &name);
        let listed = inventory(&path, Some(&data), Some(&shown)).unwrap();
        assert!(listed.bytes > 0);
        assert_eq!(listed.path, path.display().to_string());
        let entry = |listed: &Inventory, table: &str| {
            listed.tables.iter().find(|t| t.name == table).cloned()
        };
        let before = entry(&listed, &table.name).unwrap();
        assert_eq!(before.kind, TableKind::Results);
        assert_eq!(before.usage, database::Usage::OtherVersion);
        assert_eq!((before.rows, before.bytes), (4, Some(13)));
        assert_eq!(before.version.as_deref(), Some("1"));
        let now = entry(&listed, &current.name).unwrap();
        assert_eq!(now.usage, database::Usage::Current);
        assert_eq!((now.rows, now.bytes), (0, None));
        assert!(entry(&listed, TABLES).is_some_and(|t| t.kind == TableKind::Internal));
        // Nothing is made where there is no database.
        let nowhere = dir.join("none.sqlite3");
        assert!(inventory(&nowhere, None, None).unwrap().tables.is_empty());
        assert!(!nowhere.exists());

        let mut results = SqliteResults::open(&path)
            .unwrap()
            .with_data(Some(data.clone()));
        let refused = results.drop_table(&current.name, Some(&shown), &[]);
        assert!(refused.unwrap_err().contains("clear"));
        assert!(results.drop_table(TABLES, Some(&shown), &[]).is_err());
        let said = results.drop_table(&table.name, Some(&shown), &[]).unwrap();
        assert!(said.contains("4 rows"), "{said}");
        assert!(!data.join(&file).exists() && !data.join(&own).exists());
        // Only what is of a result of this table is removed.
        assert!(data.join(&other).exists() && dir.join("mine").exists());
        assert!(!folder.exists());
        let known: i64 = results
            .connection
            .query_row(
                &format!("SELECT count(*) FROM {TABLES} WHERE name = ?1"),
                [&table.name],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(known, 0);
        let listed = inventory(&path, Some(&data), Some(&shown)).unwrap();
        assert!(entry(&listed, &table.name).is_none());
        assert!(entry(&listed, &current.name).is_some());
        let again = results.drop_table(&table.name, Some(&shown), &[]);
        assert!(again.unwrap_err().contains("no table"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn records_are_not_deleted_but_their_archived_copies_are() {
        let dir = scratch("drop-metadata");
        let path = dir.join("a.sqlite3");
        let table = model(false, Some(ShapeKind::Rectangle), &[]);
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        results
            .put_draft(&table, &new_draft(record(1, 1.0, &[])))
            .unwrap();
        results.save_drafts(&table).unwrap();
        // Of another script, so that nothing of the file shown is used.
        let shown = Shown {
            script: "b.py".into(),
            ..Shown::default()
        };
        for name in [table.name.clone(), table.drafts()] {
            let refused = results.drop_table(&name, Some(&shown), &[]).unwrap_err();
            assert!(refused.contains("not deleted"), "{refused}");
        }
        assert_eq!(results.annotations(&table).unwrap().len(), 1);
        // Nor archived while another file the session keeps uses it.
        let mut user = Shown::default();
        user.metadata.insert(table.name.clone(), "Box".into());
        let kept = results.archive_unused(&table.name, Some(&shown), &[user]);
        assert!(kept.unwrap_err().contains("shut it down"));
        let said = results
            .archive_unused(&table.name, Some(&shown), &[])
            .unwrap();
        assert!(said.contains(ARCHIVED), "{said}");
        let listed = results.inventory(Some(&shown)).unwrap();
        let archived: Vec<&TableEntry> = listed
            .iter()
            .filter(|t| t.kind == TableKind::Archived)
            .collect();
        assert_eq!(archived.len(), 2);
        assert!(archived.iter().all(|t| t.holds_records()));
        let copy = archived.iter().find(|t| t.rows == 1).unwrap().name.clone();
        let said = results.drop_table(&copy, Some(&shown), &[]).unwrap();
        assert!(said.contains(&copy), "{said}");
        assert!(!SqliteResults::has_table(&results.connection, &copy).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clearing_a_table_of_another_fingerprint_makes_it_again() {
        let dir = scratch("refingerprint");
        let script = dir.join("s.py");
        std::fs::write(&script, "").unwrap();
        let path = dir.join("r.sqlite3");
        let opened = |graph: &Graph| open(graph, &script, Some(&path), None).unwrap().database;
        let before = graph("int", "x");
        let mut database = opened(&before);
        let table = database.tables[&NodeId(0)].clone().unwrap();
        let one = row(&table, &before, "1");
        database
            .results
            .save(&table, &one, &int(1), &Files::new())
            .unwrap();
        drop(database);
        // The same columns, but made of something else.
        let mut after = before.to_builder();
        after.nodes[0].inputs.push(Input {
            name: "y".into(),
            ty: "list".into(),
            binding: Binding::Implicit,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        });
        let after = after.build().unwrap();
        let mut database = opened(&after);
        let why = database.tables[&NodeId(0)].clone().unwrap_err();
        assert!(why.contains("fingerprint"), "{why}");
        let mismatched = database.mismatched.remove(&NodeId(0)).unwrap();
        assert_eq!(mismatched.rows, 1);
        assert_eq!(database.results.replace(&mismatched.table), Ok(1));
        assert_eq!(
            database
                .results
                .load(&mismatched.table, &one)
                .map(|found| found.map(|(result, _)| result)),
            Ok(None)
        );
        drop(database);
        let database = opened(&after);
        assert!(database.tables[&NodeId(0)].is_ok() && database.mismatched.is_empty());
        // What else keeps a node from storing is not cleared away.
        let database = opened(&graph("set", "x"));
        assert!(database.tables[&NodeId(0)].is_err() && database.mismatched.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    use annotations::{Draft, Row};
    use plexure_core::graph::{Metadata, Region};

    /// The table of a model named `Box` kept by the parameter `frame`, with
    /// the fields `fields`.
    fn model(
        many: bool,
        shape: Option<ShapeKind>,
        fields: &[(&str, &str, &str)],
    ) -> annotations::Table {
        let mut g = GraphBuilder::new();
        let frame = g.add_parameter("int", Some("frame".into()));
        let mut metadata = Metadata::new("Box", vec![frame], many);
        metadata.region = shape.map(|shape| Region {
            field: "area".into(),
            shape,
        });
        metadata.fields = fields
            .iter()
            .map(|&(name, ty, default)| LayerField {
                name: name.into(),
                ty: ty.into(),
                choices: None,
                default: default.into(),
            })
            .collect();
        let id = g.push_table(metadata);
        let graph = g.build().unwrap();
        annotations::table(&graph, id, "a.py").unwrap()
    }

    fn rectangle(x: f64) -> Shape {
        Shape::Rectangle {
            x,
            y: 2.0,
            w: 3.5,
            h: 4.0,
            label: Some("cat".into()),
            color: None,
        }
    }

    fn record(frame: i64, x: f64, values: &[&str]) -> Row {
        Row {
            id: 0,
            key: vec![Cell::Int(frame)],
            index: Some(2),
            shape: Some(rectangle(x)),
            values: values.iter().map(|v| (*v).to_owned()).collect(),
        }
    }

    fn xs(rows: &[Row]) -> Vec<f64> {
        let x = |row: &Row| match row.shape {
            Some(Shape::Rectangle { x, .. }) => x,
            _ => f64::NAN,
        };
        rows.iter().map(x).collect()
    }

    fn new_draft(row: Row) -> Draft {
        Draft {
            id: 0,
            replaces: None,
            deleted: false,
            row,
        }
    }

    #[test]
    fn changes_are_drafts_until_they_are_saved() {
        let path = scratch("drafts").join("a.sqlite3");
        let table = model(true, Some(ShapeKind::Rectangle), &[]);
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        let first = results
            .put_draft(&table, &new_draft(record(1, 1.0, &[])))
            .unwrap();
        let second = results
            .put_draft(&table, &new_draft(record(1, 2.0, &[])))
            .unwrap();
        assert_ne!(first, second);
        results.remove_draft(&table, second).unwrap();
        // A removed id is not used for another one, so that taking back finds it free.
        let third = results
            .put_draft(&table, &new_draft(record(2, 3.0, &[])))
            .unwrap();
        assert!(third > second);
        assert!(results.annotations(&table).unwrap().is_empty());
        // They are there for the next one to open the database.
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        let drafts = results.drafts(&table).unwrap();
        assert_eq!(drafts.len(), 2);
        assert_eq!(
            (drafts[0].id, drafts[0].row.id, drafts[0].replaces),
            (first, -first, None)
        );
        assert_eq!(drafts[0].row.index, Some(2));
        assert_eq!(
            xs(&[drafts[0].row.clone(), drafts[1].row.clone()]),
            [1.0, 3.0]
        );
        // A draft with an id of its own is put back where it was.
        let again = Draft {
            id: second,
            ..new_draft(record(1, 2.0, &[]))
        };
        assert_eq!(results.put_draft(&table, &again).unwrap(), second);

        let saved = results.save_drafts(&table).unwrap();
        assert_eq!(xs(&saved), [1.0, 2.0, 3.0]);
        assert!(saved.iter().all(|r| r.id > 0));
        assert!(results.drafts(&table).unwrap().is_empty());
        assert_eq!(results.annotations(&table).unwrap(), saved);

        // Changing a record, and removing another one.
        let change = Draft {
            id: 0,
            replaces: Some(saved[0].id),
            deleted: false,
            row: Row {
                shape: Some(rectangle(9.0)),
                ..saved[0].clone()
            },
        };
        let remove = Draft {
            id: 0,
            replaces: Some(saved[1].id),
            deleted: true,
            row: saved[1].clone(),
        };
        results.put_draft(&table, &change).unwrap();
        results.put_draft(&table, &remove).unwrap();
        let drafts = results.drafts(&table).unwrap();
        assert_eq!(drafts[0].row.id, saved[0].id);
        assert!(drafts[1].deleted);
        // Nothing is changed until they are saved.
        assert_eq!(results.annotations(&table).unwrap(), saved);
        results.revert_drafts(&table).unwrap();
        assert!(results.drafts(&table).unwrap().is_empty());
        results.put_draft(&table, &change).unwrap();
        results.put_draft(&table, &remove).unwrap();
        let saved = results.save_drafts(&table).unwrap();
        assert_eq!(xs(&saved), [9.0, 3.0]);
    }

    #[test]
    fn a_failing_save_changes_nothing() {
        let path = scratch("failing").join("a.sqlite3");
        let table = model(true, Some(ShapeKind::Rectangle), &[]);
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        results
            .put_draft(&table, &new_draft(record(1, 1.0, &[])))
            .unwrap();
        let saved = results.save_drafts(&table).unwrap();
        // The second is for a record which is not there any more.
        results
            .put_draft(&table, &new_draft(record(1, 5.0, &[])))
            .unwrap();
        let gone = Draft {
            id: 0,
            replaces: Some(saved[0].id + 100),
            deleted: false,
            row: Row {
                id: saved[0].id + 100,
                ..record(1, 6.0, &[])
            },
        };
        results.put_draft(&table, &gone).unwrap();
        let error = results.save_drafts(&table).unwrap_err();
        assert!(error.contains("gone"), "{error}");
        assert_eq!(xs(&results.annotations(&table).unwrap()), [1.0]);
        // The drafts are still there to be dealt with.
        assert_eq!(results.drafts(&table).unwrap().len(), 2);
    }

    #[test]
    fn a_table_with_one_record_per_key_has_one_per_key_and_image() {
        let path = scratch("one").join("a.sqlite3");
        let table = model(false, Some(ShapeKind::Rectangle), &[]);
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        let other_image = Row {
            index: Some(3),
            ..record(1, 2.0, &[])
        };
        let without_batch = Row {
            index: None,
            ..record(1, 4.0, &[])
        };
        for row in [
            record(1, 1.0, &[]),
            other_image,
            record(2, 3.0, &[]),
            without_batch,
        ] {
            results.put_draft(&table, &new_draft(row)).unwrap();
        }
        assert_eq!(results.save_drafts(&table).unwrap().len(), 4);
        // The same key and image again: refused, also if the image is not one
        // of a batch, and nothing of the save is kept.
        for row in [
            record(1, 5.0, &[]),
            Row {
                index: None,
                ..record(1, 6.0, &[])
            },
        ] {
            results.put_draft(&table, &new_draft(row)).unwrap();
            assert!(results.save_drafts(&table).is_err());
            assert_eq!(results.annotations(&table).unwrap().len(), 4);
            results.revert_drafts(&table).unwrap();
        }
    }

    #[test]
    fn a_model_without_a_shape_is_kept_too() {
        let path = scratch("plain").join("a.sqlite3");
        let table = model(
            false,
            None,
            &[("quality", "str", "good"), ("sure", "bool", "false")],
        );
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        let row = Row {
            shape: None,
            ..record(1, 0.0, &["bad", "true"])
        };
        results.put_draft(&table, &new_draft(row)).unwrap();
        let saved = results.save_drafts(&table).unwrap();
        assert_eq!(saved[0].shape, None);
        assert_eq!(saved[0].values, ["bad", "true"]);
        // A shape is not what it has.
        let wrong = Row {
            shape: Some(rectangle(1.0)),
            ..record(2, 0.0, &["bad", "true"])
        };
        assert!(results.put_draft(&table, &new_draft(wrong)).is_err());
    }

    #[test]
    fn a_changed_model_disables_its_table_and_loses_nothing() {
        let path = scratch("changed").join("a.sqlite3");
        let table = model(true, Some(ShapeKind::Rectangle), &[]);
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        results
            .put_draft(&table, &new_draft(record(1, 1.0, &[])))
            .unwrap();
        results.save_drafts(&table).unwrap();
        results
            .put_draft(&table, &new_draft(record(1, 2.0, &[])))
            .unwrap();

        let note = ("note", "str", "none yet");
        let with_field = model(true, Some(ShapeKind::Rectangle), &[note]);
        let error = results.prepare_annotations(&with_field).unwrap_err();
        assert!(
            error.contains("another model") && error.contains("added: note"),
            "{error}"
        );
        assert!(
            error.contains("migrate Box") && error.contains("archive Box"),
            "{error}"
        );
        for other in [
            model(false, Some(ShapeKind::Rectangle), &[]),
            model(true, Some(ShapeKind::Point), &[]),
            model(true, None, &[]),
        ] {
            assert!(
                results
                    .prepare_annotations(&other)
                    .unwrap_err()
                    .contains("another model")
            );
        }
        // Everything is as it was, and is there for the model it was made for.
        results.prepare_annotations(&table).unwrap();
        assert_eq!(xs(&results.annotations(&table).unwrap()), [1.0]);
        assert_eq!(results.drafts(&table).unwrap().len(), 1);

        // A new field is added by asking for it, and the records have its default.
        let done = results.migrate_annotations(&with_field).unwrap();
        assert!(done.contains("note"), "{done}");
        results.prepare_annotations(&with_field).unwrap();
        assert_eq!(
            results.annotations(&with_field).unwrap()[0].values,
            ["none yet"]
        );
        assert_eq!(
            results.drafts(&with_field).unwrap()[0].row.values,
            ["none yet"]
        );
        assert!(
            results
                .migrate_annotations(&with_field)
                .unwrap()
                .contains("nothing")
        );
        // A field which is gone is left in the table, with its values, and is
        // there again if the field is.
        let note_of = |results: &mut SqliteResults, table: &annotations::Table| {
            let rows = results.annotations(table).unwrap();
            results
                .connection
                .execute(
                    &format!("UPDATE {} SET \"f:note\" = 'kept'", quote(&table.name)),
                    [],
                )
                .unwrap();
            rows
        };
        assert!(results.prepare_annotations(&table).is_err());
        let left = results.migrate_annotations(&table).unwrap();
        assert!(left.contains("left out the fields note"), "{left}");
        results.prepare_annotations(&table).unwrap();
        note_of(&mut results, &table);
        assert!(results.prepare_annotations(&with_field).is_err());
        results.migrate_annotations(&with_field).unwrap();
        results.prepare_annotations(&with_field).unwrap();
        assert_eq!(
            results.annotations(&with_field).unwrap()[0].values,
            ["kept"]
        );
        // The records survive all of it.
        assert_eq!(xs(&results.annotations(&with_field).unwrap()), [1.0]);

        // What is not a new field is not migrated.
        let retyped = model(true, Some(ShapeKind::Rectangle), &[("note", "int", "0")]);
        assert!(
            results
                .migrate_annotations(&retyped)
                .unwrap_err()
                .contains("another type: note")
        );
        let once = model(false, Some(ShapeKind::Rectangle), &[note]);
        assert!(
            results
                .migrate_annotations(&once)
                .unwrap_err()
                .contains("cannot be migrated")
        );
        assert_eq!(xs(&results.annotations(&with_field).unwrap()), [1.0]);
    }

    #[test]
    fn what_is_put_aside_is_kept_and_the_model_starts_anew() {
        let path = scratch("archive").join("a.sqlite3");
        let table = model(false, Some(ShapeKind::Rectangle), &[]);
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        results
            .put_draft(&table, &new_draft(record(1, 1.0, &[])))
            .unwrap();
        results.save_drafts(&table).unwrap();
        assert_eq!(
            results.stored_annotations().unwrap(),
            std::slice::from_ref(&table.name)
        );
        let many = model(true, Some(ShapeKind::Rectangle), &[]);
        assert!(results.prepare_annotations(&many).is_err());
        let said = results.archive_annotations(&many).unwrap();
        assert!(said.contains("@archived@"), "{said}");
        results.prepare_annotations(&many).unwrap();
        assert!(results.annotations(&many).unwrap().is_empty());
        // Another with the same name does not get in the way of the first.
        results
            .put_draft(&many, &new_draft(record(1, 2.0, &[])))
            .unwrap();
        results.save_drafts(&many).unwrap();
        results.archive_annotations(&many).unwrap();
        assert!(results.stored_annotations().unwrap().is_empty());
        // The old records are still in the database.
        let kept: Vec<String> = results
            .connection
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE '%@archived@%' AND name NOT LIKE '%draft%' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(kept.len(), 2);
        let count = |name: &str| -> i64 {
            let query = format!("SELECT count(*) FROM {}", quote(name));
            results
                .connection
                .query_row(&query, [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!((count(&kept[0]), count(&kept[1])), (1, 1));
        // Nothing to put aside for what has no records.
        assert!(results.archive_annotations(&many).is_err());
    }

    #[test]
    fn the_metadata_has_a_format_of_its_own() {
        let path = scratch("format").join("a.sqlite3");
        let table = model(true, Some(ShapeKind::Rectangle), &[]);
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        results
            .put_draft(&table, &new_draft(record(1, 1.0, &[])))
            .unwrap();
        results.save_drafts(&table).unwrap();
        let newer = format!(
            "UPDATE {METADATA_FORMATS} SET format = {}",
            METADATA_FORMAT + 1
        );
        results.connection.execute(&newer, []).unwrap();
        let error = results.prepare_annotations(&table).unwrap_err();
        assert!(
            error.contains("format") && error.contains("left as it is"),
            "{error}"
        );
        // The results of nodes do not care, and the metadata is as it was.
        assert_eq!(results.annotations(&table).unwrap().len(), 1);
        let graph = graph("int", "x");
        results
            .prepare(&database::table(&graph, NodeId(0), "a.py").unwrap())
            .unwrap();
        let back = format!("UPDATE {METADATA_FORMATS} SET format = {METADATA_FORMAT}");
        results.connection.execute(&back, []).unwrap();
        results.prepare_annotations(&table).unwrap();
    }

    #[test]
    fn a_table_somebody_else_made_is_left_as_it_is() {
        let path = scratch("theirs").join("a.sqlite3");
        let table = model(true, Some(ShapeKind::Rectangle), &[]);
        let mut results = SqliteResults::open(&path).unwrap();
        let theirs = format!("CREATE TABLE {} (x)", quote(&table.name));
        results.connection.execute(&theirs, []).unwrap();
        let error = results.prepare_annotations(&table).unwrap_err();
        assert!(error.contains("did not make"), "{error}");
        assert!(results.stored_annotations().unwrap().is_empty());
        // Their table is gone from under the records.
        let mut results = SqliteResults::open(&scratch("theirs-gone").join("a.sqlite3")).unwrap();
        let table = model(true, Some(ShapeKind::Point), &[]);
        results.prepare_annotations(&table).unwrap();
        results
            .connection
            .execute(&format!("DROP TABLE {}", quote(&table.drafts())), [])
            .unwrap();
        assert!(
            results
                .prepare_annotations(&table)
                .unwrap_err()
                .contains("gone")
        );
    }

    #[test]
    fn other_databases_are_left_as_they_are() {
        let dir = scratch("foreign");
        let path = dir.join("r.sqlite3");
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE mine (x)")
            .unwrap();
        let before = std::fs::read(&path).unwrap();
        let error = SqliteResults::open(&path).unwrap_err();
        assert!(error.contains("not a Plexure database"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), before);

        let path = dir.join("newer.sqlite3");
        SqliteResults::open(&path).unwrap();
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", FORMAT + 1)
            .unwrap();
        let error = SqliteResults::open(&path).unwrap_err();
        assert!(error.contains("another format"), "{error}");

        let path = dir.join("text.sqlite3");
        std::fs::write(
            &path,
            "this is not a database, but long enough to be noticed",
        )
        .unwrap();
        assert!(SqliteResults::open(&path).is_err());
        // Said of the nodes.
        let opened = open(&graph("int", "x"), &dir.join("a.py"), Some(&path), None).unwrap();
        let why = opened.database.tables[&NodeId(0)].as_ref().unwrap_err();
        assert!(why.starts_with("cannot open the database"), "{why}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clones_of_a_repository_share_a_database() {
        let dir = scratch("git").canonicalize().unwrap();
        let data = Some(dir.join("data"));
        let clone = |name: &str, url: Option<&str>| {
            let top = dir.join(name);
            std::fs::create_dir_all(top.join(".git")).unwrap();
            std::fs::create_dir_all(top.join("sub")).unwrap();
            let config = url.map_or_else(String::new, |url| {
                format!("[remote \"origin\"]\n\turl = {url}\n")
            });
            std::fs::write(top.join(".git/config"), config).unwrap();
            let script = top.join("sub/s.py");
            std::fs::write(&script, "").unwrap();
            locate_in(&script, None, None, data.clone()).unwrap()
        };
        let https = clone("a", Some("https://me:secret@example.org/g/r.git"));
        let ssh = clone("b", Some("git@example.org:g/r"));
        assert_eq!(https, ssh);
        assert_eq!(https.script, "sub/s.py");
        assert!(https.path.starts_with(dir.join("data")));
        assert!(!https.path.display().to_string().contains("secret"));

        // Without an origin each has its own.
        let alone = clone("c", None);
        assert_eq!(alone.script, "sub/s.py");
        assert_ne!(alone.path, clone("d", None).path);

        // A worktree has the configuration of its repository.
        let worktree = dir.join("w");
        std::fs::create_dir_all(&worktree).unwrap();
        let git_dir = dir.join("a/.git/worktrees/w");
        std::fs::create_dir_all(&git_dir).unwrap();
        std::fs::write(git_dir.join("commondir"), "../..\n").unwrap();
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", git_dir.display()),
        )
        .unwrap();
        std::fs::create_dir_all(worktree.join("sub")).unwrap();
        std::fs::write(worktree.join("sub/s.py"), "").unwrap();
        let of_worktree = locate_in(&worktree.join("sub/s.py"), None, None, data.clone()).unwrap();
        assert_eq!(of_worktree, https);

        // Outside a repository: by the full path. An explicit file wins.
        let script_a = dir.join("a/sub/s.py");
        let outside = dir.join("o.py");
        std::fs::write(&outside, "").unwrap();
        let plain = locate_in(&outside, None, None, data.clone()).unwrap();
        assert_eq!(plain.script, outside.display().to_string());
        let explicit = locate_in(&outside, Some(&dir.join("x.db")), None, None).unwrap();
        assert_eq!(explicit.path, dir.join("x.db"));
        assert!(explicit.data.is_err());
        assert!(locate_in(&outside, None, None, None).is_err());

        // The data storage belongs to the database, below the data directory.
        let stem = |path: &Path| path.file_stem().unwrap().to_owned();
        let name = |location: &Location| location.data.clone().unwrap();
        assert_eq!(name(&https).parent().unwrap(), dir.join("data/data"));
        assert_eq!(name(&https).file_name().unwrap(), stem(&https.path));
        let one = locate_in(&outside, Some(&dir.join("x.db")), None, data.clone()).unwrap();
        let two = locate_in(&script_a, Some(&dir.join("x.db")), None, data.clone()).unwrap();
        assert_eq!(name(&one), name(&two));
        assert_eq!(name(&one).parent().unwrap(), dir.join("data/data"));
        let other = locate_in(&outside, Some(&dir.join("y.db")), None, data.clone()).unwrap();
        assert_ne!(name(&one), name(&other));
        let given = locate_in(&outside, None, Some(&dir.join("files")), data).unwrap();
        assert_eq!(name(&given), dir.join("files"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_data_directory_follows_the_xdg_specification() {
        let path = |data: Option<&str>, home: Option<&str>| {
            directory(data.map(Into::into), home.map(Into::into))
        };
        let expected = |p: &str| Some(PathBuf::from(p));
        assert_eq!(path(Some("/d"), Some("/h")), expected("/d/plexure"));
        assert_eq!(
            path(Some("relative"), Some("/h")),
            expected("/h/.local/share/plexure")
        );
        assert_eq!(path(None, None), None);
    }
}
