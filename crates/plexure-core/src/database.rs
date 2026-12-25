//! Results kept in a database for nodes with `persist`: which table a node has, what
//! its rows hold, why there may be none, and which file it is. Reading and writing
//! it is for the frontend (see [`Results`]).
//!
//! Primitive results are values in the rows. The others (see [`ResultKind`]) are
//! turned into bytes by the Python worker, which writes most of them into files
//! of the data storage, a directory beside the database; the rows then name the
//! files.

use crate::annotations;
use crate::cache::{Key, TrackedData, Value};
use crate::graph::Query;
use crate::graph::{
    Binding, BranchSource, Conditional, Graph, MetadataId, Node, NodeId, ParamId, ParamKey,
    PersistMode, ResultKind,
};
use crate::protocol::{Files, QueryData};
use crate::table;
use crate::value::{Choices, ValueType};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Debug;
use std::path::PathBuf;

mod inventory;

pub use inventory::{
    ARCHIVED, Bookkeeping, DatabaseQuery, DatabaseReply, Inventory, Shown, TableAction,
    TableChange, TableEntry, TableKind, Usage, check, classify, folder_of, size_text,
};

/// The table which has the fingerprint of every table of results.
pub const RESULT_TABLES: &str = "plexure_tables";
/// The table which says what each table of metadata was made for.
pub const METADATA_TABLES: &str = "plexure_metadata";
/// The table which says what format the tables of metadata are.
pub const METADATA_FORMATS: &str = "plexure_metadata_format";
/// The table of the values used for parameters with `keep_recent`.
pub const RECENT_TABLE: &str = "plexure_recent";
/// The table of the jobs saved with a script (see [`crate::job`]).
pub const JOBS_TABLE: &str = "plexure_jobs";
/// The table of the scopes of a script (see [`crate::scopes`]).
pub const SCOPES_TABLE: &str = "plexure_scopes";

/// The table of the notes written on results (see [`crate::journal`]).
pub const NOTES_TABLE: &str = "plexure_notes";

/// The table of the nodes switched off of each script; no results.
pub const DISABLED_TABLE: &str = "plexure_disabled";

/// A value as the database holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Int(i64),
    Real(f64),
    Text(String),
    /// Of a column which only counts for some choices of conditional bindings,
    /// the others: nothing.
    Null,
}

/// The declared type of a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColumnType {
    Integer,
    Real,
    Text,
}

impl ColumnType {
    pub fn sql(self) -> &'static str {
        match self {
            Self::Integer => "INTEGER",
            Self::Real => "REAL",
            Self::Text => "TEXT",
        }
    }

    pub(crate) fn of(ty: ValueType) -> Self {
        match ty {
            ValueType::Float => Self::Real,
            ValueType::Int | ValueType::Bool => Self::Integer,
            ValueType::Str | ValueType::Path => Self::Text,
        }
    }
}

/// A result as the database has it.
#[derive(Clone, Debug, PartialEq)]
pub enum Stored {
    /// A primitive one.
    Value(Cell),
    /// A file, by its path relative to the data storage.
    File(String),
    /// An array in the row, as the bytes of an NPY file in base64.
    Npy(String),
    /// Structured data in the row, as JSON.
    Json(String),
}

/// What the results of a table are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultType {
    Value(ValueType),
    /// One of [`ResultKind`]: each row says in which form it holds one.
    Object,
}

/// The name of the Polars data type of `ty`.
pub(crate) fn dtype(ty: ValueType) -> &'static str {
    match ty {
        ValueType::Float => "Float64",
        ValueType::Int => "Int64",
        ValueType::Bool => "Boolean",
        ValueType::Str | ValueType::Path => "String",
    }
}

/// What the database holds for `value` of the parameter `label`.
pub(crate) fn cell_of(
    value: &Value,
    choices: Option<&Choices>,
    label: &str,
) -> Result<Cell, String> {
    Ok(match value {
        Value::Float(bits) => match f64::from_bits(*bits) {
            number if number.is_nan() => return Err(format!("`{label}` is NaN")),
            number => Cell::Real(number),
        },
        Value::Int(digits) => Cell::Int(
            digits
                .parse()
                .map_err(|_| format!("`{label}` does not fit in 64 bits"))?,
        ),
        Value::Bool(value) => Cell::Int((*value).into()),
        Value::Str(text) => Cell::Text(text.clone()),
        Value::Choice(indices) => {
            let choices = choices.ok_or_else(|| format!("`{label}` has no choices"))?;
            Cell::Text(choices.text(indices))
        }
    })
}

/// A cell of type `ty` as the worker is given it.
pub(crate) fn json_of(ty: ValueType, cell: &Cell) -> Result<Json, String> {
    // Checks the type.
    let text = typed_text(ty, cell)?;
    Ok(match (ty, cell) {
        (_, Cell::Null) => Json::Null,
        (ValueType::Bool, Cell::Int(number)) => Json::Bool(*number == 1),
        (_, Cell::Int(number)) => json!(number),
        // JSON has no infinity.
        (_, Cell::Real(number)) if number.is_finite() => json!(number),
        (_, Cell::Real(_) | Cell::Text(_)) => Json::String(text),
    })
}

/// A column which says what a result is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub ty: ColumnType,
    /// Whether it may be empty (a [`Cell::Null`]): what it says is not part of
    /// every result, as the choices of conditional bindings leave it out.
    pub optional: bool,
}

/// The column of the result.
pub const RESULT: &str = "result";
/// Of a table of [`ResultType::Object`], the column which says what is in the
/// column of the result: `file`, `npy` or `json`.
pub const FORMAT: &str = "format";

/// The column of [`Table::files`], as JSON.
pub const FILES: &str = "files";

/// What fills a column of a [`Table`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    /// The value of a parameter.
    Parameter {
        key: ParamKey,
        label: String,
        choices: Option<Choices>,
    },
    /// The version of a node upstream, which is the same for all rows.
    Version(String),
    /// The digest of the data of a queried node or of a table of metadata.
    Data(TrackedData),
}

/// A column of the stored results as a data frame has them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// Its name in the data frame.
    pub name: String,
    /// Its column in the table.
    pub column: String,
    pub ty: ValueType,
}

impl Field {
    /// Name of the Polars data type.
    pub fn dtype(&self) -> &'static str {
        dtype(self.ty)
    }

    /// A cell of it as a table shows it; `Err` if it holds something else.
    pub fn text(&self, cell: &Cell) -> Result<String, String> {
        typed_text(self.ty, cell)
    }
}

fn typed_text(ty: ValueType, cell: &Cell) -> Result<String, String> {
    Ok(match (ty, cell) {
        (_, Cell::Null) => String::new(),
        (ValueType::Float, Cell::Real(number)) => format!("{number:?}"),
        (ValueType::Int, Cell::Int(number)) => number.to_string(),
        (ValueType::Bool, Cell::Int(number @ (0 | 1))) => (*number == 1).to_string(),
        (ValueType::Str | ValueType::Path, Cell::Text(text)) => text.clone(),
        _ => return Err("a stored result is not of the annotated type".into()),
    })
}

/// `names`, in order, with a number added to those which were there already.
pub(crate) fn unique_names(taken: &mut HashSet<String>, name: String) -> String {
    let mut unique = name.clone();
    let mut number = 1;
    while !taken.insert(unique.clone()) {
        number += 1;
        unique = format!("{name}_{number}");
    }
    unique
}

/// What the digest of a result starts with which is like no other.
pub const UNIQUE: &str = "unique:";

/// The table of one version of a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub name: String,
    /// Those which a result is found by.
    pub columns: Vec<Column>,
    sources: Vec<Source>,
    /// The type of the results.
    pub result: ResultType,
    /// Whether its rows say which files the runs read (`plexure.track_file`), as
    /// those of an automatic version do.
    pub files: bool,
    /// The directory of the data storage its files are in.
    pub folder: String,
    /// What the node and everything upstream of it are made of.
    pub fingerprint: String,
    /// The columns of the stored results seen as a data frame: parameters,
    /// versions and the result. Empty if they cannot be seen as one, as they
    /// are not primitive.
    pub fields: Vec<Field>,
}

impl Table {
    /// The columns which hold a result, with the SQL type of each.
    pub fn result_columns(&self) -> Vec<(&'static str, &'static str)> {
        let mut columns = match self.result {
            ResultType::Value(ty) => vec![(RESULT, ColumnType::of(ty).sql())],
            // Declared so that a blob and a text are each kept as they are.
            ResultType::Object => vec![(FORMAT, "TEXT"), (RESULT, "BLOB")],
        };
        if self.files {
            columns.push((FILES, "TEXT"));
        }
        columns
    }

    /// The values of [`Self::columns`] for `key`; why such a result cannot be
    /// stored otherwise.
    pub fn row(&self, key: &Key) -> Result<Vec<Cell>, String> {
        let values: BTreeMap<ParamKey, &Value> = key
            .params
            .iter()
            .map(|(param, value)| (*param, value))
            .collect();
        self.sources
            .iter()
            .zip(&self.columns)
            .map(|(source, column)| {
                let (param, label, choices) = match source {
                    Source::Version(version) => return Ok(Cell::Text(version.clone())),
                    Source::Data(of) => {
                        return match key.data.iter().find(|(n, _)| n == of) {
                            // Nothing is found by it again.
                            Some((TrackedData::Value { .. }, digest))
                                if digest.starts_with(UNIQUE) =>
                            {
                                Err("a node upstream which is tracked by value returned \
                                     what cannot be compared"
                                    .into())
                            }
                            Some((_, digest)) => Ok(Cell::Text(digest.clone())),
                            None if column.optional => Ok(Cell::Null),
                            None => Err("a query has no data".into()),
                        };
                    }
                    Source::Parameter {
                        key,
                        label,
                        choices,
                    } => (key, label, choices),
                };
                match values.get(param) {
                    Some(value) => cell_of(value, choices.as_ref(), label),
                    None if column.optional => Ok(Cell::Null),
                    None => Err(format!("`{label}` has no value")),
                }
            })
            .collect()
    }

    /// The columns the parameters upstream are in, with the parameter of each.
    pub fn parameter_columns(&self) -> impl Iterator<Item = (&str, ParamKey)> {
        let columns = self.columns.iter().zip(&self.sources);
        columns.filter_map(|(column, source)| match source {
            Source::Parameter { key, .. } => Some((column.name.as_str(), *key)),
            Source::Version(_) | Source::Data(_) => None,
        })
    }

    /// Whether a row with these [`Self::columns`] is one the node would not
    /// compute now: of other versions upstream, or of other data than `digests`
    /// says the queried nodes have.
    pub fn outdated(&self, row: &[Cell], digests: &BTreeMap<NodeId, String>) -> bool {
        self.sources.iter().zip(row).any(|(source, cell)| {
            let now = match source {
                Source::Parameter { .. } => None,
                Source::Version(version) => Some(version),
                Source::Data(TrackedData::Query(node)) => digests.get(node),
                // Those of the current values cannot be told by.
                // Not columns: who gives a version says when results change.
                Source::Data(
                    TrackedData::Table { .. } | TrackedData::File(_) | TrackedData::Value { .. },
                ) => None,
            };
            *cell != Cell::Null && now.is_some_and(|now| *cell != Cell::Text(now.clone()))
        })
    }

    /// `rows` of [`Self::fields`], as the worker is given them.
    pub fn data(&self, rows: &[Vec<Cell>]) -> Result<QueryData, String> {
        let columns = self.fields.iter().map(|f| table::Column {
            name: f.name.clone(),
            dtype: f.dtype().to_owned(),
        });
        let values = self.fields.iter().enumerate().map(|(i, field)| {
            let values = rows.iter().map(|row| {
                let cell = row.get(i).ok_or("a stored result cannot be read")?;
                json_of(field.ty, cell)
            });
            values.collect::<Result<Vec<_>, String>>()
        });
        Ok(QueryData {
            columns: columns.collect(),
            values: values.collect::<Result<_, _>>()?,
        })
    }

    /// What to store for a result the worker says is `text`.
    pub fn cell(&self, text: &str) -> Result<Cell, String> {
        let wrong = || format!("the result `{text}` cannot be stored");
        let ResultType::Value(ty) = self.result else {
            return Err(wrong());
        };
        Ok(match ty {
            ValueType::Float => match text.parse::<f64>().map_err(|_| wrong())? {
                number if number.is_nan() => return Err("the result is NaN".into()),
                number => Cell::Real(number),
            },
            ValueType::Int => Cell::Int(
                text.parse()
                    .map_err(|_| "the result does not fit in 64 bits")?,
            ),
            ValueType::Bool => Cell::Int((text == "true").into()),
            ValueType::Str | ValueType::Path => Cell::Text(text.into()),
        })
    }

    /// A stored result as the worker converts it back.
    pub fn text(&self, cell: &Cell) -> Result<String, String> {
        let ResultType::Value(ty) = self.result else {
            return Err("a stored result is not of the annotated type".into());
        };
        typed_text(ty, cell)
    }
}

/// Where results are kept, as the frontend has it.
pub trait Results: Debug + Send {
    /// The result stored for `row` (see [`Table::row`]), with the files it was
    /// computed from if [`Table::files`].
    fn load(&mut self, table: &Table, row: &[Cell]) -> Result<Option<(Stored, Files)>, String>;
    /// Stores a result, replacing what there was for `row`, whose files are
    /// removed.
    fn save(
        &mut self,
        table: &Table,
        row: &[Cell],
        result: &Stored,
        files: &Files,
    ) -> Result<(), String>;
    /// Removes the files of a result which is not to be stored.
    fn discard(&mut self, table: &Table, result: &Stored);
    /// Removes all rows, and their files.
    fn clear(&mut self, table: &Table) -> Result<(), String>;
    /// Drops the table of the name of `table`, which no longer fits (see
    /// [`Database::mismatched`]), with the files its rows name as far as
    /// [`parts`] allows them for `table`, and makes it again as `table` is.
    /// Returns how many rows were removed.
    fn replace(&mut self, _: &Table) -> Result<u64, String> {
        Err("there is no database".into())
    }
    /// How many rows there are.
    fn count(&mut self, table: &Table) -> Result<u64, String>;
    /// All saved records of a table, in the order of their ids.
    fn annotations(&mut self, table: &annotations::Table) -> Result<Vec<annotations::Row>, String>;
    /// What the user changed and did not save, in the order it was made.
    fn drafts(&mut self, table: &annotations::Table) -> Result<Vec<annotations::Draft>, String>;
    /// Adds `draft` (with the id `0`) or replaces the one with its id; returns
    /// its id. A new one gets one no draft had before.
    fn put_draft(
        &mut self,
        table: &annotations::Table,
        draft: &annotations::Draft,
    ) -> Result<i64, String>;
    fn remove_draft(&mut self, table: &annotations::Table, id: i64) -> Result<(), String>;
    /// Makes the drafts what the table has, in one step, and returns the records
    /// it has now. Nothing happens if that fails.
    fn save_drafts(&mut self, table: &annotations::Table) -> Result<Vec<annotations::Row>, String>;
    /// Drops all drafts.
    fn revert_drafts(&mut self, table: &annotations::Table) -> Result<(), String>;
    /// Checks that the database has what `table` needs, as when it was opened.
    fn prepare_table(&mut self, _: &annotations::Table) -> Result<(), String> {
        Ok(())
    }
    /// Makes the tables the database has for a model which has other fields
    /// those `table` has; says what was done.
    fn migrate_table(&mut self, _: &annotations::Table) -> Result<String, String> {
        Err("there is no database".into())
    }
    /// Puts the tables the database has for a model aside; says where they are.
    fn archive_table(&mut self, _: &annotations::Table) -> Result<String, String> {
        Err("there is no database".into())
    }
    /// The names of the tables of metadata the database has records for.
    fn stored_tables(&mut self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    /// Rows of a table with [`Table::fields`], in the order of those. They are
    /// sorted by the field `sort` names (descending if so), then by what they
    /// are found by.
    fn read(
        &mut self,
        table: &Table,
        sort: Option<(usize, bool)>,
        offset: u64,
        limit: Option<u64>,
    ) -> Result<Vec<Vec<Cell>>, String>;
    /// Of the rows [`Self::read`] gives, what they are found by: the values of
    /// [`Table::columns`].
    fn read_keys(
        &mut self,
        table: &Table,
        sort: Option<(usize, bool)>,
        offset: u64,
        limit: Option<u64>,
    ) -> Result<Vec<Vec<Cell>>, String>;
}

/// The database of a loaded file.
#[derive(Debug)]
pub struct Database {
    pub results: Box<dyn Results>,
    /// The tables of the `persist` nodes, or why one keeps nothing.
    pub tables: BTreeMap<NodeId, Result<Table, String>>,
    /// Of the nodes which keep nothing as the table the database has for them
    /// no longer fits (other columns, another fingerprint), the table as the
    /// graph wants it: clearing them makes it (see [`Results::replace`]).
    pub mismatched: BTreeMap<NodeId, Mismatched>,
    /// The tables of metadata, or why one cannot be used.
    pub annotations: BTreeMap<MetadataId, Result<annotations::Table, String>>,
    /// Of those which cannot be used, what the model needs, so that what is in
    /// the database can be migrated or put aside.
    pub disabled: BTreeMap<MetadataId, annotations::Table>,
    /// The data storage, for tables of [`ResultType::Object`].
    pub data: Option<PathBuf>,
}

/// A table of the database which no longer fits the graph, see
/// [`Database::mismatched`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatched {
    /// What it is to be.
    pub table: Table,
    /// How many rows the one there has.
    pub rows: u64,
}

/// Why `persist` cannot be given `mode` for a node returning `returns`, stored as
/// `stored_as`; `image` if it has `@image`.
pub fn check_mode(
    returns: &str,
    stored_as: Option<ResultKind>,
    image: bool,
    mode: PersistMode,
) -> Result<(), String> {
    use PersistMode::{Auto, Compress, File, Inline};
    let (what, allowed): (&str, &[PersistMode]) = if ValueType::from_annotation(returns).is_some() {
        ("a float, int, bool, str or pathlib.Path", &[Auto, Inline])
    } else {
        match stored_as {
            Some(ResultKind::Frame) => ("a data frame", &[Auto, File]),
            Some(ResultKind::Picture) => ("an image", &[Auto, File, Compress]),
            Some(ResultKind::Array) if image => ("an image", &[Auto, File, Compress]),
            // Arrays, structured data, and what cannot be stored anyway, which
            // is said of the node.
            _ => return Ok(()),
        }
    };
    if allowed.contains(&mode) {
        return Ok(());
    }
    let name = match mode {
        Auto => "True",
        File => "\"file\"",
        Inline => "\"inline\"",
        Compress => "\"compress\"",
    };
    Err(format!("persist={name} cannot be used for {what}"))
}

/// Tells data apart: the same for the same columns and values.
pub fn digest(data: &QueryData) -> String {
    let text = serde_json::to_string(data).expect("data is serializable");
    format!("{:016x}", hash(&text))
}

/// A part of the name of a table or column: SQLite ignores the case of those, and
/// `@` separates parts.
pub(crate) fn encode(part: &str) -> String {
    part.chars()
        .map(|c| match c {
            'A'..='Z' | '%' | '@' => format!("%{:02x}", u32::from(c)),
            _ => c.to_string(),
        })
        .collect()
}

/// The first of `names` which is there more than once.
fn repeated<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut seen = HashSet::new();
    names.into_iter().find(|name| !seen.insert(*name))
}

/// The table of `node`, a `persist` node of the script at `script` (in its repository,
/// or its full path); `Err` says why it has none.
///
/// Where inputs are bound conditionally it is made of what any choice can make a
/// result of (the columns), and what the choices are (the fingerprint); a column
/// which only some choices have is empty where the choice leaves it out
/// ([`Column::optional`]).
pub fn table(graph: &Graph, id: NodeId, script: &str) -> Result<Table, String> {
    // Which parameters count depends on the choice, so the table is of those of
    // all.
    let always = graph.no_branches();
    let graph = &graph.all_branches();
    let node = graph.node(id).ok_or("there is no such node")?;
    let version = node.storage.version.as_deref().ok_or("it has no version")?;
    let result = match (ValueType::from_annotation(&node.returns), node.stored_as) {
        (Some(ty), _) => ResultType::Value(ty),
        (None, Some(_)) => ResultType::Object,
        (None, None) => {
            return Err(format!(
                "the return annotation is `{}`, which is not a type that can be stored",
                node.returns
            ));
        }
    };
    // What is behind a node tracked by value counts by that.
    let upstream: Vec<_> = graph
        .key_nodes(id)
        .into_iter()
        .filter(|&n| n != id)
        .filter_map(|n| graph.node(n))
        .collect();
    let queried: Vec<_> = graph
        .history_set(id)
        .into_iter()
        .filter_map(|n| graph.node(n))
        .collect();
    let params = graph.key_parameters(id);
    for &key in params {
        if let ParamKey::Explicit { parameter } = key
            && graph.parameter(parameter).is_some_and(|p| p.name.is_none())
        {
            return Err(format!(
                "`{}` upstream has no name: give it one with Parameter[type](name)",
                graph.parameter_label(key)
            ));
        }
    }
    let labels: Vec<String> = params.iter().map(|&k| graph.parameter_label(k)).collect();
    if let Some(name) = repeated(labels.iter().map(String::as_str)) {
        return Err(format!("two parameters upstream are named `{name}`"));
    }

    // One table for all versions of the code, with the version in a column.
    let auto = (version == AUTO_VERSION)
        .then(|| auto_version(graph, id))
        .transpose()?;
    let mut made_of = made_of(graph, &upstream, node)?;
    // The library which wrote the stored files reads them; only said when it is
    // not Polars, so that other fingerprints stay as they were.
    if table::OTHER_DATAFRAMES.contains(&node.returns.as_str()) {
        for entry in made_of.iter_mut().filter(|e| e["node"] == node.name.as_str()) {
            entry["returns"] = Json::String(node.returns.clone());
        }
    }

    // In the order of the fingerprint.
    let mut nodes: Vec<_> = upstream.iter().copied().chain([node]).collect();
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    let mut columns = Vec::new();
    let mut sources = Vec::new();
    let mut fields = Vec::new();
    let mut taken = HashSet::from([RESULT.to_owned()]);
    for (&key, label) in params.iter().zip(labels) {
        let (ty, choices) = match graph.parameter_kind(key) {
            Some(crate::value::Kind::Value(ty)) => (ColumnType::of(ty), None),
            Some(crate::value::Kind::Choice(choices)) => (ColumnType::Text, Some(choices.clone())),
            None => continue,
        };
        let column = format!("p:{}", encode(&label));
        // The node's own inputs are called as in its function.
        let own = match key {
            ParamKey::Implicit { node: of, input } if of == id => {
                node.inputs.get(input).map(|i| i.name.clone())
            }
            _ => None,
        };
        fields.push(Field {
            name: unique_names(&mut taken, own.unwrap_or_else(|| label.clone())),
            column: column.clone(),
            ty: match graph.parameter_kind(key) {
                Some(crate::value::Kind::Value(ty)) => ty,
                _ => ValueType::Str,
            },
        });
        // Not part of the result of every choice.
        let optional = !always.key_parameters(id).contains(&key);
        columns.push(Column {
            name: column,
            ty,
            optional,
        });
        sources.push(Source::Parameter {
            key,
            label,
            choices,
        });
    }
    // The files parameters name are part of what an automatic version finds; one
    // given by hand says when results change.
    let files = params.iter().filter(|&&key| {
        let kind = graph.parameter_kind(key);
        kind == Some(crate::value::Kind::Value(ValueType::Path))
    });
    for &key in files.filter(|_| auto.is_some() && !node.confirm) {
        columns.push(Column {
            name: format!("f:{}", encode(&graph.parameter_label(key))),
            ty: ColumnType::Text,
            // There is no digest of a file which is not there.
            optional: true,
        });
        sources.push(Source::Data(TrackedData::File(key)));
    }
    let versions = match &auto {
        Some(version) => vec![("version".to_owned(), node, version.clone())],
        None => {
            let mut versions = Vec::new();
            for &n in nodes.iter().filter(|n| n.id != id) {
                let version = match n.storage.version.as_deref() {
                    Some(AUTO_VERSION) => auto_version(graph, n.id)?,
                    Some(version) => version.to_owned(),
                    None => continue,
                };
                versions.push((format!("{}.version", n.name), n, version));
            }
            versions
        }
    };
    for (field, n, version) in versions {
            let column = format!("v:{}", encode(&n.name));
            fields.push(Field {
                name: unique_names(&mut taken, field),
                column: column.clone(),
                ty: ValueType::Str,
            });
            columns.push(Column {
                name: column,
                ty: ColumnType::Text,
                optional: false,
            });
            sources.push(Source::Version(version));
    }
    // Which are not part of the data frame: they say nothing to its reader.
    let always_queried = always.history_set(id);
    for n in queried {
        columns.push(Column {
            name: format!("q:{}", encode(&n.name)),
            ty: ColumnType::Text,
            optional: !always_queried.contains(&n.id),
        });
        sources.push(Source::Data(TrackedData::Query(n.id)));
    }
    let always_tabled = always.table_set(id);
    for (of, all) in graph.table_set(id) {
        let name = graph.table(of).map_or("", |t| t.name.as_str());
        let scope = if all { ":all" } else { "" };
        columns.push(Column {
            name: format!("a:{}{scope}", encode(name)),
            ty: ColumnType::Text,
            optional: !always_tabled.contains(&(of, all)),
        });
        sources.push(Source::Data(TrackedData::Table { table: of, all }));
    }
    let always_taken = always.key_values(id);
    for &(of, tag) in graph.key_values(id) {
        let name = graph.node(of).map_or("", |n| n.name.as_str());
        // The same node with other values of parameters.
        let through = match tag {
            0 => String::new(),
            _ => format!(":{tag:016x}"),
        };
        columns.push(Column {
            name: format!("n:{}{through}", encode(name)),
            ty: ColumnType::Text,
            optional: !always_taken.contains(&(of, tag)),
        });
        sources.push(Source::Data(TrackedData::Value { node: of, tag }));
    }
    match result {
        ResultType::Value(ty) => fields.push(Field {
            name: RESULT.into(),
            column: RESULT.into(),
            ty,
        }),
        ResultType::Object => fields.clear(),
    }
    let files = auto.is_some() && !node.confirm;
    // Of other parameters it is another table.
    let version = match auto {
        None => version.to_owned(),
        Some(_) => {
            let made: Vec<_> = columns
                .iter()
                .map(|c| (&c.name, c.ty.sql(), c.optional))
                .collect();
            let object = result == ResultType::Object;
            let made = json!([made, object, files]).to_string();
            format!("{AUTO_VERSION}-{:08x}", hash(&made) >> 32)
        }
    };
    let fingerprint = match node.storage.version.as_deref() == Some(AUTO_VERSION) {
        // The version of each row says what it was made by.
        true => AUTO_VERSION.to_owned(),
        false => Json::Array(made_of).to_string(),
    };
    let name = table_name(script, &node.name, &version);
    Ok(Table {
        folder: folder_name(&format!("{}@{version}", node.name), &name),
        name,
        columns,
        sources,
        result,
        files,
        fingerprint,
        fields,
    })
}

/// How `node` and what is `upstream` of it are wired, ordered by name: what
/// each input is bound to, and what it gets which no value of a parameter says.
/// Fails for a default which cannot be compared.
fn made_of(graph: &Graph, upstream: &[&Node], node: &Node) -> Result<Vec<Json>, String> {
    // The node and everything upstream of it, in an order of their own.
    let mut nodes: Vec<_> = upstream.iter().copied().chain([node]).collect();
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    let mut made_of = Vec::new();
    for n in &nodes {
        let mut inputs = Vec::new();
        for (i, input) in n.inputs.iter().enumerate() {
            // What a node reports and when it stops do not change what it returns.
            if matches!(
                input.binding,
                Binding::Progress | Binding::Cancel | Binding::Run
            ) {
                continue;
            }
            let bound = match input.binding {
                Binding::Node { node } => {
                    json!({"node": graph.node(node).map(|n| n.name.as_str())})
                }
                Binding::Query {
                    node,
                    what: Query::History,
                } => {
                    json!({"query": graph.node(node).map(|n| n.name.as_str())})
                }
                Binding::Table { table, all } => json!({
                    "table": graph.table(table).map(|t| t.name.as_str()),
                    "all": all,
                }),
                Binding::Parameter { parameter } => parameter_of(graph, parameter),
                Binding::Setter { parameter } => json!({
                    "setter": graph.parameter(parameter).map(|p| p.display_name())
                }),
                Binding::Conditional(ref c) => conditional_of(graph, c),
                Binding::Implicit
                | Binding::Progress
                | Binding::Cancel
                | Binding::Run
                | Binding::Parameters
                | Binding::Unconnected => Json::Null,
            };
            // What the function gets which no column says.
            let fixed = graph
                .input_parameter(n.id, i)
                .is_some_and(|key| graph.parameter_kind(key).is_none());
            let default = match input.default.as_ref().filter(|_| fixed) {
                None => Json::Null,
                Some(default) => Json::String(default.repr.clone().ok_or_else(|| {
                    format!(
                        "the default of `{}.{}` cannot be compared: only None, bool, int, \
                         float, str, bytes, enum members and tuples of these can",
                        n.name, input.name
                    )
                })?),
            };
            let mut entry = json!({"name": input.name, "bound": bound, "default": default});
            // Only when there is one, so that other fingerprints stay as they were.
            if let Some(transform) = &input.transform {
                entry["transform"] = Json::String(transform.text.clone());
            }
            // What the node it takes is computed with, which no column says.
            if !input.overrides.is_empty() {
                let overrides = input.overrides.iter().map(|o| {
                    let name = graph.parameter_label(o.key);
                    (name, Json::String(o.value.clone()))
                });
                entry["overrides"] = Json::Object(overrides.collect());
            }
            inputs.push(entry);
        }
        inputs.sort_by_key(|input| input["name"].to_string());
        let entry = json!({"node": n.name, "inputs": inputs});
        made_of.push(entry);
    }

    Ok(made_of)
}

/// The `version` of a `persist` node which is that of its code.
pub const AUTO_VERSION: &str = "auto";

/// What [`made_from`] tells apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kept {
    /// In memory, over a reload.
    Memory,
    /// In the database, by `version="auto"`.
    Database,
}

/// The code versions of `node` and of everything upstream (up to nodes tracked by
/// value, of which only the values count), and how they are wired; why its results are not found by that otherwise: one of them is not
/// pure (`pure=False`) or has no version. In memory, one which acts (`confirm`)
/// is not kept either.
fn made_from(graph: &Graph, id: NodeId, kept: Kept) -> Result<String, String> {
    let graph = &graph.all_branches();
    let node = graph.node(id).ok_or("there is no such node")?;
    let upstream: Vec<_> = graph
        .key_nodes(id)
        .into_iter()
        .filter(|&n| n != id)
        .filter_map(|n| graph.node(n))
        .collect();
    let mut versions = Vec::new();
    for n in upstream.iter().copied().chain([node]) {
        if n.impure {
            return Err(format!(
                "`{}` is `pure=False`: its results are not found again",
                n.name
            ));
        }
        if n.confirm && kept == Kept::Memory {
            return Err(format!("`{}` acts", n.name));
        }
        // One given by hand says when results change, whatever the code does.
        let given = n.storage.version.as_ref().filter(|v| *v != AUTO_VERSION);
        let version = given
            .or(n.code.as_ref())
            .ok_or_else(|| format!("the code of `{}` has no version", n.name))?;
        // What is kept of the output in memory depends on the view too.
        let view = (kept == Kept::Memory).then(|| format!("{:?}", n.view));
        versions.push((n.name.as_str(), version, &n.returns, view));
    }
    versions.sort_unstable_by(|a, b| a.0.cmp(b.0));
    // What the choices of a parameter are, as values are kept by position.
    let choices: Vec<_> = graph
        .key_parameters(id)
        .iter()
        .filter_map(|&key| match graph.parameter_kind(key)? {
            crate::value::Kind::Choice(choices) => Some(json!([
                graph.parameter_label(key),
                choices.options,
                choices.multiple
            ])),
            crate::value::Kind::Value(_) => None,
        })
        .collect();
    let made_of = made_of(graph, &upstream, node)?;
    Ok(json!({"versions": versions, "wired": made_of, "choices": choices}).to_string())
}

/// Tells what `node` computes apart from what a node of the same name computed
/// before the file was loaded again; `None` if nothing of it is to be kept over
/// that.
pub fn lineage(graph: &Graph, id: NodeId) -> Option<String> {
    made_from(graph, id, Kept::Memory).ok()
}

/// What the rows of a node with `version="auto"` have as their version: it
/// changes with the code of the node or of anything upstream, and with how they
/// are wired.
pub fn auto_version(graph: &Graph, id: NodeId) -> Result<String, String> {
    made_from(graph, id, Kept::Database).map(|made| format!("{:016x}", hash(&made)))
}

/// The name of the table of `version` of the node `node` of the script `script`.
pub fn table_name(script: &str, node: &str, version: &str) -> String {
    format!("{}@{}@{}", encode(script), encode(node), encode(version))
}

/// A part of a name as [`encode`] wrote it; `None` if it is not one.
pub(crate) fn decode(part: &str) -> Option<String> {
    let mut text = String::new();
    let mut chars = part.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => {
                let digits: String = chars.by_ref().take(2).collect();
                let code = u32::from_str_radix(&digits, 16)
                    .ok()
                    .filter(|_| digits.len() == 2)?;
                text.push(char::from_u32(code)?);
            }
            '@' => return None,
            _ => text.push(c),
        }
    }
    Some(text)
}

/// What an input bound to `parameter` is bound to, for the fingerprint: also
/// whether its node may leave it unused, as that leaves the column empty.
fn parameter_of(graph: &Graph, parameter: ParamId) -> Json {
    let found = graph.parameter(parameter);
    let mut bound = json!({"parameter": found.map(|p| p.display_name())});
    // Only when it is, so that other fingerprints stay as they were.
    if found.is_some_and(|p| p.optional) {
        bound["optional"] = Json::Bool(true);
    }
    bound
}

/// What a conditional binding is, for the fingerprint: what decides and each
/// branch. Which one is in use is not part of it: the columns say that.
fn conditional_of(graph: &Graph, conditional: &Conditional) -> Json {
    let name = |node: NodeId| graph.node(node).map(|n| n.name.as_str());
    let branches: Vec<Json> = conditional
        .branches
        .iter()
        .map(|branch| {
            let source = match branch.source {
                BranchSource::Node { node } => json!({"node": name(node)}),
                BranchSource::Parameter { parameter } => parameter_of(graph, parameter),
                BranchSource::Constant => json!("constant"),
            };
            json!({"value": branch.label, "source": source})
        })
        .collect();
    json!({
        "condition": conditional.condition.and_then(|p| graph.parameter(p)).map(|p| p.display_name()),
        "decided_by": conditional.by_node.and_then(name),
        "optional": conditional.optional,
        "branches": branches,
    })
}

/// The nodes upstream of `node` without a version: changes to their code are not
/// noticed (those of nodes tracked by value are by their values).
pub fn unversioned(graph: &Graph, node: NodeId) -> Vec<&str> {
    graph
        .key_nodes(node)
        .into_iter()
        .filter(|&n| n != node)
        .filter_map(|n| graph.node(n))
        .filter(|n| n.storage.version.is_none())
        .map(|n| n.name.as_str())
        .collect()
}

/// The URL of the `origin` remote in the text of a git configuration.
pub fn origin_url(config: &str) -> Option<String> {
    let mut origin = false;
    let mut url = None;
    for line in config.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[') {
            let section = section.split(']').next().unwrap_or_default();
            let (name, sub) = section.split_once(' ').unwrap_or((section, ""));
            origin = name.eq_ignore_ascii_case("remote") && sub.trim() == "\"origin\"";
        } else if origin
            && let Some((name, value)) = line.split_once('=')
            && name.trim().eq_ignore_ascii_case("url")
        {
            let value = value.trim().trim_matches('"');
            url = Some(value.to_owned()).filter(|v| !v.is_empty());
        }
    }
    url
}

/// The same for all ways of writing the URL of a repository: its host and path,
/// without how it is reached and who reaches it.
pub fn normalize_url(url: &str) -> String {
    let (host, path) = if let Some((scheme, rest)) = url.split_once("://") {
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        if scheme.eq_ignore_ascii_case("file") {
            ("", path)
        } else {
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            // Without the port, which differs between HTTPS and SSH.
            let host = match host.strip_prefix('[') {
                Some(v6) => v6.split(']').next().unwrap_or_default(),
                None => host.split(':').next().unwrap_or_default(),
            };
            (host, path)
        }
    } else {
        // `user@host:path`, as long as no `/` comes before the colon.
        match url.split_once(':') {
            Some((authority, path)) if !authority.contains('/') => {
                let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
                (host, path)
            }
            // A directory.
            _ => ("", url),
        }
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    format!("{}/{}", host.to_lowercase(), path.trim_end_matches('/'))
}

/// FNV-1a, which stays the same.
pub(crate) fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// `text` as far as it is safe in a file name.
fn plain(text: &str, also: &[char]) -> String {
    text.chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' => c,
            _ if also.contains(&c) => c,
            _ => '_',
        })
        .collect()
}

/// The directory of the files of the table `name`, readable as `readable` says.
fn folder_name(readable: &str, name: &str) -> String {
    let readable: String = plain(readable, &['@', '_']).chars().take(60).collect();
    let readable = readable.trim_start_matches('.');
    format!("{readable}-{:016x}", hash(name))
}

/// The files and directories of the data storage (relative to it) which `result`
/// of `table` consists of. `Err` if it names something which is not a result of
/// this table, as a row written by something else may: nothing of it is to be
/// read or removed.
pub fn parts(table: &Table, result: &Stored) -> Result<Vec<String>, String> {
    parts_in(&table.folder, result)
}

/// [`parts`] of a result of the table whose files are in `folder`.
pub fn parts_in(folder: &str, result: &Stored) -> Result<Vec<String>, String> {
    // The name Plexure gave a result: 32 hexadecimal digits.
    let is_id = |id: &str| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
    let is_file =
        |name: &str| !name.starts_with('.') && !name.is_empty() && !name.contains(['/', '\\']);
    let outside = |path: &str| format!("a stored result names `{path}`, which is not its own");
    // `folder/id.ext`, or `folder/id/file` of a directory of its own.
    let part = |path: &str| {
        let names: Vec<&str> = path.split('/').collect();
        match names[..] {
            [own, file]
                if own == folder
                    && is_file(file)
                    && file.split_once('.').is_some_and(|(id, _)| is_id(id)) =>
            {
                Ok(path.to_owned())
            }
            [own, id, file] if own == folder && is_id(id) && is_file(file) => {
                Ok(format!("{own}/{id}"))
            }
            _ => Err(outside(path)),
        }
    };
    match result {
        Stored::Value(_) | Stored::Npy(_) => Ok(Vec::new()),
        Stored::File(path) => Ok(vec![part(path)?]),
        Stored::Json(text) => {
            let json: Json = serde_json::from_str(text)
                .map_err(|e| format!("a stored result cannot be read: {e}"))?;
            let mut parts = Vec::new();
            let mut todo = vec![&json];
            while let Some(value) = todo.pop() {
                match value {
                    Json::Array(items) => todo.extend(items),
                    Json::Object(entries) => {
                        // Only references have both: other dicts with this key
                        // are written as lists of pairs.
                        match (entries.get("$plexure"), entries.get("file")) {
                            (Some(_), Some(Json::String(path))) => parts.push(part(path)?),
                            _ => todo.extend(entries.values()),
                        }
                    }
                    _ => {}
                }
            }
            parts.sort();
            parts.dedup();
            Ok(parts)
        }
    }
}

/// The name of the database file for what `identity` says: readable, as far as
/// it goes, and different for every identity.
pub fn file_name(identity: &str) -> String {
    const READABLE: usize = 80;
    let hash = hash(identity);
    let plain = plain(identity, &[]);
    // The end says most.
    let end = &plain[plain.len().saturating_sub(READABLE)..];
    let end = end.trim_start_matches(['_', '.', '-']);
    format!("{end}-{hash:016x}.sqlite3")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::GraphBuilder;
    use crate::graph::{DefaultValue, Input, Storage, Transform};

    fn input(name: &str, ty: &str, binding: Binding) -> Input {
        Input {
            name: name.into(),
            ty: ty.into(),
            binding,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        }
    }

    fn versioned(version: &str) -> Storage {
        Storage {
            persist: true,
            version: Some(version.into()),
            ..Storage::default()
        }
    }

    /// `Load(Scale)` with a version, and `total(load, n, other: list = ...)`.
    fn graph() -> GraphBuilder {
        let mut g = GraphBuilder::new();
        let scale = g.add_parameter("float", Some("Scale".into()));
        let x = input("x", "float", Binding::Parameter { parameter: scale });
        let load = g.add_node("Load", None, vec![x], "float").unwrap();
        g.nodes[load.0].storage = versioned("v@1");
        let mut other = input("other", "list", Binding::Implicit);
        other.default = Some(DefaultValue {
            text: None,
            repr: Some("(1, 2)".into()),
        });
        let inputs = vec![
            input("data", "float", Binding::Node { node: load }),
            input("n", "int", Binding::Implicit),
            other,
        ];
        let total = g.add_node("total", None, inputs, "int").unwrap();
        g.nodes[total.0].storage = versioned("2");
        g
    }

    const TOTAL: NodeId = NodeId(1);

    #[test]
    fn a_table_has_the_parameters_and_versions_upstream() {
        let g = graph();
        let table = table(&g.clone().build().unwrap(), TOTAL, "src/My.py").unwrap();
        assert_eq!(table.name, "src/%4dy.py@total@2");
        let columns: Vec<_> = table
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c.ty))
            .collect();
        assert_eq!(
            columns,
            [
                ("p:%53cale", ColumnType::Real),
                ("p:total.n", ColumnType::Integer),
                ("v:%4coad", ColumnType::Text),
            ]
        );
        assert_eq!(table.result, ResultType::Value(ValueType::Int));
        assert_eq!(table.result_columns(), [("result", "INTEGER")]);
        assert!(table.folder.starts_with("total@2-"), "{}", table.folder);
        assert!(table.fingerprint.contains("(1, 2)"));
        assert_eq!(
            unversioned(&g.clone().build().unwrap(), TOTAL),
            [] as [&str; 0]
        );

        let key = |scale: &str, n: &str| {
            Key::of(&g.clone().build().unwrap(), TOTAL, |param| match param {
                ParamKey::Explicit { .. } => Some(scale.to_owned()),
                _ => Some(n.to_owned()),
            })
            .unwrap()
        };
        assert_eq!(
            table.row(&key("1", "+3")),
            Ok(vec![
                Cell::Real(1.0),
                Cell::Int(3),
                Cell::Text("v@1".into())
            ])
        );
        assert!(table.row(&key("nan", "3")).unwrap_err().contains("NaN"));
        let huge = table.row(&key("1", "99999999999999999999"));
        assert!(huge.unwrap_err().contains("64 bits"));
    }

    #[test]
    fn stored_results_have_readable_columns() {
        let named = |g: &GraphBuilder| -> Vec<(String, &str)> {
            let fields = table(&g.clone().build().unwrap(), TOTAL, "a.py")
                .unwrap()
                .fields;
            fields
                .into_iter()
                .map(|f| (f.name.clone(), f.dtype()))
                .collect()
        };
        let expected = |names: [&str; 4]| -> Vec<(String, &str)> {
            let types = ["Float64", "Int64", "String", "Int64"];
            names.map(str::to_owned).into_iter().zip(types).collect()
        };
        let mut g = graph();
        assert_eq!(
            named(&g),
            expected(["Scale", "n", "Load.version", "result"])
        );
        g.parameters[0].name = Some("result".into());
        assert_eq!(
            named(&g),
            expected(["result_2", "n", "Load.version", "result"])
        );
        g.parameters[0].name = Some("n".into());
        assert_eq!(named(&g), expected(["n", "n_2", "Load.version", "result"]));
        g.nodes[1].returns = "numpy.ndarray".into();
        g.nodes[TOTAL.0].stored_as = Some(ResultKind::Array);
        assert_eq!(named(&g), []);
    }

    #[test]
    fn queries_are_found_again_by_their_data() {
        let mut g = graph();
        let mut data = input(
            "all",
            "polars.DataFrame",
            Binding::Query {
                node: TOTAL,
                what: Query::History,
            },
        );
        data.ty = "polars.DataFrame".into();
        let summary = g.add_node("summary", None, vec![data], "float").unwrap();
        g.nodes[summary.0].storage = versioned("1");
        let table_of =
            |g: &GraphBuilder| table(&g.clone().build().unwrap(), summary, "a.py").unwrap();
        let of_summary = table_of(&g);
        // Nothing of what is upstream of the queried node.
        let names =
            |t: &Table| -> Vec<String> { t.columns.iter().map(|c| c.name.clone()).collect() };
        assert_eq!(names(&of_summary), ["q:total"]);
        assert_eq!(of_summary.fields.len(), 1);
        assert!(of_summary.fingerprint.contains(r#"{"query":"total"}"#));
        let mut changed = g.clone();
        changed.nodes[0].inputs[0].name = "y".into();
        assert_eq!(table_of(&changed).fingerprint, of_summary.fingerprint);

        let source = table(&g.clone().build().unwrap(), TOTAL, "a.py").unwrap();
        let line = |n: i64| {
            let version = Cell::Text("v@1".into());
            vec![
                Cell::Real(f64::INFINITY),
                Cell::Int(n),
                version,
                Cell::Int(2 * n),
            ]
        };
        let data = source.data(&[line(1)]).unwrap();
        assert_eq!(data.columns[1].name, "n");
        assert_eq!(data.values[0], [json!("inf")]);
        assert_eq!(data.values[3], [json!(2)]);
        let empty = source.data(&[]).unwrap();
        assert_eq!(empty.columns, data.columns);
        assert_eq!(digest(&data), digest(&source.data(&[line(1)]).unwrap()));
        assert_ne!(digest(&data), digest(&source.data(&[line(2)]).unwrap()));
        assert_ne!(digest(&data), digest(&empty));
        assert!(source.data(&[vec![Cell::Int(1); 4]]).is_err());

        let key = Key {
            params: Vec::new(),
            data: vec![(crate::cache::TrackedData::Query(TOTAL), digest(&data))],
        };
        assert_eq!(of_summary.row(&key), Ok(vec![Cell::Text(digest(&data))]));
    }

    #[test]
    fn the_fingerprint_says_which_library_other_than_polars_wrote_the_files() {
        let fingerprint = |returns: &str| {
            let mut g = graph();
            g.nodes[TOTAL.0].returns = returns.into();
            g.nodes[TOTAL.0].stored_as = Some(ResultKind::Frame);
            table(&g.build().unwrap(), TOTAL, "a.py")
                .unwrap()
                .fingerprint
        };
        let polars = fingerprint(table::DATAFRAME);
        // As it was before other libraries were known.
        assert!(!polars.contains("returns"));
        let pandas = fingerprint("pandas.DataFrame");
        assert_ne!(pandas, polars);
        assert_ne!(fingerprint("pyarrow.Table"), pandas);
    }

    #[test]
    fn the_fingerprint_is_of_names_bindings_and_fixed_defaults() {
        let fingerprint = |g: &GraphBuilder| {
            table(&g.clone().build().unwrap(), TOTAL, "a.py")
                .unwrap()
                .fingerprint
        };
        let old = fingerprint(&graph());
        let mut g = graph();
        g.nodes[1].doc = Some("other".into());
        g.nodes[1].returns = "float".into();
        g.nodes[0].storage = versioned("9");
        // The default of what can be given a value is not part of it.
        g.nodes[1].inputs[1].default = Some(DefaultValue {
            text: Some("1".into()),
            repr: None,
        });
        assert_eq!(fingerprint(&g), old);
        let mut g = graph();
        g.nodes[0].inputs[0].name = "y".into();
        assert_ne!(fingerprint(&g), old);
        let mut g = graph();
        g.nodes[1].inputs[2].default = None;
        assert_ne!(fingerprint(&g), old);
        // A transform is, and what it says.
        let mut g = graph();
        g.nodes[1].inputs[0].transform = Some(Transform { text: "len".into() });
        let transformed = fingerprint(&g);
        assert_ne!(transformed, old);
        g.nodes[1].inputs[0].transform = Some(Transform {
            text: "lambda v: v + 1".into(),
        });
        assert_ne!(fingerprint(&g), transformed);
    }

    #[test]
    fn what_an_input_overrides_is_in_the_fingerprint_and_no_column() {
        use crate::graph::Override;
        let of = |g: &GraphBuilder| table(&g.clone().build().unwrap(), TOTAL, "a.py").unwrap();
        let plain = of(&graph());
        let columns = |t: &Table| t.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        assert!(columns(&plain).contains(&"p:%53cale".to_owned()));
        let scale = ParamKey::Explicit {
            parameter: ParamId(0),
        };
        let mut g = graph();
        g.nodes[1].inputs[0].overrides = vec![Override {
            key: scale,
            value: "2".into(),
        }];
        let overridden = of(&g);
        assert_ne!(overridden.fingerprint, plain.fingerprint);
        assert!(
            overridden
                .fingerprint
                .contains(r#""overrides":{"Scale":"2"}"#)
        );
        // `total` takes `Scale` through the override only.
        assert!(!columns(&overridden).contains(&"p:%53cale".to_owned()));
        g.nodes[1].inputs[0].overrides[0].value = "3".into();
        assert_ne!(of(&g).fingerprint, overridden.fingerprint);
    }

    /// `quick(q)` and `exact(e)` with versions, `pick` taking one of them by
    /// `method`, and `total(v)`, stored, taking `pick` too.
    fn conditional_graph() -> (GraphBuilder, [NodeId; 3]) {
        use crate::graph::{Branch, Conditional};
        let mut g = GraphBuilder::new();
        let method = g.add_parameter("str", Some("method".into()));
        let q = g.add_parameter("int", Some("q".into()));
        let e = g.add_parameter("int", Some("e".into()));
        let one = |p| vec![input("n", "int", Binding::Parameter { parameter: p })];
        let quick = g.add_node("quick", None, one(q), "int").unwrap();
        let exact = g.add_node("exact", None, one(e), "int").unwrap();
        let branch = |label: &str, node| Branch {
            label: label.into(),
            source: crate::graph::BranchSource::Node { node },
        };
        let by = Binding::Conditional(Conditional {
            condition: Some(method),
            branches: vec![branch("quick", quick), branch("exact", exact)],
            optional: false,
            chosen: None,
            by_node: None,
        });
        let total = g
            .add_node("total", None, vec![input("v", "int", by)], "int")
            .unwrap();
        g.nodes[total.0].storage = versioned("1");
        (g, [quick, exact, total])
    }

    fn chosen(g: &GraphBuilder, total: NodeId, branch: Option<usize>) -> Graph {
        g.clone().build().unwrap().choose(&[(total, 0, branch)])
    }

    #[test]
    fn a_table_of_a_conditional_binding_has_what_all_choices_have() {
        let (g, [_, _, total]) = conditional_graph();
        let graph = g.clone().build().unwrap();
        let table = table(&graph, total, "a.py").unwrap();
        let columns: Vec<_> = table
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c.optional))
            .collect();
        // The condition always counts, what only a branch has does not.
        assert_eq!(columns, [("p:method", false), ("p:q", true), ("p:e", true)]);
        // The same whichever branch the graph has in use.
        for branch in [None, Some(0), Some(1)] {
            assert_eq!(
                super::table(&chosen(&g, total, branch), total, "a.py").unwrap(),
                table
            );
        }
    }

    #[test]
    fn a_row_of_a_conditional_binding_is_empty_where_the_branch_is_not_in_use() {
        let (g, [.., total]) = conditional_graph();
        let table = table(&g.clone().build().unwrap(), total, "a.py").unwrap();
        let value = |param: ParamKey, graph: &Graph| match param {
            ParamKey::Explicit { parameter } => {
                match graph.parameter(parameter).unwrap().name.as_deref() {
                    Some("method") => Some("quick".to_owned()),
                    _ => Some("7".to_owned()),
                }
            }
            ParamKey::Implicit { .. } => None,
        };
        let graph = chosen(&g, total, Some(0));
        let key = Key::of(&graph, total, |p| value(p, &graph)).unwrap();
        assert_eq!(
            table.row(&key),
            Ok(vec![Cell::Text("quick".into()), Cell::Int(7), Cell::Null])
        );
        let graph = chosen(&g, total, Some(1));
        let key = Key::of(&graph, total, |p| value(p, &graph)).unwrap();
        assert_eq!(
            table.row(&key),
            Ok(vec![Cell::Text("quick".into()), Cell::Null, Cell::Int(7)])
        );
        // What is not optional has to be there.
        let none = Key::default();
        assert!(table.row(&none).unwrap_err().contains("no value"));
        // Empty cells are shown empty, and are no values in a data frame.
        assert_eq!(table.fields[1].text(&Cell::Null), Ok(String::new()));
    }

    #[test]
    fn the_fingerprint_of_a_conditional_binding_has_all_branches_but_not_the_choice() {
        let (g, [quick, _, total]) = conditional_graph();
        let fingerprint = |g: &GraphBuilder, branch| {
            super::table(&chosen(g, total, branch), total, "a.py")
                .unwrap()
                .fingerprint
        };
        let old = fingerprint(&g, None);
        assert_eq!(fingerprint(&g, Some(1)), old);
        assert!(
            old.contains(r#""value":"exact""#) && old.contains(r#""node":"exact""#),
            "{old}"
        );
        // A branch bound to something else, another label, or another condition.
        let mut other = g.clone();
        let Binding::Conditional(c) = &mut other.nodes[total.0].inputs[0].binding else {
            panic!()
        };
        c.branches[1].source = crate::graph::BranchSource::Node { node: quick };
        assert_ne!(fingerprint(&other, None), old);
        let mut other = g.clone();
        let Binding::Conditional(c) = &mut other.nodes[total.0].inputs[0].binding else {
            panic!()
        };
        c.branches[1].label = "slow".into();
        assert_ne!(fingerprint(&other, None), old);
        let mut other = g.clone();
        let Binding::Conditional(c) = &mut other.nodes[total.0].inputs[0].binding else {
            panic!()
        };
        c.optional = true;
        assert_ne!(fingerprint(&other, None), old);
    }

    #[test]
    fn the_column_of_a_parameter_a_node_may_leave_unused_is_optional() {
        let mut g = GraphBuilder::new();
        let channels = g
            .add_node("channels", None, vec![], "Parameter[int] | None")
            .unwrap();
        let p = g.add_parameter("int", Some("channels".into()));
        g.parameters[p.0].source = Some(channels);
        let c = input("c", "int | None", Binding::Parameter { parameter: p });
        let pick = g.add_node("pick", None, vec![c], "int").unwrap();
        g.nodes[pick.0].storage = versioned("1");
        let of = |g: &GraphBuilder| table(&g.clone().build().unwrap(), pick, "a.py").unwrap();
        let always = of(&g);
        assert!(!always.columns[0].optional);
        g.parameters[p.0].optional = true;
        let optional = of(&g);
        assert!(optional.columns[0].optional);
        // Rows with an empty cell are new: another table.
        assert_ne!(optional.fingerprint, always.fingerprint);
        // Whether it is used now changes nothing.
        let unused = g.clone().build().unwrap().choose_with(&[], &[p].into());
        assert_eq!(table(&unused, pick, "a.py").unwrap(), optional);
        let key = Key::of(&unused, pick, |_| Some("2".into())).unwrap();
        assert_eq!(optional.row(&key), Ok(vec![Cell::Null]));
    }

    #[test]
    fn says_why_a_node_has_no_table() {
        let why = |change: &dyn Fn(&mut GraphBuilder)| {
            let mut g = graph();
            change(&mut g);
            table(&g.clone().build().unwrap(), TOTAL, "a.py").unwrap_err()
        };
        let has = |reason: String, part: &str| assert!(reason.contains(part), "{reason}");
        has(why(&|g| g.nodes[1].returns = "list".into()), "annotation");
        has(why(&|g| g.parameters[0].name = None), "no name");
        has(
            why(&|g| g.parameters[0].name = Some("total.n".into())),
            "two parameters",
        );
        has(
            why(&|g| g.nodes[1].inputs[2].default.as_mut().unwrap().repr = None),
            "`total.other`",
        );
    }

    #[test]
    fn other_types_have_rows_which_say_what_they_hold() {
        let mut g = graph();
        g.nodes[1].returns = "numpy.ndarray".into();
        g.nodes[TOTAL.0].stored_as = Some(ResultKind::Array);
        let table = table(&g.clone().build().unwrap(), TOTAL, "a.py").unwrap();
        assert_eq!(table.result, ResultType::Object);
        assert_eq!(
            table.result_columns(),
            [("format", "TEXT"), ("result", "BLOB")]
        );
        assert!(table.cell("1").is_err());
    }

    #[test]
    fn db_values_are_checked_against_the_type() {
        use PersistMode::{Auto, Compress, File, Inline};
        let allowed = |returns: &str, kind, image| {
            [Auto, File, Inline, Compress]
                .map(|mode| check_mode(returns, kind, image, mode).is_ok())
        };
        assert_eq!(allowed("int", None, false), [true, false, true, false]);
        let frame = Some(ResultKind::Frame);
        assert_eq!(
            allowed("polars.DataFrame", frame, false),
            [true, true, false, false]
        );
        let array = Some(ResultKind::Array);
        assert_eq!(allowed("numpy.ndarray", array, false), [true; 4]);
        assert_eq!(
            allowed("numpy.ndarray", array, true),
            [true, true, false, true]
        );
        let picture = Some(ResultKind::Picture);
        assert_eq!(
            allowed("PIL.Image.Image", picture, false),
            [true, true, false, true]
        );
        assert_eq!(
            allowed("dict", Some(ResultKind::Structured), true),
            [true; 4]
        );
        assert_eq!(allowed("object", None, false), [true; 4]);
        assert_eq!(
            check_mode("str", None, false, Compress),
            Err(
                "persist=\"compress\" cannot be used for a float, int, bool, str or pathlib.Path"
                    .into()
            )
        );
    }

    #[test]
    fn results_only_own_files_of_their_table() {
        let table = table(&graph().clone().build().unwrap(), TOTAL, "a.py").unwrap();
        let folder = &table.folder;
        let id = "0123456789abcdef0123456789abcdef";
        let file = |path: String| parts(&table, &Stored::File(path));
        let one = format!("{folder}/{id}.npy");
        assert_eq!(file(one.clone()), Ok(vec![one]));
        let own = format!("{folder}/{id}");
        assert_eq!(file(format!("{own}/value.json")), Ok(vec![own.clone()]));
        for path in [
            format!("/{folder}/{id}.npy"),
            format!("other/{id}.npy"),
            format!("{folder}/../{id}.npy"),
            format!("{folder}/notes.txt"),
            format!("{folder}/{id}/.."),
            format!("{folder}/{id}"),
            format!("{id}.npy"),
        ] {
            assert!(file(path.clone()).is_err(), "{path}");
        }
        let json = format!(
            r#"{{"a": [{{"$plexure": "array", "file": "{own}/0.npy"}}],
                 "b": {{"$plexure": "frame", "file": "{own}/1.parquet"}},
                 "c": {{"file": "/etc/passwd"}},
                 "d": {{"$plexure": "dict", "v": [["$plexure", 1], ["file", "x"]]}}}}"#
        );
        assert_eq!(parts(&table, &Stored::Json(json)), Ok(vec![own]));
        let evil = r#"[{"$plexure": "array", "file": "../x"}]"#;
        assert!(parts(&table, &Stored::Json(evil.into())).is_err());
        assert_eq!(parts(&table, &Stored::Npy("AA==".into())), Ok(vec![]));
    }

    #[test]
    fn results_are_converted_both_ways() {
        let mut g = graph();
        let mut of = |returns: &str| {
            g.nodes[1].returns = returns.into();
            table(&g.clone().build().unwrap(), TOTAL, "a.py").unwrap()
        };
        let float = of("float");
        for text in ["1.5", "-0.0", "inf", "1e+300", "3.0"] {
            let cell = float.cell(text).unwrap();
            let back: f64 = float.text(&cell).unwrap().parse().unwrap();
            assert_eq!(back, text.parse::<f64>().unwrap());
        }
        assert!(float.cell("nan").unwrap_err().contains("NaN"));
        assert!(float.text(&Cell::Text("1".into())).is_err());
        let int = of("int");
        assert_eq!(int.cell("-5"), Ok(Cell::Int(-5)));
        assert!(int.cell("9223372036854775808").is_err());
        let boolean = of("bool");
        assert_eq!(boolean.cell("true"), Ok(Cell::Int(1)));
        assert_eq!(boolean.text(&Cell::Int(0)), Ok("false".into()));
        assert!(boolean.text(&Cell::Int(2)).is_err());
        let string = of("str");
        assert_eq!(string.cell(""), Ok(Cell::Text(String::new())));
    }

    #[test]
    fn ways_of_writing_a_repository_agree() {
        for url in [
            "https://example.org/Group/repo.git",
            "https://user:secret@Example.org:8443/Group/repo/",
            "ssh://git@example.org:2222/Group/repo.git",
            "git@example.org:Group/repo.git",
            "git://example.org/Group/repo",
        ] {
            assert_eq!(normalize_url(url), "example.org/Group/repo", "{url}");
        }
        assert_eq!(normalize_url("/srv/git/repo.git"), "/srv/git/repo");
        assert_eq!(normalize_url("file:///srv/git/repo.git"), "/srv/git/repo");
        assert_eq!(normalize_url("ssh://git@[::1]:22/repo"), "::1/repo");
    }

    #[test]
    fn reads_the_origin_of_a_git_configuration() {
        let config = "[core]\n\turl = no\n[remote \"upstream\"]\n\turl = other\n\
                      [remote \"origin\"]\n\turl = git@example.org:a/b\n\
                      \tfetch = +refs/*\n[branch \"main\"]\n";
        assert_eq!(origin_url(config).as_deref(), Some("git@example.org:a/b"));
        assert_eq!(origin_url("[remote \"upstream\"]\nurl = x\n"), None);
    }

    #[test]
    fn file_names_are_safe_and_tell_identities_apart() {
        let a = file_name("example.org/a/b:dir/script.py");
        assert!(a.starts_with("example.org_a_b_dir_script.py-"), "{a}");
        assert!(a.ends_with(".sqlite3"));
        assert_ne!(a, file_name("example.org/a/b/dir/script.py"));
        let long = file_name(&"/é".repeat(500));
        assert!(long.len() < 120 && !long.contains('/'), "{long}");
    }

    #[test]
    fn a_node_tracked_by_value_is_a_column_instead_of_what_is_behind_it() {
        // `total(l=load, m=override(load, p="9"), y)`, with `load(p)`.
        let build = |by_value: bool, version: &str, code: &str| {
            let mut g = GraphBuilder::new();
            let p = g.add_parameter("float", Some("p".into()));
            let bound = Binding::Parameter { parameter: p };
            let inputs = vec![input("x", "float", bound)];
            let load = g.add_node("load", None, inputs, "dict").unwrap();
            let from = |name: &str| input(name, "dict", Binding::Node { node: load });
            let mut other = from("m");
            other.overrides = vec![crate::graph::Override {
                key: ParamKey::Explicit { parameter: p },
                value: "9".into(),
            }];
            let inputs = vec![from("l"), other, input("y", "float", Binding::Implicit)];
            let total = g.add_node("total", None, inputs, "float").unwrap();
            g.nodes[load.0].by_value = by_value;
            g.nodes[load.0].impure = by_value;
            g.nodes[load.0].code = Some(code.into());
            g.nodes[total.0].code = Some("t".into());
            g.nodes[total.0].storage = versioned(version);
            (g.build().unwrap(), total, load)
        };
        let (graph, total, load) = build(true, "1", "a");
        let of = table(&graph, total, "a.py").unwrap();
        let names: Vec<_> = of.columns.iter().map(|c| c.name.as_str()).collect();
        let &(_, tag) = graph.key_values(total).last().unwrap();
        assert_eq!(
            names,
            ["p:total.y", "n:load", &format!("n:load:{tag:016x}")]
        );
        assert!(of.columns.iter().all(|c| !c.optional));
        let mut key = Key::of(&graph, total, |_| Some("1".into())).unwrap();
        let value = |tag| TrackedData::Value { node: load, tag };
        key.data = vec![(value(0), "a".into()), (value(tag), "b".into())];
        let text = |text: &str| Cell::Text(text.into());
        let row = [Cell::Real(1.0), text("a"), text("b")];
        assert_eq!(of.row(&key).unwrap(), row);
        // One which is like no other is not found again, so it is not stored.
        key.data[1].1 = format!("{UNIQUE}3");
        assert!(of.row(&key).unwrap_err().contains("cannot be compared"));
        // Its code does not count, that of the others does.
        let auto = |by_value, code| {
            let (graph, total, _) = build(by_value, AUTO_VERSION, code);
            auto_version(&graph, total)
        };
        assert_eq!(auto(true, "a").unwrap(), auto(true, "b").unwrap());
        assert_ne!(auto(false, "a").unwrap(), auto(false, "b").unwrap());
        assert_ne!(auto(true, "a").unwrap(), auto(false, "a").unwrap());
        assert!(unversioned(&graph, total).is_empty());
    }

    #[test]
    fn an_automatic_version_has_one_table_for_all_code() {
        let build = |ty: &str, code: &str, impure: bool| {
            let mut g = GraphBuilder::new();
            let inputs = vec![input("x", ty, Binding::Implicit)];
            let f = g.add_node("f", None, inputs, "int").unwrap();
            g.nodes[f.0].storage = versioned(AUTO_VERSION);
            g.nodes[f.0].code = Some(code.into());
            g.nodes[f.0].impure = impure;
            table(&g.build().unwrap(), f, "a.py")
        };
        let one = build("int", "1", false).unwrap();
        let other = build("int", "2", false).unwrap();
        assert_eq!(one.name, other.name);
        assert_eq!(one.fingerprint, other.fingerprint);
        assert_ne!(one.sources, other.sources);
        // Of other columns it is another table.
        assert_ne!(one.name, build("str", "1", false).unwrap().name);
        // A file is looked for where there is one.
        let path = build("pathlib.Path", "1", false).unwrap();
        assert!(path.columns.iter().any(|c| c.name.starts_with("f:") && c.optional));
        assert!(build("int", "1", true).unwrap_err().contains("pure=False"));
    }
}
