//! The SQLite database in which the results of `persist` nodes are kept: which file it
//! is, and reading and writing it. What goes into it is up to
//! [`plexure_core::database`]. The files of results which are not in it are
//! written by the Python worker; they are removed here, with their rows.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use plexure_core::annotations;
use plexure_core::database::{
    self, Cell, FORMAT as FORMAT_COLUMN, RESULT, ResultType, Stored, Table,
};
use plexure_core::{Database, Graph, NodeId, RecentValues, Results};
use rusqlite::types::{ToSqlOutput, Value, ValueRef};
use rusqlite::{Connection, OptionalExtension, ToSql, TransactionBehavior, params_from_iter};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Tells a database of results from any other (`PRAGMA application_id`).
const APPLICATION: i64 = 0x706c_7872;
/// The format of what is in it (`PRAGMA user_version`).
const FORMAT: i64 = 1;
/// The fingerprint of every table of results.
const TABLES: &str = "plexure_tables";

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
        .map(|c| format!("{} = ?", quote(&c.name)))
        .collect();
    format!(" WHERE {}", columns.join(" AND "))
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
        return Err("it is not a plexure database of results".into());
    }
    if format != FORMAT {
        return Err("it was written by a plexure with another format".into());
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
    pub fn prepare(&mut self, table: &Table) -> Result<(), String> {
        let sql = |e: rusqlite::Error| format!("cannot open the database: {e}");
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let mut expected: Vec<(String, String)> = table
            .columns
            .iter()
            .map(|c| (c.name.clone(), c.ty.sql()))
            .chain(
                table
                    .result_columns()
                    .into_iter()
                    .map(|(name, ty)| (name.to_owned(), ty)),
            )
            .map(|(name, ty)| (name, ty.to_owned()))
            .collect();
        let mut found: Vec<(String, String)> = transaction
            .prepare("SELECT name, type FROM pragma_table_info(?1)")
            .map_err(sql)?
            .query_map([&table.name], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(sql)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql)?;
        if found.is_empty() {
            let mut definitions: Vec<String> = expected
                .iter()
                .map(|(name, ty)| format!("{} {ty} NOT NULL", quote(name)))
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
            transaction.execute(&create, []).map_err(sql)?;
            transaction
                .execute(
                    &format!("INSERT OR REPLACE INTO {TABLES} (name, fingerprint) VALUES (?1, ?2)"),
                    [&table.name, &table.fingerprint],
                )
                .map_err(sql)?;
        } else {
            expected.sort();
            found.sort();
            let change = "change the version of the node";
            if found != expected {
                return Err(format!(
                    "its table in the database has other columns: {change}"
                ));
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
                return Err(format!(
                    "what is upstream of it changed since its table in the database was \
                     made (another fingerprint): {change}"
                ));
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

    fn insert(&mut self, table: &Table, row: &[Cell], result: &Stored) -> Result<(), String> {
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
        let (Some(data), Ok(parts)) = (&self.data, database::parts(table, result)) else {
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
                        ValueRef::Null | ValueRef::Blob(_) => None,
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

impl SqliteResults {
    /// Creates the table of annotations, or checks that the one there has the
    /// same columns.
    pub fn prepare_annotations(&mut self, table: &annotations::Table) -> Result<(), String> {
        let sql = |e: rusqlite::Error| format!("cannot open the database: {e}");
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let expected: Vec<(String, String)> = table
            .columns()
            .into_iter()
            .chain([(annotations::ID.to_owned(), "INTEGER")])
            .map(|(name, ty)| (name, ty.to_owned()))
            .collect();
        let found: Vec<(String, String)> = transaction
            .prepare("SELECT name, type FROM pragma_table_info(?1)")
            .map_err(sql)?
            .query_map([&table.name], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(sql)?
            .collect::<rusqlite::Result<_>>()
            .map_err(sql)?;
        if found.is_empty() {
            // Ids are not used again, so that taking back a removal finds it free.
            let id = format!(
                "{} INTEGER PRIMARY KEY AUTOINCREMENT",
                quote(annotations::ID)
            );
            let columns = table.columns();
            let columns = columns
                .iter()
                .map(|(name, ty)| format!("{} {ty}", quote(name)));
            let definitions: Vec<String> = [id].into_iter().chain(columns).collect();
            let create = format!(
                "CREATE TABLE {} ({})",
                quote(&table.name),
                definitions.join(", ")
            );
            transaction.execute(&create, []).map_err(sql)?;
        } else {
            // Fields of a model can come and go: a new one is added, and one
            // no longer there is left as it is.
            let field = |name: &str| name.starts_with("f:");
            let other_type =
                |(name, ty): &(String, String)| found.iter().any(|(n, t)| n == name && t != ty);
            let missing: Vec<&(String, String)> = expected
                .iter()
                .filter(|(name, _)| !found.iter().any(|(n, _)| n == name))
                .collect();
            let extra = found
                .iter()
                .filter(|(name, _)| !expected.iter().any(|(n, _)| n == name));
            if expected.iter().any(other_type)
                || missing.iter().any(|(name, _)| !field(name))
                || extra.into_iter().any(|(name, _)| !field(name))
            {
                return Err(
                    "its annotations in the database are kept by other parameters \
                            or have other types; they are left as they are"
                        .into(),
                );
            }
            for (name, ty) in missing {
                let add = format!(
                    "ALTER TABLE {} ADD COLUMN {} {ty}",
                    quote(&table.name),
                    quote(name)
                );
                transaction.execute(&add, []).map_err(sql)?;
            }
        }
        transaction.commit().map_err(sql)
    }

    fn annotation_rows(
        &self,
        table: &annotations::Table,
    ) -> rusqlite::Result<Vec<Option<annotations::Row>>> {
        let columns: Vec<String> = [annotations::ID.to_owned()]
            .into_iter()
            .chain(table.columns().into_iter().map(|(name, _)| name))
            .map(|name| quote(&name))
            .collect();
        let query = format!(
            "SELECT {} FROM {} ORDER BY {}",
            columns.join(", "),
            quote(&table.name),
            quote(annotations::ID)
        );
        let mut statement = self.connection.prepare_cached(&query)?;
        let params = table.params.len();
        let width = columns_width(table);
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
            let key = (0..params)
                .map(|i| cell(i + 1))
                .collect::<rusqlite::Result<Option<Vec<Cell>>>>()?;
            // After the id and the parameters.
            let after = params + 1;
            let index: Option<i64> = row.get(after)?;
            // Geometry, label, color and fields.
            let rest = (after + 1..width)
                .map(cell)
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let annotation = table.annotation_of(&rest);
            let id = row.get(0)?;
            Ok(key
                .zip(annotation)
                .map(|(key, (shape, values))| annotations::Row {
                    id,
                    key,
                    index: index.and_then(|i| u64::try_from(i).ok()),
                    shape,
                    values,
                }))
        })?;
        rows.collect()
    }
}

/// The number of columns of a table of annotations, its id among them.
fn columns_width(table: &annotations::Table) -> usize {
    table.columns().len() + 1
}

impl Results for SqliteResults {
    fn annotations(&mut self, table: &annotations::Table) -> Result<Vec<annotations::Row>, String> {
        let rows = self.annotation_rows(table).map_err(|e| e.to_string())?;
        // Others than plexure may have written what is no annotation.
        Ok(rows.into_iter().flatten().collect())
    }

    fn put_annotation(
        &mut self,
        table: &annotations::Table,
        id: Option<i64>,
        row: &annotations::Row,
    ) -> Result<i64, String> {
        let index = row.index.and_then(|i| i64::try_from(i).ok());
        let integer = |n: Option<i64>| ToSqlOutput::Owned(n.map_or(Value::Null, Value::Integer));
        let shape = table.cells(&row.shape, &row.values)?;
        let mut values: Vec<ToSqlOutput<'_>> = row.key.iter().map(sql_value).collect();
        values.push(integer(index));
        let null = ToSqlOutput::Owned(Value::Null);
        values.extend(
            shape
                .iter()
                .map(|c| c.as_ref().map_or_else(|| null.clone(), sql_value)),
        );
        values.push(integer(id));
        let mut columns: Vec<String> = table
            .columns()
            .iter()
            .map(|(name, _)| quote(name))
            .collect();
        let updates: Vec<String> = columns
            .iter()
            .map(|c| format!("{c} = excluded.{c}"))
            .collect();
        columns.push(quote(annotations::ID));
        let places = vec!["?"; columns.len()].join(", ");
        // Updated, not replaced: columns of fields which are gone stay.
        let insert = format!(
            "INSERT INTO {} ({}) VALUES ({places}) ON CONFLICT ({}) DO UPDATE SET {}",
            quote(&table.name),
            columns.join(", "),
            quote(annotations::ID),
            updates.join(", ")
        );
        self.connection
            .execute(&insert, params_from_iter(values))
            .map_err(|e| e.to_string())?;
        Ok(id.unwrap_or_else(|| self.connection.last_insert_rowid()))
    }

    fn remove_annotation(&mut self, table: &annotations::Table, id: i64) -> Result<(), String> {
        let delete = format!(
            "DELETE FROM {} WHERE {} = ?1",
            quote(&table.name),
            quote(annotations::ID)
        );
        self.connection
            .execute(&delete, [id])
            .map(drop)
            .map_err(|e| e.to_string())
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

    fn load(&mut self, table: &Table, row: &[Cell]) -> Result<Option<Stored>, String> {
        let found = self.stored(table, row).map_err(|e| e.to_string())?;
        match found.into_iter().next() {
            None => Ok(None),
            Some(None) => Err("a stored result cannot be read".into()),
            Some(Some(result)) => {
                database::parts(table, &result)?;
                Ok(Some(result))
            }
        }
    }

    fn save(&mut self, table: &Table, row: &[Cell], result: &Stored) -> Result<(), String> {
        let old = match table.result {
            ResultType::Object => self.stored(table, row).map_err(|e| e.to_string())?,
            ResultType::Value(_) => Vec::new(),
        };
        self.insert(table, row, result)?;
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
        // Unless something else is in it.
        if let Some(data) = &self.data {
            let _ = std::fs::remove_dir(data.join(&table.folder));
        }
        Ok(())
    }
}

/// Nothing is read or written without tables.
#[derive(Debug)]
struct Unusable;

impl Results for Unusable {
    fn annotations(&mut self, _: &annotations::Table) -> Result<Vec<annotations::Row>, String> {
        Ok(Vec::new())
    }

    fn put_annotation(
        &mut self,
        _: &annotations::Table,
        _: Option<i64>,
        _: &annotations::Row,
    ) -> Result<i64, String> {
        Err("there is no database".into())
    }

    fn remove_annotation(&mut self, _: &annotations::Table, _: i64) -> Result<(), String> {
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

    fn load(&mut self, _: &Table, _: &[Cell]) -> Result<Option<Stored>, String> {
        Ok(None)
    }

    fn save(&mut self, _: &Table, _: &[Cell], _: &Stored) -> Result<(), String> {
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
    let layers: Vec<(NodeId, usize)> = graph
        .nodes()
        .iter()
        .flat_map(|n| {
            let layers = n.annotate.as_ref().map_or(0, |a| a.layers.len());
            (0..layers).map(|layer| (n.id, layer))
        })
        .collect();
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
    let tables = nodes
        .iter()
        .map(|node| {
            let table = database::table(graph, node.id, &name).and_then(|table| {
                match &mut results {
                    Ok(results) => results.prepare(&table)?,
                    Err(error) => return Err(error.clone()),
                }
                if table.result == ResultType::Object {
                    if let Some(Err(error)) = &data {
                        return Err(error.clone());
                    }
                    stores_files = true;
                }
                Ok(table)
            });
            (node.id, table)
        })
        .collect();
    let annotations = layers
        .into_iter()
        .map(|(node, layer)| {
            let table = annotations::table(graph, node, layer, &name).and_then(|table| {
                match &mut results {
                    Ok(results) => results.prepare_annotations(&table)?,
                    Err(error) => return Err(error.clone()),
                }
                Ok(table)
            });
            ((node, layer), table)
        })
        .collect();
    let results: Box<dyn Results> = match results {
        Ok(results) => Box::new(results),
        Err(_) => Box::new(Unusable),
    };
    let data = data.and_then(Result::ok).filter(|_| stores_files);
    Some(Opened {
        database: Database {
            results,
            tables,
            annotations,
            data: data.clone(),
        },
        path,
        data,
    })
}

/// The table of the values used for parameters with `keep_recent`. It is made
/// when first written to, and no other table is touched, so it needs no other
/// [`FORMAT`].
const RECENT: &str = "plexure_recent";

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

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::GraphBuilder;
    use plexure_core::cache::Key;
    use plexure_core::graph::{LayerField, ShapeKind};
    use plexure_core::{Binding, Input, ResultKind, Shape, Storage};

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
        assert_eq!(results.load(&table, &one), Ok(None));
        results.save(&table, &one, &int(10)).unwrap();
        results
            .save(&table, &row(&table, &graph, "2"), &int(20))
            .unwrap();
        results.save(&table, &one, &int(11)).unwrap();
        drop(results);

        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare(&table).unwrap();
        assert_eq!(results.load(&table, &one), Ok(Some(int(11))));
        results.clear(&table).unwrap();
        assert_eq!(results.load(&table, &row(&table, &graph, "2")), Ok(None));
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
                .save(&table, &row(&table, &graph, x), &int(result))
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
            .save(&table, &one, &Stored::File(first.clone()))
            .unwrap();
        let loaded = results.load(&table, &one);
        assert_eq!(loaded, Ok(Some(Stored::File(first.clone()))));
        // Replaced by a directory, which is replaced by what is in the row.
        let second = write(2, true);
        results
            .save(&table, &one, &Stored::File(second.clone()))
            .unwrap();
        assert!(!exists(&first) && exists(&second));
        let npy = Stored::Npy("AAEC/w==".into());
        results.save(&table, &one, &npy).unwrap();
        assert!(!exists(&second));
        assert_eq!(results.load(&table, &one), Ok(Some(npy)));
        // JSON in the row with files of its own.
        let third = write(3, true);
        let embedded = third.replace("value.json", "0.npy");
        let json = Stored::Json(format!(
            r#"[{{"$plexure": "array", "file": "{embedded}"}}]"#
        ));
        results.save(&table, &one, &json).unwrap();
        assert_eq!(results.load(&table, &one), Ok(Some(json)));
        let fourth = write(4, false);
        results
            .save(&table, &two, &Stored::File(fourth.clone()))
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
        results.save(&table, &one, &outside).unwrap();
        assert!(
            results
                .load(&table, &one)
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
            results.save(&table, &[], &self::text(text)).unwrap();
        }
        assert_eq!(results.load(&table, &[]), Ok(Some(text("b"))));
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
        assert!(columns.contains("other columns"), "{columns}");
        // The same columns, but made of something else.
        let mut other = graph("int", "x").to_builder();
        let unfillable = Input {
            name: "y".into(),
            ty: "list".into(),
            binding: Binding::Implicit,
            default: None,
            choices: None,
        };
        other.nodes[0].inputs.push(unfillable);
        let fingerprint = prepare(&mut results, &other.clone().build().unwrap()).unwrap_err();
        assert!(fingerprint.contains("fingerprint"), "{fingerprint}");
        // Another version has a table of its own.
        other.nodes[0].storage.version = Some("2".into());
        prepare(&mut results, &other.build().unwrap()).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `row` without the values of its fields.
    fn results_row(row: &annotations::Row) -> annotations::Row {
        annotations::Row {
            values: Vec::new(),
            ..row.clone()
        }
    }

    #[test]
    fn annotations_are_kept_changed_and_removed() {
        let path = scratch("annotations").join("a.sqlite3");
        let table = annotations::Table {
            name: "a.py@img@annotations@%52ectangle".into(),
            params: Vec::new(),
            batch: false,
            shape: ShapeKind::Rectangle,
            fields: Vec::new(),
        };
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        let mut row = annotations::Row {
            id: 0,
            key: Vec::new(),
            index: Some(2),
            values: Vec::new(),
            shape: Shape::Rectangle {
                x: 1.0,
                y: 2.0,
                w: 3.5,
                h: 4.0,
                label: Some("cat".into()),
                color: None,
            },
        };
        row.id = results.put_annotation(&table, None, &row).unwrap();
        let second = results.put_annotation(&table, None, &row).unwrap();
        assert_ne!(second, row.id);
        results.remove_annotation(&table, second).unwrap();
        // A removed id is not used for another one.
        let third = results.put_annotation(&table, None, &row).unwrap();
        assert!(third > second);
        results.remove_annotation(&table, third).unwrap();
        // They are there for the next one to open the database.
        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare_annotations(&table).unwrap();
        assert_eq!(results.annotations(&table).unwrap(), [row]);

        // A field of a model which is new is added; its annotations have the
        // default. One which is gone is left.
        let mut with_field = table.clone();
        with_field.fields = vec![LayerField {
            name: "note".into(),
            ty: "str".into(),
            choices: None,
            default: "none yet".into(),
        }];
        results.prepare_annotations(&with_field).unwrap();
        let read = results.annotations(&with_field).unwrap();
        assert_eq!(read[0].values, ["none yet"]);
        results.prepare_annotations(&table).unwrap();
        results
            .put_annotation(&table, Some(read[0].id), &results_row(&read[0]))
            .unwrap();
        assert_eq!(results.annotations(&with_field).unwrap().len(), 1);

        // Of other columns: left as they are.
        let add = format!("ALTER TABLE {} ADD COLUMN extra TEXT", quote(&table.name));
        results.connection.execute(&add, []).unwrap();
        assert!(results.prepare_annotations(&table).is_err());
        assert_eq!(results.annotations(&table).unwrap().len(), 1);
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
        assert!(error.contains("not a plexure database"), "{error}");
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
