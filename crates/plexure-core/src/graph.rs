//! The parameterized compute graph.
//!
//! A [`Graph`] is a directed acyclic graph whose vertices are [`Node`]s (operations)
//! and whose edges are data dependencies: every [`Input`] of a node is either bound
//! to the output of another node, bound to an explicit [`Parameter`], or left
//! unbound, which makes it an *implicit* parameter of that node.
//!
//! The graph only describes structure (names, docs, type annotations as text); it
//! does not know how to run anything.
//!
//! A [`GraphBuilder`] puts one together; a [`Graph`] is checked and does not
//! change.

mod builder;
mod edges;
mod index;
mod traverse;

pub use builder::GraphBuilder;
pub use edges::{Edge, EdgeGroup, EdgeKind, Followed, Passes, Vertex};
pub use traverse::{Direction, ParamOrNode};

use crate::image::{ImageSpec, PlotSettings};
use crate::table::is_supported_output;
use crate::value::{Choices, Kind, Limits, ValueType};
use serde::{Deserialize, Serialize};
use index::Index;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

/// Identifies a node; equal to its index in [`Graph::nodes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub usize);

/// Identifies an explicit parameter; equal to its index in [`Graph::parameters`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ParamId(pub usize);

/// Identifies a table of metadata; equal to its index in [`Graph::metadata`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MetadataId(pub usize);

/// What feeds a node input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Binding {
    /// The output of another node.
    Node { node: NodeId },
    /// What the database has of a node, as `what` says. It is no data
    /// dependency: the node does not wait for that one, nor get its result.
    Query { node: NodeId, what: Query },
    /// What the user has put in a table of metadata, as a data frame, a list or
    /// one value: that of the current values of the parameters it is kept by,
    /// or with `all` that of all values. It is no data dependency, and it
    /// orders nothing: the node which edits the table may query it too.
    Table { table: MetadataId, all: bool },
    /// An explicit [`Parameter`], possibly shared with other inputs.
    Parameter { parameter: ParamId },
    /// A function which sets a parameter, for the user's actions. It is no data
    /// dependency.
    Setter { parameter: ParamId },
    /// A function the node reports its progress with. No data dependency.
    Progress,
    /// A function telling the node whether to stop. No data dependency.
    Cancel,
    /// Not bound: an implicit parameter owned by this input alone.
    Implicit,
}

/// What of a node is queried from the database ([`Binding::Query`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Query {
    /// All results the database has of a `persist` node, as a data frame. The
    /// parameters of the node are not those of the one querying it.
    History,
}

/// One named input of a node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    pub name: String,
    /// The type annotation, as text.
    pub ty: String,
    pub binding: Binding,
    /// The Python default value of the input, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<DefaultValue>,
    /// Set if the annotation has a fixed set of values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Choices>,
}

/// A Python default value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultValue {
    /// The value as it would be typed into an input field; `None` if it cannot be
    /// (an unsupported type, or e.g. a default of `None`).
    pub text: Option<String>,
    /// For an input whose parameter cannot be given a value, the default written
    /// such that the same value always is: `None` if that cannot be done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repr: Option<String>,
}

/// Identifies something the user can give a value: an explicit parameter, or the
/// implicit parameter of one node input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParamKey {
    Explicit { parameter: ParamId },
    Implicit { node: NodeId, input: usize },
}

/// What `persist` says about how the database keeps results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PersistMode {
    /// `True`: what fits the type, in the database for the primitive ones and
    /// else in a file.
    #[default]
    Auto,
    /// In a file.
    File,
    /// In the database itself.
    Inline,
    /// In a compressed file.
    Compress,
}

impl PersistMode {
    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
}

/// What a result is stored as, where that is more than a value in the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultKind {
    /// A Polars data frame.
    Frame,
    /// A numpy array.
    Array,
    /// A PIL image.
    Picture,
    /// Dicts, lists, tuples and pydantic models.
    Structured,
}

/// What a result is shown with in a tab, going by its return annotation: for
/// the button of a result which is not there yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewKind {
    Table,
    Image,
    Plot,
    /// What a plugin shows (`@plexure.view`, or a claimed return annotation).
    Plugin(crate::plugin::PluginName),
    /// A structured value.
    Value,
}

/// Which results of a node are kept on top of the current one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Storage {
    /// In memory.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cache: bool,
    /// At most this many of them there; `None` is no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_size: Option<usize>,
    /// In a database (see [`crate::database`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub persist: bool,
    /// How.
    #[serde(default, skip_serializing_if = "PersistMode::is_auto")]
    pub persist_mode: PersistMode,
    /// Chosen by hand, to be changed when the node would return something else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl Storage {
    /// Whether any are kept.
    pub fn any(&self) -> bool {
        self.cache || self.persist
    }
}

/// What can be drawn on images as annotations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Rectangle,
    Point,
    Polygon,
}

/// A field of a custom annotation model, besides its shape.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerField {
    pub name: String,
    /// The type annotation, as text.
    pub ty: String,
    /// Set if it has a fixed set of values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Choices>,
    /// What a new annotation has, as entered.
    pub default: String,
}

impl LayerField {
    /// How it is given a value; `None` if it cannot be, which the binding does
    /// not allow.
    pub fn kind(&self) -> Option<Kind<'_>> {
        match &self.choices {
            Some(choices) => Some(Kind::Choice(choices)),
            None => ValueType::from_annotation(&self.ty).map(Kind::Value),
        }
    }
}

/// Where in what is annotated a record of a table is: a shape on an image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    /// The name of the field of the model which holds the shape.
    pub field: String,
    pub shape: ShapeKind,
}

/// A table of metadata (`@plexure.metadata`): what the user enters about
/// what nodes show, kept in the database by the values of some parameters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    pub id: MetadataId,
    /// The name of its Python class.
    pub name: String,
    /// The parameters its records are kept by.
    pub keys: Vec<ParamId>,
    /// Whether there can be more than one record for the same values of the
    /// keys (and, of images in a batch, for the same image).
    pub many: bool,
    /// The shape a record has, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<Region>,
    /// The other fields of the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<LayerField>,
}

impl Metadata {
    /// A table of this name, kept by `keys`. Its id is given by the
    /// [`GraphBuilder`] it is added to.
    pub fn new(name: impl Into<String>, keys: Vec<ParamId>, many: bool) -> Self {
        Self {
            id: MetadataId(0),
            name: name.into(),
            keys,
            many,
            region: None,
            fields: Vec::new(),
        }
    }
}

/// Whether any of `nodes` which edit `table` returns a batch of images.
pub(crate) fn edits_batch(nodes: &[Node], table: MetadataId) -> bool {
    nodes.iter().any(|n| {
        n.annotate.as_ref().is_some_and(|a| a.tables.contains(&table))
            && n.image.as_ref().is_some_and(|image| image.batch.is_some())
    })
}

/// What can be edited about what a node shows (`@image(annotate=...)`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Annotate {
    /// The tables, each once: the "layers" of the node.
    pub tables: Vec<MetadataId>,
}

/// A column of the data frames of a node whose rows set a parameter when
/// selected (`@select`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selector {
    pub column: String,
    pub parameter: ParamId,
}

/// An operation in the graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub doc: Option<String>,
    pub inputs: Vec<Input>,
    /// The return type annotation, as text.
    pub returns: String,
    /// Set if the arrays it returns are to be seen as images.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageSpec>,
    /// The nodes whose results are drawn on the images it returns. No data
    /// dependency: it neither waits for them nor gets what they return.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overlays: Vec<NodeId>,
    /// Set if the user can annotate its images.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotate: Option<Annotate>,
    /// How the plots it returns are drawn unless chosen otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plot: Option<PlotSettings>,
    /// The live view can show its results, although `returns` alone does not tell
    /// (as for the name of a class).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub displayable: bool,
    /// The web UI computes it in the browser, with Pyodide (see
    /// [`crate::browser`]). Only such nodes can be bound to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub browser: bool,
    /// The user has to confirm every call of its function.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirm: bool,
    /// Only computed once something shows or needs its result.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lazy: bool,
    /// What shows its results, if they are seen in a tab of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<ViewKind>,
    /// What its results are stored as, if its return annotation names one of
    /// [`ResultKind`]; `returns` alone does not tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored_as: Option<ResultKind>,
    /// What selecting in its result sets. No data dependency.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub select: Vec<Selector>,
    #[serde(flatten)]
    pub storage: Storage,
}

impl Node {
    /// A node with these inputs and nothing else to say about it. Its id is given
    /// by the [`GraphBuilder`] it is added to.
    pub fn new(name: impl Into<String>, inputs: Vec<Input>, returns: impl Into<String>) -> Self {
        Self {
            id: NodeId(0),
            name: name.into(),
            doc: None,
            inputs,
            returns: returns.into(),
            image: None,
            overlays: Vec::new(),
            annotate: None,
            plot: None,
            displayable: false,
            browser: false,
            confirm: false,
            lazy: false,
            view: None,
            stored_as: None,
            select: Vec::new(),
            storage: Storage::default(),
        }
    }

    /// Whether the live view can show its results.
    pub fn has_supported_output(&self) -> bool {
        self.displayable
            || self.image.is_some()
            || self.stored_as == Some(ResultKind::Array)
            || is_supported_output(&self.returns)
    }

    /// Whether it can be asked to stop: it has a [`Binding::Cancel`] input.
    pub fn cancellable(&self) -> bool {
        self.inputs.iter().any(|i| i.binding == Binding::Cancel)
    }

    /// The first non-empty line of the docstring, as plain text: without the
    /// Markdown marks of headings, code and strong emphasis.
    pub fn doc_summary(&self) -> Option<String> {
        self.doc
            .as_deref()?
            .lines()
            .map(|l| l.trim().trim_start_matches('#').trim_start())
            .find(|l| !l.is_empty())
            .map(|l| l.replace("**", "").replace('`', ""))
    }
}

/// An explicitly defined parameter. Shared by every input bound to it, so it only
/// has a single value per execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parameter {
    pub id: ParamId,
    /// The type annotation, as text.
    pub ty: String,
    pub name: Option<String>,
    /// Set if the type has a fixed set of values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Choices>,
    /// What else `Parameter()` said about the values; empty if [`Self::source`]
    /// says it.
    #[serde(default, skip_serializing_if = "Limits::is_empty")]
    pub limits: Limits,
    /// The node which returns what the parameter is like, if one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<NodeId>,
}

impl Parameter {
    /// A parameter of any value of type `ty`. Its id is given by the
    /// [`GraphBuilder`] it is added to.
    pub fn new(ty: impl Into<String>, name: Option<String>) -> Self {
        Self {
            id: ParamId(0),
            ty: ty.into(),
            name,
            choices: None,
            limits: Limits::default(),
            source: None,
        }
    }

    /// Name shown to humans.
    pub fn display_name(&self) -> String {
        match &self.name {
            Some(name) => name.clone(),
            None => format!("parameter {}", self.id.0),
        }
    }
}

/// Why a graph (or a change to it) is invalid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphError {
    /// A node or parameter's id does not equal its position.
    BadId(String),
    DuplicateInput {
        node: String,
        input: String,
    },
    UnknownNode(NodeId),
    /// A node that does not run in the browser is bound to one that does.
    BrowserInput {
        node: String,
        from: String,
    },
    UnknownParameter(ParamId),
    /// A node refers to a table of metadata which is not there.
    NoSuchTable(String),
    /// A table of metadata, or the way a node uses it, is wrong.
    BadMetadata(String),
    /// A node which cannot say what a parameter is like does so.
    BadSource(String),
    /// A node which runs in the browser queries the database.
    BrowserHistory(String),
    /// A node which runs in the browser sets parameters.
    BrowserSelect(String),
    /// A node sets a parameter which is upstream of it.
    SelectUpstream {
        node: String,
        parameter: String,
    },
    Cycle,
    /// A browser node has to do with annotations.
    BrowserAnnotations(String),
    Json(String),
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadId(what) => write!(f, "{what} has an id that does not match its position"),
            Self::DuplicateInput { node, input } => {
                write!(f, "node `{node}` has more than one input named `{input}`")
            }
            Self::UnknownNode(id) => write!(f, "reference to unknown node {}", id.0),
            Self::BrowserInput { node, from } => write!(
                f,
                "node `{node}` cannot be bound to `{from}`: a browser node can only be \
                 bound to browser nodes"
            ),
            Self::UnknownParameter(id) => write!(f, "reference to unknown parameter {}", id.0),
            Self::NoSuchTable(node) => {
                write!(f, "node `{node}` uses a table of metadata which does not exist")
            }
            Self::BadMetadata(why) => write!(f, "{why}"),
            Self::BadSource(node) => write!(f, "node `{node}` cannot define a parameter"),
            Self::BrowserHistory(node) => write!(
                f,
                "node `{node}` cannot query a history: a browser node has no database"
            ),
            Self::BrowserSelect(node) => {
                write!(f, "node `{node}` cannot set parameters: it is a browser node")
            }
            Self::SelectUpstream { node, parameter } => write!(
                f,
                "node `{node}` cannot set `{parameter}`, which is upstream of it: selecting \
                 would compute anew what was selected in"
            ),
            Self::Cycle => write!(f, "the compute graph contains a cycle"),
            Self::BrowserAnnotations(node) => write!(
                f,
                "node `{node}` is computed in the browser, where there are no annotations"
            ),
            Self::Json(e) => write!(f, "invalid graph JSON: {e}"),
        }
    }
}

impl std::error::Error for GraphError {}

/// A parameterized compute graph, which is valid: see [`GraphBuilder::build`].
/// It does not change, so cloning it is cheap.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(try_from = "GraphBuilder")]
pub struct Graph {
    nodes: Arc<[Node]>,
    parameters: Arc<[Parameter]>,
    metadata: Arc<[Metadata]>,
    #[serde(skip)]
    index: Arc<Index>,
}

impl PartialEq for Graph {
    fn eq(&self, other: &Self) -> bool {
        // The rest follows from these.
        self.nodes == other.nodes
            && self.parameters == other.parameters
            && self.metadata == other.metadata
    }
}

impl Graph {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.parameters.is_empty() && self.metadata.is_empty()
    }

    /// Indexed by [`NodeId`].
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Indexed by [`ParamId`].
    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    /// Indexed by [`MetadataId`].
    pub fn metadata(&self) -> &[Metadata] {
        &self.metadata
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.0)
    }

    pub fn parameter(&self, id: ParamId) -> Option<&Parameter> {
        self.parameters.get(id.0)
    }

    pub fn table(&self, id: MetadataId) -> Option<&Metadata> {
        self.metadata.get(id.0)
    }

    /// The parameters the records of `table` are kept by.
    pub fn table_key(&self, table: MetadataId) -> BTreeSet<ParamKey> {
        let keys = self.table(table).into_iter().flat_map(|t| &t.keys);
        keys.map(|&parameter| ParamKey::Explicit { parameter }).collect()
    }

    /// Whether the images of the nodes which edit `table` are a batch.
    pub fn table_is_batch(&self, table: MetadataId) -> bool {
        edits_batch(&self.nodes, table)
    }

    pub fn has_lazy(&self) -> bool {
        self.nodes.iter().any(|n| n.lazy)
    }

    /// Whether `node` or a node depending on it has results which are kept.
    pub fn keeps_results(&self, node: NodeId) -> bool {
        let mut nodes = self.downstream_nodes(node);
        nodes.insert(node);
        nodes
            .iter()
            .any(|&n| self.node(n).is_some_and(|n| n.storage.any()))
    }

    /// The nodes which set `parameter`, with `select` or a setter.
    pub fn setting(&self, parameter: ParamId) -> impl Iterator<Item = NodeId> + '_ {
        let sets = |e: &Edge| {
            matches!(
                e.kind,
                EdgeKind::Setter | EdgeKind::Feedback | EdgeKind::Select
            )
        };
        let incoming = self.incoming(Vertex::Parameter(parameter)).filter(sets);
        let nodes: BTreeSet<NodeId> = incoming.filter_map(|e| e.from.node()).collect();
        nodes.into_iter()
    }

    /// The parameters `node` sets.
    pub fn set_by(&self, node: NodeId) -> BTreeSet<ParamId> {
        let sets = |e: &Edge| {
            matches!(
                e.kind,
                EdgeKind::Setter | EdgeKind::Feedback | EdgeKind::Select
            )
        };
        let outgoing = self.outgoing(Vertex::Node(node)).filter(sets);
        outgoing.filter_map(|e| e.to.parameter()).collect()
    }

    pub fn has_browser_nodes(&self) -> bool {
        self.nodes.iter().any(|n| n.browser)
    }

    /// Whether the same arguments can be given to the same nodes of `other`: types
    /// and documentation may be written differently, as by another version of
    /// Python.
    pub fn same_shape(&self, other: &Graph) -> bool {
        let sources = |graph: &Graph| graph.parameters.iter().map(|p| p.source).collect::<Vec<_>>();
        sources(self) == sources(other)
            && self.metadata == other.metadata
            && self.nodes.len() == other.nodes.len()
            && self.nodes.iter().zip(other.nodes.iter()).all(|(a, b)| {
                a.name == b.name
                    && a.select == b.select
                    && a.overlays == b.overlays
                    && a.annotate == b.annotate
                    && a.browser == b.browser
                    && a.inputs.len() == b.inputs.len()
                    && a.inputs.iter().zip(&b.inputs).all(|(a, b)| {
                        a.name == b.name && a.binding == b.binding && a.choices == b.choices
                    })
            })
    }

    /// The node which says what a parameter is like, if one does.
    pub fn parameter_source(&self, key: ParamKey) -> Option<NodeId> {
        match key {
            ParamKey::Explicit { parameter } => self.parameter(parameter)?.source,
            ParamKey::Implicit { .. } => None,
        }
    }

    /// The parameter `node` says what is like, if it does.
    pub fn defined_parameter(&self, node: NodeId) -> Option<ParamKey> {
        let mut outgoing = self.outgoing(Vertex::Node(node));
        let found = outgoing.find(|e| e.kind == EdgeKind::Definition)?;
        Some(ParamKey::Explicit {
            parameter: found.to.parameter()?,
        })
    }

    /// How the user gives a parameter a value; `None` if they cannot.
    pub fn parameter_kind(&self, key: ParamKey) -> Option<Kind<'_>> {
        let choices = match key {
            ParamKey::Explicit { parameter } => self.parameter(parameter)?.choices.as_ref(),
            ParamKey::Implicit { node, input } => {
                self.node(node)?.inputs.get(input)?.choices.as_ref()
            }
        };
        match choices {
            Some(choices) => Some(Kind::Choice(choices)),
            None => ValueType::from_annotation(self.parameter_type(key)).map(Kind::Value),
        }
    }

    /// The `(node, input index)` pairs that are implicit parameters.
    pub fn implicit_parameters(&self) -> impl Iterator<Item = (NodeId, usize)> + '_ {
        self.nodes.iter().flat_map(|n| {
            n.inputs
                .iter()
                .enumerate()
                .filter(|(_, input)| input.binding == Binding::Implicit)
                .map(move |(i, _)| (n.id, i))
        })
    }

    /// All parameters: the explicit ones, then the implicit ones.
    pub fn parameter_keys(&self) -> Vec<ParamKey> {
        self.parameters
            .iter()
            .map(|p| ParamKey::Explicit { parameter: p.id })
            .chain(
                self.implicit_parameters()
                    .map(|(node, input)| ParamKey::Implicit { node, input }),
            )
            .collect()
    }

    /// The parameter feeding input `input` of `node`, if it is fed by one.
    pub fn input_parameter(&self, node: NodeId, input: usize) -> Option<ParamKey> {
        match self.node(node)?.inputs.get(input)?.binding {
            Binding::Node { .. }
            | Binding::Query { .. }
            | Binding::Table { .. }
            | Binding::Setter { .. }
            | Binding::Progress
            | Binding::Cancel => None,
            Binding::Parameter { parameter } => Some(ParamKey::Explicit { parameter }),
            Binding::Implicit => Some(ParamKey::Implicit { node, input }),
        }
    }

    /// Name shown to humans: the parameter's name, or `node.input` if implicit.
    pub fn parameter_label(&self, key: ParamKey) -> String {
        match key {
            ParamKey::Explicit { parameter } => self
                .parameter(parameter)
                .map(Parameter::display_name)
                .unwrap_or_default(),
            ParamKey::Implicit { node, input } => self
                .node(node)
                .and_then(|n| Some(format!("{}.{}", n.name, n.inputs.get(input)?.name)))
                .unwrap_or_default(),
        }
    }

    /// The type annotation of a parameter, as text.
    pub fn parameter_type(&self, key: ParamKey) -> &str {
        let ty = match key {
            ParamKey::Explicit { parameter } => self.parameter(parameter).map(|p| &p.ty),
            ParamKey::Implicit { node, input } => self
                .node(node)
                .and_then(|n| n.inputs.get(input))
                .map(|i| &i.ty),
        };
        ty.map_or("", String::as_str)
    }

    /// The inputs fed by a parameter.
    pub fn parameter_inputs(&self, key: ParamKey) -> impl Iterator<Item = (NodeId, usize)> + '_ {
        let (explicit, implicit) = match key {
            ParamKey::Explicit { parameter } => (Some(parameter), None),
            ParamKey::Implicit { node, input } => {
                let own = (self.input_parameter(node, input) == Some(key)).then_some((node, input));
                (None, own)
            }
        };
        let used = explicit.into_iter().flat_map(|p| self.outgoing(Vertex::Parameter(p)));
        let used = used.filter(|e| e.kind == EdgeKind::Argument);
        let used = used.filter_map(|e| Some((e.to.node()?, e.input?)));
        used.chain(implicit)
    }

    /// The parameters that affect the result of `node`.
    pub fn parameter_set(&self, node: NodeId) -> &BTreeSet<ParamKey> {
        static NONE: BTreeSet<ParamKey> = BTreeSet::new();
        self.index.parameter_sets.get(node.0).unwrap_or(&NONE)
    }

    /// The nodes affected by a parameter.
    pub fn downstream_set(&self, key: ParamKey) -> BTreeSet<NodeId> {
        let ids = self.nodes.iter().map(|n| n.id);
        ids.filter(|&id| self.parameter_set(id).contains(&key)).collect()
    }

    /// All nodes whose history some node queries.
    pub fn queried(&self) -> BTreeSet<NodeId> {
        let queries = self.edges().filter(|e| e.kind == EdgeKind::Query(Query::History));
        queries.filter_map(|e| e.from.node()).collect()
    }

    /// Nodes ordered so that every node comes after those it has an edge from,
    /// also through parameters.
    pub fn topological_order(&self) -> &[NodeId] {
        &self.index.order
    }

    /// The layer of every node (indexed by node id): 0 for nodes with no edge to
    /// them, otherwise one more than the deepest of what they have one from.
    /// Implicit parameters are in their node, explicit ones have a column of
    /// their own (see [`Self::parameter_layer`]).
    pub fn layers(&self) -> Vec<usize> {
        let mut layers = vec![0; self.nodes.len()];
        for &id in self.topological_order() {
            let incoming = self.incoming(Vertex::Node(id));
            layers[id.0] = incoming
                .map(|edge| match edge.from {
                    Vertex::Node(from) => layers[from.0] + 1,
                    Vertex::Parameter(p) => self.parameter_layer(p, &layers) + 1,
                })
                .max()
                .unwrap_or(0);
        }
        layers
    }

    /// The column of an explicit parameter, given those of the nodes: the first,
    /// but after the node defining it and those setting it.
    pub fn parameter_layer(&self, parameter: ParamId, layers: &[usize]) -> usize {
        let source = self.parameter(parameter).and_then(|p| p.source);
        let setting = self.incoming(Vertex::Parameter(parameter));
        let setting = setting
            .filter(|e| matches!(e.kind, EdgeKind::Setter | EdgeKind::Select))
            .filter_map(|e| e.from.node());
        let before = source.into_iter().chain(setting);
        before.map(|node| layers[node.0] + 1).max().unwrap_or(0)
    }

    /// Serializes to JSON (the transport format towards the UI).
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a graph is always serializable")
    }

    /// Parses and validates a graph from JSON.
    pub fn from_json(json: &str) -> Result<Self, GraphError> {
        let graph: GraphBuilder =
            serde_json::from_str(json).map_err(|e| GraphError::Json(e.to_string()))?;
        graph.build()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_node_cannot_set_what_is_upstream_of_it() {
        use super::*;
        let input = |binding| Input {
            name: "x".into(),
            ty: "int".into(),
            binding,
            default: None,
            choices: None,
        };
        let selector = |parameter| Selector {
            column: "x".into(),
            parameter,
        };
        let mut graph = GraphBuilder::new();
        let p = graph.add_parameter("int", None);
        let q = graph.add_parameter("int", None);
        let uses = |graph: &mut GraphBuilder, name: &str, binding| {
            graph
                .add_node(name, None, vec![input(binding)], "int")
                .unwrap()
        };
        let a = uses(&mut graph, "a", Binding::Parameter { parameter: q });
        let b = uses(&mut graph, "b", Binding::Parameter { parameter: p });
        let refused = |graph: &GraphBuilder| {
            matches!(graph.clone().build(), Err(GraphError::SelectUpstream { .. }))
        };
        let mut own = graph.clone();
        own.nodes[a.0].select = vec![selector(q)];
        assert!(refused(&own));
        graph.nodes[b.0].select = vec![selector(q)];
        // `a` would set `p`, which `b` uses, which sets `q`, which `a` uses.
        let mut both = graph.clone();
        both.nodes[a.0].select = vec![selector(p)];
        assert!(refused(&both));
        let graph = graph.build().unwrap();
        // The parameter comes after what sets it, and so does what uses it.
        assert_eq!(graph.layers(), [3, 1]);
        assert_eq!(graph.topological_order(), [b, a]);
        assert_eq!(graph.parameter_set(b).len(), 1);
    }

    use super::*;

    /// A table of rectangles kept by `keys`, edited by the nodes `annotate` is
    /// given to.
    fn rectangles(g: &mut GraphBuilder, keys: Vec<ParamId>) -> (MetadataId, Annotate) {
        let mut table = Metadata::new("Boxes", keys, true);
        table.region = Some(Region {
            field: "area".into(),
            shape: ShapeKind::Rectangle,
        });
        let id = g.push_table(table);
        (id, Annotate { tables: vec![id] })
    }

    fn input(name: &str, binding: Binding) -> Input {
        Input {
            name: name.into(),
            ty: "float".into(),
            binding,
            default: None,
            choices: None,
        }
    }

    #[test]
    fn a_query_is_not_a_data_dependency() {
        let mut g = GraphBuilder::new();
        let x = input("x", Binding::Implicit);
        let experiment = g.add_node("experiment", None, vec![x], "int").unwrap();
        let query = input("all", Binding::Query { node: experiment, what: Query::History });
        let summary = g.add_node("summary", None, vec![query], "int").unwrap();
        let from = input("s", Binding::Node { node: summary });
        let report = g.add_node("report", None, vec![from], "int").unwrap();

        let g = g.build().unwrap();

        assert!(g.parameter_set(report).is_empty());
        assert!(g.upstream_nodes(summary).is_empty());
        assert!(g.downstream_nodes(experiment).is_empty());
        assert_eq!(g.history_set(report), BTreeSet::from([experiment]));
        assert!(g.history_set(experiment).is_empty());
        assert_eq!(g.queried(), BTreeSet::from([experiment]));
        assert_eq!(g.history_dependents(experiment), BTreeSet::from([summary, report]));
        assert_eq!(g.layers(), [0, 1, 2]);
        assert_eq!(g.input_parameter(summary, 0), None);
        assert_eq!(g.parameter_keys().len(), 1);
        let mut browser = g.to_builder();
        browser.nodes[summary.0].browser = true;
        assert_eq!(
            browser.build(),
            Err(GraphError::BrowserHistory("summary".into()))
        );
    }

    #[test]
    fn highlighting_is_the_same_in_both_directions() {
        let mut g = GraphBuilder::new();
        let node = |g: &mut GraphBuilder, name: &str, bindings: &[Binding]| {
            let inputs = bindings.iter().enumerate();
            let inputs = inputs.map(|(i, &b)| input(&format!("i{i}"), b)).collect();
            g.add_node(name, None, inputs, "int").unwrap()
        };
        let data = |node| Binding::Node { node };
        let drawn = node(&mut g, "drawn", &[]);
        let k = g.add_parameter("int", Some("k".into()));
        let image = node(&mut g, "image", &[Binding::Parameter { parameter: k }]);
        g.nodes[image.0].overlays = vec![drawn];
        let cropped = node(&mut g, "cropped", &[data(image)]);
        let (table, annotate) = rectangles(&mut g, vec![k]);
        g.nodes[image.0].annotate = Some(annotate);
        let annotations = Binding::Table { table, all: false };
        let marked = node(&mut g, "marked", &[annotations]);
        let bounds = node(&mut g, "bounds", &[data(marked)]);
        let p = g.add_parameter("int", None);
        g.parameters[p.0].source = Some(bounds);
        let bound = Binding::Parameter { parameter: p };
        let last = node(&mut g, "last", &[bound]);
        let all = node(&mut g, "all", &[Binding::Query { node: last, what: Query::History }]);

        let g = g.build().unwrap();
        let ids = [drawn, image, cropped, marked, bounds, last, all];
        let every = BTreeSet::from(EdgeGroup::ALL);
        let related = |from, direction, chosen: &BTreeSet<EdgeGroup>| {
            g.related(ParamOrNode::Node(from), direction, chosen).0
        };
        for from in ids {
            let down = related(from, Direction::Downstream, &every);
            for to in ids {
                let up = related(to, Direction::Upstream, &every);
                assert_eq!(down.contains(&to), up.contains(&from), "{from:?} {to:?}");
            }
        }
        let through = |from| related(from, Direction::Downstream, &every);
        assert_eq!(through(image), BTreeSet::from([cropped, marked, bounds, last, all]));
        // What is only drawn on an image is not part of what is computed from it.
        assert_eq!(through(drawn), BTreeSet::from([image]));
        let up = related(cropped, Direction::Upstream, &every);
        assert_eq!(up, BTreeSet::from([image]));

        // Only what is chosen is followed.
        let data = BTreeSet::from([EdgeGroup::Data]);
        assert_eq!(related(image, Direction::Downstream, &data), BTreeSet::from([cropped]));
        assert!(related(drawn, Direction::Downstream, &data).is_empty());
        let history = BTreeSet::from([EdgeGroup::History]);
        assert_eq!(related(all, Direction::Upstream, &history), BTreeSet::from([last]));
    }

    /// compute -> answer, plus bar(param), baz(param, bar), foo(implicit x).
    fn sample() -> Graph {
        let mut g = GraphBuilder::new();
        let compute = g.add_node("compute", None, vec![], "int").unwrap();
        g.add_node(
            "answer",
            Some("doc".into()),
            vec![input("value", Binding::Node { node: compute })],
            "str",
        )
        .unwrap();
        let p = g.add_parameter("float", None);
        let bar = g
            .add_node(
                "bar",
                None,
                vec![input("x", Binding::Parameter { parameter: p })],
                "float",
            )
            .unwrap();
        g.add_node(
            "baz",
            None,
            vec![
                input("y", Binding::Parameter { parameter: p }),
                input("z", Binding::Node { node: bar }),
            ],
            "float",
        )
        .unwrap();
        g.add_node("foo", None, vec![input("x", Binding::Implicit)], "float")
            .unwrap();
        g.build().unwrap()
    }

    #[test]
    fn builds_and_validates() {
        let g = sample();
        let between_nodes: Vec<_> = g.edges().filter_map(|e| e.nodes()).collect();
        assert_eq!(between_nodes, [(NodeId(0), NodeId(1)), (NodeId(2), NodeId(3))]);
        // The other two: the parameter `p` as `bar` and `baz` get it.
        assert_eq!(g.edges().count(), 4);
        assert_eq!(
            g.implicit_parameters().collect::<Vec<_>>(),
            vec![(NodeId(4), 0)]
        );
    }

    #[test]
    fn edges_are_all_relations() {
        let mut g = GraphBuilder::new();
        let a = g.add_node("a", None, vec![], "int").unwrap();
        let p = g.add_parameter("int", None);
        let q = g.add_parameter("int", None);
        g.parameters[p.0].source = Some(a);
        let (table, annotate) = rectangles(&mut g, Vec::new());
        g.nodes[a.0].annotate = Some(annotate);
        let b = g
            .add_node(
                "b",
                None,
                vec![
                    input("data", Binding::Node { node: a }),
                    input("query", Binding::Query { node: a, what: Query::History }),
                    input("drawn", Binding::Table { table, all: true }),
                    input("p", Binding::Parameter { parameter: p }),
                    input("set", Binding::Setter { parameter: q }),
                    input("own", Binding::Implicit),
                    input("progress", Binding::Progress),
                    input("stop", Binding::Cancel),
                ],
                "int",
            )
            .unwrap();
        g.nodes[b.0].overlays = vec![a];
        let column = "x".into();
        g.nodes[b.0].select = vec![Selector { column, parameter: q }];

        let g = g.build().unwrap();
        let (a, b) = (Vertex::Node(a), Vertex::Node(b));
        let (p, q) = (Vertex::Parameter(p), Vertex::Parameter(q));
        let found: Vec<_> = g.edges().map(|e| (e.from, e.to, e.kind, e.input)).collect();
        assert_eq!(
            found,
            [
                (a, b, EdgeKind::Data, Some(0)),
                (a, b, EdgeKind::Query(Query::History), Some(1)),
                (p, b, EdgeKind::Argument, Some(3)),
                (b, q, EdgeKind::Setter, Some(4)),
                (a, b, EdgeKind::Overlay, None),
                (b, q, EdgeKind::Select, None),
                // The editor of a table, to what queries it.
                (a, b, EdgeKind::Table, Some(2)),
                (a, p, EdgeKind::Definition, None),
            ]
        );
        assert_eq!(g.layers(), [0, 2]);
        assert_eq!(g.parameter_layer(ParamId(1), &g.layers()), 3);
    }

    #[test]
    fn layers_follow_dependencies() {
        assert_eq!(sample().layers(), vec![0, 1, 1, 2, 0]);
    }

    #[test]
    fn parameter_and_downstream_sets() {
        let g = sample();
        let p = ParamKey::Explicit {
            parameter: ParamId(0),
        };
        let x = ParamKey::Implicit {
            node: NodeId(4),
            input: 0,
        };
        assert_eq!(g.parameter_keys(), vec![p, x]);
        assert_eq!(g.parameter_label(x), "foo.x");
        assert_eq!(*g.parameter_set(NodeId(3)), BTreeSet::from([p]));
        assert!(g.parameter_set(NodeId(1)).is_empty());
        assert_eq!(g.downstream_set(p), BTreeSet::from([NodeId(2), NodeId(3)]));
        assert_eq!(g.downstream_set(x), BTreeSet::from([NodeId(4)]));
    }

    #[test]
    fn upstream_and_downstream_nodes() {
        let mut g = sample().to_builder();
        let baz = Binding::Node { node: NodeId(3) };
        g.add_node("last", None, vec![input("x", baz)], "float")
            .unwrap();
        let g = g.build().unwrap();
        assert_eq!(
            g.upstream_nodes(NodeId(5)),
            BTreeSet::from([NodeId(2), NodeId(3)])
        );
        assert!(g.upstream_nodes(NodeId(2)).is_empty());
        assert_eq!(
            g.downstream_nodes(NodeId(2)),
            BTreeSet::from([NodeId(3), NodeId(5)])
        );
        assert!(g.downstream_nodes(NodeId(5)).is_empty());
    }

    #[test]
    fn rejects_unknown_references() {
        let mut g = GraphBuilder::new();
        let err = g
            .add_node(
                "a",
                None,
                vec![input("x", Binding::Node { node: NodeId(0) })],
                "int",
            )
            .unwrap_err();
        assert_eq!(err, GraphError::UnknownNode(NodeId(0)));
        let err = g
            .add_node(
                "a",
                None,
                vec![input(
                    "x",
                    Binding::Parameter {
                        parameter: ParamId(3),
                    },
                )],
                "int",
            )
            .unwrap_err();
        assert_eq!(err, GraphError::UnknownParameter(ParamId(3)));
        assert!(g.nodes.is_empty());
    }

    #[test]
    fn what_is_refused_adds_nothing() {
        let mut g = GraphBuilder::new();
        let a = g.add_node("a", None, vec![], "int").unwrap();
        let p = g.next_parameter();
        let added = vec![Parameter::new("int", None)];
        // Sets what it is also bound to.
        let bound = input("x", Binding::Parameter { parameter: p });
        let set = input("set", Binding::Setter { parameter: p });
        let mut node = Node::new("b", vec![bound, set], "int");
        let before = g.clone();
        let error = g.try_add(added.clone(), Vec::new(), node.clone()).unwrap_err();
        assert!(matches!(error, GraphError::SelectUpstream { .. }));
        assert_eq!(g, before);

        node.inputs.pop();
        node.inputs.push(input("y", Binding::Node { node: a }));
        assert_eq!(g.try_add(added, Vec::new(), node), Ok(NodeId(1)));
        assert_eq!(g.parameters[0].id, p);
        g.build().unwrap();
    }

    #[test]
    fn tables_have_to_be_there() {
        let mut g = GraphBuilder::new();
        let (table, _) = rectangles(&mut g, Vec::new());
        let binding = |table| Binding::Table { table, all: false };
        g.add_node("ok", None, vec![input("x", binding(table))], "int")
            .unwrap();
        let error = g
            .add_node("bad", None, vec![input("x", binding(MetadataId(1)))], "int")
            .unwrap_err();
        assert_eq!(error, GraphError::NoSuchTable("bad".into()));
        let mut bad = g.clone();
        bad.nodes[0].annotate = Some(Annotate { tables: vec![MetadataId(7)] });
        assert_eq!(bad.build(), Err(GraphError::NoSuchTable("ok".into())));
    }

    /// `image(k)`, edited by a table kept by `k`, and `count` which queries it.
    fn edited() -> (GraphBuilder, MetadataId, ParamId, NodeId) {
        let mut g = GraphBuilder::new();
        let k = g.add_parameter("int", Some("k".into()));
        let image = g
            .add_node(
                "image",
                None,
                vec![input("k", Binding::Parameter { parameter: k })],
                "int",
            )
            .unwrap();
        let (table, annotate) = rectangles(&mut g, vec![k]);
        g.nodes[image.0].annotate = Some(annotate);
        (g, table, k, image)
    }

    #[test]
    fn tables_survive_json_and_are_checked_when_it_comes_in() {
        let (mut g, table, _, image) = edited();
        let own = Binding::Table { table, all: false };
        g.add_node("count", None, vec![input("a", own)], "int").unwrap();
        let g = g.build().unwrap();
        let again = Graph::from_json(&g.to_json()).unwrap();
        assert_eq!(again, g);
        assert_eq!(again.metadata().len(), 1);
        assert_eq!(again.table(table).unwrap().name, "Boxes");
        assert_eq!(again.node(image).unwrap().annotate, Some(Annotate { tables: vec![table] }));
        // A graph without them, as an older one has none.
        let mut value: serde_json::Value = serde_json::from_str(&g.to_json()).unwrap();
        value.as_object_mut().unwrap().remove("metadata");
        let plain = serde_json::to_string(&value).unwrap();
        assert_eq!(Graph::from_json(&plain), Err(GraphError::NoSuchTable("image".into())));
        // One which refers to what is not there is refused.
        let mut value: serde_json::Value = serde_json::from_str(&g.to_json()).unwrap();
        value["metadata"][0]["keys"] = serde_json::json!([5]);
        let wrong = serde_json::to_string(&value).unwrap();
        assert_eq!(Graph::from_json(&wrong), Err(GraphError::UnknownParameter(ParamId(5))));
    }

    #[test]
    fn what_queries_a_table_has_its_keys_as_parameters_and_no_cycle_with_its_editor() {
        let (mut g, table, k, image) = edited();
        let other = g.add_parameter("int", Some("other".into()));
        let own = Binding::Table { table, all: false };
        let all = Binding::Table { table, all: true };
        // The editor takes from what queries the table, which is edited by it.
        let count = g
            .add_node("count", None, vec![input("a", own), input("o", Binding::Parameter { parameter: other })], "int")
            .unwrap();
        let every = g.add_node("every", None, vec![input("a", all)], "int").unwrap();
        g.nodes[image.0].inputs.push(input("c", Binding::Node { node: count }));
        // The editor of the table queries it too.
        g.nodes[image.0].inputs.push(input("self", own));
        let g = g.build().unwrap();
        let key = |parameter| ParamKey::Explicit { parameter };
        assert_eq!(g.parameter_set(count), &BTreeSet::from([key(k), key(other)]));
        assert!(g.parameter_set(every).is_empty());
        assert_eq!(g.parameter_set(image), &BTreeSet::from([key(k), key(other)]));
        assert_eq!(g.table_dependents(table), BTreeSet::from([count, every, image]));
        assert_eq!(g.table_set(image), BTreeSet::from([(table, false)]));
        assert_eq!(g.table_set(every), BTreeSet::from([(table, true)]));
        // `count` queries what `image` edits, not the other way: no edge from
        // the node to itself, and none which orders.
        let edges: Vec<_> = g.edges().filter(|e| e.kind == EdgeKind::Table).collect();
        assert_eq!(edges.len(), 2);
        assert!(edges.iter().all(|e| e.from == Vertex::Node(image) && e.to != e.from));
        assert!(g.topological_order().iter().position(|&n| n == count)
            < g.topological_order().iter().position(|&n| n == image));
    }

    #[test]
    fn a_node_can_only_edit_tables_kept_by_its_parameters() {
        let (mut g, table, ..) = edited();
        let other = g.add_parameter("int", Some("other".into()));
        g.metadata[table.0].keys.push(other);
        let error = g.clone().build().unwrap_err();
        let GraphError::BadMetadata(why) = error else {
            panic!("{error:?}");
        };
        assert!(why.contains("`image`") && why.contains("`other`"), "{why}");
        // Once it is a parameter of the node.
        g.nodes[0].inputs.push(input("o", Binding::Parameter { parameter: other }));
        g.build().unwrap();
    }

    #[test]
    fn tables_are_checked_by_themselves() {
        let (mut g, ..) = edited();
        let again = g.metadata[0].clone();
        g.metadata.push(Metadata { id: MetadataId(1), ..again });
        let GraphError::BadMetadata(why) = g.clone().build().unwrap_err() else {
            panic!();
        };
        assert!(why.contains("named `Boxes`"), "{why}");
        g.metadata[1].name = "Other".into();
        g.metadata[1].keys = vec![ParamId(0), ParamId(0)];
        let GraphError::BadMetadata(why) = g.clone().build().unwrap_err() else {
            panic!();
        };
        assert!(why.contains("more than once"), "{why}");
        g.metadata[1].keys = vec![ParamId(9)];
        assert_eq!(g.clone().build(), Err(GraphError::UnknownParameter(ParamId(9))));
        g.metadata[1].keys = Vec::new();
        g.metadata[1].fields.push(LayerField {
            name: "area".into(),
            ty: "str".into(),
            choices: None,
            default: String::new(),
        });
        let GraphError::BadMetadata(why) = g.clone().build().unwrap_err() else {
            panic!();
        };
        assert!(why.contains("`area`"), "{why}");
    }

    #[test]
    fn editors_of_one_table_agree_on_batches() {
        let (mut g, table, k, image) = edited();
        let second = g
            .add_node("second", None, vec![input("k", Binding::Parameter { parameter: k })], "int")
            .unwrap();
        g.nodes[second.0].annotate = Some(Annotate { tables: vec![table] });
        let spec = |batch: bool| {
            let dims = if batch { "BxHxW" } else { "HxW" };
            crate::image::ImageSpec::new(dims, None, None).unwrap()
        };
        g.nodes[image.0].image = Some(spec(true));
        g.nodes[second.0].image = Some(spec(false));
        let GraphError::BadMetadata(why) = g.clone().build().unwrap_err() else {
            panic!();
        };
        assert!(why.contains("batch"), "{why}");
        g.nodes[second.0].image = Some(spec(true));
        let built = g.build().unwrap();
        assert!(built.table_is_batch(table));
    }

    #[test]
    fn a_browser_node_has_no_tables() {
        let (mut g, table, ..) = edited();
        let count = g
            .add_node("count", None, vec![input("a", Binding::Table { table, all: true })], "int")
            .unwrap();
        g.nodes[count.0].browser = true;
        assert_eq!(g.build(), Err(GraphError::BrowserAnnotations("count".into())));
    }

    #[test]
    fn rejects_duplicate_inputs() {
        let mut g = GraphBuilder::new();
        let err = g
            .add_node(
                "a",
                None,
                vec![input("x", Binding::Implicit), input("x", Binding::Implicit)],
                "int",
            )
            .unwrap_err();
        assert!(matches!(err, GraphError::DuplicateInput { .. }));
    }

    #[test]
    fn json_roundtrip() {
        let g = sample();
        assert_eq!(Graph::from_json(&g.to_json()).unwrap(), g);
    }

    #[test]
    fn json_with_cycle_is_rejected() {
        let mut g = GraphBuilder::new();
        g.add_node("a", None, vec![], "int").unwrap();
        g.add_node(
            "b",
            None,
            vec![input("x", Binding::Node { node: NodeId(0) })],
            "int",
        )
        .unwrap();
        g.nodes[0]
            .inputs
            .push(input("y", Binding::Node { node: NodeId(1) }));
        assert_eq!(g.clone().build(), Err(GraphError::Cycle));
        assert_eq!(Graph::from_json(&g.to_json()), Err(GraphError::Cycle));
    }

    #[test]
    fn malformed_json_is_an_error() {
        assert!(matches!(Graph::from_json("{"), Err(GraphError::Json(_))));
    }

    #[test]
    fn only_browser_nodes_are_bound_to_browser_nodes() {
        let mut g = GraphBuilder::new();
        let a = g.add_node("a", None, vec![], "int").unwrap();
        let bound = |node| Input {
            name: "x".into(),
            ty: "int".into(),
            binding: Binding::Node { node },
            default: None,
            choices: None,
        };
        let b = g.add_node("b", None, vec![bound(a)], "int").unwrap();
        g.nodes[b.0].browser = true;
        assert!(g.clone().build().unwrap().has_browser_nodes());

        let mut c = Node::new("c", vec![bound(b)], "int");
        let error = GraphError::BrowserInput {
            node: "c".into(),
            from: "b".into(),
        };
        assert_eq!(g.try_add(Vec::new(), Vec::new(), c.clone()), Err(error));
        assert_eq!(g.nodes.len(), 2);
        c.browser = true;
        g.try_add(Vec::new(), Vec::new(), c).unwrap();
        let g = g.build().unwrap();

        // How types are written does not matter, how nodes are connected does.
        let mut other = g.to_builder();
        other.nodes[0].returns = "builtins.int".into();
        assert!(g.same_shape(&other.clone().build().unwrap()));
        other.nodes[1].inputs[0].binding = Binding::Implicit;
        assert!(!g.same_shape(&other.build().unwrap()));
    }

    #[test]
    fn a_node_can_define_a_parameter() {
        let mut g = GraphBuilder::new();
        let load = g.add_node("load", None, vec![], "int").unwrap();
        let x = input("x", Binding::Node { node: load });
        let n = input("n", Binding::Implicit);
        let bounds = g
            .add_node("bounds", None, vec![x, n], "Parameter[int]")
            .unwrap();
        let p = g.add_parameter("int", Some("bounds".into()));
        g.parameters[p.0].source = Some(bounds);
        let t = input("t", Binding::Parameter { parameter: p });
        let select = g.add_node("select", None, vec![t], "int").unwrap();
        let g = g.build().unwrap();
        let key = ParamKey::Explicit { parameter: p };

        // No data dependency: only for the order and the layout.
        assert_eq!(*g.parameter_set(select), BTreeSet::from([key]));
        assert!(g.upstream_nodes(select).is_empty());
        assert!(g.downstream_nodes(load) == BTreeSet::from([bounds]));
        assert_eq!(g.layers(), [0, 1, 3]);
        let every = BTreeSet::from(EdgeGroup::ALL);
        let (nodes, params) = g.related(ParamOrNode::Node(select), Direction::Upstream, &every);
        assert_eq!(nodes, BTreeSet::from([load, bounds]));
        assert_eq!(params.len(), 2);
        let (nodes, params) = g.related(ParamOrNode::Node(load), Direction::Downstream, &every);
        assert_eq!(nodes, BTreeSet::from([bounds, select]));
        assert_eq!(params, BTreeSet::from([key]));

        // Whose own parameter the node cannot use.
        let mut cyclic = g.to_builder();
        cyclic.nodes[bounds.0].inputs[1].binding = Binding::Parameter { parameter: p };
        assert_eq!(cyclic.build(), Err(GraphError::Cycle));
    }
}
