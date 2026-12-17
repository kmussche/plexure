//! What the database of results has, table by table, and what may be done to each:
//! the "Database" panel of the UI and `plexure database`. Which tables there are
//! and how large they are is read by the frontend; what each one is, is decided
//! here from its name and the bookkeeping tables, never from its columns.

use super::{
    AUTO_VERSION, auto_version, encode,
    DISABLED_TABLE, JOBS_TABLE, METADATA_FORMATS, METADATA_TABLES, NOTES_TABLE, RECENT_TABLE, RESULT_TABLES, SCOPES_TABLE, decode,
    folder_name, table_name,
};
use crate::annotations;
use crate::graph::Graph;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// What ends the name of the table of drafts of a table of metadata, see
/// [`annotations::Table::drafts`].
const DRAFTS: &str = "@draft";
/// What follows the name of a table of metadata in the names of the tables it
/// was archived into.
pub const ARCHIVED: &str = "@archived@";

/// What a table of the database is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableKind {
    /// The results of one version of a `persist` node.
    Results,
    /// The saved records of a table of metadata: what users entered.
    Metadata,
    /// What was changed in a table of metadata and not saved.
    Drafts,
    /// Records or drafts put aside by archiving their table.
    Archived,
    /// The recent values of parameters with `keep_recent`, of all scripts.
    Recent,
    /// The bookkeeping of Plexure and of SQLite.
    Internal,
    /// Something else made it; it is left alone.
    Other,
}

impl TableKind {
    /// What it is called, in the plural.
    pub fn title(self) -> &'static str {
        match self {
            Self::Results => "Results",
            Self::Metadata => "Metadata",
            Self::Drafts => "Drafts",
            Self::Archived => "Archived metadata",
            Self::Recent => "Recent values",
            Self::Internal => "Bookkeeping",
            Self::Other => "Other tables",
        }
    }
}

/// How a table stands to the file shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Usage {
    /// The graph shown uses it (or, of bookkeeping, Plexure does).
    Current,
    /// Of another version of a `persist` node of the file shown.
    OtherVersion,
    /// Of another script, which shares the database.
    OtherScript,
    /// Of the file shown, but of nothing it has now.
    Unused,
}

impl Usage {
    pub fn text(self) -> &'static str {
        match self {
            Self::Current => "in use",
            Self::OtherVersion => "other version",
            Self::OtherScript => "other script",
            Self::Unused => "not used",
        }
    }
}

/// What can be done to a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableAction {
    /// Delete it, with the files of its results.
    Drop,
    /// Put the records of a table of metadata, and its drafts, aside, see
    /// [`crate::Results::archive_table`].
    Archive,
    /// Make a table of metadata fit its model, see
    /// [`crate::Results::migrate_table`].
    Migrate,
    /// Delete the rows of other versions of the code from the table of a node
    /// with `version="auto"`, with their files.
    Prune,
}

/// One table of the database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableEntry {
    pub name: String,
    pub kind: TableKind,
    /// The script it is of, as its name says.
    pub script: Option<String>,
    /// The node of a table of results, the model of one of metadata.
    pub node: Option<String>,
    /// The version of the node of a table of results.
    pub version: Option<String>,
    pub rows: u64,
    /// What the files of its results take in the data storage; `None` if it has
    /// no folder there.
    pub bytes: Option<u64>,
    pub usage: Usage,
    /// Whether it may have rows of other versions of the code, see
    /// [`TableAction::Prune`].
    #[serde(default)]
    pub prunable: bool,
}

impl TableEntry {
    /// What may be done to it.
    pub fn actions(&self) -> Vec<TableAction> {
        use TableAction::{Archive, Drop, Migrate, Prune};
        match (self.kind, self.usage) {
            // That is what clearing the node does.
            (TableKind::Results, Usage::Current) if self.prunable => vec![Prune],
            (TableKind::Results, Usage::Current) => Vec::new(),
            (TableKind::Results | TableKind::Archived, _) => vec![Drop],
            (TableKind::Metadata, Usage::Current) => vec![Migrate, Archive],
            (TableKind::Metadata, _) => vec![Archive],
            _ => Vec::new(),
        }
    }

    /// Whether it holds records users entered, which deleting it says.
    pub fn holds_records(&self) -> bool {
        self.kind == TableKind::Archived
    }

    /// Why `action` cannot be done to it, if it cannot.
    pub fn refusal(&self, action: TableAction) -> Option<String> {
        use TableAction::{Archive, Drop, Migrate, Prune};
        if self.actions().contains(&action) {
            return None;
        }
        let why = match (action, self.kind) {
            (Drop, TableKind::Results) => {
                "it is the table of a node of the file shown: clear the stored results of the \
                 node instead"
            }
            (Drop, TableKind::Metadata | TableKind::Drafts) => {
                "what users entered is not deleted: archive the table of metadata, then its \
                 archived copy can be deleted"
            }
            (Drop, _) => "only tables of results and archived records can be deleted",
            (Archive, TableKind::Drafts) => "drafts are archived with their table",
            (Archive, _) => "only tables of metadata can be archived",
            (Migrate, TableKind::Metadata) => {
                "only the tables of metadata of the file shown can be migrated"
            }
            (Migrate, _) => "only tables of metadata can be migrated",
            (Prune, _) => {
                "only the table of a node with `version=\"auto\"` of the file shown has outdated \
                 rows to delete"
            }
        };
        Some(why.to_owned())
    }
}

/// Everything the database of the file shown has.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    /// The database file.
    pub path: String,
    /// The data storage, where the files of results are.
    pub data: Option<String>,
    /// What the database file takes, with its write-ahead log.
    pub bytes: u64,
    /// Ordered by kind, then name.
    pub tables: Vec<TableEntry>,
    /// Whether whoever asked may change it (not so in the web UI for those who
    /// may not change the root, as it holds the tables of other scripts).
    pub may_change: bool,
}

/// What the bookkeeping tables of the database say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bookkeeping {
    /// The tables of results (those with a fingerprint).
    pub results: BTreeSet<String>,
    /// The tables of metadata (those with a definition).
    pub metadata: BTreeSet<String>,
}

/// The tables a graph uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// What its script is called in the names of tables.
    pub script: String,
    /// The tables of its `persist` nodes.
    pub results: BTreeSet<String>,
    /// The names of its `persist` nodes.
    pub nodes: BTreeSet<String>,
    /// The tables of its metadata, with the model of each.
    pub metadata: BTreeMap<String, String>,
    /// The tables of its nodes with `version="auto"`: the column of the version
    /// and what rows of the code as it is have there.
    pub prunable: BTreeMap<String, (String, String)>,
}

impl Shown {
    /// Those of `graph`, of the script called `script` (see [`super::table`]).
    pub fn of(graph: &Graph, script: &str) -> Self {
        let mut shown = Self {
            script: script.to_owned(),
            ..Self::default()
        };
        for node in graph.nodes().iter().filter(|n| n.storage.persist) {
            shown.nodes.insert(node.name.clone());
            // Also where the table cannot be used: it is still the node's.
            match node.storage.version.as_deref() {
                Some(AUTO_VERSION) => {
                    let table = super::table(graph, node.id, script);
                    let version = auto_version(graph, node.id);
                    if let (Ok(table), Ok(version)) = (table, version) {
                        let column = format!("v:{}", encode(&node.name));
                        shown.prunable.insert(table.name.clone(), (column, version));
                        shown.results.insert(table.name);
                    }
                }
                Some(version) => {
                    shown
                        .results
                        .insert(table_name(script, &node.name, version));
                }
                None => {}
            }
        }
        for metadata in graph.metadata() {
            let name = annotations::table_name(script, &metadata.name);
            shown.metadata.insert(name, metadata.name.clone());
        }
        shown
    }

    /// Whether it uses the table `name`.
    pub fn uses(&self, name: &str) -> bool {
        let metadata = |name: &str| self.metadata.contains_key(name);
        self.results.contains(name)
            || metadata(name)
            || name.strip_suffix(DRAFTS).is_some_and(metadata)
    }
}

/// The parts of a name separated by `@`, decoded.
fn parts(name: &str) -> Option<Vec<String>> {
    name.split('@').map(decode).collect()
}

/// The script and model of the name of a table of metadata.
fn of_metadata(name: &str) -> Option<(String, String)> {
    match parts(name)?.as_slice() {
        [script, metadata, model] if metadata == "metadata" => {
            Some((script.clone(), model.clone()))
        }
        _ => None,
    }
}

/// What the table `name` is, by its name and `known`, and how it stands to the
/// graph `shown` (`None` if no file is shown); without its rows and size.
pub fn classify(name: &str, known: &Bookkeeping, shown: Option<&Shown>) -> TableEntry {
    let mut entry = TableEntry {
        name: name.to_owned(),
        kind: TableKind::Other,
        script: None,
        node: None,
        version: None,
        rows: 0,
        bytes: None,
        usage: Usage::Unused,
        prunable: false,
    };
    // How a table which the graph shown does not use stands to it.
    let other = |script: Option<&String>| match (shown, script) {
        (Some(shown), Some(script)) if shown.script != *script => Usage::OtherScript,
        (None, _) => Usage::OtherScript,
        _ => Usage::Unused,
    };
    let bookkeeping = [
        RESULT_TABLES,
        METADATA_TABLES,
        METADATA_FORMATS,
        JOBS_TABLE,
        SCOPES_TABLE,
        DISABLED_TABLE,
        NOTES_TABLE,
    ];
    if name.starts_with("sqlite_") || bookkeeping.contains(&name) {
        entry.kind = TableKind::Internal;
        entry.usage = Usage::Current;
    } else if name == RECENT_TABLE {
        entry.kind = TableKind::Recent;
        entry.usage = Usage::Current;
    } else if known.results.contains(name) {
        entry.kind = TableKind::Results;
        if let Some([script, node, version]) = parts(name).as_deref() {
            entry.script = Some(script.clone());
            entry.node = Some(node.clone());
            entry.version = Some(version.clone());
        }
        entry.prunable = shown.is_some_and(|shown| shown.prunable.contains_key(name));
        entry.usage = match shown {
            Some(shown) if shown.results.contains(name) => Usage::Current,
            Some(shown)
                if entry.script.as_ref() == Some(&shown.script)
                    && entry.node.as_ref().is_some_and(|n| shown.nodes.contains(n)) =>
            {
                Usage::OtherVersion
            }
            _ => other(entry.script.as_ref()),
        };
    } else {
        let drafts = name
            .strip_suffix(DRAFTS)
            .filter(|base| known.metadata.contains(*base));
        let archived = name
            .split_once(ARCHIVED)
            .map(|(base, _)| base)
            .filter(|base| of_metadata(base).is_some());
        let (kind, base) = if known.metadata.contains(name) {
            (TableKind::Metadata, name)
        } else if let Some(base) = drafts {
            (TableKind::Drafts, base)
        } else if let Some(base) = archived {
            (TableKind::Archived, base)
        } else {
            return entry;
        };
        entry.kind = kind;
        if let Some((script, model)) = of_metadata(base) {
            entry.script = Some(script);
            entry.node = Some(model);
        }
        let current = kind != TableKind::Archived
            && shown.is_some_and(|shown| shown.metadata.contains_key(base));
        entry.usage = if current {
            Usage::Current
        } else {
            other(entry.script.as_ref())
        };
    }
    entry
}

/// The folder of the data storage the files of the table of results `name` go
/// into, see [`super::Table::folder`].
pub fn folder_of(name: &str) -> Option<String> {
    match parts(name)?.as_slice() {
        [_, node, version] => Some(folder_name(&format!("{node}@{version}"), name)),
        _ => None,
    }
}

/// Why `action` cannot be done to `entry`: it is not one for it, or one of
/// `others`, the files a session keeps besides the one shown, uses it.
pub fn check(entry: &TableEntry, action: TableAction, others: &[Shown]) -> Result<(), String> {
    if let Some(why) = entry.refusal(action) {
        return Err(why);
    }
    match others.iter().find(|other| other.uses(&entry.name)) {
        Some(other) => Err(format!(
            "`{}`, which this session keeps open, uses it: shut it down first",
            other.script
        )),
        None => Ok(()),
    }
}

/// E.g. `512 B`, `3.4 kB` or `12.0 MB` (of 1024 bytes and so on).
pub fn size_text(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "kB", "MB", "GB"] {
        if value < 1024.0 || unit == "GB" {
            return if unit == "B" {
                format!("{bytes} B")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.0;
    }
    unreachable!()
}

/// What the UI asks of the database of the file shown: what it has, after doing
/// `change` if there is one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseQuery {
    pub change: Option<TableChange>,
}

/// Something done to a table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableChange {
    pub action: TableAction,
    pub table: String,
}

/// The answer to a [`DatabaseQuery`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseReply {
    pub query: DatabaseQuery,
    /// What the database has, after the change.
    pub inventory: Result<Inventory, String>,
    /// What the change did, or why it was not done.
    pub outcome: Option<Result<String, String>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{GraphBuilder, Metadata, Storage};

    fn known() -> Bookkeeping {
        Bookkeeping {
            results: [
                "a.py@f@2",
                "a.py@f@1",
                "a.py@gone@1",
                "b.py@f@1",
                "a.py@metadata@3",
            ]
            .map(str::to_owned)
            .into(),
            metadata: ["a.py@metadata@%42ox", "b.py@metadata@%42ox"]
                .map(str::to_owned)
                .into(),
        }
    }

    /// `a.py` with the node `f` of version 2 and the model `Box`.
    fn shown() -> Shown {
        let mut g = GraphBuilder::new();
        let f = g.add_node("f", None, Vec::new(), "int").unwrap();
        g.nodes[f.0].storage = Storage {
            persist: true,
            version: Some("2".into()),
            ..Storage::default()
        };
        g.push_table(Metadata::new("Box", Vec::new(), true));
        Shown::of(&g.build().unwrap(), "a.py")
    }

    fn of(name: &str) -> (TableKind, Usage) {
        let entry = classify(name, &known(), Some(&shown()));
        (entry.kind, entry.usage)
    }

    #[test]
    fn tables_are_told_apart_by_name_and_bookkeeping() {
        use TableKind::*;
        use Usage::*;
        assert_eq!(of("a.py@f@2"), (Results, Current));
        assert_eq!(of("a.py@f@1"), (Results, OtherVersion));
        assert_eq!(of("a.py@gone@1"), (Results, Unused));
        assert_eq!(of("b.py@f@1"), (Results, OtherScript));
        // A node called `metadata` has a table of results like any other.
        assert_eq!(of("a.py@metadata@3"), (Results, Unused));
        assert_eq!(of("a.py@metadata@%42ox"), (Metadata, Current));
        assert_eq!(of("a.py@metadata@%42ox@draft"), (Drafts, Current));
        assert_eq!(of("b.py@metadata@%42ox"), (Metadata, OtherScript));
        assert_eq!(of("b.py@metadata@%42ox@draft"), (Drafts, OtherScript));
        let archived = "a.py@metadata@%42ox@archived@20260101T000000";
        assert_eq!(of(archived), (Archived, Unused));
        let drafts = "b.py@metadata@%42ox@archived@draft@20260101T000000-2";
        assert_eq!(of(drafts), (Archived, OtherScript));
        assert_eq!(of("plexure_recent"), (Recent, Current));
        for internal in [
            "plexure_tables",
            "plexure_metadata",
            "plexure_jobs",
            "plexure_scopes",
            "plexure_disabled",
            "plexure_notes",
            "sqlite_sequence",
        ] {
            assert_eq!(of(internal), (Internal, Current));
        }
        // Not Plexure's, though it looks like it.
        for other in [
            "a.py@f@3",
            "mine",
            "a.py@metadata@%42ox@other",
            "x@archived@1",
        ] {
            assert_eq!(of(other), (Other, Unused), "{other}");
        }
        let entry = classify("a.py@metadata@%42ox", &known(), Some(&shown()));
        assert_eq!(entry.node.as_deref(), Some("Box"));
        let entry = classify("b.py@f@1", &known(), None);
        assert_eq!(
            (
                entry.script.as_deref(),
                entry.node.as_deref(),
                entry.version.as_deref()
            ),
            (Some("b.py"), Some("f"), Some("1"))
        );
        assert_eq!(entry.usage, OtherScript);
    }

    #[test]
    fn only_results_not_in_use_and_archived_records_are_deleted() {
        use TableAction::*;
        let entry = |name: &str| classify(name, &known(), Some(&shown()));
        assert_eq!(entry("a.py@f@1").actions(), [Drop]);
        assert_eq!(entry("b.py@f@1").actions(), [Drop]);
        assert!(entry("a.py@f@2").actions().is_empty());
        assert!(entry("a.py@f@2").refusal(Drop).unwrap().contains("clear"));
        assert_eq!(entry("a.py@metadata@%42ox").actions(), [Migrate, Archive]);
        assert_eq!(entry("b.py@metadata@%42ox").actions(), [Archive]);
        let metadata = entry("a.py@metadata@%42ox");
        assert!(metadata.refusal(Drop).unwrap().contains("archive"));
        assert!(entry("a.py@metadata@%42ox@draft").actions().is_empty());
        let archived = entry("a.py@metadata@%42ox@archived@20260101T000000");
        assert_eq!(archived.actions(), [Drop]);
        assert!(archived.holds_records() && !entry("a.py@f@1").holds_records());
        for name in ["plexure_tables", "plexure_recent", "mine"] {
            assert!(entry(name).actions().is_empty(), "{name}");
            assert!(check(&entry(name), Drop, &[]).is_err());
        }
        // Nor what another file which the session keeps uses.
        let mut b = shown();
        b.script = "b.py".into();
        b.results = ["b.py@f@1".to_owned()].into();
        assert!(check(&entry("b.py@f@1"), Drop, &[]).is_ok());
        let kept = check(&entry("b.py@f@1"), Drop, &[b]).unwrap_err();
        assert!(kept.contains("b.py"), "{kept}");
    }

    #[test]
    fn names_say_the_folder_of_the_files() {
        let mut g = GraphBuilder::new();
        let f = g
            .add_node("Fit@x", None, Vec::new(), "numpy.ndarray")
            .unwrap();
        g.nodes[f.0].storage = Storage {
            persist: true,
            version: Some("1.0".into()),
            ..Storage::default()
        };
        g.nodes[f.0].stored_as = Some(crate::graph::ResultKind::Array);
        let table = super::super::table(&g.build().unwrap(), f, "src/My.py").unwrap();
        assert_eq!(folder_of(&table.name), Some(table.folder));
        assert_eq!(folder_of("plexure_tables"), None);
        assert_eq!(decode("%4dy%40"), Some("My@".into()));
        assert_eq!(decode("%4"), None);
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1536), "1.5 kB");
        assert_eq!(size_text(3 << 20), "3.0 MB");
        assert_eq!(size_text(5 << 40), "5120.0 GB");
    }
}
