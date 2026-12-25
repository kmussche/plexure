//! What the engine knows of the database of results: the tables of stored
//! results and what queries of them get, what was stored by this engine, and
//! the reading and writing of rows. The engine decides when; what it would do to
//! the rest (warnings, nodes to compute again) it is told.

use super::stamps::Stamps;
use crate::cache::Key;
use crate::database::{self, Database, ResultType, Stored as Value};
use crate::graph::NodeId;
use crate::protocol::{Files, Output, QueryData, RunId, StoreTo, Written};
use crate::select::{self, CellValue};
use crate::state::StoredTable;
use crate::table::{Column, MAX_PAGE, Page, PageQuery, Rows, TableInfo};
use crate::value::ValueType;
use std::collections::{BTreeMap, HashMap};

/// What clearing did to the table of a node.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Cleared {
    /// Its rows are gone.
    Emptied,
    /// It no longer fitted and was made again: the node keeps its results now.
    Replaced,
    /// Why it could not be cleared.
    Failed(String),
}

#[derive(Debug, Default)]
pub(super) struct Stored {
    database: Option<Database>,
    /// Keys the database had nothing for.
    missed: BTreeMap<NodeId, Key>,
    /// The runs whose results the database has, of those stored by this engine.
    saved: HashMap<(NodeId, Key), RunId>,
    /// What the database has of the nodes whose results can be seen as a table.
    tables: BTreeMap<NodeId, StoredTable>,
    /// What queries of a node get, or why nothing.
    queries: BTreeMap<NodeId, Result<QueryData, String>>,
    /// Digests of those, see [`Key::data`].
    digests: BTreeMap<NodeId, String>,
    /// The revision given to the tables last; apart between engines, like run ids.
    revision: u64,
}

impl Stored {
    pub(super) fn number_from(&mut self, first_run: RunId) {
        self.revision = self.revision.max(first_run);
    }

    pub(super) fn set_database(&mut self, database: Option<Database>) {
        self.database = database;
    }

    pub(super) fn database(&self) -> Option<&Database> {
        self.database.as_ref()
    }

    /// Takes the database away, for tests which change it behind the engine.
    #[cfg(test)]
    pub(super) fn take_database(&mut self) -> Option<Database> {
        self.database.take()
    }

    pub(super) fn database_mut(&mut self) -> Option<&mut Database> {
        self.database.as_mut()
    }

    /// Why `persist` nodes keep nothing in the database.
    pub(super) fn disabled(&self) -> BTreeMap<NodeId, String> {
        let tables = self.database.iter().flat_map(|d| &d.tables);
        tables
            .filter_map(|(&node, table)| Some((node, table.as_ref().err()?.clone())))
            .collect()
    }

    /// Everything about stored results, which another graph or worker has none of.
    pub(super) fn clear(&mut self) {
        self.missed.clear();
        self.saved.clear();
        self.tables.clear();
        self.queries.clear();
        self.digests.clear();
    }

    /// The nodes whose results the database keeps.
    pub(super) fn table_nodes(&self) -> Vec<NodeId> {
        self.database
            .iter()
            .flat_map(|d| d.tables.keys().copied())
            .collect()
    }

    /// The table of a node whose results are kept, if it can be.
    pub(super) fn table(&self, node: NodeId) -> Option<&database::Table> {
        let Some(Ok(table)) = self.database.as_ref()?.tables.get(&node) else {
            return None;
        };
        Some(table)
    }

    /// The stored results which can be seen as tables.
    pub(super) fn tables(&self) -> &BTreeMap<NodeId, StoredTable> {
        &self.tables
    }

    /// See [`Key::data`].
    pub(super) fn digests(&self) -> &BTreeMap<NodeId, String> {
        &self.digests
    }

    pub(super) fn digest(&self, node: NodeId) -> Option<&String> {
        self.digests.get(&node)
    }

    /// Takes the digests of a server, for a [`super::Place::Browser`] engine, which
    /// has no database.
    pub(super) fn follow_digests(&mut self, digests: &BTreeMap<NodeId, String>) {
        self.digests.clone_from(digests);
    }

    /// What queries of a node get, or why nothing.
    pub(super) fn query_data(&self, node: NodeId) -> Option<&Result<QueryData, String>> {
        self.queries.get(&node)
    }

    /// Reads what queries of `node` get. Whether it is other than it was: what
    /// is computed from it is to be computed again.
    pub(super) fn read_queried(&mut self, node: NodeId) -> bool {
        let data = match &mut self.database {
            None => Err("there is no database".to_owned()),
            Some(database) => match database.tables.get(&node) {
                None => Err("it keeps nothing in the database".to_owned()),
                Some(Err(why)) => Err(why.clone()),
                Some(Ok(table)) if table.fields.is_empty() => {
                    Err("its results cannot be queried".to_owned())
                }
                Some(Ok(table)) => database
                    .results
                    .read(table, None, 0, None)
                    .and_then(|rows| table.data(&rows))
                    .map_err(|error| format!("cannot read the database: {error}")),
            },
        };
        if self.queries.get(&node) == Some(&data) {
            return false;
        }
        match &data {
            Ok(data) => self.digests.insert(node, database::digest(data)),
            Err(_) => self.digests.remove(&node),
        };
        self.queries.insert(node, data);
        true
    }

    /// Looks at what the database has of `node` again.
    pub(super) fn refresh_table(&mut self, node: NodeId) {
        let Some(database) = &mut self.database else {
            return;
        };
        let Some(Ok(table)) = database.tables.get(&node) else {
            return;
        };
        if table.fields.is_empty() {
            return;
        }
        let columns = columns_of(table);
        let info = database
            .results
            .count(table)
            .map(|rows| TableInfo {
                rows,
                array: false,
                columns: columns.into(),
            })
            .map_err(|error| format!("cannot read the database: {error}"));
        self.revision += 1;
        let revision = self.revision;
        self.tables.insert(node, StoredTable { revision, info });
    }

    /// The data storage, as the worker is told.
    pub(super) fn data(&self) -> Option<String> {
        let data = self.database.as_ref()?.data.as_ref()?;
        Some(data.to_str()?.to_owned())
    }

    /// Where the worker is to write the result of `node` for `key`, if it is to.
    pub(super) fn store_to(&self, node: NodeId, key: Option<&Key>) -> Option<StoreTo> {
        let table = self.table(node)?;
        // Else it cannot be stored, which is said when it is done.
        if table.result != ResultType::Object || table.row(key?).is_err() {
            return None;
        }
        Some(StoreTo {
            data: self.data()?,
            folder: table.folder.clone(),
        })
    }

    /// Of the nodes whose table no longer fits, how many rows it has: clearing
    /// them makes a new one (see [`Database::mismatched`]).
    pub(super) fn resettable(&self) -> BTreeMap<NodeId, u64> {
        let mismatched = self.database.iter().flat_map(|d| &d.mismatched);
        mismatched.map(|(&node, m)| (node, m.rows)).collect()
    }

    /// Removes everything stored of `node`: `None` if it keeps nothing in the
    /// database, else what became of it.
    pub(super) fn clear_node(&mut self, node: NodeId) -> Option<Cleared> {
        let database = self.database.as_mut()?;
        // A table which no longer fits is made again, empty.
        if let Some(mismatched) = database.mismatched.get(&node) {
            let cleared = match database.results.replace(&mismatched.table) {
                Ok(_) => {
                    let table = database.mismatched.remove(&node)?.table;
                    database.tables.insert(node, Ok(table));
                    Cleared::Replaced
                }
                Err(error) => Cleared::Failed(format!("cannot clear the database: {error}")),
            };
            self.saved.retain(|(saved, _), _| *saved != node);
            return Some(cleared);
        }
        // A table of a node which keeps nothing there for other reasons is left
        // alone.
        let Some(Ok(table)) = database.tables.get(&node) else {
            return None;
        };
        let cleared = match database.results.clear(table) {
            Ok(()) => Cleared::Emptied,
            Err(error) => Cleared::Failed(format!("cannot clear the database: {error}")),
        };
        self.saved.retain(|(saved, _), _| *saved != node);
        Some(cleared)
    }

    /// Notes that the database has nothing for `key` of `node`.
    pub(super) fn miss(&mut self, node: NodeId, key: Key) {
        self.missed.insert(node, key);
    }

    /// Forgets that it has nothing for `node`, as that may have changed.
    pub(super) fn forget_miss(&mut self, node: NodeId) {
        self.missed.remove(&node);
    }

    pub(super) fn forget_misses(&mut self) {
        self.missed.clear();
    }

    /// Removes what the worker wrote for a result which is not stored.
    pub(super) fn discard(&mut self, node: NodeId, value: Option<Written>) {
        let Some(database) = &mut self.database else {
            return;
        };
        let Some(Ok(table)) = database.tables.get(&node) else {
            return;
        };
        let result = match value {
            Some(Written::File(path)) => Value::File(path),
            Some(Written::Json(text)) => Value::Json(text),
            _ => return,
        };
        database.results.discard(table, &result);
    }

    /// Stores the result of a run in the database. Why not, if it should have;
    /// and whether it was, so that what the database has is to be looked at again.
    pub(super) fn save(
        &mut self,
        run: RunId,
        node: NodeId,
        key: &Key,
        output: &Output,
        value: Option<Written>,
    ) -> (Option<String>, bool) {
        let Some(database) = self.database.as_mut() else {
            return (None, false);
        };
        let Some(Ok(table)) = database.tables.get(&node) else {
            return (None, false);
        };
        // A newer result, as when a stale run finishes late.
        let at = (node, key.clone());
        if self.saved.get(&at).is_some_and(|&newer| newer > run) {
            self.discard(node, value);
            return (None, false);
        }
        let row = if output.mismatch {
            Err("the result does not match the annotation".to_owned())
        } else {
            table.row(key)
        };
        let result = match &value {
            None => Err("the result cannot be written".to_owned()),
            Some(Written::Error(why)) => Err(why.clone()),
            Some(Written::Value(text)) => table.cell(text).map(Value::Value),
            Some(Written::File(path)) => Ok(Value::File(path.clone())),
            Some(Written::Npy(data)) => Ok(Value::Npy(data.clone())),
            Some(Written::Json(text)) => Ok(Value::Json(text.clone())),
        };
        let (row, result) = match row.and_then(|row| Ok((row, result?))) {
            Ok(found) => found,
            Err(why) => {
                self.discard(node, value);
                return (Some(format!("not stored: {why}")), false);
            }
        };
        if let Err(error) = database.results.save(table, &row, &result, &output.files) {
            database.results.discard(table, &result);
            return (Some(format!("cannot write the database: {error}")), false);
        }
        self.saved.insert(at, run);
        // It may be what the node is waiting for.
        self.missed.remove(&node);
        (None, true)
    }

    /// What the database has for the current values of `node`, as the worker takes
    /// it, with the files it was computed from, which are to be as `stamps` says;
    /// each key is only asked for once. Why it could not be read, if so.
    pub(super) fn load(
        &mut self,
        node: NodeId,
        key: &Key,
        stamps: &Stamps,
    ) -> (Option<(Written, Files)>, Option<String>) {
        let Some(database) = self.database.as_mut() else {
            return (None, None);
        };
        let Some(Ok(table)) = database.tables.get(&node) else {
            return (None, None);
        };
        if self.missed.get(&node) == Some(key) {
            return (None, None);
        }
        let found = match table.row(key) {
            Err(why) => Err(format!("not stored: {why}")),
            Ok(row) => database
                .results
                .load(table, &row)
                .and_then(|found| {
                    let found = found.filter(|(_, files)| stamps.hold(files));
                    let written = |(result, files)| {
                        let written = match result {
                            Value::Value(cell) => Written::Value(table.text(&cell)?),
                            Value::File(path) => Written::File(path),
                            Value::Npy(data) => Written::Npy(data),
                            Value::Json(text) => Written::Json(text),
                        };
                        Ok((written, files))
                    };
                    found.map(written).transpose()
                })
                .map_err(|error| format!("cannot read the database: {error}")),
        };
        let warning = match found {
            Ok(Some(value)) => return (Some(value), None),
            Ok(None) => None,
            Err(warning) => Some(warning),
        };
        self.missed.insert(node, key.clone());
        (None, warning)
    }

    /// A stored result: what it is found by and the result, by the names of the
    /// columns of the database.
    pub(super) fn stored_row(
        &mut self,
        node: NodeId,
        sort: Option<(usize, bool)>,
        position: u64,
    ) -> Option<Vec<(String, CellValue)>> {
        let database = self.database.as_mut()?;
        let Some(Ok(table)) = database.tables.get(&node) else {
            return None;
        };
        let results = &mut database.results;
        let key = results.read_keys(table, sort, position, Some(1)).ok()?;
        let row = results.read(table, sort, position, Some(1)).ok()?;
        let mut values = key_values(table, key.first()?);
        // The result is the last field.
        let (field, cell) = table.fields.iter().zip(row.first()?).next_back()?;
        values.push((field.column.clone(), typed_value(field.ty, cell)));
        Some(values)
    }

    /// Rows of the stored results of a node, see [`PageQuery::stored`].
    pub(super) fn page(&mut self, query: PageQuery) -> Page {
        let rows = self.rows(&query);
        let (marked, outdated) = self.marks(&query);
        Page {
            query,
            rows,
            marked,
            outdated,
        }
    }

    /// Where the row of the mark is, and which rows of the page are outdated.
    fn marks(&mut self, query: &PageQuery) -> (Option<u64>, Vec<u64>) {
        let none = (None, Vec::new());
        let Some(database) = &mut self.database else {
            return none;
        };
        let table = query.stored.and_then(|node| database.tables.get(&node));
        let Some(Ok(table)) = table else {
            return none;
        };
        let sort = query.sort.map(|s| (s.column, s.descending));
        let results = &mut database.results;
        let limit = u64::from(query.limit.min(MAX_PAGE));
        let keys = results.read_keys(table, sort, query.offset, Some(limit));
        let outdated = (query.offset..)
            .zip(keys.unwrap_or_default())
            .filter(|(_, key)| table.outdated(key, &self.digests))
            .map(|(position, _)| position)
            .collect();
        // All rows are looked through: there are not so many.
        let marked = query.mark.as_ref().and_then(|mark| {
            let keys = results.read_keys(table, sort, 0, None).ok()?;
            let found = keys.iter().position(|key| {
                key_values(table, key).iter().all(|(column, value)| {
                    let wanted = mark.values.iter().find(|(c, _)| c == column);
                    wanted.is_some_and(|(_, wanted)| select::same(wanted, value))
                })
            })?;
            Some(found as u64)
        });
        (marked, outdated)
    }

    fn rows(&mut self, query: &PageQuery) -> Result<Rows, String> {
        let none = || "there are no stored results to show".to_owned();
        let database = self.database.as_mut().ok_or_else(none)?;
        let table = query.stored.and_then(|node| database.tables.get(&node));
        let Some(Ok(table)) = table else {
            return Err(none());
        };
        let sort = query.sort.map(|s| (s.column, s.descending));
        let limit = u64::from(query.limit.min(MAX_PAGE));
        let rows = database
            .results
            .read(table, sort, query.offset, Some(limit))
            .map_err(|error| format!("cannot read the database: {error}"))?;
        rows.iter()
            .map(|row| {
                let cells = table.fields.iter().zip(row);
                cells
                    .map(|(field, cell)| field.text(cell).map(Some))
                    .collect()
            })
            .collect()
    }
}

/// The columns of stored results as a data frame has them.
pub(super) fn columns_of(table: &database::Table) -> Vec<Column> {
    let column = |f: &database::Field| Column {
        name: f.name.clone(),
        dtype: f.dtype().to_owned(),
    };
    table.fields.iter().map(column).collect()
}

/// What a row of stored results is found by, as a selection has it: by the names
/// of the columns of the database.
pub(super) fn key_values(
    table: &database::Table,
    key: &[database::Cell],
) -> Vec<(String, CellValue)> {
    let value = |(column, cell): (&database::Column, &database::Cell)| {
        // Bools are integers in the database.
        let field = table.fields.iter().find(|f| f.column == column.name);
        let value = match field {
            Some(field) => typed_value(field.ty, cell),
            None => value_of(cell),
        };
        (column.name.clone(), value)
    };
    table.columns.iter().zip(key).map(value).collect()
}

/// A cell of the database as a selection has it.
fn value_of(cell: &database::Cell) -> CellValue {
    match cell {
        database::Cell::Int(number) => (*number).into(),
        // JSON has no infinity.
        database::Cell::Real(number) if !number.is_finite() => format!("{number:?}").into(),
        database::Cell::Real(number) => (*number).into(),
        database::Cell::Text(text) => text.clone().into(),
        database::Cell::Null => CellValue::Null,
    }
}

/// The same of a column of type `ty`.
pub(super) fn typed_value(ty: ValueType, cell: &database::Cell) -> CellValue {
    match (ty, cell) {
        (ValueType::Bool, database::Cell::Int(number)) => (*number == 1).into(),
        _ => value_of(cell),
    }
}
