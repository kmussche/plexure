//! The parameterized compute graph.
//!
//! A [`Graph`] is a directed acyclic graph whose vertices are [`Node`]s (operations)
//! and whose edges are data dependencies: every [`Input`] of a node is either bound
//! to the output of another node, bound to an explicit [`Parameter`], or left
//! unbound, which makes it an *implicit* parameter of that node.
//!
//! The graph only describes structure (names, docs, type annotations as text); it
//! does not know how to run anything.

mod edges;

pub use edges::{Edge, EdgeKind, Followed, Passes, Vertex};

use crate::image::{ImageSpec, PlotSettings};
use crate::table::is_supported_output;
use crate::value::{Choices, Kind, Limits, ValueType};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::fmt;

/// Identifies a node; equal to its index in [`Graph::nodes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub usize);

/// Identifies an explicit parameter; equal to its index in [`Graph::parameters`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ParamId(pub usize);

/// What feeds a node input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Binding {
    /// The output of another node.
    Node { node: NodeId },
    /// All results the database has of a `persist` node, as a data frame. It is no
    /// data dependency: the node does not wait for that one, whose parameters
    /// are not its own.
    Query { node: NodeId },
    /// An explicit [`Parameter`], possibly shared with other inputs.
    Parameter { parameter: ParamId },
    /// A function which sets a parameter, for the user's actions. It is no data
    /// dependency.
    Setter { parameter: ParamId },
    /// A function the node reports its progress with. No data dependency.
    Progress,
    /// A function telling the node whether to stop. No data dependency.
    Cancel,
    /// The annotations the user made on the images of a node. No data
    /// dependency: neither on its result nor on its parameters other than those
    /// the annotations are kept by.
    Annotations {
        node: NodeId,
        layer: usize,
        /// Those for all parameter values, not just the current ones.
        all: bool,
    },
    /// Not bound: an implicit parameter owned by this input alone.
    Implicit,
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

/// One kind of annotation of a node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    /// The name of its Python class.
    pub name: String,
    pub shape: ShapeKind,
    /// Of a custom model; none for a shape of plexure's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<LayerField>,
}

/// What can be annotated on the images of a node (`@image(annotate=...)`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Annotate {
    pub layers: Vec<Layer>,
    /// The parameters annotations are kept by; `None` for all upstream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Vec<ParamKey>>,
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
    /// Whether the live view can show its results.
    pub fn has_supported_output(&self) -> bool {
        self.displayable || self.image.is_some() || is_supported_output(&self.returns)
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
    /// A node which cannot say what a parameter is like does so.
    BadSource(String),
    /// A node which runs in the browser queries the database.
    BrowserQuery(String),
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
            Self::BadSource(node) => write!(f, "node `{node}` cannot define a parameter"),
            Self::BrowserQuery(node) => write!(
                f,
                "node `{node}` cannot use `query`: a browser node has no database"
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

/// A parameterized compute graph.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub parameters: Vec<Parameter>,
}

impl Graph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.parameters.is_empty()
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.0)
    }

    pub fn parameter(&self, id: ParamId) -> Option<&Parameter> {
        self.parameters.get(id.0)
    }

    /// Defines an explicit parameter.
    pub fn add_parameter(&mut self, ty: impl Into<String>, name: Option<String>) -> ParamId {
        let id = ParamId(self.parameters.len());
        self.parameters.push(Parameter {
            id,
            ty: ty.into(),
            name,
            choices: None,
            limits: Limits::default(),
            source: None,
        });
        id
    }

    /// Adds a node. It can only be bound to nodes that already exist, which keeps
    /// the graph acyclic by construction.
    pub fn add_node(
        &mut self,
        name: impl Into<String>,
        doc: Option<String>,
        inputs: Vec<Input>,
        returns: impl Into<String>,
    ) -> Result<NodeId, GraphError> {
        let id = NodeId(self.nodes.len());
        let node = Node {
            id,
            name: name.into(),
            doc,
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
        };
        self.check_node(&node, id.0)?;
        self.nodes.push(node);
        Ok(id)
    }

    /// Has the arrays `node` returns seen as images.
    pub fn set_image(&mut self, node: NodeId, image: ImageSpec) {
        if let Some(node) = self.nodes.get_mut(node.0) {
            node.image = Some(image);
        }
    }

    /// Has the results of `overlays` drawn on the images `node` returns.
    pub fn set_overlays(&mut self, node: NodeId, overlays: Vec<NodeId>) -> Result<(), GraphError> {
        if let Some(&later) = overlays.iter().find(|o| o.0 >= node.0) {
            return Err(GraphError::UnknownNode(later));
        }
        let found = self.nodes.get_mut(node.0).ok_or(GraphError::UnknownNode(node))?;
        found.overlays = overlays;
        self.check_browser(&self.nodes[node.0])
    }

    /// Has the user able to annotate the images of `node`.
    pub fn set_annotate(&mut self, node: NodeId, annotate: Annotate) {
        if let Some(node) = self.nodes.get_mut(node.0) {
            node.annotate = Some(annotate);
        }
    }

    /// The parameters the annotations of `node` are kept by.
    pub fn annotation_key(&self, node: NodeId) -> BTreeSet<ParamKey> {
        let given = self.node(node).and_then(|n| n.annotate.as_ref()?.key.as_ref());
        match given {
            Some(key) => key.iter().copied().collect(),
            None => self.parameter_set(node),
        }
    }

    /// The annotations `node` is computed from, as `(node, layer, all)`: those
    /// it is bound to, or a node upstream of it is.
    pub fn annotation_set(&self, node: NodeId) -> BTreeSet<(NodeId, usize, bool)> {
        let mut nodes = self.upstream_nodes(node);
        nodes.insert(node);
        let inputs = nodes.iter().filter_map(|&n| self.node(n));
        inputs
            .flat_map(|n| &n.inputs)
            .filter_map(|input| match input.binding {
                Binding::Annotations { node, layer, all } => Some((node, layer, all)),
                _ => None,
            })
            .collect()
    }

    /// The nodes computed from `binding`, an [`Binding::Annotations`]: those
    /// bound to it, and everything depending on them.
    pub fn annotation_dependents(&self, binding: Binding) -> BTreeSet<NodeId> {
        self.affected(|id, i| self.nodes[id.0].inputs[i].binding == binding)
    }

    /// Has every call of the function of `node` wait to be confirmed.
    pub fn set_confirm(&mut self, node: NodeId) {
        if let Some(node) = self.nodes.get_mut(node.0) {
            node.confirm = true;
        }
    }

    /// Has `node` only computed once something shows or needs its result.
    pub fn set_lazy(&mut self, node: NodeId) {
        if let Some(node) = self.nodes.get_mut(node.0) {
            node.lazy = true;
        }
    }

    /// Says what shows the results of `node`.
    pub fn set_view(&mut self, node: NodeId, view: ViewKind) {
        if let Some(node) = self.nodes.get_mut(node.0) {
            node.view = Some(view);
        }
    }

    pub fn has_lazy(&self) -> bool {
        self.nodes.iter().any(|n| n.lazy)
    }

    /// Says which results of `node` are kept.
    pub fn set_storage(&mut self, node: NodeId, storage: Storage) {
        if let Some(node) = self.nodes.get_mut(node.0) {
            node.storage = storage;
        }
    }

    /// Whether `node` or a node depending on it has results which are kept.
    pub fn keeps_results(&self, node: NodeId) -> bool {
        let mut nodes = self.downstream_nodes(node);
        nodes.insert(node);
        nodes
            .iter()
            .any(|&n| self.node(n).is_some_and(|n| n.storage.any()))
    }

    /// Sets how the plots `node` returns are drawn by default.
    pub fn set_plot(&mut self, node: NodeId, plot: PlotSettings) {
        if let Some(node) = self.nodes.get_mut(node.0) {
            node.plot = Some(plot);
        }
    }

    /// Has selecting in the results of `node` set parameters.
    pub fn set_select(&mut self, node: NodeId, select: Vec<Selector>) -> Result<(), GraphError> {
        let found = self.node(node).ok_or(GraphError::UnknownNode(node))?;
        if found.browser {
            return Err(GraphError::BrowserSelect(found.name.clone()));
        }
        let name = found.name.clone();
        let overlays = found.overlays.iter().map(|&node| Binding::Node { node });
        let bindings: Vec<Binding> = found.inputs.iter().map(|i| i.binding).chain(overlays).collect();
        let parameters: Vec<ParamId> = select.iter().map(|s| s.parameter).collect();
        self.check_targets(&name, &bindings, &parameters)?;
        self.nodes[node.0].select = select;
        Ok(())
    }

    /// That a node `name` with these bindings may set `parameters`: they exist
    /// and none is upstream of it, counting all edges, those of setting among
    /// them.
    pub fn check_targets(
        &self,
        name: &str,
        bindings: &[Binding],
        parameters: &[ParamId],
    ) -> Result<(), GraphError> {
        if let Some(&unknown) = parameters.iter().find(|p| self.parameter(**p).is_none()) {
            return Err(GraphError::UnknownParameter(unknown));
        }
        let upstream = self.upstream_of_bindings(bindings);
        match parameters.iter().find(|p| upstream.contains(p)) {
            Some(&parameter) => Err(GraphError::SelectUpstream {
                node: name.to_owned(),
                parameter: self.parameters[parameter.0].display_name(),
            }),
            None => Ok(()),
        }
    }

    /// The explicit parameters upstream of a node with these bindings along any
    /// edge.
    fn upstream_of_bindings(&self, bindings: &[Binding]) -> BTreeSet<ParamId> {
        let mut found = BTreeSet::new();
        let mut seen = HashSet::new();
        let mut nodes = Vec::new();
        let mut todo: Vec<Binding> = bindings.to_vec();
        loop {
            match todo.pop() {
                Some(
                    Binding::Node { node }
                    | Binding::Query { node }
                    | Binding::Annotations { node, .. },
                ) => nodes.push(node),
                Some(Binding::Parameter { parameter }) if found.insert(parameter) => {
                    // What says what it is like, and what sets it.
                    nodes.extend(self.parameter(parameter).and_then(|p| p.source));
                    nodes.extend(self.setting(parameter));
                }
                Some(_) => {}
                None => {
                    let Some(node) = nodes.pop() else {
                        return found;
                    };
                    if seen.insert(node)
                        && let Some(node) = self.node(node)
                    {
                        todo.extend(node.inputs.iter().map(|i| i.binding));
                        let overlays = node.overlays.iter();
                        todo.extend(overlays.map(|&node| Binding::Node { node }));
                    }
                }
            }
        }
    }

    /// The nodes which set `parameter`, with `select` or a setter.
    pub fn setting(&self, parameter: ParamId) -> impl Iterator<Item = NodeId> + '_ {
        let sets = move |n: &&Node| self.set_by(n.id).contains(&parameter);
        self.nodes.iter().filter(sets).map(|n| n.id)
    }

    /// The parameters `node` sets.
    pub fn set_by(&self, node: NodeId) -> BTreeSet<ParamId> {
        let Some(node) = self.node(node) else {
            return BTreeSet::new();
        };
        let setters = node.inputs.iter().filter_map(|i| match i.binding {
            Binding::Setter { parameter } => Some(parameter),
            _ => None,
        });
        let selectors = node.select.iter().map(|s| s.parameter);
        selectors.chain(setters).collect()
    }

    /// Has `node` computed in the browser by the web UI. Fails if a node that is
    /// not is bound to it.
    pub fn set_browser(&mut self, node: NodeId) -> Result<(), GraphError> {
        if let Some(node) = self.nodes.get_mut(node.0) {
            node.browser = true;
        }
        self.nodes.iter().try_for_each(|n| self.check_browser(n))
    }

    /// That only browser nodes are bound to browser nodes. For a browser node
    /// that is still to be added, use [`Self::browser_input`].
    fn check_browser(&self, node: &Node) -> Result<(), GraphError> {
        if node.browser {
            let queries = |i: &Input| matches!(i.binding, Binding::Query { .. });
            if node.inputs.iter().any(queries) {
                return Err(GraphError::BrowserQuery(node.name.clone()));
            }
            let annotated = |i: &Input| matches!(i.binding, Binding::Annotations { .. });
            if node.annotate.is_some() || node.inputs.iter().any(annotated) {
                return Err(GraphError::BrowserAnnotations(node.name.clone()));
            }
            let sets = |i: &Input| matches!(i.binding, Binding::Setter { .. });
            if node.inputs.iter().any(sets) {
                return Err(GraphError::BrowserSelect(node.name.clone()));
            }
            return Ok(());
        }
        let overlays = node.overlays.iter().map(|&node| Binding::Node { node });
        match self.browser_input(node.inputs.iter().map(|i| i.binding).chain(overlays)) {
            Some(from) => Err(GraphError::BrowserInput {
                node: node.name.clone(),
                from: from.name.clone(),
            }),
            None => Ok(()),
        }
    }

    /// The first browser node these bindings are bound to.
    pub fn browser_input(&self, bindings: impl IntoIterator<Item = Binding>) -> Option<&Node> {
        bindings.into_iter().find_map(|binding| match binding {
            Binding::Node { node } => self.node(node).filter(|n| n.browser),
            _ => None,
        })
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
            && self.nodes.len() == other.nodes.len()
            && self.nodes.iter().zip(&other.nodes).all(|(a, b)| {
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

    /// Gives the type of an explicit parameter a fixed set of values.
    pub fn set_parameter_choices(&mut self, parameter: ParamId, choices: Choices) {
        if let Some(parameter) = self.parameters.get_mut(parameter.0) {
            parameter.choices = Some(choices);
        }
    }

    /// Says what else the values of an explicit parameter have to be.
    pub fn set_parameter_limits(&mut self, parameter: ParamId, limits: Limits) {
        if let Some(parameter) = self.parameters.get_mut(parameter.0) {
            parameter.limits = limits;
        }
    }

    /// Has `node` say what `parameter` is like.
    pub fn set_parameter_source(&mut self, parameter: ParamId, node: NodeId) {
        if let Some(parameter) = self.parameters.get_mut(parameter.0) {
            parameter.source = Some(node);
        }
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
        let found = self.parameters.iter().find(|p| p.source == Some(node))?;
        Some(ParamKey::Explicit {
            parameter: found.id,
        })
    }

    /// The node defining the parameter an input is bound to.
    fn defining(&self, binding: Binding) -> Option<NodeId> {
        match binding {
            Binding::Parameter { parameter } => self.parameter(parameter)?.source,
            _ => None,
        }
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

    /// Marks the results of `node` as ones the live view can show.
    pub fn set_displayable(&mut self, node: NodeId) {
        if let Some(node) = self.nodes.get_mut(node.0) {
            node.displayable = true;
        }
    }

    /// Says what the results of `node` are stored as.
    pub fn set_stored_as(&mut self, node: NodeId, kind: ResultKind) {
        if let Some(node) = self.nodes.get_mut(node.0) {
            node.stored_as = Some(kind);
        }
    }

    /// Checks one node; references must point below `node_limit`.
    fn check_node(&self, node: &Node, node_limit: usize) -> Result<(), GraphError> {
        let mut seen = HashSet::new();
        if let Some(&later) = node.overlays.iter().find(|o| o.0 >= node_limit) {
            return Err(GraphError::UnknownNode(later));
        }
        for input in &node.inputs {
            if !seen.insert(input.name.as_str()) {
                return Err(GraphError::DuplicateInput {
                    node: node.name.clone(),
                    input: input.name.clone(),
                });
            }
            match input.binding {
                Binding::Node { node }
                | Binding::Query { node }
                | Binding::Annotations { node, .. }
                    if node.0 >= node_limit =>
                {
                    return Err(GraphError::UnknownNode(node));
                }
                Binding::Parameter { parameter } | Binding::Setter { parameter }
                    if parameter.0 >= self.parameters.len() =>
                {
                    return Err(GraphError::UnknownParameter(parameter));
                }
                Binding::Parameter { .. } => {
                    if let Some(source) = self.defining(input.binding)
                        && source.0 >= node_limit
                    {
                        return Err(GraphError::UnknownNode(source));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Checks all invariants: ids match positions, references resolve, input names
    /// are unique per node and the graph is acyclic.
    pub fn validate(&self) -> Result<(), GraphError> {
        for (i, p) in self.parameters.iter().enumerate() {
            if p.id.0 != i {
                return Err(GraphError::BadId(format!("parameter {i}")));
            }
            if let Some(source) = p.source {
                let node = self.node(source).ok_or(GraphError::UnknownNode(source))?;
                let again = self.parameters[..i].iter().any(|q| q.source == p.source);
                if again || node.browser {
                    return Err(GraphError::BadSource(node.name.clone()));
                }
            }
        }
        for (i, n) in self.nodes.iter().enumerate() {
            if n.id.0 != i {
                return Err(GraphError::BadId(format!("node {i}")));
            }
            self.check_node(n, self.nodes.len())?;
            self.check_browser(n)?;
            if !n.select.is_empty() {
                if n.browser {
                    return Err(GraphError::BrowserSelect(n.name.clone()));
                }
                let unknown = n.select.iter().find(|s| self.parameter(s.parameter).is_none());
                if let Some(selector) = unknown {
                    return Err(GraphError::UnknownParameter(selector.parameter));
                }
            }
        }
        // Setting a parameter upstream of the node would be a cycle.
        self.topological_order().map(|_| ())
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
            | Binding::Annotations { .. }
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
        self.nodes.iter().flat_map(move |n| {
            (0..n.inputs.len())
                .filter(move |&i| self.input_parameter(n.id, i) == Some(key))
                .map(move |i| (n.id, i))
        })
    }

    /// The parameters that affect the result of `node`.
    pub fn parameter_set(&self, node: NodeId) -> BTreeSet<ParamKey> {
        let mut params = BTreeSet::new();
        let mut seen = HashSet::new();
        let mut todo = vec![node];
        while let Some(id) = todo.pop() {
            let Some(n) = self.node(id) else { continue };
            for (i, input) in n.inputs.iter().enumerate() {
                let Some(edge) = input.binding.edge(id, i) else {
                    // An implicit one, if it is a parameter at all.
                    params.extend(self.input_parameter(id, i));
                    continue;
                };
                match (edge.kind.passes(), edge.from) {
                    (Passes::All, Vertex::Node(from)) => {
                        if seen.insert(from) {
                            todo.push(from);
                        }
                    }
                    (Passes::AnnotationKey, Vertex::Node(from)) => {
                        params.extend(self.annotation_key(from));
                    }
                    (Passes::Itself, Vertex::Parameter(parameter)) => {
                        params.insert(ParamKey::Explicit { parameter });
                    }
                    _ => {}
                }
            }
        }
        params
    }

    /// The nodes affected by a parameter.
    pub fn downstream_set(&self, key: ParamKey) -> BTreeSet<NodeId> {
        self.affected(|n, i| {
            let annotated = match self.nodes[n.0].inputs[i].binding {
                Binding::Annotations { node, all: false, .. } => {
                    self.annotation_key(node).contains(&key)
                }
                _ => false,
            };
            annotated || self.input_parameter(n, i) == Some(key)
        })
    }

    /// The nodes with an input for which `direct` holds, and everything that
    /// depends on them. In one pass, as a UI asks while drawing.
    fn affected(&self, direct: impl Fn(NodeId, usize) -> bool) -> BTreeSet<NodeId> {
        let mut found = vec![false; self.nodes.len()];
        // A graph with a cycle is never shown.
        for id in self.topological_order().unwrap_or_default() {
            let inputs = &self.nodes[id.0].inputs;
            found[id.0] = inputs.iter().enumerate().any(|(i, input)| {
                let carried = input.binding.edge(id, i).filter(|e| e.kind.carries_result());
                let from = carried.and_then(|e| e.from.node());
                from.is_some_and(|from| found[from.0]) || direct(id, i)
            });
        }
        let ids = self.nodes.iter().map(|n| n.id);
        ids.filter(|id| found[id.0]).collect()
    }

    /// The nodes that `node` depends on, directly or indirectly.
    pub fn upstream_nodes(&self, node: NodeId) -> BTreeSet<NodeId> {
        let mut nodes = BTreeSet::new();
        let mut todo = vec![node];
        while let Some(id) = todo.pop() {
            let Some(n) = self.node(id) else { continue };
            for edge in n.edges().filter(|e| e.kind.carries_result()) {
                if let Some((from, _)) = edge.nodes()
                    && nodes.insert(from)
                {
                    todo.push(from);
                }
            }
        }
        nodes
    }

    /// The nodes whose database results `node` is computed from: those it
    /// queries, or a node upstream of it does.
    pub fn query_set(&self, node: NodeId) -> BTreeSet<NodeId> {
        let mut nodes = self.upstream_nodes(node);
        nodes.insert(node);
        let inputs = nodes.iter().filter_map(|&n| self.node(n));
        inputs
            .flat_map(|n| &n.inputs)
            .filter_map(|input| match input.binding {
                Binding::Query { node } => Some(node),
                _ => None,
            })
            .collect()
    }

    /// All nodes some node queries.
    pub fn queried(&self) -> BTreeSet<NodeId> {
        let queries = self.edges().filter(|e| e.kind == EdgeKind::Query);
        queries.filter_map(|e| e.from.node()).collect()
    }

    /// The nodes computed from the database results of `node`: those which query
    /// it, and everything depending on them.
    pub fn query_dependents(&self, node: NodeId) -> BTreeSet<NodeId> {
        let queried = Binding::Query { node };
        self.affected(|id, i| self.nodes[id.0].inputs[i].binding == queried)
    }

    /// The nodes that depend on `node`, directly or indirectly.
    pub fn downstream_nodes(&self, node: NodeId) -> BTreeSet<NodeId> {
        self.affected(|id, i| {
            matches!(self.nodes[id.0].inputs[i].binding, Binding::Node { node: from } if from == node)
        })
    }

    /// The nodes and parameters `start` depends on, also through the nodes which
    /// define parameters; for highlighting (see [`Followed`]). `start` is not
    /// part of it.
    pub fn upstream_through_definitions(
        &self,
        start: NodeId,
    ) -> (BTreeSet<NodeId>, BTreeSet<ParamKey>) {
        let edges: Vec<Edge> = self.edges().collect();
        let (mut nodes, mut params) = (BTreeSet::new(), BTreeSet::new());
        let mut seen = HashSet::new();
        let mut todo = vec![Vertex::Node(start)];
        for edge in edges.iter().filter(|e| e.to == Vertex::Node(start)) {
            if edge.kind.highlighted() == Followed::AtTheEnd {
                todo.push(edge.from);
                nodes.extend(edge.from.node());
            }
        }
        while let Some(vertex) = todo.pop() {
            if let Some(n) = vertex.node().and_then(|id| self.node(id)) {
                let own = (0..n.inputs.len()).filter_map(|i| self.input_parameter(n.id, i));
                params.extend(own);
            }
            for edge in edges.iter().filter(|e| e.to == vertex) {
                if edge.kind.highlighted() == Followed::Always && seen.insert(edge.from) {
                    todo.push(edge.from);
                    nodes.extend(edge.from.node());
                }
            }
        }
        (nodes, params)
    }

    /// The nodes and parameters depending on the nodes in `start`, also through
    /// the nodes which define parameters; for highlighting (see [`Followed`]).
    pub fn downstream_through_definitions(
        &self,
        start: impl IntoIterator<Item = NodeId>,
    ) -> (BTreeSet<NodeId>, BTreeSet<ParamKey>) {
        let edges: Vec<Edge> = self.edges().collect();
        let (mut nodes, mut params) = (BTreeSet::new(), BTreeSet::new());
        let mut seen = HashSet::new();
        let mut todo: Vec<Vertex> = start.into_iter().map(Vertex::Node).collect();
        // Those at the end, which nothing else depends on for that.
        let mut last = BTreeSet::new();
        while let Some(vertex) = todo.pop() {
            for edge in edges.iter().filter(|e| e.from == vertex) {
                match edge.kind.highlighted() {
                    Followed::Always if seen.insert(edge.to) => {
                        todo.push(edge.to);
                        match edge.to {
                            Vertex::Node(node) => {
                                nodes.insert(node);
                            }
                            Vertex::Parameter(parameter) => {
                                params.insert(ParamKey::Explicit { parameter });
                            }
                        }
                    }
                    Followed::AtTheEnd => last.extend(edge.to.node()),
                    Followed::Always | Followed::Never => {}
                }
            }
        }
        nodes.extend(last);
        (nodes, params)
    }

    /// Nodes ordered so that every node comes after those it has an edge from,
    /// also through parameters.
    pub fn topological_order(&self) -> Result<Vec<NodeId>, GraphError> {
        let order = self.vertex_order()?;
        Ok(order.into_iter().filter_map(Vertex::node).collect())
    }

    /// All vertices, each after those it has an edge from.
    fn vertex_order(&self) -> Result<Vec<Vertex>, GraphError> {
        let nodes = self.nodes.len();
        let count = nodes + self.parameters.len();
        let index = |vertex| match vertex {
            Vertex::Node(node) if node.0 < nodes => Ok(node.0),
            Vertex::Node(node) => Err(GraphError::UnknownNode(node)),
            Vertex::Parameter(p) if p.0 < self.parameters.len() => Ok(nodes + p.0),
            Vertex::Parameter(p) => Err(GraphError::UnknownParameter(p)),
        };
        let vertex = |i: usize| match i.checked_sub(nodes) {
            Some(p) => Vertex::Parameter(ParamId(p)),
            None => Vertex::Node(NodeId(i)),
        };
        let mut pending: Vec<usize> = vec![0; count];
        let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); count];
        for edge in self.edges() {
            let (from, to) = (index(edge.from)?, index(edge.to)?);
            pending[to] += 1;
            dependents[from].push(to);
        }
        let mut ready: Vec<usize> = (0..count).filter(|&i| pending[i] == 0).collect();
        let mut order = Vec::with_capacity(count);
        while let Some(i) = ready.pop() {
            order.push(vertex(i));
            for &d in &dependents[i] {
                pending[d] -= 1;
                if pending[d] == 0 {
                    ready.push(d);
                }
            }
        }
        if order.len() == count {
            Ok(order)
        } else {
            Err(GraphError::Cycle)
        }
    }

    /// The layer of every node (indexed by node id): 0 for nodes with no edge to
    /// them, otherwise one more than the deepest of what they have one from.
    /// Implicit parameters are in their node, explicit ones have a column of
    /// their own (see [`Self::parameter_layer`]).
    /// Fails if the graph has a cycle.
    pub fn layers(&self) -> Result<Vec<usize>, GraphError> {
        let mut layers = vec![0; self.nodes.len()];
        for id in self.topological_order()? {
            let incoming = self.nodes[id.0].edges().filter(|e| e.to == Vertex::Node(id));
            layers[id.0] = incoming
                .map(|edge| match edge.from {
                    Vertex::Node(from) => layers[from.0] + 1,
                    Vertex::Parameter(p) => self.parameter_layer(p, &layers) + 1,
                })
                .max()
                .unwrap_or(0);
        }
        Ok(layers)
    }

    /// The column of an explicit parameter, given those of the nodes: the first,
    /// but after the node defining it and those setting it.
    pub fn parameter_layer(&self, parameter: ParamId, layers: &[usize]) -> usize {
        let source = self.parameter(parameter).and_then(|p| p.source);
        let before = source.into_iter().chain(self.setting(parameter));
        before.map(|node| layers[node.0] + 1).max().unwrap_or(0)
    }

    /// Serializes to JSON (the transport format towards the UI).
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a graph is always serializable")
    }

    /// Parses and validates a graph from JSON.
    pub fn from_json(json: &str) -> Result<Self, GraphError> {
        let graph: Self =
            serde_json::from_str(json).map_err(|e| GraphError::Json(e.to_string()))?;
        graph.validate()?;
        Ok(graph)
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
        let mut graph = Graph::new();
        let p = graph.add_parameter("int", None);
        let q = graph.add_parameter("int", None);
        let uses = |graph: &mut Graph, name: &str, binding| {
            graph
                .add_node(name, None, vec![input(binding)], "int")
                .unwrap()
        };
        let a = uses(&mut graph, "a", Binding::Parameter { parameter: q });
        let b = uses(&mut graph, "b", Binding::Parameter { parameter: p });
        assert!(matches!(
            graph.set_select(a, vec![selector(q)]),
            Err(GraphError::SelectUpstream { .. })
        ));
        graph.set_select(b, vec![selector(q)]).unwrap();
        // `a` would set `p`, which `b` uses, which sets `q`, which `a` uses.
        assert!(matches!(
            graph.set_select(a, vec![selector(p)]),
            Err(GraphError::SelectUpstream { .. })
        ));
        graph.validate().unwrap();
        // The parameter comes after what sets it, and so does what uses it.
        assert_eq!(graph.layers().unwrap(), [3, 1]);
        assert_eq!(graph.topological_order().unwrap(), [b, a]);
        assert_eq!(graph.parameter_set(b).len(), 1);
    }

    use super::*;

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
        let mut g = Graph::new();
        let x = input("x", Binding::Implicit);
        let experiment = g.add_node("experiment", None, vec![x], "int").unwrap();
        let query = input("all", Binding::Query { node: experiment });
        let summary = g.add_node("summary", None, vec![query], "int").unwrap();
        let from = input("s", Binding::Node { node: summary });
        let report = g.add_node("report", None, vec![from], "int").unwrap();

        assert!(g.parameter_set(report).is_empty());
        assert!(g.upstream_nodes(summary).is_empty());
        assert!(g.downstream_nodes(experiment).is_empty());
        assert_eq!(g.query_set(report), BTreeSet::from([experiment]));
        assert!(g.query_set(experiment).is_empty());
        assert_eq!(g.queried(), BTreeSet::from([experiment]));
        assert_eq!(g.query_dependents(experiment), BTreeSet::from([summary, report]));
        assert_eq!(g.layers().unwrap(), [0, 1, 2]);
        assert_eq!(g.input_parameter(summary, 0), None);
        assert_eq!(g.parameter_keys().len(), 1);
        g.validate().unwrap();
        assert_eq!(
            g.set_browser(summary),
            Err(GraphError::BrowserQuery("summary".into()))
        );
    }

    #[test]
    fn highlighting_is_the_same_in_both_directions() {
        let mut g = Graph::new();
        let node = |g: &mut Graph, name: &str, bindings: &[Binding]| {
            let inputs = bindings.iter().enumerate();
            let inputs = inputs.map(|(i, &b)| input(&format!("i{i}"), b)).collect();
            g.add_node(name, None, inputs, "int").unwrap()
        };
        let data = |node| Binding::Node { node };
        let drawn = node(&mut g, "drawn", &[]);
        let image = node(&mut g, "image", &[]);
        g.set_overlays(image, vec![drawn]).unwrap();
        let cropped = node(&mut g, "cropped", &[data(image)]);
        let annotations = Binding::Annotations {
            node: image,
            layer: 0,
            all: false,
        };
        let marked = node(&mut g, "marked", &[annotations]);
        let bounds = node(&mut g, "bounds", &[data(marked)]);
        let p = g.add_parameter("int", None);
        g.set_parameter_source(p, bounds);
        let bound = Binding::Parameter { parameter: p };
        let last = node(&mut g, "last", &[bound]);
        let all = node(&mut g, "all", &[Binding::Query { node: last }]);

        let ids = [drawn, image, cropped, marked, bounds, last, all];
        for from in ids {
            let (down, _) = g.downstream_through_definitions([from]);
            for to in ids {
                let (up, _) = g.upstream_through_definitions(to);
                assert_eq!(down.contains(&to), up.contains(&from), "{from:?} {to:?}");
            }
        }
        let through = |from| g.downstream_through_definitions([from]).0;
        assert_eq!(through(image), BTreeSet::from([cropped, marked, bounds, last]));
        // What is only drawn on an image is not part of what is computed from it.
        assert_eq!(through(drawn), BTreeSet::from([image]));
        let up = g.upstream_through_definitions(cropped).0;
        assert_eq!(up, BTreeSet::from([image]));
    }

    /// compute -> answer, plus bar(param), baz(param, bar), foo(implicit x).
    fn sample() -> Graph {
        let mut g = Graph::new();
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
        g
    }

    #[test]
    fn builds_and_validates() {
        let g = sample();
        g.validate().unwrap();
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
        let mut g = Graph::new();
        let a = g.add_node("a", None, vec![], "int").unwrap();
        let p = g.add_parameter("int", None);
        let q = g.add_parameter("int", None);
        g.set_parameter_source(p, a);
        let layer = 0;
        let b = g
            .add_node(
                "b",
                None,
                vec![
                    input("data", Binding::Node { node: a }),
                    input("query", Binding::Query { node: a }),
                    input("drawn", Binding::Annotations { node: a, layer, all: true }),
                    input("p", Binding::Parameter { parameter: p }),
                    input("set", Binding::Setter { parameter: q }),
                    input("own", Binding::Implicit),
                    input("progress", Binding::Progress),
                    input("stop", Binding::Cancel),
                ],
                "int",
            )
            .unwrap();
        g.set_overlays(b, vec![a]).unwrap();
        let column = "x".into();
        g.set_select(b, vec![Selector { column, parameter: q }]).unwrap();

        let (a, b) = (Vertex::Node(a), Vertex::Node(b));
        let (p, q) = (Vertex::Parameter(p), Vertex::Parameter(q));
        let found: Vec<_> = g.edges().map(|e| (e.from, e.to, e.kind, e.input)).collect();
        let annotations = EdgeKind::Annotations { layer, all: true };
        assert_eq!(
            found,
            [
                (a, b, EdgeKind::Data, Some(0)),
                (a, b, EdgeKind::Query, Some(1)),
                (a, b, annotations, Some(2)),
                (p, b, EdgeKind::Argument, Some(3)),
                (b, q, EdgeKind::Setter, Some(4)),
                (a, b, EdgeKind::Overlay, None),
                (b, q, EdgeKind::Select, None),
                (a, p, EdgeKind::Definition, None),
            ]
        );
        assert_eq!(g.layers().unwrap(), [0, 2]);
        assert_eq!(g.parameter_layer(ParamId(1), &g.layers().unwrap()), 3);
    }

    #[test]
    fn layers_follow_dependencies() {
        assert_eq!(sample().layers().unwrap(), vec![0, 1, 1, 2, 0]);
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
        assert_eq!(g.parameter_set(NodeId(3)), BTreeSet::from([p]));
        assert!(g.parameter_set(NodeId(1)).is_empty());
        assert_eq!(g.downstream_set(p), BTreeSet::from([NodeId(2), NodeId(3)]));
        assert_eq!(g.downstream_set(x), BTreeSet::from([NodeId(4)]));
    }

    #[test]
    fn upstream_and_downstream_nodes() {
        let mut g = sample();
        let baz = Binding::Node { node: NodeId(3) };
        g.add_node("last", None, vec![input("x", baz)], "float")
            .unwrap();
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
        let mut g = Graph::new();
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
    fn rejects_duplicate_inputs() {
        let mut g = Graph::new();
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
        let mut g = Graph::new();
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
        assert_eq!(g.validate(), Err(GraphError::Cycle));
        assert_eq!(Graph::from_json(&g.to_json()), Err(GraphError::Cycle));
    }

    #[test]
    fn malformed_json_is_an_error() {
        assert!(matches!(Graph::from_json("{"), Err(GraphError::Json(_))));
    }

    #[test]
    fn only_browser_nodes_are_bound_to_browser_nodes() {
        let mut g = Graph::new();
        let a = g.add_node("a", None, vec![], "int").unwrap();
        let bound = |node| Input {
            name: "x".into(),
            ty: "int".into(),
            binding: Binding::Node { node },
            default: None,
            choices: None,
        };
        let b = g.add_node("b", None, vec![bound(a)], "int").unwrap();
        g.set_browser(b).unwrap();
        assert!(g.validate().is_ok());
        assert!(g.has_browser_nodes());

        let c = g.add_node("c", None, vec![bound(b)], "int").unwrap();
        let error = GraphError::BrowserInput {
            node: "c".into(),
            from: "b".into(),
        };
        assert_eq!(g.validate(), Err(error));
        g.set_browser(c).unwrap();
        assert!(g.validate().is_ok());

        // How types are written does not matter, how nodes are connected does.
        let mut other = g.clone();
        other.nodes[0].returns = "builtins.int".into();
        assert!(g.same_shape(&other));
        other.nodes[1].inputs[0].binding = Binding::Implicit;
        assert!(!g.same_shape(&other));
    }

    #[test]
    fn a_node_can_define_a_parameter() {
        let mut g = Graph::new();
        let load = g.add_node("load", None, vec![], "int").unwrap();
        let x = input("x", Binding::Node { node: load });
        let n = input("n", Binding::Implicit);
        let bounds = g
            .add_node("bounds", None, vec![x, n], "Parameter[int]")
            .unwrap();
        let p = g.add_parameter("int", Some("bounds".into()));
        g.set_parameter_source(p, bounds);
        let t = input("t", Binding::Parameter { parameter: p });
        let select = g.add_node("select", None, vec![t], "int").unwrap();
        g.validate().unwrap();
        let key = ParamKey::Explicit { parameter: p };

        // No data dependency: only for the order and the layout.
        assert_eq!(g.parameter_set(select), BTreeSet::from([key]));
        assert!(g.upstream_nodes(select).is_empty());
        assert!(g.downstream_nodes(load) == BTreeSet::from([bounds]));
        assert_eq!(g.layers().unwrap(), [0, 1, 3]);
        let (nodes, params) = g.upstream_through_definitions(select);
        assert_eq!(nodes, BTreeSet::from([load, bounds]));
        assert_eq!(params.len(), 2);
        let (nodes, params) = g.downstream_through_definitions([load]);
        assert_eq!(nodes, BTreeSet::from([bounds, select]));
        assert_eq!(params, BTreeSet::from([key]));

        // Whose own parameter the node cannot use.
        let mut cyclic = g.clone();
        cyclic.nodes[bounds.0].inputs[1].binding = Binding::Parameter { parameter: p };
        assert_eq!(cyclic.validate(), Err(GraphError::Cycle));
    }
}
