//! Metadata: what the user enters about what nodes show (`@plexure.metadata`),
//! kept in the database and given to nodes bound to a table with `query(table)`.
//! A record has a shape on an image if its model has one, and other fields.
//!
//! Records are kept by the values of the parameters of [`Metadata::keys`], and
//! for a batch by the image in it. This says what their table is and what the
//! worker is given; reading and writing is for the frontend (see
//! [`crate::database::Results`]). What the user changed and has not saved yet
//! is kept apart, in a [`Draft`].

use crate::cache::Value;
use crate::database::{self, Cell, Column, ColumnType};
use crate::graph::{Graph, LayerField, MetadataId, NodeId, ParamKey, ShapeKind};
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
    /// Where it is on the image; `None` for a model without a shape.
    pub shape: Option<Shape>,
    /// Of [`Table::fields`], as entered.
    pub values: Vec<String>,
}

/// A change of the user which is not saved: a new record, one changed or one
/// removed.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// Identifies it in the draft table; `0` before it is written.
    pub id: i64,
    /// The saved record it changes or removes.
    pub replaces: Option<i64>,
    pub deleted: bool,
    /// What the record becomes, or for a removal what it was. Its id is that of
    /// the record it replaces, or else the negative of that of the draft: so
    /// the user sees one id for a record, as long as it is not saved.
    pub row: Row,
}

impl Draft {
    /// The id the record is seen with: see [`Self::row`].
    pub fn seen_as(replaces: Option<i64>, id: i64) -> i64 {
        replaces.unwrap_or(-id)
    }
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

/// The table of a [`crate::graph::Metadata`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub id: MetadataId,
    /// The name of the model's class, which commands call it by.
    pub model: String,
    /// Of the table of saved records; the drafts have another (see
    /// [`Self::drafts`]).
    pub name: String,
    pub params: Vec<Parameter>,
    /// The images of the nodes which edit it are a batch.
    pub batch: bool,
    /// More than one record for the same values of the keys.
    pub many: bool,
    /// What its shape is called in the model, and what it is.
    pub region: Option<(String, ShapeKind)>,
    /// The others.
    pub fields: Vec<LayerField>,
}

/// What a draft table has besides the columns of the table: which record it
/// replaces and whether it removes it.
pub const REPLACES: &str = "replaces";
pub const DELETED: &str = "deleted";

/// The column of a field of a custom model.
fn field_column(field: &LayerField) -> String {
    format!("f:{}", database::encode(&field.name))
}

/// The SQL and Polars types of a field.
fn field_types(field: &LayerField) -> (ValueType, &'static str) {
    let ty = match field.kind() {
        Some(Kind::Value(ty)) => ty,
        _ => ValueType::Str,
    };
    (ty, database::dtype(ty))
}

/// What the database holds for the value `text` of `field`.
fn field_cell(field: &LayerField, text: &str) -> Result<Cell, String> {
    let kind = field.kind().ok_or("it cannot be entered")?;
    let value = Value::of(kind, text)
        .ok_or_else(|| format!("`{text}` is not a value of `{}`", field.name))?;
    let choices = match kind {
        Kind::Choice(choices) => Some(choices),
        Kind::Value(_) => None,
    };
    database::cell_of(&value, choices, &field.name)
}

impl Table {
    /// The columns which hold the shape, with their SQL and Polars types: those
    /// of the geometry, then the label and color.
    fn region_columns(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        let Some((_, shape)) = self.region else {
            return Vec::new();
        };
        let mut columns = geometry_columns(shape).to_vec();
        columns.extend(TEXTS.map(|name| (name, "TEXT", "String")));
        columns
    }

    /// The columns of the table and their SQL types, without [`ID`].
    pub fn columns(&self) -> Vec<(String, &'static str)> {
        let params = self.params.iter();
        let mut columns: Vec<(String, &'static str)> = params
            .map(|p| (p.column.name.clone(), p.column.ty.sql()))
            .collect();
        columns.push((INDEX.to_owned(), ColumnType::Integer.sql()));
        columns.extend(
            self.region_columns()
                .iter()
                .map(|&(name, sql, _)| (name.to_owned(), sql)),
        );
        let fields = self.fields.iter();
        columns.extend(fields.map(|f| (field_column(f), ColumnType::of(field_types(f).0).sql())));
        columns
    }

    /// The name of the table of drafts.
    pub fn drafts(&self) -> String {
        format!("{}@draft", self.name)
    }

    /// What the table is like, as text: the columns, the keys and whether it has
    /// many. Kept in the database, so that a changed model is noticed.
    pub fn definition(&self) -> String {
        let columns: Vec<Json> = self.columns().iter().map(|(n, t)| json!([n, t])).collect();
        let keys: Vec<&str> = self.params.iter().map(|p| p.label.as_str()).collect();
        let region = self
            .region
            .as_ref()
            .map(|(field, shape)| json!([field, shape]));
        json!({
            "columns": columns,
            "keys": keys,
            "many": self.many,
            "batch": self.batch,
            "region": region,
        })
        .to_string()
    }

    /// What the geometry, label, color and field columns hold for a record, in
    /// the order of [`Self::columns`] after the parameters and the index; `Err`
    /// if `shape` or `values` are not those of the model.
    pub fn cells(
        &self,
        shape: Option<&Shape>,
        values: &[String],
    ) -> Result<Vec<Option<Cell>>, String> {
        if values.len() != self.fields.len() {
            return Err("not the fields of the model".into());
        }
        let mut cells: Vec<Option<Cell>> = Vec::new();
        match (&self.region, shape) {
            (None, None) => {}
            (Some((_, kind)), Some(shape)) if shape.kind() == *kind => {
                let geometry = geometry(shape).into_iter().map(|value| match value {
                    Json::Number(number) => number.as_f64().map(Cell::Real),
                    points => Some(Cell::Text(points.to_string())),
                });
                let texts = [shape.label(), shape.color()];
                let texts = texts.map(|t| t.map(|t| Cell::Text(t.to_owned())));
                cells.extend(geometry.chain(texts));
            }
            _ => return Err("not the shape of the model".into()),
        }
        for (field, value) in self.fields.iter().zip(values) {
            cells.push(Some(field_cell(field, value)?));
        }
        Ok(cells)
    }

    /// The shape and field values which [`Self::cells`] holds; `None` if they
    /// hold none. A field without a value, as of records made before it was
    /// there, has its default.
    pub fn annotation_of(&self, cells: &[Option<Cell>]) -> Option<(Option<Shape>, Vec<String>)> {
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
        let after = self.region_columns().len();
        let shape = match self.region.as_ref().map(|(_, kind)| *kind) {
            None => None,
            Some(kind) => {
                let geometry = after - TEXTS.len();
                let (label, color) = (text(geometry)?, text(geometry + 1)?);
                let shape = match kind {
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
                shape.validate().ok()?;
                Some(shape)
            }
        };
        let values = self.fields.iter().enumerate().map(|(i, field)| {
            let cell = cells.get(after + i);
            let value = match cell.and_then(Option::as_ref) {
                None | Some(Cell::Null) => field.default.clone(),
                Some(Cell::Int(n)) if field_types(field).0 == ValueType::Bool => {
                    (*n != 0).to_string()
                }
                Some(Cell::Int(n)) => n.to_string(),
                Some(Cell::Real(n)) => format!("{n:?}"),
                Some(Cell::Text(text)) => text.clone(),
            };
            Some(value)
        });
        Some((shape, values.collect::<Option<_>>()?))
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
    /// if there is one, then the geometry, label and color if there is a shape,
    /// and the fields.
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
                let cell = row.key.get(i).ok_or("a record cannot be read")?;
                database::json_of(param.ty, cell)
            });
            column(&param.field, dtype, cells.collect::<Result<_, String>>()?);
        }
        if self.batch {
            let cells = rows.iter().map(|row| json!(row.index.unwrap_or(0)));
            column(INDEX, "Int64", cells.collect());
        }
        if let Some((_, kind)) = self.region {
            let shapes: Vec<&Shape> = rows.iter().filter_map(|row| row.shape.as_ref()).collect();
            if shapes.len() != rows.len() {
                return Err("a record has no shape".into());
            }
            let geometries: Vec<Vec<Json>> = shapes.iter().map(|s| geometry(s)).collect();
            for (i, &(name, _, dtype)) in geometry_columns(kind).iter().enumerate() {
                let cells = geometries
                    .iter()
                    .map(|g| g.get(i).cloned().unwrap_or_default());
                column(name, dtype, cells.collect());
            }
            let texts: Vec<[Option<&str>; 2]> =
                shapes.iter().map(|s| [s.label(), s.color()]).collect();
            for (i, name) in TEXTS.into_iter().enumerate() {
                column(name, "String", texts.iter().map(|t| json!(t[i])).collect());
            }
        }
        // Last, so that the worker finds them there.
        let mut taken: HashSet<String> = columns_taken(self);
        for (i, field) in self.fields.iter().enumerate() {
            let (ty, dtype) = field_types(field);
            let cells = rows.iter().map(|row| {
                let text = row.values.get(i).ok_or("a record cannot be read")?;
                match field.choices {
                    // As it is, also if there is no such choice (any more).
                    Some(_) => Ok(json!(text)),
                    None => database::json_of(ty, &field_cell(field, text)?),
                }
            });
            let name = database::unique_names(&mut taken, field.name.clone());
            let cells = cells.collect::<Result<_, String>>()?;
            columns.push(table::Column {
                name,
                dtype: dtype.to_owned(),
            });
            values.push(cells);
        }
        Ok(QueryData { columns, values })
    }
}

/// The names of the columns of a data frame which are not those of fields.
fn columns_taken(table: &Table) -> HashSet<String> {
    let params = table.params.iter().map(|p| p.field.as_str());
    let region = table.region_columns();
    let region = region.iter().map(|&(name, ..)| name);
    let named = table.region.iter().map(|(field, _)| field.as_str());
    let index = table.batch.then_some(INDEX);
    params
        .chain(region)
        .chain(named)
        .chain(index)
        .map(str::to_owned)
        .collect()
}

/// The name of the table of the records of the model `model` of the script `script`.
pub fn table_name(script: &str, model: &str) -> String {
    format!(
        "{}@metadata@{}",
        database::encode(script),
        database::encode(model)
    )
}

/// The table of `metadata` of the script at `script`; `Err` says why it has none.
pub fn table(graph: &Graph, id: MetadataId, script: &str) -> Result<Table, String> {
    let metadata = graph.table(id).ok_or("there is no such table")?;
    let mut taken: HashSet<String> = [INDEX]
        .into_iter()
        .chain(TEXTS)
        .chain(["x", "y", "w", "h", POINTS])
        .map(str::to_owned)
        .collect();
    taken.extend(metadata.region.iter().map(|r| r.field.clone()));
    let mut labels = HashSet::new();
    let mut params = Vec::new();
    for &parameter in &metadata.keys {
        let key = ParamKey::Explicit { parameter };
        let label = graph.parameter_label(key);
        // Those which cannot be given a value are always the same.
        let (ty, choices) = match graph.parameter_kind(key) {
            Some(Kind::Value(ty)) => (ty, None),
            Some(Kind::Choice(choices)) => (ValueType::Str, Some(choices.clone())),
            None => {
                return Err(format!(
                    "`{label}` is a parameter which cannot be given a value"
                ));
            }
        };
        if graph.parameter(parameter).is_some_and(|p| p.name.is_none()) {
            return Err(format!(
                "`{label}` has no name: give it one with Parameter[type](name)"
            ));
        }
        if !labels.insert(label.clone()) {
            return Err(format!("two parameters are named `{label}`"));
        }
        params.push(Parameter {
            key,
            field: database::unique_names(&mut taken, label.clone()),
            column: Column {
                name: format!("p:{}", database::encode(&label)),
                ty: ColumnType::of(ty),
                optional: false,
            },
            label,
            ty,
            choices,
        });
    }
    Ok(Table {
        id,
        model: metadata.name.clone(),
        name: table_name(script, &metadata.name),
        params,
        batch: graph.table_is_batch(id),
        many: metadata.many,
        region: metadata.region.as_ref().map(|r| (r.field.clone(), r.shape)),
        fields: metadata.fields.clone(),
    })
}

/// What the user does with the records of the tables of a node. Nothing is
/// saved before [`Change::Save`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    Add {
        layer: usize,
        index: Option<u64>,
        #[serde(default)]
        shape: Option<Shape>,
        /// Of the fields of the table, as entered.
        #[serde(default)]
        values: Vec<String>,
    },
    Update {
        layer: usize,
        id: i64,
        #[serde(default)]
        shape: Option<Shape>,
        #[serde(default)]
        values: Vec<String>,
    },
    Remove {
        layer: usize,
        id: i64,
    },
    /// Takes back the last change made for these parameter values.
    Undo,
    /// Makes the last change taken back again.
    Redo,
    /// Saves all changes to the tables of the node, whatever values the
    /// parameters have.
    Save,
    /// Drops all changes which are not saved to the tables of the node.
    Revert,
}

/// A change to the records of the tables of a node: the body of
/// [`crate::UiAction::Annotate`], but for the graph version.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub node: NodeId,
    /// [`NodeAnnotations::at`] of what the user saw: a change made for other
    /// parameter values is not applied.
    pub at: String,
    pub change: Change,
}

/// What [`crate::UiAction::Annotate`] comes to for the session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnnotateRequest {
    /// That of the graph the node is of, see [`crate::Snapshot::graph_version`].
    pub graph_version: u64,
    pub edit: Edit,
}

/// What the user did to a record which is not saved yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemState {
    /// As it is saved.
    #[default]
    Saved,
    /// Made, to be added on saving.
    New,
    /// A saved record which is changed, to be updated on saving.
    Changed,
    /// A saved record which is removed, to be deleted on saving. It is shown
    /// as it was.
    Deleted,
}

/// A record as a UI shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// Positive for a saved record, negative for one which is new.
    pub id: i64,
    #[serde(default)]
    pub index: Option<u64>,
    #[serde(default)]
    pub shape: Option<Shape>,
    /// Of the fields of the table, as entered.
    #[serde(default)]
    pub values: Vec<String>,
    /// What is done to it, until it is saved.
    #[serde(default)]
    pub state: ItemState,
    /// Where a changed record is saved, if that is elsewhere.
    #[serde(default)]
    pub was: Option<Shape>,
    /// What `str()` of the instance of the model says, once the worker has told.
    #[serde(default)]
    pub text: Option<String>,
}

/// A record the worker is asked to say what `str()` of its instance is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Describe {
    /// What the answer is for.
    pub key: String,
    pub shape: Option<Shape>,
    /// Of the fields of the table, as entered.
    pub values: Vec<String>,
}

impl Item {
    /// What the worker is asked about it, and by which key the text is kept.
    pub fn describe(&self) -> Describe {
        let key = serde_json::to_string(&(&self.shape, &self.values)).unwrap_or_default();
        Describe {
            key,
            shape: self.shape.clone(),
            values: self.values.clone(),
        }
    }

    /// It is changed, new or removed, and not saved.
    pub fn unsaved(&self) -> bool {
        self.state != ItemState::Saved
    }
}

/// The records of the tables of a node for the current parameter values.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeAnnotations {
    /// Names the parameter values; `None` while they cannot be edited, as
    /// [`Self::problem`] says.
    pub at: Option<String>,
    /// By table: the records of the current values, with what is not saved.
    pub layers: Vec<Vec<Item>>,
    /// Why nothing can be edited, if that is so.
    #[serde(default)]
    pub problem: Option<String>,
    /// By table: why it cannot be used, if that is so.
    #[serde(default)]
    pub unusable: Vec<Option<String>>,
    /// By table: how many changes are not saved, for any values of the keys.
    #[serde(default)]
    pub unsaved: Vec<usize>,
    pub undo: bool,
    pub redo: bool,
}

impl NodeAnnotations {
    /// Whether anything of the node is not saved.
    pub fn is_unsaved(&self) -> bool {
        self.unsaved.iter().any(|&n| n > 0)
    }
}

/// What there is to say of a table of metadata, for `plexure metadata`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableStatus {
    /// The name of its model.
    pub model: String,
    /// The names of what it is kept by.
    pub keys: Vec<String>,
    pub many: bool,
    /// What shape its records have, if any.
    pub shape: Option<String>,
    /// The nodes which edit it.
    pub editors: Vec<String>,
    /// How many saved records there are, of any values of the keys.
    pub saved: usize,
    /// How many changes are not saved.
    pub unsaved: usize,
    /// Why it cannot be used, if it cannot.
    pub problem: Option<String>,
}

/// The tables of metadata of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetadataStatus {
    pub tables: Vec<TableStatus>,
    /// The tables the database has records for which the file has no use for.
    pub unused: Vec<String>,
    /// Why the database cannot be read, if so.
    pub problem: Option<String>,
}

/// One table of records and drafts in memory, which does what the database
/// does, for tests.
#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub(crate) struct Memory {
    pub saved: Vec<Row>,
    pub drafts: Vec<Draft>,
    last_saved: i64,
    last_draft: i64,
}

#[cfg(test)]
impl Memory {
    pub fn put_draft(&mut self, draft: &Draft) -> i64 {
        let id = match draft.id {
            0 => {
                self.last_draft += 1;
                self.last_draft
            }
            id => id,
        };
        self.last_draft = self.last_draft.max(id);
        self.drafts.retain(|d| d.id != id);
        let row = Row {
            id: Draft::seen_as(draft.replaces, id),
            ..draft.row.clone()
        };
        self.drafts.push(Draft {
            id,
            row,
            ..draft.clone()
        });
        id
    }

    pub fn remove_draft(&mut self, id: i64) {
        self.drafts.retain(|d| d.id != id);
    }

    pub fn save_drafts(&mut self) -> Vec<Row> {
        for draft in std::mem::take(&mut self.drafts) {
            match (draft.replaces, draft.deleted) {
                (Some(id), true) => self.saved.retain(|r| r.id != id),
                (Some(id), false) => {
                    if let Some(row) = self.saved.iter_mut().find(|r| r.id == id) {
                        *row = Row { id, ..draft.row };
                    }
                }
                (None, _) => {
                    self.last_saved += 1;
                    let id = self.last_saved;
                    self.saved.push(Row { id, ..draft.row });
                }
            }
        }
        self.saved.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{GraphBuilder, Input, Metadata, Region};

    fn graph(many: bool, region: Option<ShapeKind>) -> (Graph, MetadataId) {
        let mut graph = GraphBuilder::new();
        let x = graph.add_parameter("int", Some("x".into()));
        let mut metadata = Metadata::new("Box", vec![x], many);
        metadata.region = region.map(|shape| Region {
            field: "area".into(),
            shape,
        });
        let id = graph.push_table(metadata);
        let input = Input {
            name: "x".into(),
            ty: "int".into(),
            binding: crate::graph::Binding::Parameter { parameter: x },
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        };
        graph.add_node("img", None, vec![input], "ndarray").unwrap();
        (graph.build().unwrap(), id)
    }

    fn rectangle(x: f64, label: Option<&str>) -> Shape {
        Shape::Rectangle {
            x,
            y: 2.0,
            w: 3.0,
            h: 4.0,
            label: label.map(str::to_owned),
            color: Some("red".into()),
        }
    }

    #[test]
    fn rows_are_given_for_the_current_values_or_all() {
        let (graph, id) = graph(true, Some(ShapeKind::Rectangle));
        let table = table(&graph, id, "a.py").unwrap();
        // Uppercase letters are written as their codes.
        assert_eq!(table.name, "a.py@metadata@%42ox");
        assert_eq!(table.drafts(), "a.py@metadata@%42ox@draft");
        assert_eq!(table.params[0].field, "x_2");
        let row = |x: i64| Row {
            id: x,
            key: vec![Cell::Int(x)],
            index: None,
            values: Vec::new(),
            shape: Some(rectangle(1.0, None)),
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
    fn a_model_without_a_shape_has_only_fields() {
        let (graph, id) = graph(false, None);
        let mut table = table(&graph, id, "a.py").unwrap();
        table.fields = vec![LayerField {
            name: "quality".into(),
            ty: "str".into(),
            choices: None,
            default: "good".into(),
        }];
        let columns: Vec<_> = table.columns().into_iter().map(|c| c.0).collect();
        assert_eq!(columns, ["p:x", "index", "f:quality"]);
        let cells = table.cells(None, &["bad".to_owned()]).unwrap();
        assert_eq!(cells, [Some(Cell::Text("bad".into()))]);
        assert_eq!(
            table.annotation_of(&cells),
            Some((None, vec!["bad".to_owned()]))
        );
        // A shape is not what the model has.
        assert!(
            table
                .cells(Some(&rectangle(1.0, None)), &["bad".to_owned()])
                .is_err()
        );
        let row = Row {
            id: 1,
            key: vec![Cell::Int(1)],
            index: None,
            shape: None,
            values: vec!["bad".into()],
        };
        let data = table.data(&[row], None).unwrap();
        let names: Vec<_> = data.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["x_2", "quality"]);
    }

    #[test]
    fn shapes_go_into_columns_and_back() {
        let (graph, id) = graph(true, Some(ShapeKind::Rectangle));
        let mut table = table(&graph, id, "a.py").unwrap();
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
            (ShapeKind::Rectangle, rectangle(1.0, Some("b"))),
        ] {
            table.region = Some(("area".into(), kind));
            let cells = table.cells(Some(&shape), &[]).unwrap();
            // Without the parameter and the index.
            assert_eq!(cells.len(), table.columns().len() - 2);
            assert_eq!(table.annotation_of(&cells), Some((Some(shape), Vec::new())));
        }
    }

    #[test]
    fn fields_of_models_are_typed_and_default_where_missing() {
        let (graph, id) = graph(true, Some(ShapeKind::Point));
        let mut table = table(&graph, id, "a.py").unwrap();
        let field = |name: &str, ty: &str, default: &str| LayerField {
            name: name.into(),
            ty: ty.into(),
            choices: None,
            default: default.into(),
        };
        table.fields = vec![field("sure", "bool", "false"), field("x", "float", "1.5")];
        let shape = Shape::Point {
            x: 0.0,
            y: 0.0,
            label: None,
            color: None,
        };
        let values = ["true".to_owned(), "2".to_owned()];
        let mut cells = table.cells(Some(&shape), &values).unwrap();
        assert_eq!(cells[4..], [Some(Cell::Int(1)), Some(Cell::Real(2.0))]);
        cells[5] = None;
        let (_, read) = table.annotation_of(&cells).unwrap();
        assert_eq!(read, ["true", "1.5"]);
        let wrong = ["yes".to_owned(), "2".to_owned()];
        assert!(table.cells(Some(&shape), &wrong).is_err());
        assert!(table.cells(Some(&shape), &[]).is_err());
        // A field named like a column of the geometry gets a number.
        let row = Row {
            id: 1,
            key: vec![Cell::Int(1)],
            index: None,
            shape: Some(shape),
            values: values.to_vec(),
        };
        let data = table.data(&[row], None).unwrap();
        let names: Vec<&str> = data.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["x_2", "x", "y", "label", "color", "sure", "x_3"]);
    }

    #[test]
    fn the_definition_changes_with_the_model() {
        let (graph, id) = graph(true, Some(ShapeKind::Rectangle));
        let one = table(&graph, id, "a.py").unwrap();
        let mut other = one.clone();
        assert_eq!(one.definition(), other.definition());
        other.many = false;
        assert_ne!(one.definition(), other.definition());
        other.many = true;
        other.region = None;
        assert_ne!(one.definition(), other.definition());
    }
}
