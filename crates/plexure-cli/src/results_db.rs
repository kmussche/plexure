//! The SQLite database in which the results of `db` nodes are kept: which file it
//! is, and reading and writing it. What goes into it is up to
//! [`plexure_core::database`].

use plexure_core::database::{self, Cell, ColumnType, RESULT, Table};
use plexure_core::{Database, Graph, Results};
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

/// `$XDG_DATA_HOME/plexure/db`, where `$XDG_DATA_HOME` is by default
/// `~/.local/share`. Like the XDG specification says, relative paths are ignored.
fn directory(data_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |value: Option<OsString>| value.map(PathBuf::from).filter(|p| p.is_absolute());
    let base =
        absolute(data_home).or_else(|| absolute(home).map(|h| h.join(".local/share")))?;
    Some(base.join("plexure/db"))
}

/// Where the results of the script at `script` go: into `explicit` if that is
/// given, else into a file below `directory` of its own. Clones of a repository
/// share one.
fn locate_in(
    script: &Path,
    explicit: Option<&Path>,
    directory: Option<PathBuf>,
) -> Result<Location, String> {
    let full = script
        .canonicalize()
        .unwrap_or_else(|_| script.to_owned());
    let repository = repository(&full);
    let name = repository
        .as_ref()
        .map_or_else(|| full.display().to_string(), |r| r.relative.clone());
    let path = match explicit {
        Some(path) => std::path::absolute(path).map_err(|e| e.to_string())?,
        None => {
            let identity = match repository.as_ref().and_then(|r| r.origin.as_ref()) {
                Some(origin) => format!("{}:{name}", database::normalize_url(origin)),
                None => full.display().to_string(),
            };
            directory
                .ok_or("there is no home directory for a database: give --database")?
                .join(database::file_name(&identity))
        }
    };
    Ok(Location { path, script: name })
}

/// [`locate_in`] the data directory of the user.
pub fn locate(script: &Path, explicit: Option<&Path>) -> Result<Location, String> {
    let home = std::env::var_os("HOME");
    let directory = directory(std::env::var_os("XDG_DATA_HOME"), home);
    locate_in(script, explicit, directory)
}

/// A name in SQL.
fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

struct Sql<'a>(&'a Cell);

impl ToSql for Sql<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self.0 {
            Cell::Int(number) => ToSqlOutput::Owned(Value::Integer(*number)),
            Cell::Real(number) => ToSqlOutput::Owned(Value::Real(*number)),
            Cell::Text(text) => ToSqlOutput::Borrowed(ValueRef::Text(text.as_bytes())),
        })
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
        Ok(Self { connection })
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
            .map(|c| (c.name.clone(), c.ty))
            .chain([(RESULT.to_owned(), table.result_type())])
            .map(|(name, ty): (String, ColumnType)| (name, ty.sql().to_owned()))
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
                let keys: Vec<String> =
                    table.columns.iter().map(|c| quote(&c.name)).collect();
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
                    &format!(
                        "INSERT OR REPLACE INTO {TABLES} (name, fingerprint) VALUES (?1, ?2)"
                    ),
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

    fn insert(&mut self, table: &Table, row: &[Cell], result: &Cell) -> rusqlite::Result<()> {
        let name = quote(&table.name);
        let columns: Vec<String> = table
            .columns
            .iter()
            .map(|c| quote(&c.name))
            .chain([quote(RESULT)])
            .collect();
        let places = vec!["?"; columns.len()].join(", ");
        let transaction = self.connection.transaction()?;
        transaction
            .prepare_cached(&format!("DELETE FROM {name}{}", matching(table)))?
            .execute(params_from_iter(row.iter().map(Sql)))?;
        transaction
            .prepare_cached(&format!(
                "INSERT INTO {name} ({}) VALUES ({places})",
                columns.join(", ")
            ))?
            .execute(params_from_iter(row.iter().chain([result]).map(Sql)))?;
        transaction.commit()
    }
}

impl Results for SqliteResults {
    fn load(&mut self, table: &Table, row: &[Cell]) -> Result<Option<Cell>, String> {
        let query = format!(
            "SELECT {} FROM {}{}",
            quote(RESULT),
            quote(&table.name),
            matching(table)
        );
        let read = || {
            self.connection
                .prepare_cached(&query)?
                .query_row(params_from_iter(row.iter().map(Sql)), |found| {
                    Ok(match found.get_ref(0)? {
                        ValueRef::Integer(number) => Some(Cell::Int(number)),
                        ValueRef::Real(number) => Some(Cell::Real(number)),
                        ValueRef::Text(text) => std::str::from_utf8(text)
                            .ok()
                            .map(|text| Cell::Text(text.into())),
                        ValueRef::Null | ValueRef::Blob(_) => None,
                    })
                })
                .optional()
        };
        match read().map_err(|e: rusqlite::Error| e.to_string())? {
            Some(None) => Err("a stored result cannot be read".into()),
            found => Ok(found.flatten()),
        }
    }

    fn save(&mut self, table: &Table, row: &[Cell], result: &Cell) -> Result<(), String> {
        self.insert(table, row, result).map_err(|e| e.to_string())
    }

    fn clear(&mut self, table: &Table) -> Result<(), String> {
        let delete = format!("DELETE FROM {}", quote(&table.name));
        self.connection
            .execute(&delete, [])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Nothing is read or written without tables.
#[derive(Debug)]
struct Unusable;

impl Results for Unusable {
    fn load(&mut self, _: &Table, _: &[Cell]) -> Result<Option<Cell>, String> {
        Ok(None)
    }

    fn save(&mut self, _: &Table, _: &[Cell], _: &Cell) -> Result<(), String> {
        Ok(())
    }

    fn clear(&mut self, _: &Table) -> Result<(), String> {
        Ok(())
    }
}

/// The database of the graph from the script at `script`, with its file; `None`
/// without `db` nodes, for which nothing is created.
pub fn open(
    graph: &Graph,
    script: &Path,
    explicit: Option<&Path>,
) -> Option<(Database, Option<PathBuf>)> {
    let nodes: Vec<_> = graph.nodes.iter().filter(|n| n.storage.db).collect();
    if nodes.is_empty() {
        return None;
    }
    let location = locate(script, explicit);
    let path = location.as_ref().ok().map(|l| l.path.clone());
    let opened = location.and_then(|location| {
        let results = SqliteResults::open(&location.path).map_err(|e| {
            format!(
                "cannot open the database {}: {e}",
                location.path.display()
            )
        })?;
        Ok((results, location.script))
    });
    // Why nodes keep nothing is said of each: what is wrong with itself first.
    let name = match &opened {
        Ok((_, script)) => script.clone(),
        Err(_) => script.display().to_string(),
    };
    let mut results = opened.map(|(results, _)| results);
    let tables = nodes
        .iter()
        .map(|node| {
            let table = database::table(graph, node.id, &name).and_then(|table| {
                match &mut results {
                    Ok(results) => results.prepare(&table)?,
                    Err(error) => return Err(error.clone()),
                }
                Ok(table)
            });
            (node.id, table)
        })
        .collect();
    let results: Box<dyn Results> = match results {
        Ok(results) => Box::new(results),
        Err(_) => Box::new(Unusable),
    };
    Some((Database { results, tables }, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::cache::Key;
    use plexure_core::{Binding, Input, NodeId, Storage};

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("plexure-results-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A node `f(x: float) -> returns`.
    fn graph(returns: &str, input: &str) -> Graph {
        let mut g = Graph::new();
        let x = Input {
            name: input.into(),
            ty: "float".into(),
            binding: Binding::Implicit,
            default: None,
            choices: None,
        };
        let f = g.add_node("F", None, vec![x], returns).unwrap();
        g.set_storage(
            f,
            Storage {
                db: true,
                version: Some("1".into()),
                ..Storage::default()
            },
        );
        g
    }

    fn row(table: &Table, graph: &Graph, text: &str) -> Vec<Cell> {
        let key = Key::of(graph, NodeId(0), |_| Some(text)).unwrap();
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
        results.save(&table, &one, &Cell::Int(10)).unwrap();
        results
            .save(&table, &row(&table, &graph, "2"), &Cell::Int(20))
            .unwrap();
        results.save(&table, &one, &Cell::Int(11)).unwrap();
        drop(results);

        let mut results = SqliteResults::open(&path).unwrap();
        results.prepare(&table).unwrap();
        assert_eq!(results.load(&table, &one), Ok(Some(Cell::Int(11))));
        results.clear(&table).unwrap();
        assert_eq!(results.load(&table, &row(&table, &graph, "2")), Ok(None));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_node_without_parameters_has_one_result() {
        let dir = scratch("single");
        let mut graph = graph("str", "x");
        graph.nodes[0].inputs.clear();
        let table = database::table(&graph, NodeId(0), "a.py").unwrap();
        let mut results = SqliteResults::open(&dir.join("r.sqlite3")).unwrap();
        results.prepare(&table).unwrap();
        for text in ["a", "b"] {
            results.save(&table, &[], &Cell::Text(text.into())).unwrap();
        }
        assert_eq!(results.load(&table, &[]), Ok(Some(Cell::Text("b".into()))));
        let count: i64 = results
            .connection
            .query_row(&format!("SELECT count(*) FROM {}", quote(&table.name)), [], |r| {
                r.get(0)
            })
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
        let mut other = graph("int", "x");
        let unfillable = Input {
            name: "y".into(),
            ty: "list".into(),
            binding: Binding::Implicit,
            default: None,
            choices: None,
        };
        other.nodes[0].inputs.push(unfillable);
        let fingerprint = prepare(&mut results, &other).unwrap_err();
        assert!(fingerprint.contains("fingerprint"), "{fingerprint}");
        // Another version has a table of its own.
        other.nodes[0].storage.version = Some("2".into());
        prepare(&mut results, &other).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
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
        std::fs::write(&path, "this is not a database, but long enough to be noticed").unwrap();
        assert!(SqliteResults::open(&path).is_err());
        // Said of the nodes.
        let (database, _) = open(&graph("int", "x"), &dir.join("a.py"), Some(&path)).unwrap();
        let why = database.tables[&NodeId(0)].as_ref().unwrap_err();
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
            locate_in(&script, None, data.clone()).unwrap()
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
        let of_worktree = locate_in(&worktree.join("sub/s.py"), None, data.clone()).unwrap();
        assert_eq!(of_worktree, https);

        // Outside a repository: by the full path. An explicit file wins.
        let outside = dir.join("o.py");
        std::fs::write(&outside, "").unwrap();
        let plain = locate_in(&outside, None, data).unwrap();
        assert_eq!(plain.script, outside.display().to_string());
        let explicit = locate_in(&outside, Some(&dir.join("x.db")), None).unwrap();
        assert_eq!(explicit.path, dir.join("x.db"));
        assert!(locate_in(&outside, None, None).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_data_directory_follows_the_xdg_specification() {
        let path = |data: Option<&str>, home: Option<&str>| {
            directory(data.map(Into::into), home.map(Into::into))
        };
        let expected = |p: &str| Some(PathBuf::from(p));
        assert_eq!(path(Some("/d"), Some("/h")), expected("/d/plexure/db"));
        assert_eq!(
            path(Some("relative"), Some("/h")),
            expected("/h/.local/share/plexure/db")
        );
        assert_eq!(path(None, None), None);
    }
}
