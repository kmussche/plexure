//! Annotations: shapes the user draws on the images of a node
//! (`@image(annotate=...)`), kept in the database and given to nodes bound to
//! them with `annotations(node)`.
//!
//! They are kept by the values of the parameters of [`Graph::annotation_key`], and
//! for a batch by the image in it. This says what their table is and what the
//! worker is given; reading and writing is for the frontend (see
//! [`crate::database::Results`]).

use crate::cache::Value;
use crate::database::{self, Cell, Column, ColumnType};
use crate::graph::{Graph, NodeId, ParamKey, ShapeKind};
use crate::protocol::QueryData;
use crate::shapes::Shape;
use crate::table;
use crate::value::{Choices, Kind, ValueType};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::collections::HashSet;

/// The columns of an annotation besides those of the parameters, in the table
/// and in the data frame.
pub const ID: &str = "id";
pub const INDEX: &str = "index";
const TEXTS: [&str; 2] = ["label", "color"];
/// The corners of a polygon: JSON in the table, a list of pairs in the data
/// frame.
const POINTS: &str = "points";
/// The Polars data type the worker makes of [`POINTS`].
const POINTS_DTYPE: &str = "Points";

/// The columns of the geometry of `shape`, with their SQL and Polars types.
fn geometry_columns(shape: ShapeKind) -> &'static [(&'static str, &'static str, &'static str)] {
    const fn number(name: &'static str) -> (&'static str, &'static str, &'static str) {
        (name, "REAL", "Float64")
    }
    match shape {
        ShapeKind::Rectangle => const { &[number("x"), number("y"), number("w"), number("h")] },
        ShapeKind::Point => const { &[number("x"), number("y")] },
        ShapeKind::Polygon => &[(POINTS, "TEXT", POINTS_DTYPE)],
    }
}

/// What is in the columns of the geometry of `shape`.
fn geometry(shape: &Shape) -> Vec<Json> {
    match shape {
        Shape::Rectangle { x, y, w, h, .. } => vec![json!(x), json!(y), json!(w), json!(h)],
        Shape::Point { x, y, .. } => vec![json!(x), json!(y)],
        Shape::Polygon { points, .. } => vec![json!(points)],
    }
}

/// One annotation of a table.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: i64,
    /// The values of [`Table::params`].
    pub key: Vec<Cell>,
    /// Which image of a batch it is on; `None` if there is no batch.
    pub index: Option<u64>,
    pub shape: Shape,
}

/// A parameter annotations are kept by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub key: ParamKey,
    /// Its name in messages.
    pub label: String,
    /// Its name in the data frame.
    pub field: String,
    /// Its column in the table.
    pub column: Column,
    pub ty: ValueType,
    choices: Option<Choices>,
}

/// The table of one layer of a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub name: String,
    pub params: Vec<Parameter>,
    /// The images of the node are a batch.
    pub batch: bool,
    pub shape: ShapeKind,
}

impl Table {
    /// The columns of the table and their SQL types, without [`ID`].
    pub fn columns(&self) -> Vec<(&str, &'static str)> {
        let params = self.params.iter();
        let mut columns: Vec<(&str, &'static str)> = params
            .map(|p| (p.column.name.as_str(), p.column.ty.sql()))
            .collect();
        columns.push((INDEX, ColumnType::Integer.sql()));
        let geometry = geometry_columns(self.shape).iter();
        columns.extend(geometry.map(|&(name, sql, _)| (name, sql)));
        columns.extend(TEXTS.map(|c| (c, ColumnType::Text.sql())));
        columns
    }

    /// What the geometry, label and color columns hold for `shape`, in the order
    /// of [`Self::columns`].
    pub fn cells(&self, shape: &Shape) -> Vec<Option<Cell>> {
        let geometry = geometry(shape).into_iter().map(|value| match value {
            Json::Number(number) => number.as_f64().map(Cell::Real),
            points => Some(Cell::Text(points.to_string())),
        });
        let texts = [shape.label(), shape.color()];
        let texts = texts.map(|t| t.map(|t| Cell::Text(t.to_owned())));
        geometry.chain(texts).collect()
    }

    /// The shape which [`Self::cells`] holds; `None` if they hold none.
    pub fn shape_of(&self, cells: &[Option<Cell>]) -> Option<Shape> {
        let number = |i: usize| match cells.get(i)? {
            Some(Cell::Real(number)) => Some(*number),
            Some(Cell::Int(number)) => Some(*number as f64),
            _ => None,
        };
        let text = |i: usize| match cells.get(i)? {
            Some(Cell::Text(text)) => Some(Some(text.clone())),
            None => Some(None),
            _ => None,
        };
        let after = geometry_columns(self.shape).len();
        let (label, color) = (text(after)?, text(after + 1)?);
        let shape = match self.shape {
            ShapeKind::Rectangle => Shape::Rectangle {
                x: number(0)?,
                y: number(1)?,
                w: number(2)?,
                h: number(3)?,
                label,
                color,
            },
            ShapeKind::Point => Shape::Point {
                x: number(0)?,
                y: number(1)?,
                label,
                color,
            },
            ShapeKind::Polygon => {
                let Some(Cell::Text(points)) = cells.first()? else {
                    return None;
                };
                Shape::Polygon {
                    points: serde_json::from_str(points).ok()?,
                    label,
                    color,
                }
            }
        };
        shape.validate().is_ok().then_some(shape)
    }

    /// The values the parameters are kept by, for what `text` says they have;
    /// `None` while one of them has none.
    pub fn key(
        &self,
        graph: &Graph,
        text: impl Fn(ParamKey) -> Option<String>,
    ) -> Result<Option<Vec<Cell>>, String> {
        let mut key = Vec::new();
        for param in &self.params {
            let value = graph
                .parameter_kind(param.key)
                .and_then(|kind| Value::of(kind, &text(param.key)?));
            let Some(value) = value else { return Ok(None) };
            let choices = param.choices.as_ref();
            key.push(database::cell_of(&value, choices, &param.label)?);
        }
        Ok(Some(key))
    }

    /// What the worker is given of the rows of the images with the parameter
    /// values `key`, or of all: a column per parameter, the index in the batch
    /// if there is one, then the geometry, label and color.
    pub fn data(&self, rows: &[Row], key: Option<&[Cell]>) -> Result<QueryData, String> {
        let rows: Vec<&Row> = rows
            .iter()
            .filter(|row| key.is_none_or(|key| row.key == key))
            .collect();
        let mut columns = Vec::new();
        let mut values: Vec<Vec<Json>> = Vec::new();
        let mut column = |name: &str, dtype: &str, cells: Vec<Json>| {
            columns.push(table::Column {
                name: name.to_owned(),
                dtype: dtype.to_owned(),
            });
            values.push(cells);
        };
        for (i, param) in self.params.iter().enumerate() {
            let dtype = database::dtype(param.ty);
            let cells = rows.iter().map(|row| {
                let cell = row.key.get(i).ok_or("an annotation cannot be read")?;
                database::json_of(param.ty, cell)
            });
            column(&param.field, dtype, cells.collect::<Result<_, String>>()?);
        }
        if self.batch {
            let cells = rows.iter().map(|row| json!(row.index.unwrap_or(0)));
            column(INDEX, "Int64", cells.collect());
        }
        let geometries: Vec<Vec<Json>> = rows.iter().map(|row| geometry(&row.shape)).collect();
        for (i, &(name, _, dtype)) in geometry_columns(self.shape).iter().enumerate() {
            let cells = geometries.iter().map(|g| g.get(i).cloned().unwrap_or_default());
            column(name, dtype, cells.collect());
        }
        let texts: Vec<[Option<&str>; 2]> = rows
            .iter()
            .map(|row| [row.shape.label(), row.shape.color()])
            .collect();
        for (i, name) in TEXTS.into_iter().enumerate() {
            column(name, "String", texts.iter().map(|t| json!(t[i])).collect());
        }
        Ok(QueryData { columns, values })
    }
}

/// The table of layer `layer` of `node` of the script at `script`; `Err` says
/// why it has none.
pub fn table(graph: &Graph, id: NodeId, layer: usize, script: &str) -> Result<Table, String> {
    let node = graph.node(id).ok_or("there is no such node")?;
    let annotate = node.annotate.as_ref().ok_or("it has no annotations")?;
    let layer = annotate.layers.get(layer).ok_or("there is no such layer")?;
    if graph.nodes.iter().filter(|n| n.name == node.name).count() > 1 {
        return Err(format!(
            "another node of the file is also named `{}`",
            node.name
        ));
    }
    let mut taken: HashSet<String> = [INDEX]
        .into_iter()
        .chain(geometry_columns(layer.shape).iter().map(|&(name, ..)| name))
        .chain(TEXTS)
        .map(str::to_owned)
        .collect();
    let mut labels = HashSet::new();
    let mut params = Vec::new();
    for key in graph.annotation_key(id) {
        let label = graph.parameter_label(key);
        // Those which cannot be given a value are always the same.
        let (ty, choices) = match graph.parameter_kind(key) {
            Some(Kind::Value(ty)) => (ty, None),
            Some(Kind::Choice(choices)) => (ValueType::Str, Some(choices.clone())),
            None => continue,
        };
        if let ParamKey::Explicit { parameter } = key
            && graph.parameter(parameter).is_some_and(|p| p.name.is_none())
        {
            return Err(format!(
                "`{label}` has no name: give it one with Parameter[type](name)"
            ));
        }
        if !labels.insert(label.clone()) {
            return Err(format!("two parameters are named `{label}`"));
        }
        // The node's own inputs are called as in its function.
        let own = match key {
            ParamKey::Implicit { node: of, input } if of == id => {
                node.inputs.get(input).map(|i| i.name.clone())
            }
            _ => None,
        };
        let name = own.unwrap_or_else(|| label.clone());
        params.push(Parameter {
            key,
            field: database::unique_names(&mut taken, name),
            column: Column {
                name: format!("p:{}", database::encode(&label)),
                ty: ColumnType::of(ty),
            },
            label,
            ty,
            choices,
        });
    }
    Ok(Table {
        name: format!(
            "{}@{}@annotations@{}",
            database::encode(script),
            database::encode(&node.name),
            database::encode(&layer.name)
        ),
        params,
        batch: node.image.as_ref().is_some_and(|image| image.batch.is_some()),
        shape: layer.shape,
    })
}

/// What the user does with the annotations of a node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    Add {
        layer: usize,
        index: Option<u64>,
        shape: Shape,
    },
    Update {
        layer: usize,
        id: i64,
        shape: Shape,
    },
    Remove {
        layer: usize,
        id: i64,
    },
    /// Takes back the last change made for these parameter values.
    Undo,
    /// Makes the last change taken back again.
    Redo,
}

/// A change to the annotations of a node: the body of `POST /annotate`, but for
/// the graph version.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub node: NodeId,
    /// [`NodeAnnotations::at`] of what the user saw: a change made for other
    /// parameter values is not applied.
    pub at: String,
    pub change: Change,
}

/// The body of `POST /annotate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnnotateRequest {
    /// That of the graph the node is of, see [`crate::Snapshot::graph_version`].
    pub graph_version: u64,
    pub edit: Edit,
}

/// An annotation as a UI shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: i64,
    #[serde(default)]
    pub index: Option<u64>,
    pub shape: Shape,
}

/// The annotations of the images of a node for the current parameter values.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeAnnotations {
    /// Names the parameter values; `None` while they cannot be annotated, as
    /// [`Self::problem`] says.
    pub at: Option<String>,
    /// By layer.
    pub layers: Vec<Vec<Item>>,
    #[serde(default)]
    pub problem: Option<String>,
    pub undo: bool,
    pub redo: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Annotate as Declared, Binding, Input, Layer, ShapeKind};

    fn graph() -> (Graph, NodeId) {
        let mut graph = Graph::new();
        let x = Input {
            name: "x".into(),
            ty: "int".into(),
            binding: Binding::Implicit,
            default: None,
            choices: None,
        };
        let node = graph.add_node("img", None, vec![x], "ndarray").unwrap();
        let layers = vec![Layer {
            name: "Rectangle".into(),
            shape: ShapeKind::Rectangle,
        }];
        graph.set_annotate(node, Declared { layers, key: None });
        (graph, node)
    }

    #[test]
    fn rows_are_given_for_the_current_values_or_all() {
        let (graph, node) = graph();
        let table = table(&graph, node, 0, "a.py").unwrap();
        // Uppercase letters are written as their codes.
        assert_eq!(table.name, "a.py@img@annotations@%52ectangle");
        assert_eq!(table.params[0].field, "x_2");
        let row = |x: i64| Row {
            id: x,
            key: vec![Cell::Int(x)],
            index: None,
            shape: Shape::Rectangle {
                x: 1.0,
                y: 2.0,
                w: 3.0,
                h: 4.0,
                label: None,
                color: Some("red".into()),
            },
        };
        let rows = [row(1), row(2)];
        let key = table.key(&graph, |_| Some("2".into())).unwrap().unwrap();
        let current = table.data(&rows, Some(&key)).unwrap();
        assert_eq!(current.values[0], [json!(2)]);
        assert_eq!(current.values[5], [Json::Null]);
        assert_eq!(table.data(&rows, None).unwrap().values[0].len(), 2);
        assert_eq!(table.key(&graph, |_| None), Ok(None));
    }

    #[test]
    fn shapes_go_into_columns_and_back() {
        let (graph, node) = graph();
        let mut table = table(&graph, node, 0, "a.py").unwrap();
        for (kind, shape) in [
            (
                ShapeKind::Point,
                Shape::Point {
                    x: 1.5,
                    y: 2.0,
                    label: Some("a".into()),
                    color: None,
                },
            ),
            (
                ShapeKind::Polygon,
                Shape::Polygon {
                    points: vec![[0.0, 0.0], [4.0, 0.0], [2.0, 3.0]],
                    label: None,
                    color: Some("red".into()),
                },
            ),
        ] {
            table.shape = kind;
            let cells = table.cells(&shape);
            // Without the parameter and the index.
            assert_eq!(cells.len(), table.columns().len() - 2);
            assert_eq!(table.shape_of(&cells), Some(shape));
        }
    }
}
