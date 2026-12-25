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
use index::Index;
use serde::{Deserialize, Serialize};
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Both of them in one object (`plexure.Run`): progress, whether to stop and
    /// tracking a loop. No data dependency.
    Run,
    /// The values of the parameters the node depends on (`plexure.Parameters`).
    /// No data dependency.
    Parameters,
    /// One of several sources, by the value of a parameter, of which only the
    /// chosen one is computed.
    Conditional(Conditional),
    /// Not bound: an implicit parameter owned by this input alone.
    Implicit,
    /// To be connected (`plexure.Input()`) and not: it is no parameter, and
    /// the node is disabled.
    Unconnected,
}

/// What feeds an input of a node when it is bound conditionally
/// (`plexure.conditional`): the value of a parameter says which of the
/// [`Branch`]es does, and only that one is computed and given to the node.
///
/// The condition is a parameter: with `condition` set, an explicit one (a
/// `bool` for one branch, else of the values the labels of the branches stand
/// for); without, the implicit parameter of the input, which has the labels as
/// its choices ([`Input::choices`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conditional {
    pub condition: Option<ParamId>,
    /// Instead of `condition`: the node whose result decides, a plain value of
    /// which [`Output::decision`](crate::protocol::Output::decision) says the
    /// label of its branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_node: Option<NodeId>,
    /// The sources, each with the text of the value of the condition which
    /// chooses it (`true` for a `bool`).
    pub branches: Vec<Branch>,
    /// Whether the input does without when no branch is chosen (`None`, or its
    /// Python default). Else that is an error.
    #[serde(default)]
    pub optional: bool,
    /// The branch in use, found by the engine from the value of the condition
    /// ([`Graph::choose`]); the graph's edges follow it. Where no branch is
    /// chosen, or the value is not known yet, none.
    #[serde(default)]
    pub chosen: Option<usize>,
}

impl Conditional {
    /// The parameter which decides, as input `input` of `node`; none if the result
    /// of a node does.
    pub fn condition_key(&self, node: NodeId, input: usize) -> Option<ParamKey> {
        match (self.condition, self.by_node) {
            (Some(parameter), _) => Some(ParamKey::Explicit { parameter }),
            (None, None) => Some(ParamKey::Implicit { node, input }),
            (None, Some(_)) => None,
        }
    }

    /// Whether the input chooses by itself: it is a parameter with the labels
    /// of the branches as choices.
    pub fn selects_itself(&self) -> bool {
        self.condition.is_none() && self.by_node.is_none()
    }

    /// The branch which `value` of the condition chooses.
    pub fn branch_for(&self, value: &str) -> Option<usize> {
        self.branches.iter().position(|b| b.label == value)
    }

    /// The branch in use, if one is.
    pub fn branch(&self) -> Option<&Branch> {
        self.branches.get(self.chosen?)
    }
}

/// One source of a [`Conditional`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    /// The value of the condition which chooses it.
    pub label: String,
    pub source: BranchSource,
}

/// What a [`Branch`] gives the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BranchSource {
    /// The result of a node.
    Node { node: NodeId },
    /// The value of an explicit parameter.
    Parameter { parameter: ParamId },
    /// A value Python keeps (see `node_choices`): the worker has it.
    Constant,
}

impl Binding {
    /// Whether two bindings are alike but for which branch is in use.
    pub fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Conditional(a), Self::Conditional(b)) => {
                a.condition == b.condition
                    && a.by_node == b.by_node
                    && a.branches == b.branches
                    && a.optional == b.optional
            }
            _ => self == other,
        }
    }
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
    /// A function the worker applies to what the binding gives, before the node's
    /// function is called (`plexure.transform`); the annotation is of its result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<Transform>,
    /// Of an input bound to a node, parameters which the node is computed
    /// with in other values than the consumer's (`plexure.override`): the
    /// input takes the result of the node in a context below the consumer's
    /// which sets them. Ordered by parameter, each once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<Override>,
}

/// A parameter an input overrides ([`Input::overrides`]) and its value there.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Override {
    pub key: ParamKey,
    /// As it would be entered: of choices, the label.
    pub value: String,
}

/// A function applied to what an input is given ([`Input::transform`]). The
/// function stays in Python; the graph has what it says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transform {
    /// The function's name, or the source of a lambda, shortened.
    pub text: String,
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
        n.annotate
            .as_ref()
            .is_some_and(|a| a.tables.contains(&table))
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
    /// The named worker process which computes it; `None` for the main one of
    /// the file (see [`crate::lanes`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// The user has to confirm every call of its function.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirm: bool,
    /// It does not follow from what it takes (`pure=False`): nothing of it, or
    /// of what takes from it, is kept over a reload.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub impure: bool,
    /// Tracked by value (`tracked_by="value"`): what takes from it depends on
    /// what it returns, not on what that is computed from.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_value: bool,
    /// Only computed once something shows or needs its result.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lazy: bool,
    /// Switched off in the code: it is not computed, nor is what takes from
    /// it, and the user cannot switch it on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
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
    /// A digest of the code it runs, computed by the worker (`_version.py`);
    /// `None` for a graph which did not come from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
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
            worker: None,
            confirm: false,
            impure: false,
            by_value: false,
            lazy: false,
            disabled: false,
            view: None,
            stored_as: None,
            select: Vec::new(),
            storage: Storage::default(),
            code: None,
        }
    }

    /// Whether the live view can show its results.
    pub fn has_supported_output(&self) -> bool {
        self.displayable
            || self.image.is_some()
            || self.stored_as == Some(ResultKind::Array)
            || is_supported_output(&self.returns)
    }

    /// The name of its first input which is to be connected and is not
    /// ([`Binding::Unconnected`]), which keeps it from being computed.
    pub fn unconnected(&self) -> Option<&str> {
        let mut inputs = self.inputs.iter();
        let found = inputs.find(|i| i.binding == Binding::Unconnected);
        found.map(|i| i.name.as_str())
    }

    /// Whether it can be asked to stop: it has a [`Binding::Cancel`] or
    /// [`Binding::Run`] input.
    pub fn cancellable(&self) -> bool {
        self.inputs
            .iter()
            .any(|i| matches!(i.binding, Binding::Cancel | Binding::Run))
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
    /// [`Self::source`] may return `None` (`-> Parameter[T] | None`): the
    /// parameter is then not used, see [`Self::unused`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// What [`Self::source`] returned last was `None`, found by the engine
    /// ([`Graph::choose_with`]). The inputs bound to it are then as one whose
    /// conditional binding chose nothing: their edges from it are
    /// [`EdgeKind::Branch`], so it is in no parameter set, and they are given
    /// nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unused: bool,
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
            optional: false,
            unused: false,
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
    /// Two nodes have the same name.
    DuplicateName(String),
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
    /// A conditional binding which cannot work.
    BadConditional(String),
    /// A node which cannot say what a parameter is like does so.
    BadSource(String),
    /// A parameter is said to be optional, or not used, without a node which
    /// may return `None` for it.
    BadOptional(String),
    /// A node which runs in the browser queries the database.
    BrowserHistory(String),
    /// A node which runs in the browser names a worker.
    BrowserWorker(String),
    /// A node which runs in the browser sets parameters.
    BrowserSelect(String),
    /// A node which runs in the browser is shown by a plugin.
    BrowserPlugin {
        node: String,
        plugin: String,
    },
    /// A node sets a parameter which is upstream of it.
    SelectUpstream {
        node: String,
        parameter: String,
    },
    Cycle,
    /// A browser node has to do with annotations.
    BrowserAnnotations(String),
    /// An input overrides parameters which it cannot: why.
    BadOverride(String),
    Json(String),
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadId(what) => write!(f, "{what} has an id that does not match its position"),
            Self::DuplicateInput { node, input } => {
                write!(f, "node `{node}` has more than one input named `{input}`")
            }
            Self::DuplicateName(name) => write!(
                f,
                "two nodes are called `{name}`: names are unique (a node of a library used \
                 again takes `name=`)"
            ),
            Self::UnknownNode(id) => write!(f, "reference to unknown node {}", id.0),
            Self::BrowserInput { node, from } => write!(
                f,
                "node `{node}` cannot be bound to `{from}`: a browser node can only be \
                 bound to browser nodes"
            ),
            Self::UnknownParameter(id) => write!(f, "reference to unknown parameter {}", id.0),
            Self::NoSuchTable(node) => {
                write!(
                    f,
                    "node `{node}` uses a table of metadata which does not exist"
                )
            }
            Self::BadMetadata(why) | Self::BadConditional(why) | Self::BadOverride(why) => {
                write!(f, "{why}")
            }
            Self::BadSource(node) => write!(f, "node `{node}` cannot define a parameter"),
            Self::BadOptional(parameter) => write!(
                f,
                "parameter `{parameter}` can only be unused if a node defines it and may \
                 return None"
            ),
            Self::BrowserHistory(node) => write!(
                f,
                "node `{node}` cannot query a history: a browser node has no database"
            ),
            Self::BrowserWorker(node) => write!(
                f,
                "node `{node}` cannot have a `worker`: it is computed in the browser"
            ),
            Self::BrowserSelect(node) => {
                write!(
                    f,
                    "node `{node}` cannot set parameters: it is a browser node"
                )
            }
            Self::BrowserPlugin { node, plugin } => write!(
                f,
                "node `{node}` cannot be a browser node: it is shown by the plugin `{plugin}`, \
                 and browsers run no plugins"
            ),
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
        keys.map(|&parameter| ParamKey::Explicit { parameter })
            .collect()
    }

    /// Whether the images of the nodes which edit `table` are a batch.
    pub fn table_is_batch(&self, table: MetadataId) -> bool {
        edits_batch(&self.nodes, table)
    }

    pub fn has_lazy(&self) -> bool {
        self.nodes.iter().any(|n| n.lazy) || self.index.branch_fed.contains(&true)
    }

    /// Whether `node` is computed when a node or a view takes it, not by
    /// itself: it is `lazy`, or only a branch of conditional bindings (or
    /// upstream of nodes which are).
    pub fn on_demand(&self, node: NodeId) -> bool {
        self.node(node).is_some_and(|n| n.lazy) || self.index.branch_fed.get(node.0) == Some(&true)
    }

    /// Whether nothing in use takes from `node`: it is only a branch which is
    /// not chosen, or used by nodes which are not in use. The parameters only
    /// such nodes have are not in use either, see [`Self::parameter_in_use`].
    pub fn inactive(&self, node: NodeId) -> bool {
        self.index.inactive.get(node.0) == Some(&true)
    }

    /// Whether any node in use is affected by `key`, or it affects none at all;
    /// not if the node defining it returned `None` ([`Parameter::unused`]).
    pub fn parameter_in_use(&self, key: ParamKey) -> bool {
        if self.unused_parameter(key).is_some() {
            return false;
        }
        let nodes = self.downstream_set(key);
        nodes.is_empty() || nodes.iter().any(|&n| !self.inactive(n))
    }

    /// The node defining `key`, if it returned `None` for it last
    /// ([`Parameter::unused`]).
    pub fn unused_parameter(&self, key: ParamKey) -> Option<NodeId> {
        match key {
            ParamKey::Explicit { parameter } => {
                let parameter = self.parameter(parameter).filter(|p| p.unused)?;
                parameter.source
            }
            ParamKey::Implicit { .. } => None,
        }
    }

    /// The conditional bindings: of which input of which node.
    pub fn conditionals(&self) -> impl Iterator<Item = (NodeId, usize, &Conditional)> + '_ {
        self.nodes.iter().flat_map(|n| {
            n.inputs
                .iter()
                .enumerate()
                .filter_map(move |(i, input)| match &input.binding {
                    Binding::Conditional(c) => Some((n.id, i, c)),
                    _ => None,
                })
        })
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
        let sources = |graph: &Graph| {
            graph
                .parameters
                .iter()
                .map(|p| (p.source, p.optional))
                .collect::<Vec<_>>()
        };
        sources(self) == sources(other)
            && self.metadata == other.metadata
            && self.nodes.len() == other.nodes.len()
            && self.nodes.iter().zip(other.nodes.iter()).all(|(a, b)| {
                a.name == b.name
                    && a.select == b.select
                    && a.overlays == b.overlays
                    && a.annotate == b.annotate
                    && a.browser == b.browser
                    && a.worker == b.worker
                    && a.inputs.len() == b.inputs.len()
                    && a.inputs.iter().zip(&b.inputs).all(|(a, b)| {
                        a.name == b.name
                            && a.binding.same_as(&b.binding)
                            && a.choices == b.choices
                            && a.overrides == b.overrides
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
                .filter(|(_, input)| match &input.binding {
                    Binding::Implicit => true,
                    Binding::Conditional(c) => c.selects_itself(),
                    _ => false,
                })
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
            Binding::Conditional(ref conditional) => conditional.condition_key(node, input),
            Binding::Node { .. }
            | Binding::Query { .. }
            | Binding::Table { .. }
            | Binding::Setter { .. }
            | Binding::Progress
            | Binding::Cancel
            | Binding::Run
            | Binding::Parameters
            | Binding::Unconnected => None,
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

    /// What makes a parameter "the same" across reloads: its label and type.
    pub fn parameter_identity(&self, key: ParamKey) -> (String, String) {
        (
            self.parameter_label(key),
            self.parameter_type(key).to_owned(),
        )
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
        let used = explicit
            .into_iter()
            .flat_map(|p| self.outgoing(Vertex::Parameter(p)));
        let used = used.filter(|e| e.kind == EdgeKind::Argument);
        let used = used.filter_map(|e| Some((e.to.node()?, e.input?)));
        used.chain(implicit)
    }

    /// The parameters that affect the result of `node`.
    pub fn parameter_set(&self, node: NodeId) -> &BTreeSet<ParamKey> {
        static NONE: BTreeSet<ParamKey> = BTreeSet::new();
        self.index.parameter_sets.get(node.0).unwrap_or(&NONE)
    }

    /// The parameters results of `node` are found by: those of
    /// [`Self::parameter_set`] which do not only get to it through nodes tracked
    /// by value ([`Node::by_value`]), whose values count instead.
    pub fn key_parameters(&self, node: NodeId) -> &BTreeSet<ParamKey> {
        &self.key_set(node).params
    }

    /// The nodes tracked by value whose values results of `node` are found by,
    /// each with a tag which tells apart what overrides ([`Input::overrides`])
    /// it is computed with; `0` without any.
    pub fn key_values(&self, node: NodeId) -> &BTreeSet<(NodeId, u64)> {
        &self.key_set(node).values
    }

    fn key_set(&self, node: NodeId) -> &index::KeySet {
        static NONE: index::KeySet = index::KeySet {
            params: BTreeSet::new(),
            values: BTreeSet::new(),
        };
        self.index.key_sets.get(node.0).unwrap_or(&NONE)
    }

    /// The tag (see [`Self::key_values`]) of a value taken with `input`, which has
    /// `tag` where that takes it from. It says the same in another process, and
    /// after the parameters have moved.
    pub fn tag_through(&self, input: &Input, tag: u64) -> u64 {
        if input.overrides.is_empty() {
            return tag;
        }
        let mut said: Vec<_> = (input.overrides.iter())
            .map(|o| (self.parameter_identity(o.key), o.value.as_str()))
            .collect();
        said.sort_unstable();
        let text = format!("{said:?}{tag}");
        crate::database::hash(&text).max(1)
    }

    /// The nodes affected by a parameter.
    pub fn downstream_set(&self, key: ParamKey) -> BTreeSet<NodeId> {
        let ids = self.nodes.iter().map(|n| n.id);
        ids.filter(|&id| self.parameter_set(id).contains(&key))
            .collect()
    }

    /// All nodes whose history some node queries.
    pub fn queried(&self) -> BTreeSet<NodeId> {
        let queries = self
            .edges()
            .filter(|e| e.kind == EdgeKind::Query(Query::History));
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
                    // As after the nodes editing it, but not the node itself.
                    Vertex::Table(table) => self.table_layer_without(table, &layers, Some(id)),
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

    /// The column of a table of metadata, given the layers of the nodes: after
    /// the last node which edits it, the first if none does.
    pub fn table_layer(&self, table: MetadataId, layers: &[usize]) -> usize {
        self.table_layer_without(table, layers, None)
    }

    fn table_layer_without(
        &self,
        table: MetadataId,
        layers: &[usize],
        except: Option<NodeId>,
    ) -> usize {
        let editors = self.incoming(Vertex::Table(table));
        let editors = editors.filter_map(|e| e.from.node());
        let editors = editors.filter(|&n| Some(n) != except);
        editors.map(|node| layers[node.0] + 1).max().unwrap_or(0)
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
            transform: None,
            overrides: Vec::new(),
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
            matches!(
                graph.clone().build(),
                Err(GraphError::SelectUpstream { .. })
            )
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
            transform: None,
            overrides: Vec::new(),
        }
    }

    /// A plugin which shows nothing, for the name of one.
    struct Shows;

    impl crate::plugin::Plugin for Shows {
        fn name(&self) -> &'static str {
            "shows"
        }
        fn claims(&self) -> &'static [crate::plugin::Claim] {
            &[crate::plugin::Claim {
                annotation: "shows.Plot",
                class: "Plot",
                module_root: "shows",
                module_suffix: "",
                plot: true,
            }]
        }
    }

    #[test]
    fn a_browser_node_shown_by_a_plugin_is_refused() {
        static SHOWS: Shows = Shows;
        crate::plugin::register(&[&SHOWS]);
        let plugin = crate::plugin::PluginName::new("shows").unwrap();
        let mut g = GraphBuilder::new();
        let shown = g.add_node("shown", None, vec![], "float").unwrap();
        g.nodes[shown.0].view = Some(ViewKind::Plugin(plugin));
        assert!(g.clone().build().is_ok());
        g.nodes[shown.0].browser = true;
        let refused = Err(GraphError::BrowserPlugin {
            node: "shown".into(),
            plugin: "shows".into(),
        });
        assert_eq!(g.clone().build(), refused);
        // Shown in the tab of a plot, which the view does not say; the annotation does.
        g.nodes[shown.0].view = Some(ViewKind::Plot);
        g.nodes[shown.0].returns = "shows.Plot".into();
        assert_eq!(g.clone().build(), refused);
        g.nodes[shown.0].browser = false;
        assert!(g.build().is_ok());
    }

    #[test]
    fn a_query_is_not_a_data_dependency() {
        let mut g = GraphBuilder::new();
        let x = input("x", Binding::Implicit);
        let experiment = g.add_node("experiment", None, vec![x], "int").unwrap();
        let query = input(
            "all",
            Binding::Query {
                node: experiment,
                what: Query::History,
            },
        );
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
        assert_eq!(
            g.history_dependents(experiment),
            BTreeSet::from([summary, report])
        );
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
            let inputs = inputs
                .map(|(i, b)| input(&format!("i{i}"), b.clone()))
                .collect();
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
        let all = node(
            &mut g,
            "all",
            &[Binding::Query {
                node: last,
                what: Query::History,
            }],
        );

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
        assert_eq!(
            through(image),
            BTreeSet::from([cropped, marked, bounds, last, all])
        );
        // What is only drawn on an image is not part of what is computed from it.
        assert_eq!(through(drawn), BTreeSet::from([image]));
        let up = related(cropped, Direction::Upstream, &every);
        assert_eq!(up, BTreeSet::from([image]));

        // Only what is chosen is followed.
        let data = BTreeSet::from([EdgeGroup::Data]);
        assert_eq!(
            related(image, Direction::Downstream, &data),
            BTreeSet::from([cropped])
        );
        assert!(related(drawn, Direction::Downstream, &data).is_empty());
        let history = BTreeSet::from([EdgeGroup::History]);
        assert_eq!(
            related(all, Direction::Upstream, &history),
            BTreeSet::from([last])
        );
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
        assert_eq!(
            between_nodes,
            [(NodeId(0), NodeId(1)), (NodeId(2), NodeId(3))]
        );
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
                    input(
                        "query",
                        Binding::Query {
                            node: a,
                            what: Query::History,
                        },
                    ),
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
        g.nodes[b.0].select = vec![Selector {
            column,
            parameter: q,
        }];

        let g = g.build().unwrap();
        let (a, b) = (Vertex::Node(a), Vertex::Node(b));
        let (p, q) = (Vertex::Parameter(p), Vertex::Parameter(q));
        let t = Vertex::Table(table);
        let found: Vec<_> = g.edges().map(|e| (e.from, e.to, e.kind, e.input)).collect();
        assert_eq!(
            found,
            [
                (a, b, EdgeKind::Data, Some(0)),
                (a, b, EdgeKind::Query(Query::History), Some(1)),
                (p, b, EdgeKind::Argument, Some(3)),
                (b, q, EdgeKind::Setter, Some(4)),
                (a, b, EdgeKind::DisplayData, None),
                (b, q, EdgeKind::Select, None),
                // The editor of a table, and what queries it.
                (a, t, EdgeKind::Edits, None),
                (t, b, EdgeKind::Table, Some(2)),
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
        let error = g
            .try_add(added.clone(), Vec::new(), node.clone())
            .unwrap_err();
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
        bad.nodes[0].annotate = Some(Annotate {
            tables: vec![MetadataId(7)],
        });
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
        g.add_node("count", None, vec![input("a", own)], "int")
            .unwrap();
        let g = g.build().unwrap();
        let again = Graph::from_json(&g.to_json()).unwrap();
        assert_eq!(again, g);
        assert_eq!(again.metadata().len(), 1);
        assert_eq!(again.table(table).unwrap().name, "Boxes");
        assert_eq!(
            again.node(image).unwrap().annotate,
            Some(Annotate {
                tables: vec![table]
            })
        );
        // A graph without them, as an older one has none.
        let mut value: serde_json::Value = serde_json::from_str(&g.to_json()).unwrap();
        value.as_object_mut().unwrap().remove("metadata");
        let plain = serde_json::to_string(&value).unwrap();
        assert_eq!(
            Graph::from_json(&plain),
            Err(GraphError::NoSuchTable("image".into()))
        );
        // One which refers to what is not there is refused.
        let mut value: serde_json::Value = serde_json::from_str(&g.to_json()).unwrap();
        value["metadata"][0]["keys"] = serde_json::json!([5]);
        let wrong = serde_json::to_string(&value).unwrap();
        assert_eq!(
            Graph::from_json(&wrong),
            Err(GraphError::UnknownParameter(ParamId(5)))
        );
    }

    #[test]
    fn a_table_is_highlighted_with_its_editors_and_what_queries_it() {
        let (mut g, table, _, image) = edited();
        let own = Binding::Table { table, all: false };
        let count = g
            .add_node("count", None, vec![input("a", own)], "int")
            .unwrap();
        let g = g.build().unwrap();
        let every = BTreeSet::from(EdgeGroup::ALL);
        let (nodes, _, tables) = g.related(ParamOrNode::Table(table), Direction::Upstream, &every);
        assert_eq!(nodes, BTreeSet::from([image]));
        assert!(tables.is_empty());
        let (nodes, _, _) = g.related(ParamOrNode::Table(table), Direction::Downstream, &every);
        assert_eq!(nodes, BTreeSet::from([count]));
        // From a node, the table is part of the way.
        let (nodes, _, tables) = g.related(ParamOrNode::Node(count), Direction::Upstream, &every);
        assert_eq!(nodes, BTreeSet::from([image]));
        assert_eq!(tables, BTreeSet::from([table]));
        // Where the editor is, the table is in the column after it, whatever
        // queries it is still where it was.
        let layers = g.layers();
        assert_eq!(g.table_layer(table, &layers), layers[image.0] + 1);
        assert_eq!(layers[count.0], layers[image.0] + 1);
    }

    #[test]
    fn what_queries_a_table_has_its_keys_as_parameters_and_no_cycle_with_its_editor() {
        let (mut g, table, k, image) = edited();
        let other = g.add_parameter("int", Some("other".into()));
        let own = Binding::Table { table, all: false };
        let all = Binding::Table { table, all: true };
        // The editor takes from what queries the table, which is edited by it.
        let count = g
            .add_node(
                "count",
                None,
                vec![
                    input("a", own.clone()),
                    input("o", Binding::Parameter { parameter: other }),
                ],
                "int",
            )
            .unwrap();
        let every = g
            .add_node("every", None, vec![input("a", all)], "int")
            .unwrap();
        g.nodes[image.0]
            .inputs
            .push(input("c", Binding::Node { node: count }));
        // The editor of the table queries it too.
        g.nodes[image.0].inputs.push(input("self", own));
        let g = g.build().unwrap();
        let key = |parameter| ParamKey::Explicit { parameter };
        assert_eq!(
            g.parameter_set(count),
            &BTreeSet::from([key(k), key(other)])
        );
        assert!(g.parameter_set(every).is_empty());
        assert_eq!(
            g.parameter_set(image),
            &BTreeSet::from([key(k), key(other)])
        );
        assert_eq!(
            g.table_dependents(table),
            BTreeSet::from([count, every, image])
        );
        assert_eq!(g.table_set(image), BTreeSet::from([(table, false)]));
        assert_eq!(g.table_set(every), BTreeSet::from([(table, true)]));
        // The editor goes to the table and the table to what queries it (the
        // editor too), and none of that orders anything: no edge from the editor
        // to what queries the table.
        let table_vertex = Vertex::Table(table);
        let edits: Vec<_> = g.edges().filter(|e| e.kind == EdgeKind::Edits).collect();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].from, Vertex::Node(image));
        assert_eq!(edits[0].to, table_vertex);
        let queries: Vec<_> = g.edges().filter(|e| e.kind == EdgeKind::Table).collect();
        assert_eq!(queries.len(), 3);
        assert!(queries.iter().all(|e| e.from == table_vertex));
        let to: BTreeSet<_> = queries.iter().filter_map(|e| e.to.node()).collect();
        assert_eq!(to, BTreeSet::from([count, every, image]));
        assert!(
            !g.edges()
                .any(|e| e.nodes() == Some((image, count)) && e.input == Some(0))
        );
        // Over every kind, from the editor, the consumers are found through it.
        let all = g.reach([Vertex::Node(image)], Direction::Downstream, |_| true);
        assert!(all.contains(&table_vertex));
        assert!(all.contains(&Vertex::Node(count)) && all.contains(&Vertex::Node(every)));
        // And what is made of the data of nodes is as without the table.
        assert_eq!(g.downstream_nodes(image), BTreeSet::new());
        assert!(
            g.topological_order().iter().position(|&n| n == count)
                < g.topological_order().iter().position(|&n| n == image)
        );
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
        g.nodes[0]
            .inputs
            .push(input("o", Binding::Parameter { parameter: other }));
        g.build().unwrap();
    }

    #[test]
    fn tables_are_checked_by_themselves() {
        let (mut g, ..) = edited();
        let again = g.metadata[0].clone();
        g.metadata.push(Metadata {
            id: MetadataId(1),
            ..again
        });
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
        assert_eq!(
            g.clone().build(),
            Err(GraphError::UnknownParameter(ParamId(9)))
        );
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
            .add_node(
                "second",
                None,
                vec![input("k", Binding::Parameter { parameter: k })],
                "int",
            )
            .unwrap();
        g.nodes[second.0].annotate = Some(Annotate {
            tables: vec![table],
        });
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
            .add_node(
                "count",
                None,
                vec![input("a", Binding::Table { table, all: true })],
                "int",
            )
            .unwrap();
        g.nodes[count.0].browser = true;
        assert_eq!(
            g.build(),
            Err(GraphError::BrowserAnnotations("count".into()))
        );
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
            transform: None,
            overrides: Vec::new(),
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
        let (nodes, params, _) = g.related(ParamOrNode::Node(select), Direction::Upstream, &every);
        assert_eq!(nodes, BTreeSet::from([load, bounds]));
        assert_eq!(params.len(), 2);
        let (nodes, params, _) = g.related(ParamOrNode::Node(load), Direction::Downstream, &every);
        assert_eq!(nodes, BTreeSet::from([bounds, select]));
        assert_eq!(params, BTreeSet::from([key]));

        // Whose own parameter the node cannot use.
        let mut cyclic = g.to_builder();
        cyclic.nodes[bounds.0].inputs[1].binding = Binding::Parameter { parameter: p };
        assert_eq!(cyclic.build(), Err(GraphError::Cycle));
    }

    /// `a(p)`, `b(q)` and `pick(v)` taking one of them by the value of a
    /// `Literal`-like parameter `which`, with the branch in use `chosen`.
    fn picking(chosen: Option<usize>) -> (Graph, [NodeId; 3], [ParamId; 3]) {
        let mut g = GraphBuilder::new();
        let p = g.add_parameter("int", Some("p".into()));
        let q = g.add_parameter("int", Some("q".into()));
        let which = g.add_parameter("str", Some("which".into()));
        g.parameters[which.0].choices = Some(Choices {
            options: vec!["a".into(), "b".into()],
            multiple: false,
        });
        let a = g
            .add_node(
                "a",
                None,
                vec![input("p", Binding::Parameter { parameter: p })],
                "int",
            )
            .unwrap();
        let b = g
            .add_node(
                "b",
                None,
                vec![input("q", Binding::Parameter { parameter: q })],
                "int",
            )
            .unwrap();
        let branch = |label: &str, node| Branch {
            label: label.into(),
            source: BranchSource::Node { node },
        };
        let by = Binding::Conditional(Conditional {
            condition: Some(which),
            by_node: None,
            branches: vec![branch("a", a), branch("b", b)],
            optional: false,
            chosen,
        });
        let pick = g
            .add_node("pick", None, vec![input("v", by)], "int")
            .unwrap();
        (g.build().unwrap(), [a, b, pick], [p, q, which])
    }

    #[test]
    fn a_conditional_binding_depends_on_its_condition_and_the_branch_in_use() {
        let [a, b, pick] = picking(Some(0)).1;
        let (g, _, [p, q, which]) = picking(Some(0));
        let key = |parameter| ParamKey::Explicit { parameter };
        assert_eq!(*g.parameter_set(pick), BTreeSet::from([key(which), key(p)]));
        assert_eq!(g.upstream_nodes(pick), BTreeSet::from([a]));
        assert_eq!(g.downstream_set(key(q)), BTreeSet::from([b]));

        let (g, ..) = picking(Some(1));
        assert_eq!(*g.parameter_set(pick), BTreeSet::from([key(which), key(q)]));
        assert_eq!(g.upstream_nodes(pick), BTreeSet::from([b]));

        // No value, or none which chooses: only the condition counts.
        let (g, ..) = picking(None);
        assert_eq!(*g.parameter_set(pick), BTreeSet::from([key(which)]));
        assert!(g.upstream_nodes(pick).is_empty());
        // The order and layout do not depend on the choice.
        assert_eq!(g.layers(), picking(Some(0)).0.layers());
    }

    /// `decide(r)`, `a(p)`, `b(q)` and `pick(v)`, which takes `a` or `b` by what
    /// `decide` returns.
    fn deciding(chosen: Option<usize>) -> (Graph, [NodeId; 4], [ParamId; 3]) {
        let mut g = GraphBuilder::new();
        let r = g.add_parameter("int", Some("r".into()));
        let p = g.add_parameter("int", Some("p".into()));
        let q = g.add_parameter("int", Some("q".into()));
        let one = |name: &str, parameter| input(name, Binding::Parameter { parameter });
        let decide = g
            .add_node("decide", None, vec![one("r", r)], "str")
            .unwrap();
        let a = g.add_node("a", None, vec![one("p", p)], "int").unwrap();
        let b = g.add_node("b", None, vec![one("q", q)], "int").unwrap();
        let branch = |label: &str, node| Branch {
            label: label.into(),
            source: BranchSource::Node { node },
        };
        let by = Binding::Conditional(Conditional {
            condition: None,
            by_node: Some(decide),
            branches: vec![branch("a", a), branch("b", b)],
            optional: false,
            chosen,
        });
        let pick = g
            .add_node("pick", None, vec![input("v", by)], "int")
            .unwrap();
        (g.build().unwrap(), [decide, a, b, pick], [r, p, q])
    }

    #[test]
    fn the_result_of_a_node_can_decide_and_what_it_depends_on_counts() {
        let ([decide, a, b, pick], [r, p, q]) = {
            let (_, nodes, parameters) = deciding(None);
            (nodes, parameters)
        };
        let key = |parameter| ParamKey::Explicit { parameter };
        let (g, ..) = deciding(Some(0));
        // The node waits for it, and what it depends on counts, and no parameter
        // is the condition.
        let edge = g
            .incoming(Vertex::Node(pick))
            .find(|e| e.from == Vertex::Node(decide));
        assert_eq!(edge.map(|e| e.kind), Some(EdgeKind::Decision));
        assert_eq!(*g.parameter_set(pick), BTreeSet::from([key(r), key(p)]));
        assert_eq!(g.upstream_nodes(pick), BTreeSet::from([decide, a]));
        assert_eq!(g.downstream_nodes(decide), BTreeSet::from([pick]));
        assert_eq!(g.input_parameter(pick, 0), None);
        assert!(
            g.parameter_keys()
                .iter()
                .all(|k| !matches!(k, ParamKey::Implicit { node, .. } if *node == pick))
        );
        // What decides is not taken as a branch only.
        assert!(!g.on_demand(decide) && !g.inactive(decide));
        assert!(g.on_demand(a) && g.on_demand(b) && g.inactive(b));

        let (g, ..) = deciding(Some(1));
        assert_eq!(*g.parameter_set(pick), BTreeSet::from([key(r), key(q)]));
        // Nothing chosen yet: what decides, only.
        let (g, ..) = deciding(None);
        assert_eq!(*g.parameter_set(pick), BTreeSet::from([key(r)]));
        assert_eq!(g.upstream_nodes(pick), BTreeSet::from([decide]));
        // Every choice may be made.
        let wide = g.all_branches();
        assert_eq!(
            *wide.parameter_set(pick),
            BTreeSet::from([key(r), key(p), key(q)])
        );
        assert_eq!(wide.upstream_nodes(pick), BTreeSet::from([decide, a, b]));
        assert_eq!(
            *g.no_branches().parameter_set(pick),
            BTreeSet::from([key(r)])
        );
    }

    #[test]
    fn what_decides_has_to_make_sense() {
        let (g, [decide, _, _, pick], [.., q]) = deciding(None);
        let change = |edit: &dyn Fn(&mut GraphBuilder)| {
            let mut builder = g.to_builder();
            edit(&mut builder);
            builder.build()
        };
        fn conditional(b: &mut GraphBuilder, pick: NodeId) -> &mut Conditional {
            match &mut b.nodes[pick.0].inputs[0].binding {
                Binding::Conditional(c) => c,
                _ => unreachable!(),
            }
        }
        // By a parameter and by a node.
        assert!(matches!(
            change(&|b| conditional(b, pick).condition = Some(q)),
            Err(GraphError::BadConditional(_))
        ));
        // A node taking itself, or one which is later.
        assert!(matches!(
            change(&|b| conditional(b, pick).by_node = Some(pick)),
            Err(GraphError::BadConditional(_))
        ));
        assert!(matches!(
            change(&|b| conditional(b, pick).by_node = Some(NodeId(9))),
            Err(GraphError::UnknownNode(_))
        ));
        // A server node waits for what decides: not a browser node.
        let mut builder = g.to_builder();
        builder.nodes[decide.0].browser = true;
        assert!(matches!(
            builder.build(),
            Err(GraphError::BrowserInput { .. })
        ));
    }

    #[test]
    fn nodes_only_taken_by_branches_are_on_demand_and_inactive_unless_chosen() {
        let (g, [a, b, pick], [p, q, which]) = picking(Some(0));
        assert!(g.on_demand(a) && g.on_demand(b) && !g.on_demand(pick));
        assert!(!g.inactive(a) && g.inactive(b) && !g.inactive(pick));
        let key = |parameter| ParamKey::Explicit { parameter };
        assert!(g.parameter_in_use(key(p)) && g.parameter_in_use(key(which)));
        assert!(!g.parameter_in_use(key(q)));

        let g = g.choose(&[(pick, 0, Some(1))]);
        assert!(g.inactive(a) && !g.inactive(b));
        assert!(!g.parameter_in_use(key(p)) && g.parameter_in_use(key(q)));
        // Equal but for the branch in use.
        assert!(
            g.nodes()[pick.0].inputs[0]
                .binding
                .same_as(&picking(Some(0)).0.nodes()[pick.0].inputs[0].binding)
        );
        assert_ne!(g, picking(Some(0)).0);
        assert_eq!(g, picking(Some(1)).0);
        // Nothing to change: the same graph.
        assert_eq!(g.choose(&[(pick, 0, Some(1))]), g);
    }

    #[test]
    fn what_a_branch_takes_from_is_on_demand_too() {
        let mut g = GraphBuilder::new();
        let load = g
            .add_node("load", None, vec![input("x", Binding::Implicit)], "int")
            .unwrap();
        let a = g
            .add_node(
                "a",
                None,
                vec![input("l", Binding::Node { node: load })],
                "int",
            )
            .unwrap();
        let branch = Branch {
            label: "a".into(),
            source: BranchSource::Node { node: a },
        };
        let by = Binding::Conditional(Conditional {
            condition: None,
            by_node: None,
            branches: vec![branch],
            optional: true,
            chosen: None,
        });
        let mut pick = input("v", by);
        pick.choices = Some(Choices {
            options: vec!["a".into()],
            multiple: false,
        });
        let pick = g.add_node("pick", None, vec![pick], "int").unwrap();
        let g = g.build().unwrap();
        assert!(g.on_demand(load) && g.on_demand(a) && !g.on_demand(pick));
        assert!(g.inactive(load) && g.inactive(a));
        // The input chooses by itself: its own parameter.
        let own = ParamKey::Implicit {
            node: pick,
            input: 0,
        };
        assert_eq!(g.parameter_keys().last(), Some(&own));
        assert_eq!(g.parameter_set(pick), &BTreeSet::from([own]));
        assert!(matches!(g.parameter_kind(own), Some(Kind::Choice(_))));
    }

    #[test]
    fn a_conditional_binding_has_to_make_sense() {
        let (g, [_, _, pick], [.., which]) = picking(Some(0));
        let change = |edit: &dyn Fn(&mut Conditional)| {
            let mut builder = g.to_builder();
            let Binding::Conditional(c) = &mut builder.nodes[pick.0].inputs[0].binding else {
                unreachable!();
            };
            edit(c);
            builder.build()
        };
        assert!(matches!(
            change(&|c| c.branches[1].label = "a".into()),
            Err(GraphError::BadConditional(_))
        ));
        assert!(matches!(
            change(&|c| c.branches[1].label = "c".into()),
            Err(GraphError::BadConditional(_))
        ));
        assert!(matches!(
            change(&|c| c.branches.clear()),
            Err(GraphError::BadConditional(_))
        ));
        assert!(matches!(
            change(&|c| c.chosen = Some(5)),
            Err(GraphError::BadConditional(_))
        ));
        assert!(matches!(
            change(&|c| c.condition = None),
            Err(GraphError::BadConditional(_))
        ));
        assert!(change(&|c| c.chosen = None).is_ok());
        let _ = which;
    }

    #[test]
    fn a_server_node_cannot_take_a_browser_node_as_a_branch() {
        let (g, [a, _, pick], _) = picking(Some(0));
        let mut builder = g.to_builder();
        builder.nodes[a.0].browser = true;
        // Even where it is not the one in use.
        assert!(matches!(
            builder.clone().build(),
            Err(GraphError::BrowserInput { .. })
        ));
        builder.nodes[pick.0].browser = true;
        assert!(builder.build().is_ok());
    }

    /// `channels() -> Parameter[int] | None`, `gain` and `pick(c=channels, g=gain)`.
    fn optional_parameter() -> (Graph, ParamId, ParamId, NodeId) {
        let mut g = GraphBuilder::new();
        let channels = g
            .add_node("channels", None, vec![], "Parameter[int] | None")
            .unwrap();
        let p = g.add_parameter("int", Some("channels".into()));
        g.parameters[p.0].source = Some(channels);
        g.parameters[p.0].optional = true;
        let gain = g.add_parameter("int", Some("gain".into()));
        let c = input("c", Binding::Parameter { parameter: p });
        let gained = input("g", Binding::Parameter { parameter: gain });
        let pick = g.add_node("pick", None, vec![c, gained], "int").unwrap();
        (g.build().unwrap(), p, gain, pick)
    }

    #[test]
    fn an_unused_parameter_is_as_a_branch_which_is_not_chosen() {
        let (g, p, gain, pick) = optional_parameter();
        let key = |parameter| ParamKey::Explicit { parameter };
        assert_eq!(*g.parameter_set(pick), BTreeSet::from([key(p), key(gain)]));
        assert!(g.parameter_in_use(key(p)) && g.unused_parameter(key(p)).is_none());

        let unused = g.choose_with(&[], &BTreeSet::from([p, gain]));
        // Only what may be unused is.
        assert!(!unused.parameters()[gain.0].unused);
        assert_eq!(unused.parameter_set(pick), &BTreeSet::from([key(gain)]));
        assert!(!unused.parameter_in_use(key(p)));
        assert_eq!(unused.unused_parameter(key(p)), Some(NodeId(0)));
        let edge = unused
            .incoming(Vertex::Node(pick))
            .find(|e| e.input == Some(0));
        assert_eq!(edge.map(|e| e.kind), Some(EdgeKind::Branch));
        // The order and layout stay; the graph is not the same.
        assert_eq!(unused.layers(), g.layers());
        assert_ne!(unused, g);
        assert!(unused.same_shape(&g));
        assert_eq!(unused.choose_with(&[], &BTreeSet::new()), g);
        // And as for conditional bindings: what any choice has, and what all have.
        assert_eq!(unused.all_branches().parameter_set(pick).len(), 2);
        assert_eq!(
            g.no_branches().parameter_set(pick),
            &BTreeSet::from([key(gain)])
        );
    }

    #[test]
    fn only_what_a_node_defines_may_be_unused_and_it_decides_nothing() {
        let (g, p, gain, pick) = optional_parameter();
        let change = |edit: &dyn Fn(&mut GraphBuilder)| {
            let mut builder = g.to_builder();
            edit(&mut builder);
            builder.build()
        };
        assert!(matches!(
            change(&|b| b.parameters[gain.0].optional = true),
            Err(GraphError::BadOptional(_))
        ));
        assert!(matches!(
            change(&|b| b.parameters[gain.0].unused = true),
            Err(GraphError::BadOptional(_))
        ));
        let decided = Binding::Conditional(Conditional {
            condition: Some(p),
            by_node: None,
            branches: vec![Branch {
                label: "1".into(),
                source: BranchSource::Parameter { parameter: gain },
            }],
            optional: true,
            chosen: None,
        });
        assert!(matches!(
            change(&|b| b.nodes[pick.0].inputs[1].binding = decided.clone()),
            Err(GraphError::BadConditional(_))
        ));
    }

    /// `node` taking `from` as `x` with `overrides`, added to `g`.
    fn overriding(
        g: &mut GraphBuilder,
        from: NodeId,
        overrides: &[(ParamKey, &str)],
    ) -> Result<NodeId, GraphError> {
        let mut x = input("x", Binding::Node { node: from });
        x.overrides = overrides
            .iter()
            .map(|&(key, value)| Override {
                key,
                value: value.into(),
            })
            .collect();
        g.try_add(Vec::new(), Vec::new(), Node::new("over", vec![x], "int"))
    }

    #[test]
    fn what_an_input_overrides_does_not_affect_its_node() {
        let (g, [a, b, pick], [p, q, which]) = picking(Some(1));
        let key = |parameter| ParamKey::Explicit { parameter };
        let mut g = g.to_builder();
        // Choosing the branch: whatever the choice, `over` takes `a`'s.
        let over = overriding(&mut g, pick, &[(key(which), "a")]).unwrap();
        let g = g.build().unwrap();
        assert_eq!(g.parameter_set(over), &[key(p)].into());
        let chosen = g.choose(&[(pick, 0, Some(0))]);
        assert_eq!(chosen.parameter_set(over), &[key(p)].into());
        // Another input taking it as it is depends on it, and the branch.
        let mut g = g.to_builder();
        let mut x = input("x", Binding::Node { node: pick });
        x.overrides = vec![Override {
            key: key(q),
            value: "3".into(),
        }];
        let y = input("y", Binding::Node { node: pick });
        let both = g
            .try_add(Vec::new(), Vec::new(), Node::new("both", vec![x, y], "int"))
            .unwrap();
        let g = g.build().unwrap();
        assert_eq!(g.parameter_set(both), &[key(q), key(which)].into());
        let edges: Vec<EdgeKind> = g.incoming(Vertex::Node(both)).map(|e| e.kind).collect();
        assert_eq!(edges, [EdgeKind::Override, EdgeKind::Data]);
        assert!(g.downstream_nodes(b).contains(&both));
        assert!(!g.downstream_set(key(q)).contains(&over));
        let _ = a;
    }

    #[test]
    fn names_of_nodes_are_unique() {
        let mut g = GraphBuilder::new();
        g.add_node("load", None, vec![], "int").unwrap();
        let again = Node::new("load", vec![], "int");
        assert_eq!(
            g.try_add(Vec::new(), Vec::new(), again),
            Err(GraphError::DuplicateName("load".into()))
        );
        assert_eq!(g.nodes.len(), 1);
        g.add_node("load", None, vec![], "int").unwrap();
        assert!(g.build().is_err());
    }

    #[test]
    fn an_input_to_be_connected_is_no_parameter() {
        let mut g = GraphBuilder::new();
        g.add_node("open", None, vec![input("data", Binding::Unconnected)], "int")
            .unwrap();
        let g = g.build().unwrap();
        assert!(g.parameter_keys().is_empty());
        assert_eq!(g.nodes()[0].unconnected(), Some("data"));
    }

    #[test]
    fn an_input_overrides_only_what_it_can() {
        let (g, [_, _, pick], [p, _, which]) = picking(None);
        let key = |parameter| ParamKey::Explicit { parameter };
        let refused = |overrides: &[(ParamKey, &str)], why: &str| {
            let mut g = g.to_builder();
            let error = overriding(&mut g, pick, overrides).unwrap_err();
            assert!(matches!(error, GraphError::BadOverride(_)), "{error}");
            assert!(error.to_string().contains(why), "{error}");
            assert_eq!(g.nodes.len(), 3);
        };
        // What it does not depend on, saying what it does.
        let mut other = g.to_builder();
        let r = other.add_parameter("int", Some("r".into()));
        let mut g2 = other.clone();
        let error = overriding(&mut g2, pick, &[(key(r), "1")]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "`over.x` overrides `r`, which `pick` does not depend on: it depends on p, q, which"
        );
        refused(&[(key(which), "c")], "cannot set `which` to `c`");
        refused(&[(key(p), "x")], "cannot set `p` to `x`");
        refused(&[(key(p), "1"), (key(p), "2")], "more than once");
        // What its limits refuse.
        let mut limited = g.to_builder();
        limited.parameters[p.0].limits.min = Some("0".into());
        let error = overriding(&mut limited, pick, &[(key(p), "-1")]).unwrap_err();
        assert!(
            error.to_string().contains("cannot set `p` to `-1`"),
            "{error}"
        );
        assert!(overriding(&mut limited, pick, &[(key(p), "1")]).is_ok());
        // Only of an input bound to a node.
        let mut g3 = g.to_builder();
        let mut x = input("x", Binding::Parameter { parameter: p });
        x.overrides = vec![Override {
            key: key(p),
            value: "1".into(),
        }];
        let node = Node::new("over", vec![x], "int");
        assert!(matches!(
            g3.try_add(Vec::new(), Vec::new(), node),
            Err(GraphError::BadOverride(_))
        ));

        // Not what decides otherwise than where it is taken.
        let (g, [decide, _, _, pick], [r, ..]) = deciding(None);
        let mut g = g.to_builder();
        let error = overriding(&mut g, pick, &[(key(r), "1")]).unwrap_err();
        assert!(
            error.to_string().contains("`decide`, which decides"),
            "{error}"
        );
        let _ = decide;
        let (g, p, gain, pick) = optional_parameter();
        let mut g = g.to_builder();
        assert!(overriding(&mut g.clone(), pick, &[(key(gain), "1")]).is_ok());
        assert!(overriding(&mut g, pick, &[(key(p), "2")]).is_ok());
    }
}
