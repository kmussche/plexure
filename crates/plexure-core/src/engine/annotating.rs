//! What the engine does with the tables of metadata (see [`crate::annotations`]):
//! it has all records and drafts of the database, changes the drafts as the
//! user says, remembers how to take that back, and saves them on request; what
//! is computed from a table is computed again when the saved records change.
//!
//! What the user enters is not saved at once: a change is kept in the table of
//! drafts (so that it is there after a restart) until [`Change::Save`] makes
//! the records of it. What nodes get from a table are the saved records.

use super::Engine;
use super::instances::ContextId;
use crate::annotations::{
    Change, Draft, Edit, Item, ItemState, MetadataStatus, NodeAnnotations, Row, Table, TableStatus,
};
use crate::database::{self, Cell};
use crate::graph::{Binding, MetadataId, NodeId};
use crate::protocol::QueryData;
use std::collections::BTreeMap;

/// The most changes which can be taken back, per node and parameter values.
const UNDOS: usize = 200;

/// One change to a record: what it was and what it became, `None` for not there.
/// A new record has the id `0` before it is written; a record which is
/// not saved has a negative one.
#[derive(Clone, Debug)]
pub(super) struct Step {
    /// Which table of the node.
    layer: usize,
    before: Option<Row>,
    after: Option<Row>,
}

#[derive(Debug, Default)]
pub(super) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

/// What the engine keeps of the tables of metadata. Only this file looks into
/// it; the rest of the engine clears it.
#[derive(Debug, Default)]
pub(super) struct Metadata {
    /// All records and drafts of the tables of metadata of the database, or why
    /// there are none.
    records: BTreeMap<MetadataId, Result<Records, String>>,
    /// What can be taken back, by node and parameter values.
    history: BTreeMap<(NodeId, String), History>,
}

impl Metadata {
    pub(super) fn clear(&mut self) {
        self.records.clear();
        self.history.clear();
    }

    /// Reads all records and drafts of the database.
    fn read(&mut self, database: &mut database::Database) {
        self.clear();
        for (&of, table) in &database.annotations {
            let records = match table {
                Err(why) => Err(why.clone()),
                Ok(table) => {
                    let read = |error: String| format!("cannot read the database: {error}");
                    let saved = database.results.annotations(table).map_err(read);
                    let drafts = database.results.drafts(table).map_err(read);
                    saved.and_then(|saved| Ok(Records::new(saved, drafts?)))
                }
            };
            self.records.insert(of, records);
        }
    }
}

/// What the database has of a table.
#[derive(Debug)]
pub(super) struct Records {
    saved: Vec<Row>,
    drafts: Vec<Draft>,
    /// The records with the drafts made: what the user sees.
    working: Vec<Row>,
}

impl Records {
    pub(super) fn new(saved: Vec<Row>, drafts: Vec<Draft>) -> Self {
        let mut records = Self {
            saved,
            drafts,
            working: Vec::new(),
        };
        records.rebuild();
        records
    }

    fn rebuild(&mut self) {
        let mut working = self.saved.clone();
        for draft in &self.drafts {
            match draft.replaces {
                Some(id) if draft.deleted => working.retain(|r| r.id != id),
                Some(id) => {
                    if let Some(row) = working.iter_mut().find(|r| r.id == id) {
                        *row = Row {
                            id,
                            ..draft.row.clone()
                        };
                    }
                }
                None => working.push(draft.row.clone()),
            }
        }
        self.working = working;
    }

    fn draft_of(&self, id: i64) -> Option<&Draft> {
        self.drafts.iter().find(|d| match d.replaces {
            Some(replaced) => replaced == id,
            None => -d.id == id,
        })
    }
}

/// Whether two records say the same.
fn same(a: &Row, b: &Row) -> bool {
    a.key == b.key && a.index == b.index && a.shape == b.shape && a.values == b.values
}

impl Engine {
    /// Reads all records and drafts of the database.
    pub(super) fn read_annotations(&mut self) {
        match self.stored.database_mut() {
            Some(database) => self.metadata.read(database),
            None => self.metadata.clear(),
        }
    }

    /// The table and records of a table of metadata, or why there are none.
    fn records(&self, id: MetadataId) -> Result<(&Table, &Records), String> {
        let database = self.stored.database().ok_or("there is no database")?;
        let table = database
            .annotations
            .get(&id)
            .ok_or("there is no database")?
            .as_ref()?;
        match self.metadata.records.get(&id) {
            Some(Ok(records)) => Ok((table, records)),
            Some(Err(why)) => Err(why.clone()),
            None => Err("there is no database".into()),
        }
    }

    /// What the records of the table are kept by for the values of `context`;
    /// `None` while one is missing.
    fn annotation_values(
        &self,
        context: ContextId,
        table: &Table,
    ) -> Result<Option<Vec<Cell>>, String> {
        table.key(self.chosen.graph(context), |param| {
            self.resolved_in(context, param)
                .filter(|_| !self.pending_in(context, param))
        })
    }

    /// What a node bound to a table is given, and whether the images are a
    /// batch; `None` while a parameter has no value. These are saved records.
    pub(super) fn annotation_data(
        &self,
        context: ContextId,
        table: MetadataId,
        all: bool,
    ) -> Result<Option<(QueryData, &Table)>, String> {
        let (found, records) = self.records(table)?;
        let key = match all {
            true => None,
            false => match self.annotation_values(context, found)? {
                Some(key) => Some(key),
                None => return Ok(None),
            },
        };
        Ok(Some((found.data(&records.saved, key.as_deref())?, found)))
    }

    /// The parameter values of the records of the tables of `node` in
    /// `context`, a name for them all, and why a table cannot be edited.
    fn annotation_at(
        &self,
        context: ContextId,
        node: NodeId,
    ) -> (Vec<Result<Vec<Cell>, String>>, Option<String>) {
        // The same with every choice.
        let tables = self.graph.node(node).and_then(|n| n.annotate.as_ref());
        let keys: Vec<Result<Vec<Cell>, String>> = tables
            .into_iter()
            .flat_map(|a| &a.tables)
            .map(|&id| {
                let (table, _) = self.records(id)?;
                if self.held && !table.params.is_empty() {
                    return Err("waiting for the parameters".into());
                }
                let key = self.annotation_values(context, table)?;
                key.ok_or_else(|| "editing needs values for the parameters".to_owned())
            })
            .collect();
        let usable: Vec<String> = keys
            .iter()
            .filter_map(|k| Some(format!("{:?}", k.as_ref().ok()?)))
            .collect();
        let at = (!usable.is_empty()).then(|| usable.join(";"));
        (keys, at)
    }

    /// The records of every node which has them, for the values of the main
    /// context.
    pub fn annotation_views(&self) -> BTreeMap<NodeId, NodeAnnotations> {
        self.annotation_views_in(self.here())
    }

    /// The records of every node which has them, for the values of `context`:
    /// those of the key values there. Records and drafts are the same for
    /// every context with the same key values.
    pub fn annotation_views_in(&self, context: ContextId) -> BTreeMap<NodeId, NodeAnnotations> {
        if !self.contexts.contains(context) {
            return BTreeMap::new();
        }
        let annotated = self.graph.nodes().iter().filter(|n| n.annotate.is_some());
        annotated
            .map(|node| (node.id, self.annotation_view(context, node.id)))
            .collect()
    }

    fn annotation_view(&self, context: ContextId, node: NodeId) -> NodeAnnotations {
        let mut view = NodeAnnotations::default();
        let (keys, at) = self.annotation_at(context, node);
        let tables = self.graph.nodes()[node.0]
            .annotate
            .iter()
            .flat_map(|a| &a.tables);
        let mut problems = Vec::new();
        for (&id, key) in tables.zip(&keys) {
            let (items, unsaved, unusable) = match (self.records(id), key) {
                (Err(why), _) => (Vec::new(), 0, Some(why)),
                (Ok(_), Err(why)) => (Vec::new(), 0, Some(why.clone())),
                (Ok((_, records)), Ok(key)) => {
                    let current = records.working.iter().filter(|row| row.key == *key);
                    let mut items: Vec<Item> = current
                        .map(|row| {
                            let draft = records.drafts.iter().find(|d| d.row.id == row.id);
                            let (state, was) = match draft {
                                None => (ItemState::Saved, None),
                                Some(d) if d.replaces.is_none() => (ItemState::New, None),
                                Some(d) => {
                                    let before =
                                        records.saved.iter().find(|r| Some(r.id) == d.replaces);
                                    let was = before.and_then(|r| r.shape.clone());
                                    (
                                        ItemState::Changed,
                                        was.filter(|w| Some(w) != row.shape.as_ref()),
                                    )
                                }
                            };
                            Item {
                                id: row.id,
                                index: row.index,
                                shape: row.shape.clone(),
                                values: row.values.clone(),
                                state,
                                was,
                                text: None,
                            }
                        })
                        .collect();
                    // What is removed is still there, as it was, until it is saved.
                    let removed = records
                        .drafts
                        .iter()
                        .filter(|d| d.deleted && d.row.key == *key);
                    items.extend(removed.filter_map(|d| {
                        let row = records.saved.iter().find(|r| Some(r.id) == d.replaces)?;
                        Some(Item {
                            id: row.id,
                            index: row.index,
                            shape: row.shape.clone(),
                            values: row.values.clone(),
                            state: ItemState::Deleted,
                            was: None,
                            text: None,
                        })
                    }));
                    (items, records.drafts.len(), None)
                }
            };
            // The drafts of other values are there too.
            let unsaved = match (&unusable, self.records(id)) {
                (Some(_), Ok((_, records))) => records.drafts.len(),
                _ => unsaved,
            };
            problems.push(unusable);
            view.layers.push(items);
            view.unsaved.push(unsaved);
        }
        match at {
            Some(at) => {
                let history = self.metadata.history.get(&(node, at.clone()));
                view.undo = history.is_some_and(|h| !h.undo.is_empty());
                view.redo = history.is_some_and(|h| !h.redo.is_empty());
                view.at = Some(at);
            }
            None => {
                view.problem = problems.iter().flatten().next().cloned();
            }
        }
        view.unusable = problems;
        view
    }

    /// Changes the records, of the key values of the main context. Nothing
    /// happens if the parameters have other values by now than the user saw.
    pub fn annotate(&mut self, edit: &Edit) {
        self.annotate_in(self.main, edit);
    }

    /// Like [`Self::annotate`], of the key values `context` has (that of the
    /// tab edited in). Saving and reverting act on all drafts of the tables,
    /// whatever their key values.
    pub fn annotate_in(&mut self, context: ContextId, edit: &Edit) {
        let node = edit.node;
        match edit.change {
            Change::Save => return self.save_tables(node),
            Change::Revert => return self.revert_tables(node),
            _ => {}
        }
        if !self.contexts.contains(context) {
            return;
        }
        let (keys, at) = self.annotation_at(context, node);
        if at.as_deref() != Some(edit.at.as_str()) {
            return;
        }
        let Some(annotate) = self.graph.node(node).and_then(|n| n.annotate.clone()) else {
            return;
        };
        let at = edit.at.clone();
        let Some(step) = self.step(node, &annotate.tables, &keys, &at, &edit.change) else {
            return;
        };
        let table = annotate.tables[step.layer];
        let done = match self.apply_step(table, step) {
            Ok(done) => done,
            Err(error) => {
                let error = format!("cannot change the records: {error}");
                self.warnings.insert(node, error);
                return;
            }
        };
        let history = self.metadata.history.entry((node, at)).or_default();
        match edit.change {
            Change::Undo => {
                history.undo.pop();
                history.redo.push(reversed(done));
            }
            Change::Redo => {
                history.redo.pop();
                history.undo.push(done);
            }
            _ => {
                history.redo.clear();
                history.undo.push(done);
                if history.undo.len() > UNDOS {
                    history.undo.remove(0);
                }
            }
        }
        // Only drafts changed: what is computed from the table does not.
        self.schedule();
    }

    /// What the nodes bound to `table` are given now in `context`, by the
    /// bindings.
    fn consumed(&self, context: ContextId, table: MetadataId) -> Vec<(bool, Option<String>)> {
        let mut found: Vec<bool> = Vec::new();
        for input in self
            .chosen
            .graph(context)
            .nodes()
            .iter()
            .flat_map(|n| &n.inputs)
        {
            if let Binding::Table { table: t, all } = input.binding
                && t == table
                && !found.contains(&all)
            {
                found.push(all);
            }
        }
        found
            .into_iter()
            .map(|all| {
                let data = self.annotation_data(context, table, all).ok().flatten();
                (all, data.map(|(data, _)| database::digest(&data)))
            })
            .collect()
    }

    /// The tables of `node`.
    fn tables_of(&self, node: NodeId) -> Vec<MetadataId> {
        let annotate = self.graph.node(node).and_then(|n| n.annotate.as_ref());
        annotate.map(|a| a.tables.clone()).unwrap_or_default()
    }

    /// Saves the changes of the tables of `node`; the nodes computed from them
    /// are computed again if what they are given changed.
    fn save_tables(&mut self, node: NodeId) {
        for table in self.tables_of(node) {
            let contexts = self.contexts.ids();
            let before: Vec<_> = contexts.iter().map(|&c| self.consumed(c, table)).collect();
            let saved = match self.records(table) {
                Ok((found, records)) if !records.drafts.is_empty() => {
                    let found = found.clone();
                    let database = self.stored.database_mut().expect("there are records");
                    database.results.save_drafts(&found)
                }
                _ => continue,
            };
            match saved {
                Ok(rows) => {
                    self.metadata
                        .records
                        .insert(table, Ok(Records::new(rows, Vec::new())));
                    self.forget_steps(table);
                }
                Err(error) => {
                    let error = format!("cannot save the records: {error}");
                    self.warnings.insert(node, error);
                    continue;
                }
            }
            // In every context whose records changed.
            for (context, before) in contexts.into_iter().zip(before) {
                if self.consumed(context, table) != before {
                    let nodes = self.chosen.graph(context).table_dependents(table);
                    self.invalidate_in(context, nodes);
                }
            }
        }
        self.schedule();
    }

    /// Drops the changes of the tables of `node` which are not saved.
    fn revert_tables(&mut self, node: NodeId) {
        for table in self.tables_of(node) {
            let reverted = match self.records(table) {
                Ok((found, records)) if !records.drafts.is_empty() => {
                    let found = found.clone();
                    let database = self.stored.database_mut().expect("there are records");
                    database.results.revert_drafts(&found)
                }
                _ => continue,
            };
            match reverted {
                Ok(()) => {
                    if let Some(Ok(records)) = self.metadata.records.get_mut(&table) {
                        records.drafts.clear();
                        records.rebuild();
                    }
                    self.forget_steps(table);
                }
                Err(error) => {
                    let error = format!("cannot revert the changes: {error}");
                    self.warnings.insert(node, error);
                }
            }
        }
        self.schedule();
    }

    /// What can be taken back is gone with ids which are not those any more.
    fn forget_steps(&mut self, table: MetadataId) {
        let editing: Vec<NodeId> = self
            .graph
            .nodes()
            .iter()
            .filter(|n| {
                n.annotate
                    .as_ref()
                    .is_some_and(|a| a.tables.contains(&table))
            })
            .map(|n| n.id)
            .collect();
        self.metadata
            .history
            .retain(|(node, _), _| !editing.contains(node));
    }

    /// What `change` does; `None` if it does nothing.
    fn step(
        &self,
        node: NodeId,
        tables: &[MetadataId],
        keys: &[Result<Vec<Cell>, String>],
        at: &str,
        change: &Change,
    ) -> Option<Step> {
        let usable = |layer: usize| -> Option<(&Table, &Records, &Vec<Cell>)> {
            let (table, records) = self.records(*tables.get(layer)?).ok()?;
            Some((table, records, keys.get(layer)?.as_ref().ok()?))
        };
        let row = |layer: usize, id: i64| {
            let (_, records, key) = usable(layer)?;
            records
                .working
                .iter()
                .find(|r| r.id == id && r.key == *key)
                .cloned()
        };
        let history = || self.metadata.history.get(&(node, at.to_owned()));
        Some(match change {
            Change::Add {
                layer,
                index,
                shape,
                values,
            } => {
                let (table, records, key) = usable(*layer)?;
                valid(table, shape.as_ref(), values)?;
                let index = table.batch.then(|| index.unwrap_or(0));
                // One record for the same values: it is changed instead.
                let taken = records
                    .working
                    .iter()
                    .any(|r| r.key == *key && r.index == index);
                if !table.many && taken {
                    return None;
                }
                Step {
                    layer: *layer,
                    before: None,
                    after: Some(Row {
                        // Given by the database.
                        id: 0,
                        key: key.clone(),
                        index,
                        shape: shape.clone(),
                        values: values.clone(),
                    }),
                }
            }
            Change::Update {
                layer,
                id,
                shape,
                values,
            } => {
                let (table, ..) = usable(*layer)?;
                valid(table, shape.as_ref(), values)?;
                let before = row(*layer, *id)?;
                if before.shape == *shape && before.values == *values {
                    return None;
                }
                let after = Row {
                    shape: shape.clone(),
                    values: values.clone(),
                    ..before.clone()
                };
                Step {
                    layer: *layer,
                    before: Some(before),
                    after: Some(after),
                }
            }
            Change::Remove { layer, id } => Step {
                layer: *layer,
                before: Some(row(*layer, *id)?),
                after: None,
            },
            Change::Undo => reversed(history()?.undo.last()?.clone()),
            Change::Redo => history()?.redo.last()?.clone(),
            Change::Save | Change::Revert => return None,
        })
    }

    /// Writes a step to the drafts; returns it with the id a new record got.
    fn apply_step(&mut self, table: MetadataId, mut step: Step) -> Result<Step, String> {
        let database = self.stored.database_mut().ok_or("there is no database")?;
        let found = database
            .annotations
            .get(&table)
            .ok_or("there is no database")?
            .as_ref()?;
        let Some(Ok(records)) = self.metadata.records.get_mut(&table) else {
            return Err("they could not be read".into());
        };
        let results = &mut database.results;
        match (&step.before, &mut step.after) {
            (_, Some(after)) => {
                let existing = records.draft_of(after.id).cloned();
                let saved = (after.id > 0)
                    .then(|| records.saved.iter().find(|r| r.id == after.id))
                    .flatten();
                match saved {
                    // As it is saved: nothing to keep.
                    Some(saved) if same(saved, after) => {
                        if let Some(draft) = existing {
                            results.remove_draft(found, draft.id)?;
                            records.drafts.retain(|d| d.id != draft.id);
                        }
                    }
                    _ => {
                        // A new record has the id of its draft, negated.
                        let wanted = if after.id < 0 { -after.id } else { 0 };
                        let id = existing.as_ref().map_or(wanted, |d| d.id);
                        let replaces = (after.id > 0).then_some(after.id);
                        let draft = Draft {
                            id,
                            replaces,
                            deleted: false,
                            row: after.clone(),
                        };
                        let id = results.put_draft(found, &draft)?;
                        after.id = Draft::seen_as(replaces, id);
                        let draft = Draft {
                            id,
                            row: after.clone(),
                            ..draft
                        };
                        match records.drafts.iter_mut().find(|d| d.id == id) {
                            Some(found) => *found = draft,
                            None => records.drafts.push(draft),
                        }
                    }
                }
            }
            (Some(before), None) => {
                let existing = records.draft_of(before.id).cloned();
                if before.id < 0 {
                    if let Some(draft) = existing {
                        results.remove_draft(found, draft.id)?;
                        records.drafts.retain(|d| d.id != draft.id);
                    }
                } else {
                    let saved = records.saved.iter().find(|r| r.id == before.id);
                    let saved = saved.ok_or("the record is not there")?.clone();
                    let draft = Draft {
                        id: existing.as_ref().map_or(0, |d| d.id),
                        replaces: Some(before.id),
                        deleted: true,
                        row: saved,
                    };
                    let id = results.put_draft(found, &draft)?;
                    let draft = Draft { id, ..draft };
                    match records.drafts.iter_mut().find(|d| d.id == id) {
                        Some(found) => *found = draft,
                        None => records.drafts.push(draft),
                    }
                }
            }
            (None, None) => {}
        }
        records.rebuild();
        Ok(step)
    }
}

impl Engine {
    /// The tables of metadata and what the database has of them.
    pub fn metadata_status(&mut self) -> MetadataStatus {
        let mut status = MetadataStatus::default();
        let Some(database) = self.stored.database_mut() else {
            status.problem = Some("there is no database".into());
            return status;
        };
        let mut known = Vec::new();
        for metadata in self.graph.metadata() {
            let table = database.annotations.get(&metadata.id);
            let name = match table {
                Some(Ok(table)) => Some(table.name.clone()),
                _ => database.disabled.get(&metadata.id).map(|t| t.name.clone()),
            };
            known.extend(name);
            let records = self.metadata.records.get(&metadata.id);
            let (saved, unsaved) = match records {
                Some(Ok(records)) => (records.saved.len(), records.drafts.len()),
                _ => (0, 0),
            };
            let problem = match (table, records) {
                (Some(Err(why)), _) | (_, Some(Err(why))) => Some(why.clone()),
                (None, _) => Some("there is no database".to_owned()),
                _ => None,
            };
            let label = |&parameter: &crate::graph::ParamId| {
                self.graph
                    .parameter(parameter)
                    .map(|p| p.display_name())
                    .unwrap_or_default()
            };
            let editors = self.graph.nodes().iter().filter(|n| {
                n.annotate
                    .as_ref()
                    .is_some_and(|a| a.tables.contains(&metadata.id))
            });
            status.tables.push(TableStatus {
                model: metadata.name.clone(),
                keys: metadata.keys.iter().map(label).collect(),
                many: metadata.many,
                shape: metadata
                    .region
                    .as_ref()
                    .map(|r| format!("{:?}", r.shape).to_lowercase()),
                editors: editors.map(|n| n.name.clone()).collect(),
                saved,
                unsaved,
                problem,
            });
        }
        match database.results.stored_tables() {
            Ok(stored) => {
                status.unused = stored.into_iter().filter(|n| !known.contains(n)).collect();
            }
            Err(why) => status.problem = Some(why),
        }
        status
    }

    /// The table of the model called `model`, whether it can be used or not.
    fn model_table(&self, model: &str) -> Result<Table, String> {
        let metadata = self.graph.metadata().iter().find(|t| t.name == model);
        let metadata =
            metadata.ok_or_else(|| format!("there is no table of metadata `{model}`"))?;
        let database = self.stored.database().ok_or("there is no database")?;
        match database.annotations.get(&metadata.id) {
            Some(Ok(table)) => Ok(table.clone()),
            _ => database.disabled.get(&metadata.id).cloned().ok_or_else(|| {
                format!("`{model}` has no table in the database: it cannot be named")
            }),
        }
    }

    /// Makes what the database has of `model` fit its fields now, see
    /// [`crate::Results::migrate_table`].
    pub fn migrate_metadata(&mut self, model: &str) -> Result<String, String> {
        let table = self.model_table(model)?;
        let database = self.stored.database_mut().ok_or("there is no database")?;
        let said = database.results.migrate_table(&table)?;
        self.metadata_changed(&table);
        Ok(said)
    }

    /// Puts what the database has of `model` aside, see
    /// [`crate::Results::archive_table`].
    pub fn archive_metadata(&mut self, model: &str) -> Result<String, String> {
        let table = self.model_table(model)?;
        let database = self.stored.database_mut().ok_or("there is no database")?;
        let said = database.results.archive_table(&table)?;
        self.metadata_changed(&table);
        Ok(said)
    }

    /// Looks at the table again, and at what is computed from it.
    fn metadata_changed(&mut self, table: &Table) {
        let Some(database) = self.stored.database_mut() else {
            return;
        };
        let usable = database
            .results
            .prepare_table(table)
            .map(|()| table.clone());
        match usable {
            Ok(table) => {
                database.disabled.remove(&table.id);
                database.annotations.insert(table.id, Ok(table));
            }
            Err(why) => {
                database.disabled.insert(table.id, table.clone());
                database.annotations.insert(table.id, Err(why));
            }
        }
        self.read_annotations();
        self.invalidate_everywhere(|graph| graph.table_dependents(table.id));
        self.schedule();
    }
}

/// Whether `shape` and `values` are those of a record of `table`.
fn valid(table: &Table, shape: Option<&crate::shapes::Shape>, values: &[String]) -> Option<()> {
    if let Some(shape) = shape {
        shape.validate().ok()?;
    }
    table.cells(shape, values).ok().map(drop)
}

fn reversed(step: Step) -> Step {
    Step {
        layer: step.layer,
        before: step.after,
        after: step.before,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::{self, Memory};
    use crate::database::{Database, Results, Stored};
    use crate::graph::{
        Annotate, GraphBuilder, Input, Metadata, ParamId, ParamKey, Region, ShapeKind,
    };
    use crate::protocol::{Arg, Files, Output, Request};
    use crate::shapes::Shape;
    use crate::{Engine, Place};
    use std::sync::{Arc, Mutex};

    /// Records in memory, and nothing else.
    #[derive(Clone, Debug, Default)]
    struct Records(Arc<Mutex<Memory>>);

    impl Results for Records {
        fn annotations(&mut self, _: &annotations::Table) -> Result<Vec<Row>, String> {
            Ok(self.0.lock().unwrap().saved.clone())
        }
        fn drafts(&mut self, _: &annotations::Table) -> Result<Vec<Draft>, String> {
            Ok(self.0.lock().unwrap().drafts.clone())
        }
        fn put_draft(&mut self, _: &annotations::Table, draft: &Draft) -> Result<i64, String> {
            Ok(self.0.lock().unwrap().put_draft(draft))
        }
        fn remove_draft(&mut self, _: &annotations::Table, id: i64) -> Result<(), String> {
            self.0.lock().unwrap().remove_draft(id);
            Ok(())
        }
        fn save_drafts(&mut self, _: &annotations::Table) -> Result<Vec<Row>, String> {
            Ok(self.0.lock().unwrap().save_drafts())
        }
        fn revert_drafts(&mut self, _: &annotations::Table) -> Result<(), String> {
            self.0.lock().unwrap().drafts.clear();
            Ok(())
        }
        fn load(
            &mut self,
            _: &database::Table,
            _: &[Cell],
        ) -> Result<Option<(Stored, Files)>, String> {
            Ok(None)
        }
        fn save(
            &mut self,
            _: &database::Table,
            _: &[Cell],
            _: &Stored,
            _: &Files,
        ) -> Result<(), String> {
            Ok(())
        }
        fn discard(&mut self, _: &database::Table, _: &Stored) {}
        fn clear(&mut self, _: &database::Table) -> Result<(), String> {
            Ok(())
        }
        fn count(&mut self, _: &database::Table) -> Result<u64, String> {
            Ok(0)
        }
        fn read(
            &mut self,
            _: &database::Table,
            _: Option<(usize, bool)>,
            _: u64,
            _: Option<u64>,
        ) -> Result<Vec<Vec<Cell>>, String> {
            Ok(Vec::new())
        }
        fn read_keys(
            &mut self,
            _: &database::Table,
            _: Option<(usize, bool)>,
            _: u64,
            _: Option<u64>,
        ) -> Result<Vec<Vec<Cell>>, String> {
            Ok(Vec::new())
        }
    }

    const IMG: NodeId = NodeId(0);
    const FRAME: ParamKey = ParamKey::Explicit {
        parameter: ParamId(0),
    };
    const TABLE: MetadataId = MetadataId(0);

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

    fn rectangle(x: f64) -> Shape {
        Shape::Rectangle {
            x,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            label: None,
            color: None,
        }
    }

    /// `img(frame, brightness)`, edited with a table kept by the frame; `count`
    /// queries its records for the frame.
    fn engine_with(many: bool, memory: Memory) -> (Engine, Records) {
        let mut graph = GraphBuilder::new();
        let frame = graph.add_parameter("int", Some("frame".into()));
        let mut metadata = Metadata::new("Box", vec![frame], many);
        metadata.region = Some(Region {
            field: "area".into(),
            shape: ShapeKind::Rectangle,
        });
        let table = graph.push_table(metadata);
        let inputs = vec![
            input("frame", "int", Binding::Parameter { parameter: frame }),
            input("brightness", "int", Binding::Implicit),
        ];
        let img = graph.add_node("img", None, inputs, "ndarray").unwrap();
        graph.nodes[img.0].annotate = Some(Annotate {
            tables: vec![table],
        });
        let boxes = input("boxes", "list[Box]", Binding::Table { table, all: false });
        graph.add_node("count", None, vec![boxes], "int").unwrap();
        let built = graph.build().unwrap();
        let found = annotations::table(&built, table, "a.py").unwrap();
        let results = Records(Arc::new(Mutex::new(memory)));
        let mut engine = Engine::new(Place::Server);
        engine.set_database(Some(Database {
            results: Box::new(results.clone()),
            tables: Default::default(),
            mismatched: Default::default(),
            annotations: [(table, Ok(found))].into(),
            disabled: Default::default(),
            data: None,
        }));
        engine.set_graph(built);
        (engine, results)
    }

    fn engine() -> (Engine, Records) {
        engine_with(true, Memory::default())
    }

    /// `img(frame, boxes)` which edits a table and queries it too.
    fn engine_of_the_editor_which_queries() -> Engine {
        let mut graph = GraphBuilder::new();
        let frame = graph.add_parameter("int", Some("frame".into()));
        let mut metadata = Metadata::new("Box", vec![frame], true);
        metadata.region = Some(Region {
            field: "area".into(),
            shape: ShapeKind::Rectangle,
        });
        let table = graph.push_table(metadata);
        let inputs = vec![
            input("frame", "int", Binding::Parameter { parameter: frame }),
            input("boxes", "list[Box]", Binding::Table { table, all: false }),
        ];
        let img = graph.add_node("img", None, inputs, "ndarray").unwrap();
        graph.nodes[img.0].annotate = Some(Annotate {
            tables: vec![table],
        });
        let built = graph.build().unwrap();
        let found = annotations::table(&built, table, "a.py").unwrap();
        let mut engine = Engine::new(Place::Server);
        engine.set_database(Some(Database {
            results: Box::new(Records::default()),
            tables: Default::default(),
            mismatched: Default::default(),
            annotations: [(table, Ok(found))].into(),
            disabled: Default::default(),
            data: None,
        }));
        engine.set_graph(built);
        engine
    }

    /// How many boxes each run of `img` was given.
    fn seen_by_the_editor(engine: &mut Engine) -> Vec<usize> {
        let mut counts = Vec::new();
        for request in engine.take_requests() {
            if let Request::Run {
                run, node: 0, args, ..
            } = request
            {
                let found = args.iter().find_map(|a| match a {
                    Arg::Annotations { data, .. } => Some(data.values[0].len()),
                    _ => None,
                });
                counts.push(found.expect("it is given the records"));
                engine.done(run, Output::default());
            }
        }
        counts
    }

    /// How many boxes each run of `count` was given.
    fn counted(engine: &mut Engine) -> Vec<usize> {
        let mut counts = Vec::new();
        for request in engine.take_requests() {
            if let Request::Run {
                run, node: 1, args, ..
            } = request
            {
                let Some(Arg::Annotations { data, .. }) = args.first() else {
                    panic!("{args:?}");
                };
                counts.push(data.values[0].len());
                engine.done(run, Output::default());
            }
        }
        counts
    }

    fn view(engine: &Engine) -> NodeAnnotations {
        engine.annotation_views().remove(&IMG).unwrap()
    }

    fn edit(engine: &mut Engine, change: Change) {
        let at = view(engine).at.unwrap_or_default();
        engine.annotate(&Edit {
            node: IMG,
            at,
            change,
        });
    }

    fn add(engine: &mut Engine, x: f64) {
        let change = Change::Add {
            layer: 0,
            index: None,
            shape: Some(rectangle(x)),
            values: Vec::new(),
        };
        edit(engine, change);
    }

    fn xs(engine: &Engine) -> Vec<f64> {
        let layers = view(engine).layers;
        layers[0]
            .iter()
            .filter(|i| i.state != ItemState::Deleted)
            .filter_map(|i| match i.shape {
                Some(Shape::Rectangle { x, .. }) => Some(x),
                _ => None,
            })
            .collect()
    }

    fn saved(results: &Records) -> Vec<f64> {
        let saved = results.0.lock().unwrap().saved.clone();
        saved
            .iter()
            .filter_map(|r| match r.shape {
                Some(Shape::Rectangle { x, .. }) => Some(x),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn consumers_get_the_saved_records_and_wait_only_for_their_key() {
        let (mut e, results) = engine();
        assert!(view(&e).at.is_none());
        assert!(view(&e).problem.is_some());
        assert!(counted(&mut e).is_empty());
        // The brightness is not needed, nor the image.
        e.set_parameter(FRAME, Some("1".into()));
        assert_eq!(counted(&mut e), [0]);
        add(&mut e, 5.0);
        // Seen by the user, not saved, so not by nodes.
        assert_eq!(xs(&e), [5.0]);
        assert!(counted(&mut e).is_empty());
        assert!(saved(&results).is_empty());
        edit(&mut e, Change::Save);
        assert_eq!(saved(&results), [5.0]);
        assert_eq!(counted(&mut e), [1]);
        // Moving to another frame and back.
        e.set_parameter(FRAME, Some("2".into()));
        assert_eq!(counted(&mut e), [0]);
        assert!(xs(&e).is_empty());
        e.set_parameter(FRAME, Some("1".into()));
        assert_eq!(counted(&mut e), [1]);
        assert_eq!(xs(&e), [5.0]);
    }

    #[test]
    fn changes_are_kept_apart_until_they_are_saved() {
        let (mut e, results) = engine();
        e.set_parameter(FRAME, Some("1".into()));
        add(&mut e, 1.0);
        assert_eq!(view(&e).unsaved, [1]);
        assert!(view(&e).layers[0][0].unsaved());
        assert!(view(&e).layers[0][0].id < 0);
        assert!(view(&e).is_unsaved());
        // Drafts are in the database, and are there after a restart.
        let memory = results.0.lock().unwrap().clone();
        assert_eq!(memory.drafts.len(), 1);
        let (mut again, _) = engine_with(true, memory);
        again.set_parameter(FRAME, Some("1".into()));
        assert_eq!(xs(&again), [1.0]);
        assert_eq!(view(&again).unsaved, [1]);
        edit(&mut e, Change::Save);
        assert_eq!(view(&e).unsaved, [0]);
        assert!(view(&e).layers[0][0].id > 0);
        assert!(!view(&e).layers[0][0].unsaved());
        assert!(results.0.lock().unwrap().drafts.is_empty());
        // Changing a saved one, and removing another, are drafts too.
        add(&mut e, 2.0);
        edit(&mut e, Change::Save);
        let [first, second] = [0, 1].map(|i| view(&e).layers[0][i].id);
        let shape = Some(rectangle(9.0));
        edit(
            &mut e,
            Change::Update {
                layer: 0,
                id: first,
                shape,
                values: Vec::new(),
            },
        );
        edit(
            &mut e,
            Change::Remove {
                layer: 0,
                id: second,
            },
        );
        assert_eq!(xs(&e), [9.0]);
        assert_eq!(saved(&results), [1.0, 2.0]);
        assert_eq!(view(&e).unsaved, [2]);
        assert_eq!(view(&e).layers[0][0].id, first);
        assert!(view(&e).layers[0][0].unsaved());
        // What is changed or removed is told apart, and what was is kept.
        let items = view(&e).layers.remove(0);
        assert_eq!(items[0].state, ItemState::Changed);
        assert_eq!(items[0].was, Some(rectangle(1.0)));
        assert_eq!((items[1].id, items[1].state), (second, ItemState::Deleted));
        assert_eq!(items[1].shape, Some(rectangle(2.0)));
        edit(&mut e, Change::Save);
        assert_eq!(saved(&results), [9.0]);
        assert_eq!(view(&e).unsaved, [0]);
    }

    #[test]
    fn a_node_which_edits_a_table_and_queries_it_is_computed_again_when_it_is_saved() {
        let mut e = engine_of_the_editor_which_queries();
        e.set_parameter(FRAME, Some("1".into()));
        assert_eq!(seen_by_the_editor(&mut e), [0]);
        add(&mut e, 1.0);
        add(&mut e, 2.0);
        // What is not saved does not change what it is given.
        assert!(seen_by_the_editor(&mut e).is_empty());
        edit(&mut e, Change::Save);
        assert_eq!(seen_by_the_editor(&mut e), [2]);
        // Nor does saving what is not there, or dropping.
        edit(&mut e, Change::Save);
        add(&mut e, 3.0);
        edit(&mut e, Change::Revert);
        assert!(seen_by_the_editor(&mut e).is_empty());
        let id = view(&e).layers[0][0].id;
        edit(&mut e, Change::Remove { layer: 0, id });
        edit(&mut e, Change::Save);
        assert_eq!(seen_by_the_editor(&mut e), [1]);
    }

    #[test]
    fn what_is_said_of_the_tables_is_what_there_is() {
        let (mut e, _) = engine();
        e.set_parameter(FRAME, Some("1".into()));
        let status = e.metadata_status();
        let [table] = &status.tables[..] else {
            panic!("{status:?}");
        };
        assert_eq!(table.model, "Box");
        assert_eq!(table.keys, ["frame"]);
        assert_eq!((table.saved, table.unsaved), (0, 0));
        assert_eq!(table.editors, ["img"]);
        assert_eq!(table.shape.as_deref(), Some("rectangle"));
        assert!(table.many && table.problem.is_none());
        add(&mut e, 1.0);
        edit(&mut e, Change::Save);
        add(&mut e, 2.0);
        add(&mut e, 3.0);
        let status = e.metadata_status();
        assert_eq!((status.tables[0].saved, status.tables[0].unsaved), (1, 2));
        assert!(status.unused.is_empty() && status.problem.is_none());
        // Without a database there is nothing to migrate or put aside.
        assert!(
            e.migrate_metadata("Box")
                .unwrap_err()
                .contains("there is no database")
        );
        assert!(
            e.archive_metadata("Box")
                .unwrap_err()
                .contains("there is no database")
        );
        assert!(
            e.migrate_metadata("Nothing")
                .unwrap_err()
                .contains("no table of metadata")
        );
        // What cannot be used is told, and named for those who deal with it.
        let mut database = e.stored.take_database().unwrap();
        let table = database.annotations.remove(&TABLE).unwrap().unwrap();
        database
            .annotations
            .insert(TABLE, Err("made for another model".into()));
        database.disabled.insert(TABLE, table);
        e.set_database(Some(database));
        let status = e.metadata_status();
        assert_eq!(
            status.tables[0].problem.as_deref(),
            Some("made for another model")
        );
        assert_eq!(e.model_table("Box").unwrap().model, "Box");
    }

    #[test]
    fn changes_are_taken_back_and_made_again() {
        let (mut e, _) = engine();
        e.set_parameter(FRAME, Some("1".into()));
        add(&mut e, 1.0);
        let id = view(&e).layers[0][0].id;
        let shape = Some(rectangle(2.0));
        let values = Vec::new();
        edit(
            &mut e,
            Change::Update {
                layer: 0,
                id,
                shape,
                values,
            },
        );
        edit(&mut e, Change::Remove { layer: 0, id });
        assert!(xs(&e).is_empty());
        assert_eq!(view(&e).unsaved, [0]);
        for expected in [vec![2.0], vec![1.0], vec![]] {
            edit(&mut e, Change::Undo);
            assert_eq!(xs(&e), expected);
        }
        assert!(!view(&e).undo);
        edit(&mut e, Change::Redo);
        edit(&mut e, Change::Redo);
        assert_eq!(xs(&e), [2.0]);
        // The same one as before.
        assert_eq!(view(&e).layers[0][0].id, id);
        // Another change ends what could be made again.
        add(&mut e, 3.0);
        assert!(!view(&e).redo);
    }

    #[test]
    fn taking_back_what_changed_a_saved_record_leaves_no_draft() {
        let (mut e, results) = engine();
        e.set_parameter(FRAME, Some("1".into()));
        add(&mut e, 1.0);
        edit(&mut e, Change::Save);
        let id = view(&e).layers[0][0].id;
        let shape = Some(rectangle(2.0));
        edit(
            &mut e,
            Change::Update {
                layer: 0,
                id,
                shape,
                values: Vec::new(),
            },
        );
        edit(&mut e, Change::Remove { layer: 0, id });
        assert_eq!(view(&e).unsaved, [1]);
        // Saving ends what could be taken back.
        assert!(view(&e).undo);
        edit(&mut e, Change::Undo);
        edit(&mut e, Change::Undo);
        assert_eq!(xs(&e), [1.0]);
        assert_eq!(view(&e).unsaved, [0]);
        assert!(results.0.lock().unwrap().drafts.is_empty());
        // Putting back what it was is no change either.
        let shape = Some(rectangle(5.0));
        edit(
            &mut e,
            Change::Update {
                layer: 0,
                id,
                shape,
                values: Vec::new(),
            },
        );
        let shape = Some(rectangle(1.0));
        edit(
            &mut e,
            Change::Update {
                layer: 0,
                id,
                shape,
                values: Vec::new(),
            },
        );
        assert_eq!(view(&e).unsaved, [0]);
        add(&mut e, 7.0);
        edit(&mut e, Change::Save);
        assert!(!view(&e).undo);
    }

    #[test]
    fn editing_in_a_context_edits_the_records_of_its_key_values() {
        let (mut e, results) = engine();
        e.set_parameter(FRAME, Some("1".into()));
        let at_frame = |e: &mut Engine, context, frame: &str| {
            let values = [(FRAME, Some(frame.to_owned()))].into();
            let root = crate::engine::ROOT;
            let set = e.set_context(
                context,
                root,
                values,
                Default::default(),
                Default::default(),
            );
            set.unwrap();
        };
        at_frame(&mut e, 7, "2");
        at_frame(&mut e, 8, "2");
        let seen = |e: &Engine, context| -> Vec<f64> {
            let view = e.annotation_views_in(context).remove(&IMG).unwrap();
            let items = view.layers[0].iter();
            let xs = items.filter_map(|i| match i.shape {
                Some(Shape::Rectangle { x, .. }) => Some(x),
                _ => None,
            });
            xs.collect()
        };
        let at = e.annotation_views_in(7)[&IMG].at.clone().unwrap();
        let change = Change::Add {
            layer: 0,
            index: None,
            shape: Some(rectangle(3.0)),
            values: Vec::new(),
        };
        e.annotate_in(
            7,
            &Edit {
                node: IMG,
                at: at.clone(),
                change: change.clone(),
            },
        );
        // Of frame 2, whichever context shows it; not of frame 1.
        assert_eq!(seen(&e, 7), [3.0]);
        assert_eq!(seen(&e, 8), [3.0]);
        assert!(xs(&e).is_empty());
        // What another context's values are not, nothing changes.
        e.annotate(&Edit {
            node: IMG,
            at,
            change,
        });
        assert!(xs(&e).is_empty());
        // Saving saves all drafts, from wherever.
        edit(&mut e, Change::Save);
        assert_eq!(saved(&results), [3.0]);
    }

    #[test]
    fn changes_can_be_dropped() {
        let (mut e, results) = engine();
        e.set_parameter(FRAME, Some("1".into()));
        add(&mut e, 1.0);
        edit(&mut e, Change::Save);
        let id = view(&e).layers[0][0].id;
        add(&mut e, 2.0);
        edit(&mut e, Change::Remove { layer: 0, id });
        assert_eq!(xs(&e), [2.0]);
        edit(&mut e, Change::Revert);
        assert_eq!(xs(&e), [1.0]);
        assert_eq!(view(&e).unsaved, [0]);
        assert!(!view(&e).undo);
        assert!(results.0.lock().unwrap().drafts.is_empty());
        assert_eq!(saved(&results), [1.0]);
    }

    #[test]
    fn saving_computes_again_only_what_changed() {
        let (mut e, _) = engine();
        e.set_parameter(FRAME, Some("1".into()));
        assert_eq!(counted(&mut e), [0]);
        add(&mut e, 1.0);
        edit(&mut e, Change::Save);
        assert_eq!(counted(&mut e), [1]);
        // Saving nothing, or what changes nothing for it.
        edit(&mut e, Change::Save);
        assert!(counted(&mut e).is_empty());
        e.set_parameter(FRAME, Some("2".into()));
        assert_eq!(counted(&mut e), [0]);
        add(&mut e, 1.0);
        edit(&mut e, Change::Save);
        // Of frame 1, which is not its frame.
        assert_eq!(counted(&mut e), [1]);
        e.set_parameter(FRAME, Some("3".into()));
        assert_eq!(counted(&mut e), [0]);
        let other = view(&e).at.clone();
        edit(&mut e, Change::Save);
        assert_eq!(view(&e).at, other);
        assert!(counted(&mut e).is_empty());
    }

    #[test]
    fn a_save_without_values_for_the_parameters_works() {
        let (mut e, results) = engine();
        e.set_parameter(FRAME, Some("1".into()));
        add(&mut e, 1.0);
        e.set_parameter(FRAME, Some("x".into()));
        assert!(view(&e).at.is_none());
        // Without a value editing is not possible, saving is.
        add(&mut e, 2.0);
        e.annotate(&Edit {
            node: IMG,
            at: String::new(),
            change: Change::Save,
        });
        assert_eq!(saved(&results), [1.0]);
    }

    #[test]
    fn a_table_with_one_record_per_key_has_one() {
        let (mut e, _) = engine_with(false, Memory::default());
        e.set_parameter(FRAME, Some("1".into()));
        add(&mut e, 1.0);
        // It is changed instead.
        add(&mut e, 2.0);
        assert_eq!(xs(&e), [1.0]);
        e.set_parameter(FRAME, Some("2".into()));
        add(&mut e, 3.0);
        assert_eq!(xs(&e), [3.0]);
        let id = view(&e).layers[0][0].id;
        edit(&mut e, Change::Remove { layer: 0, id });
        add(&mut e, 4.0);
        assert_eq!(xs(&e), [4.0]);
    }

    #[test]
    fn changes_for_other_values_are_not_applied() {
        let (mut e, _) = engine();
        e.set_parameter(FRAME, Some("1".into()));
        let at = view(&e).at.unwrap();
        e.set_parameter(FRAME, Some("2".into()));
        let change = Change::Add {
            layer: 0,
            index: None,
            shape: Some(rectangle(1.0)),
            values: Vec::new(),
        };
        e.annotate(&Edit {
            node: IMG,
            at,
            change,
        });
        assert!(xs(&e).is_empty());
        e.set_parameter(FRAME, Some("1".into()));
        assert!(xs(&e).is_empty());
    }

    #[test]
    fn a_shape_has_to_be_what_the_model_has() {
        let (mut e, _) = engine();
        e.set_parameter(FRAME, Some("1".into()));
        let nothing = Change::Add {
            layer: 0,
            index: None,
            shape: None,
            values: Vec::new(),
        };
        edit(&mut e, nothing);
        let point = Shape::Point {
            x: 1.0,
            y: 1.0,
            label: None,
            color: None,
        };
        let wrong = Change::Add {
            layer: 0,
            index: None,
            shape: Some(point),
            values: Vec::new(),
        };
        edit(&mut e, wrong);
        let not_a_rectangle = Shape::Rectangle {
            x: 0.0,
            y: 0.0,
            w: -1.0,
            h: 1.0,
            label: None,
            color: None,
        };
        let invalid = Change::Add {
            layer: 0,
            index: None,
            shape: Some(not_a_rectangle),
            values: Vec::new(),
        };
        edit(&mut e, invalid);
        assert!(view(&e).layers[0].is_empty());
        assert_eq!(view(&e).unsaved, [0]);
    }

    #[test]
    fn a_table_which_cannot_be_used_says_why_and_nothing_else_is_affected() {
        let (mut e, results) = engine();
        let table = e.stored.database().unwrap().annotations[&TABLE].clone();
        let mut database = e.stored.take_database().unwrap();
        database
            .annotations
            .insert(TABLE, Err("its model changed".into()));
        e.set_database(Some(database));
        e.set_parameter(FRAME, Some("1".into()));
        let seen = view(&e);
        assert_eq!(seen.unusable, [Some("its model changed".to_owned())]);
        assert!(seen.at.is_none());
        add(&mut e, 1.0);
        assert!(results.0.lock().unwrap().drafts.is_empty());
        // What is computed from it says so.
        let requests = e.take_requests();
        assert!(requests.is_empty(), "{requests:?}");
        drop(table);
    }

    #[test]
    fn a_table_kept_by_a_node_returning_a_parameter_waits_for_it() {
        let mut graph = GraphBuilder::new();
        let sample = graph
            .add_node("sample", None, vec![], "Parameter[int]")
            .unwrap();
        let frame = graph.add_parameter("int", Some("sample".into()));
        graph.parameters[frame.0].source = Some(sample);
        let table = graph.push_table(Metadata::new("Note", vec![frame], false));
        let inputs = vec![input(
            "frame",
            "int",
            Binding::Parameter { parameter: frame },
        )];
        let img = graph.add_node("img", None, inputs, "ndarray").unwrap();
        graph.nodes[img.0].annotate = Some(Annotate {
            tables: vec![table],
        });
        let built = graph.build().unwrap();
        let found = annotations::table(&built, table, "a.py").unwrap();
        assert_eq!(found.params.len(), 1);
        let mut e = Engine::new(Place::Server);
        e.set_database(Some(Database {
            results: Box::new(Records::default()),
            tables: Default::default(),
            mismatched: Default::default(),
            annotations: [(table, Ok(found))].into(),
            disabled: Default::default(),
            data: None,
        }));
        e.set_graph(built);

        // The node has not said what the parameter is yet.
        assert!(e.annotation_views()[&img].at.is_none());
        let run = e
            .take_requests()
            .into_iter()
            .find_map(|r| match r {
                Request::Run { run, node, .. } if node == sample.0 => Some(run),
                _ => None,
            })
            .expect("the node defining the parameter runs");
        let limits = crate::value::Limits {
            default: Some("3".into()),
            ..Default::default()
        };
        e.done(
            run,
            Output {
                parameter: Some(Box::new(limits)),
                ..Output::default()
            },
        );
        assert!(e.annotation_views()[&img].at.is_some());
    }
}
