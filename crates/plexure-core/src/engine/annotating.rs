//! What the engine does with annotations (see [`crate::annotations`]): it has
//! all rows of the database, changes them as the user says, remembers how to take
//! that back, and computes again what depends on what changed.

use super::Engine;
use crate::annotations::{Change, Edit, Item, NodeAnnotations, Row, Table};
use crate::database::{self, Cell};
use crate::graph::Query;
use crate::graph::{Binding, NodeId};
use crate::protocol::QueryData;
use std::collections::BTreeMap;

/// The most changes which can be taken back, per node and parameter values.
const UNDOS: usize = 200;

/// One change to a row: what it was and what it became, `None` for not there.
#[derive(Clone, Debug)]
pub(super) struct Step {
    layer: usize,
    before: Option<Row>,
    after: Option<Row>,
}

#[derive(Debug, Default)]
pub(super) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl Engine {
    /// Reads all annotations of the database.
    pub(super) fn read_annotations(&mut self) {
        self.annotations.clear();
        self.history.clear();
        let Some(database) = &mut self.database else {
            return;
        };
        for (&of, table) in &database.annotations {
            let rows = match table {
                Err(why) => Err(why.clone()),
                Ok(table) => database
                    .results
                    .annotations(table)
                    .map_err(|error| format!("cannot read the database: {error}")),
            };
            self.annotations.insert(of, rows);
        }
    }

    /// The table and rows of a layer, or why there are none.
    fn layer(&self, node: NodeId, layer: usize) -> Result<(&Table, &[Row]), String> {
        let database = self.database.as_ref().ok_or("there is no database")?;
        let table = database
            .annotations
            .get(&(node, layer))
            .ok_or("there is no database")?
            .as_ref()?;
        match self.annotations.get(&(node, layer)) {
            Some(Ok(rows)) => Ok((table, rows)),
            Some(Err(why)) => Err(why.clone()),
            None => Err("there is no database".into()),
        }
    }

    /// What the annotations of `node` are kept by for the current values; `None`
    /// while one is missing.
    fn annotation_values(&self, table: &Table) -> Result<Option<Vec<Cell>>, String> {
        table.key(&self.graph, |param| {
            self.resolved(param).filter(|_| !self.pending(param))
        })
    }

    /// What a node bound to a layer is given, and whether the images are a
    /// batch; `None` while a parameter has no value.
    pub(super) fn annotation_data(
        &self,
        node: NodeId,
        layer: usize,
        all: bool,
    ) -> Result<Option<(QueryData, bool)>, String> {
        let (table, rows) = self.layer(node, layer)?;
        let key = match all {
            true => None,
            false => match self.annotation_values(table)? {
                Some(key) => Some(key),
                None => return Ok(None),
            },
        };
        Ok(Some((table.data(rows, key.as_deref())?, table.batch)))
    }

    /// The current parameter values of the annotations of `node`, and a name
    /// for them.
    fn annotation_at(&self, node: NodeId) -> Result<(Vec<Cell>, String), String> {
        // All layers are kept by the same.
        let (table, _) = self.layer(node, 0)?;
        if self.held && !self.graph.annotation_key(node).is_empty() {
            return Err("waiting for the parameters".into());
        }
        let key = self.annotation_values(table)?;
        let key = key.ok_or("annotating needs values for the parameters")?;
        let at = format!("{key:?}");
        Ok((key, at))
    }

    /// The annotations of every node which has them, for the current values.
    pub fn annotation_views(&self) -> BTreeMap<NodeId, NodeAnnotations> {
        let annotated = self.graph.nodes().iter().filter(|n| n.annotate.is_some());
        annotated
            .map(|node| (node.id, self.annotation_view(node.id)))
            .collect()
    }

    fn annotation_view(&self, node: NodeId) -> NodeAnnotations {
        let mut view = NodeAnnotations::default();
        let found = self.annotation_at(node).and_then(|(key, at)| {
            let annotate = self.graph.nodes()[node.0].annotate.as_ref();
            let layers = annotate.map_or(0, |a| a.layers.len());
            let items = (0..layers).map(|layer| {
                let (_, rows) = self.layer(node, layer)?;
                let current = rows.iter().filter(|row| row.key == key);
                let items = current.map(|row| Item {
                    id: row.id,
                    index: row.index,
                    shape: row.shape.clone(),
                    values: row.values.clone(),
                });
                Ok(items.collect())
            });
            Ok((at, items.collect::<Result<Vec<_>, String>>()?))
        });
        match found {
            Ok((at, layers)) => {
                let history = self.history.get(&(node, at.clone()));
                view.undo = history.is_some_and(|h| !h.undo.is_empty());
                view.redo = history.is_some_and(|h| !h.redo.is_empty());
                view.layers = layers;
                view.at = Some(at);
            }
            Err(why) => view.problem = Some(why),
        }
        view
    }

    /// Changes annotations. Nothing happens if the parameters have other values
    /// by now than the user saw.
    pub fn annotate(&mut self, edit: &Edit) {
        let node = edit.node;
        let Ok((key, at)) = self.annotation_at(node) else {
            return;
        };
        if at != edit.at {
            return;
        }
        let Some(step) = self.step(node, &key, &at, &edit.change) else {
            return;
        };
        // What the nodes bound to the layer are given now.
        let consumers = self.consumers(node, step.layer);
        let given = |engine: &Self, binding: &Binding| match *binding {
            Binding::Query {
                node,
                what: Query::Annotations { layer, all },
            } => engine
                .annotation_data(node, layer, all)
                .ok()
                .flatten()
                .map(|(data, _)| database::digest(&data)),
            _ => None,
        };
        let before: Vec<_> = consumers.iter().map(|b| given(self, b)).collect();

        let done = match self.apply_step(node, step) {
            Ok(done) => done,
            Err(error) => {
                let error = format!("cannot change the annotations: {error}");
                self.warnings.insert(node, error);
                return;
            }
        };
        let history = self.history.entry((node, at)).or_default();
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
        for (binding, before) in consumers.iter().zip(before) {
            if given(self, binding) != before {
                self.invalidate(self.graph.annotation_dependents(*binding));
            }
        }
        self.schedule();
    }

    /// The bindings to a layer, each once.
    fn consumers(&self, node: NodeId, layer: usize) -> Vec<Binding> {
        let inputs = self.graph.nodes().iter().flat_map(|n| &n.inputs);
        let mut found = Vec::new();
        for input in inputs {
            let ours = matches!(
                input.binding,
                Binding::Query { node: n, what: Query::Annotations { layer: l, .. } }
                    if n == node && l == layer
            );
            if ours && !found.contains(&input.binding) {
                found.push(input.binding);
            }
        }
        found
    }

    /// What `change` does; `None` if it does nothing.
    fn step(&self, node: NodeId, key: &[Cell], at: &str, change: &Change) -> Option<Step> {
        let row = |layer: usize, id: i64| {
            let (_, rows) = self.layer(node, layer).ok()?;
            rows.iter().find(|r| r.id == id && r.key == key).cloned()
        };
        let history = || self.history.get(&(node, at.to_owned()));
        Some(match change {
            Change::Add {
                layer,
                index,
                shape,
                values,
            } => {
                shape.validate().ok()?;
                let (table, _) = self.layer(node, *layer).ok()?;
                table.cells(shape, values).ok()?;
                Step {
                    layer: *layer,
                    before: None,
                    after: Some(Row {
                        // Given by the database.
                        id: 0,
                        key: key.to_vec(),
                        index: table.batch.then(|| index.unwrap_or(0)),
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
                shape.validate().ok()?;
                let (table, _) = self.layer(node, *layer).ok()?;
                table.cells(shape, values).ok()?;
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
        })
    }

    /// Writes a step to the database; returns it with the id a new row got.
    fn apply_step(&mut self, node: NodeId, mut step: Step) -> Result<Step, String> {
        let layer = (node, step.layer);
        let database = self.database.as_mut().ok_or("there is no database")?;
        let table = database
            .annotations
            .get(&layer)
            .ok_or("there is no database")?
            .as_ref()?;
        let Some(Ok(rows)) = self.annotations.get_mut(&layer) else {
            return Err("they could not be read".into());
        };
        match (&step.before, &mut step.after) {
            (before, Some(after)) => {
                // Zero is a row which never was there.
                let id = before.as_ref().map(|r| r.id).unwrap_or(after.id);
                let id = (id != 0).then_some(id);
                after.id = database.results.put_annotation(table, id, after)?;
                match rows.binary_search_by_key(&after.id, |r| r.id) {
                    Ok(i) => rows[i] = after.clone(),
                    Err(i) => rows.insert(i, after.clone()),
                }
            }
            (Some(before), None) => {
                database.results.remove_annotation(table, before.id)?;
                rows.retain(|r| r.id != before.id);
            }
            (None, None) => {}
        }
        Ok(step)
    }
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
    use crate::annotations;
    use crate::database::{Database, Results, Stored};
    use crate::graph::{Annotate, GraphBuilder, Input, Layer, ParamKey, ShapeKind};
    use crate::protocol::{Arg, Output, Request};
    use crate::shapes::Shape;
    use crate::{Engine, Place};

    /// Annotations in memory, and nothing else.
    #[derive(Debug, Default)]
    struct Memory {
        rows: Vec<Row>,
        last: i64,
    }

    impl Results for Memory {
        fn annotations(&mut self, _: &annotations::Table) -> Result<Vec<Row>, String> {
            Ok(self.rows.clone())
        }
        fn put_annotation(
            &mut self,
            _: &annotations::Table,
            id: Option<i64>,
            row: &Row,
        ) -> Result<i64, String> {
            let id = id.unwrap_or_else(|| {
                self.last += 1;
                self.last
            });
            self.rows.retain(|r| r.id != id);
            self.rows.push(Row { id, ..row.clone() });
            Ok(id)
        }
        fn remove_annotation(&mut self, _: &annotations::Table, id: i64) -> Result<(), String> {
            self.rows.retain(|r| r.id != id);
            Ok(())
        }
        fn load(&mut self, _: &database::Table, _: &[Cell]) -> Result<Option<Stored>, String> {
            Ok(None)
        }
        fn save(&mut self, _: &database::Table, _: &[Cell], _: &Stored) -> Result<(), String> {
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
    const FRAME: ParamKey = ParamKey::Implicit {
        node: IMG,
        input: 0,
    };

    fn input(name: &str, ty: &str, binding: Binding) -> Input {
        Input {
            name: name.into(),
            ty: ty.into(),
            binding,
            default: None,
            choices: None,
        }
    }

    /// img(frame, brightness), annotated by frame; count(boxes) of the current
    /// ones.
    fn engine() -> Engine {
        let mut graph = GraphBuilder::new();
        let inputs = vec![
            input("frame", "int", Binding::Implicit),
            input("brightness", "int", Binding::Implicit),
        ];
        let img = graph.add_node("img", None, inputs, "ndarray").unwrap();
        let layers = vec![Layer {
            name: "Rectangle".into(),
            shape: ShapeKind::Rectangle,
            fields: Vec::new(),
        }];
        let key = Some(vec![FRAME]);
        graph.nodes[img.0].annotate = Some(Annotate { layers, key });
        let binding = Binding::Query {
            node: img,
            what: Query::Annotations {
                layer: 0,
                all: false,
            },
        };
        let boxes = input("boxes", "list[plexure.Rectangle]", binding);
        graph.add_node("count", None, vec![boxes], "int").unwrap();
        let table = annotations::table(&graph.clone().build().unwrap(), img, 0, "a.py").unwrap();
        let mut engine = Engine::new(Place::Server);
        engine.set_database(Some(Database {
            results: Box::new(Memory::default()),
            tables: Default::default(),
            annotations: [((img, 0), Ok(table))].into(),
            data: None,
        }));
        engine.set_graph(graph.build().unwrap());
        engine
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

    fn view(engine: &Engine) -> NodeAnnotations {
        engine.annotation_views().remove(&IMG).unwrap()
    }

    fn edit(engine: &mut Engine, change: Change) {
        let at = view(engine).at.unwrap();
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
            shape: rectangle(x),
            values: Vec::new(),
        };
        edit(engine, change);
    }

    fn xs(engine: &Engine) -> Vec<f64> {
        let layers = view(engine).layers;
        layers[0]
            .iter()
            .filter_map(|i| match i.shape {
                Shape::Rectangle { x, .. } => Some(x),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn consumers_get_the_current_annotations_and_wait_only_for_their_key() {
        let mut e = engine();
        assert!(view(&e).at.is_none());
        assert!(counted(&mut e).is_empty());
        // The brightness is not needed, nor the image.
        e.set_parameter(FRAME, Some("1".into()));
        assert_eq!(counted(&mut e), [0]);
        add(&mut e, 5.0);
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
    fn changes_are_taken_back_and_made_again() {
        let mut e = engine();
        e.set_parameter(FRAME, Some("1".into()));
        add(&mut e, 1.0);
        let id = view(&e).layers[0][0].id;
        let shape = rectangle(2.0);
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
    fn changes_for_other_values_are_not_applied() {
        let mut e = engine();
        e.set_parameter(FRAME, Some("1".into()));
        let at = view(&e).at.unwrap();
        e.set_parameter(FRAME, Some("2".into()));
        let change = Change::Add {
            layer: 0,
            index: None,
            shape: rectangle(1.0),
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
}
