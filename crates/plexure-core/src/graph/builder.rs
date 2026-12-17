//! Putting a [`Graph`] together, and what makes one valid.

use super::traverse::reach;
use super::{
    Binding, Conditional, Direction, EdgeKind, Graph, GraphError, Index, Input, Metadata,
    MetadataId, Node, NodeId, ParamId, ParamKey, Parameter, Vertex, ViewKind,
};
use crate::graph::Query;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

/// A graph being put together, or one received and not checked yet: nothing is
/// guaranteed about it. [`Self::build`] makes it a [`Graph`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphBuilder {
    pub nodes: Vec<Node>,
    pub parameters: Vec<Parameter>,
    #[serde(default)]
    pub metadata: Vec<Metadata>,
}

impl GraphBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.0)
    }

    pub fn parameter(&self, id: ParamId) -> Option<&Parameter> {
        self.parameters.get(id.0)
    }

    /// The id the next node gets.
    pub fn next_node(&self) -> NodeId {
        NodeId(self.nodes.len())
    }

    /// The id the next parameter gets.
    pub fn next_parameter(&self) -> ParamId {
        ParamId(self.parameters.len())
    }

    pub fn table(&self, id: MetadataId) -> Option<&Metadata> {
        self.metadata.get(id.0)
    }

    /// Whether the images of the nodes which edit `table` are a batch.
    pub fn table_is_batch(&self, table: MetadataId) -> bool {
        super::edits_batch(&self.nodes, table)
    }

    /// The id the next table of metadata gets.
    pub fn next_table(&self) -> MetadataId {
        MetadataId(self.metadata.len())
    }

    /// Adds a table of metadata, giving it its id. Whether it is valid is for
    /// [`Self::build`] to say.
    pub fn push_table(&mut self, mut table: Metadata) -> MetadataId {
        table.id = self.next_table();
        self.metadata.push(table);
        MetadataId(self.metadata.len() - 1)
    }

    /// Adds a parameter, giving it its id.
    pub fn push_parameter(&mut self, mut parameter: Parameter) -> ParamId {
        parameter.id = self.next_parameter();
        self.parameters.push(parameter);
        ParamId(self.parameters.len() - 1)
    }

    /// Defines an explicit parameter.
    pub fn add_parameter(&mut self, ty: impl Into<String>, name: Option<String>) -> ParamId {
        self.push_parameter(Parameter::new(ty, name))
    }

    /// Adds `parameters`, numbered from [`Self::next_parameter`] on, the tables
    /// of metadata `tables`, numbered from [`Self::next_table`] on, and then
    /// `node`, giving it its id: all of it, or nothing if the graph would not be
    /// valid. The node can only be bound to nodes that already exist, which keeps
    /// the graph acyclic by construction.
    pub fn try_add(
        &mut self,
        parameters: Vec<Parameter>,
        tables: Vec<Metadata>,
        mut node: Node,
    ) -> Result<NodeId, GraphError> {
        let (nodes, before) = (self.nodes.len(), self.parameters.len());
        let tabled = self.metadata.len();
        let id = self.next_node();
        node.id = id;
        for parameter in parameters {
            self.push_parameter(parameter);
        }
        for table in tables {
            self.push_table(table);
        }
        let earlier = check_earlier(&node);
        self.nodes.push(node);
        let checked = earlier.and_then(|()| self.clone().build().map(|_| ()));
        if let Err(error) = checked {
            self.nodes.truncate(nodes);
            self.parameters.truncate(before);
            self.metadata.truncate(tabled);
            return Err(error);
        }
        Ok(id)
    }

    /// Adds a node with these inputs. Only that what it refers to exists is
    /// checked: more may be said about it in [`Self::nodes`] before the whole is
    /// checked by [`Self::build`].
    pub fn add_node(
        &mut self,
        name: impl Into<String>,
        doc: Option<String>,
        inputs: Vec<Input>,
        returns: impl Into<String>,
    ) -> Result<NodeId, GraphError> {
        let mut node = Node::new(name, inputs, returns);
        node.id = self.next_node();
        node.doc = doc;
        let id = node.id;
        check_earlier(&node)?;
        self.nodes.push(node);
        // Not indexed: only to look up what the node refers to.
        let graph = Graph {
            nodes: self.nodes.as_slice().into(),
            parameters: self.parameters.as_slice().into(),
            metadata: self.metadata.as_slice().into(),
            index: Default::default(),
        };
        if let Err(error) = graph.check_references(&graph.nodes[id.0]) {
            self.nodes.pop();
            return Err(error);
        }
        Ok(id)
    }

    /// Checks all invariants: ids match positions, references resolve, input
    /// names are unique per node, browser nodes are only used by browser nodes,
    /// no node sets what is upstream of it, and the graph is acyclic.
    pub fn build(self) -> Result<Graph, GraphError> {
        let mut graph = Graph {
            nodes: self.nodes.into(),
            parameters: self.parameters.into(),
            metadata: self.metadata.into(),
            index: Default::default(),
        };
        graph.index = Arc::new(graph.validate()?);
        Ok(graph)
    }

    /// Serializes to JSON, as [`Graph::to_json`] does.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a graph is always serializable")
    }
}

/// That `node`, which is being added, only takes from nodes which are there.
fn check_earlier(node: &Node) -> Result<(), GraphError> {
    let later = node.edges().find_map(|edge| {
        let from = edge.from.node()?;
        (edge.to == Vertex::Node(node.id) && from.0 >= node.id.0).then_some(from)
    });
    later.map_or(Ok(()), |later| Err(GraphError::UnknownNode(later)))
}

impl TryFrom<GraphBuilder> for Graph {
    type Error = GraphError;

    fn try_from(builder: GraphBuilder) -> Result<Self, GraphError> {
        builder.build()
    }
}

impl Graph {
    /// The same graph with other branches in use: `chosen` has, of conditional
    /// bindings (node and input), the index of the branch. Everything which
    /// follows from the edges is found again. The graph was valid, and which
    /// branch is in use changes neither which edges order nor what is bound
    /// to what, so it is still.
    pub fn choose(&self, chosen: &[(NodeId, usize, Option<usize>)]) -> Self {
        let unused = self.parameters.iter().filter(|p| p.unused);
        let unused: BTreeSet<ParamId> = unused.map(|p| p.id).collect();
        self.choose_with(chosen, &unused)
    }

    /// The same, and with the optional parameters in `unused` not in use
    /// ([`Parameter::unused`]): what is bound to them is as a conditional
    /// binding which chose nothing.
    pub fn choose_with(
        &self,
        chosen: &[(NodeId, usize, Option<usize>)],
        unused: &BTreeSet<ParamId>,
    ) -> Self {
        let differs = |&&(node, input, branch): &&(NodeId, usize, Option<usize>)| {
            matches!(
                self.node(node).and_then(|n| n.inputs.get(input)).map(|i| &i.binding),
                Some(Binding::Conditional(c)) if c.chosen != branch
            )
        };
        let not_used = |p: &Parameter| p.optional && unused.contains(&p.id);
        let other_use = self.parameters.iter().any(|p| p.unused != not_used(p));
        if !other_use && !chosen.iter().filter(differs).any(|_| true) {
            return self.clone();
        }
        let mut nodes = self.nodes.to_vec();
        for &(node, input, branch) in chosen {
            if let Some(Binding::Conditional(c)) = nodes
                .get_mut(node.0)
                .and_then(|n| n.inputs.get_mut(input))
                .map(|i| &mut i.binding)
            {
                c.chosen = branch.filter(|&b| b < c.branches.len());
            }
        }
        let parameters = if other_use {
            let mut parameters = self.parameters.to_vec();
            for p in &mut parameters {
                p.unused = not_used(p);
            }
            parameters.into()
        } else {
            self.parameters.clone()
        };
        let mut graph = Self {
            nodes: nodes.into(),
            parameters,
            metadata: self.metadata.clone(),
            index: Default::default(),
        };
        let mut index = Index::new(&graph.nodes, &graph.parameters, graph.metadata.len(), false);
        index
            .sort(&graph)
            .expect("the choice of a branch changes no order");
        graph.index = Arc::new(index);
        graph
    }

    /// The same graph with every branch of the conditional bindings taken as in
    /// use, none of them only possible, and every optional parameter too: what
    /// a node may be made of, whichever choice is made. It is the graph a table
    /// of stored results is made from (its columns and fingerprint do not change
    /// with the choice), not one to compute with.
    pub fn all_branches(&self) -> Self {
        self.with_index(true)
    }

    /// The same graph with no branch in use, and no optional parameter, so that
    /// what is left are the parameters and nodes which count whichever the
    /// choice is.
    pub fn no_branches(&self) -> Self {
        let none: Vec<_> = self
            .conditionals()
            .map(|(node, input, _)| (node, input, None))
            .collect();
        let optional = self.parameters.iter().filter(|p| p.optional);
        self.choose_with(&none, &optional.map(|p| p.id).collect())
    }

    fn with_index(&self, wide: bool) -> Self {
        let unused = self.parameters.iter().any(|p| p.unused);
        if self.conditionals().next().is_none() && !unused {
            return self.clone();
        }
        let mut graph = Self {
            nodes: self.nodes.clone(),
            parameters: self.parameters.clone(),
            metadata: self.metadata.clone(),
            index: Default::default(),
        };
        let mut index = Index::new(&graph.nodes, &graph.parameters, graph.metadata.len(), wide);
        index
            .sort(&graph)
            .expect("the choice of a branch changes no order");
        graph.index = Arc::new(index);
        graph
    }

    /// A builder which starts with what the graph has.
    pub fn to_builder(&self) -> GraphBuilder {
        GraphBuilder {
            nodes: self.nodes.to_vec(),
            parameters: self.parameters.to_vec(),
            metadata: self.metadata.to_vec(),
        }
    }

    /// See [`GraphBuilder::build`], the only way to a graph which has any nodes.
    /// Returns what follows from the graph, if it is valid.
    fn validate(&self) -> Result<Index, GraphError> {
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
            // Only what a node says may not be used.
            if (p.optional && p.source.is_none()) || (p.unused && !p.optional) {
                return Err(GraphError::BadOptional(p.display_name()));
            }
        }
        self.check_tables()?;
        let mut names = HashSet::new();
        for (i, node) in self.nodes.iter().enumerate() {
            if node.id.0 != i {
                return Err(GraphError::BadId(format!("node {i}")));
            }
            if !names.insert(node.name.as_str()) {
                return Err(GraphError::DuplicateName(node.name.clone()));
            }
            self.check_references(node)?;
            self.check_browser(node)?;
        }
        let mut index = Index::new(&self.nodes, &self.parameters, self.metadata.len(), false);
        // The latest first: when one is added, it is the one to blame.
        for node in self.nodes.iter().rev() {
            check_targets(&index, node, &self.parameters)?;
        }
        // Setting a parameter upstream of a node would be a cycle too.
        index.sort(self)?;
        self.check_editors(&index)?;
        self.check_overrides()?;
        Ok(index)
    }

    /// That inputs override only what they can ([`Input::overrides`]): of an
    /// input bound to a node (not of a browser node), parameters the node
    /// depends on with some choice of branches, each once, with values they
    /// may have; and none which would decide otherwise than where the input's
    /// node is computed what the node takes or what a parameter is like (those
    /// a node deciding a conditional binding or defining a parameter depends
    /// on, or a table of metadata is kept by). Then what a node depends on
    /// through an override is known from the graph.
    fn check_overrides(&self) -> Result<(), GraphError> {
        let overriding = self.nodes.iter().flat_map(|n| &n.inputs);
        if overriding.clone().all(|i| i.overrides.is_empty()) {
            return Ok(());
        }
        // What any choice of branches makes a node depend on.
        let mut wide = Index::new(&self.nodes, &self.parameters, self.metadata.len(), true);
        wide.sort(self)?;
        for node in self.nodes.iter() {
            for input in node.inputs.iter().filter(|i| !i.overrides.is_empty()) {
                let bad = |why: String| {
                    Err(GraphError::BadOverride(format!(
                        "`{}.{}` {why}",
                        node.name, input.name
                    )))
                };
                let Binding::Node { node: from } = input.binding else {
                    return bad(
                        "overrides parameters, which only an input bound to a node can".into(),
                    );
                };
                if node.browser {
                    return bad("overrides parameters, which a browser node cannot".into());
                }
                let Some(source) = self.node(from) else {
                    return Err(GraphError::UnknownNode(from));
                };
                for (j, o) in input.overrides.iter().enumerate() {
                    let name = self.parameter_label(o.key);
                    if input.overrides[..j].iter().any(|p| p.key == o.key) {
                        return bad(format!("overrides `{name}` more than once"));
                    }
                    if !wide.parameter_sets[from.0].contains(&o.key) {
                        let known: Vec<String> = wide.parameter_sets[from.0]
                            .iter()
                            .map(|&k| self.parameter_label(k))
                            .collect();
                        let known = match known.is_empty() {
                            true => "it depends on none".to_owned(),
                            false => format!("it depends on {}", known.join(", ")),
                        };
                        return bad(format!(
                            "overrides `{name}`, which `{}` does not depend on: {known}",
                            source.name
                        ));
                    }
                    let Some(kind) = self.parameter_kind(o.key) else {
                        return bad(format!("overrides `{name}`, which cannot be given a value"));
                    };
                    let limits = match o.key {
                        ParamKey::Explicit { parameter } => self
                            .parameter(parameter)
                            .map(|p| &p.limits)
                            .filter(|l| !l.is_empty()),
                        ParamKey::Implicit { .. } => None,
                    };
                    let checked = match limits {
                        Some(limits) => limits.parse(kind, &o.value),
                        None => kind.parse(&o.value),
                    };
                    if let Err(why) = checked {
                        return bad(format!("cannot set `{name}` to `{}`: {why}", o.value));
                    }
                    if let Some(why) = self.decided_with(&wide, from, o.key) {
                        return bad(format!("cannot override `{name}`: {why}"));
                    }
                }
            }
        }
        Ok(())
    }

    /// What `key` decides of what `node` is computed from, besides its own
    /// value, if anything (see [`Self::check_overrides`]).
    fn decided_with(&self, wide: &Index, node: NodeId, key: ParamKey) -> Option<String> {
        let mut nodes = reach(
            [Vertex::Node(node)],
            Direction::Upstream,
            |vertex| wide.incoming(vertex),
            EdgeKind::carries_result,
        );
        nodes.insert(Vertex::Node(node));
        let name = |id: NodeId| self.node(id).map_or("", |n| n.name.as_str());
        let depends = |id: NodeId| wide.parameter_sets[id.0].contains(&key);
        for n in nodes
            .iter()
            .filter_map(|v| v.node())
            .filter_map(|id| self.node(id))
        {
            for input in &n.inputs {
                match input.binding {
                    Binding::Conditional(ref c) if c.by_node.is_some_and(depends) => {
                        return Some(format!(
                            "`{}`, which decides what `{}.{}` takes, depends on it",
                            name(c.by_node.unwrap_or(node)),
                            n.name,
                            input.name
                        ));
                    }
                    Binding::Table { table, all: false }
                        if self.table_key(table).contains(&key) =>
                    {
                        return Some(format!(
                            "the records of `{}`, which `{}` takes, are kept by it",
                            self.table(table).map_or("", |t| t.name.as_str()),
                            n.name
                        ));
                    }
                    _ => {}
                }
            }
        }
        let defined = wide.parameter_sets[node.0].iter().filter_map(|&q| {
            let source = self.parameter_source(q)?;
            depends(source).then_some((q, source))
        });
        defined.into_iter().next().map(|(q, source)| {
            format!(
                "`{}`, which says what `{}` is like, depends on it",
                name(source),
                self.parameter_label(q)
            )
        })
    }

    /// That the tables of metadata are valid by themselves.
    fn check_tables(&self) -> Result<(), GraphError> {
        let bad = |why: String| Err(GraphError::BadMetadata(why));
        for (i, table) in self.metadata.iter().enumerate() {
            if table.id.0 != i {
                return Err(GraphError::BadId(format!("table {i}")));
            }
            let name = &table.name;
            if self.metadata[..i].iter().any(|t| t.name == *name) {
                return bad(format!("two tables of metadata are named `{name}`"));
            }
            for (j, &key) in table.keys.iter().enumerate() {
                if self.parameter(key).is_none() {
                    return Err(GraphError::UnknownParameter(key));
                }
                if table.keys[..j].contains(&key) {
                    return bad(format!("`{name}` is kept by a parameter more than once"));
                }
            }
            let mut seen = HashSet::new();
            let fields = table.fields.iter().map(|f| f.name.as_str());
            let region = table.region.iter().map(|r| r.field.as_str());
            if let Some(field) = fields.chain(region).find(|f| !seen.insert(*f)) {
                return bad(format!("`{name}` has more than one field named `{field}`"));
            }
        }
        Ok(())
    }

    /// That the nodes which edit tables of metadata are not browser nodes, edit
    /// each table once, agree on whether their images are a batch, and have
    /// the parameters the tables are kept by upstream.
    fn check_editors(&self, index: &Index) -> Result<(), GraphError> {
        for node in self.nodes.iter() {
            let Some(annotate) = &node.annotate else {
                continue;
            };
            for (i, &table) in annotate.tables.iter().enumerate() {
                let Some(found) = self.table(table) else {
                    return Err(GraphError::NoSuchTable(node.name.clone()));
                };
                if annotate.tables[..i].contains(&table) {
                    return Err(GraphError::BadMetadata(format!(
                        "node `{}` is annotated with `{}` more than once",
                        node.name, found.name
                    )));
                }
                let upstream = &index.parameter_sets[node.id.0];
                let missing = found
                    .keys
                    .iter()
                    .find(|&&parameter| !upstream.contains(&ParamKey::Explicit { parameter }));
                if let Some(&parameter) = missing {
                    return Err(GraphError::BadMetadata(format!(
                        "node `{}` is annotated with `{}`, which is kept by `{}`, not a \
                         parameter upstream of it",
                        node.name,
                        found.name,
                        self.parameters[parameter.0].display_name()
                    )));
                }
                let batch = |n: &Node| n.image.as_ref().is_some_and(|i| i.batch.is_some());
                let other = self.nodes.iter().find(|other| {
                    other
                        .annotate
                        .as_ref()
                        .is_some_and(|a| a.tables.contains(&table))
                        && batch(other) != batch(node)
                });
                if let Some(other) = other {
                    return Err(GraphError::BadMetadata(format!(
                        "nodes `{}` and `{}` are annotated with `{}`, but only one of them \
                         returns a batch of images",
                        node.name, other.name, found.name
                    )));
                }
            }
        }
        Ok(())
    }

    /// That what `node` refers to exists, and its input names are unique.
    fn check_references(&self, node: &Node) -> Result<(), GraphError> {
        let mut seen = HashSet::new();
        if let Some(input) = node.inputs.iter().find(|i| !seen.insert(i.name.as_str())) {
            return Err(GraphError::DuplicateInput {
                node: node.name.clone(),
                input: input.name.clone(),
            });
        }
        for edge in node.edges() {
            for vertex in [edge.from, edge.to] {
                match vertex {
                    Vertex::Node(id) if self.node(id).is_none() => {
                        return Err(GraphError::UnknownNode(id));
                    }
                    Vertex::Parameter(id) if self.parameter(id).is_none() => {
                        return Err(GraphError::UnknownParameter(id));
                    }
                    _ => {}
                }
            }
        }
        for input in &node.inputs {
            if let Binding::Conditional(conditional) = &input.binding {
                self.check_conditional(node, input, conditional)?;
            }
        }
        let tables = node.inputs.iter().filter_map(|i| match i.binding {
            Binding::Table { table, .. } => Some(table),
            _ => None,
        });
        let annotated = node.annotate.iter().flat_map(|a| a.tables.iter().copied());
        if tables
            .chain(annotated)
            .any(|table| self.table(table).is_none())
        {
            return Err(GraphError::NoSuchTable(node.name.clone()));
        }
        Ok(())
    }

    /// That a conditional binding has branches which differ, which the value of
    /// its condition can choose, and that what it refers to exists (the edges do).
    fn check_conditional(
        &self,
        node: &Node,
        input: &Input,
        conditional: &Conditional,
    ) -> Result<(), GraphError> {
        let bad = |why: String| {
            Err(GraphError::BadConditional(format!(
                "`{}.{}` {why}",
                node.name, input.name
            )))
        };
        if conditional.branches.is_empty() {
            return bad("has no branches".into());
        }
        if conditional
            .chosen
            .is_some_and(|c| c >= conditional.branches.len())
        {
            return bad("has a branch in use which is not there".into());
        }
        let mut seen = HashSet::new();
        if let Some(branch) = conditional
            .branches
            .iter()
            .find(|b| !seen.insert(b.label.as_str()))
        {
            return bad(format!("has more than one branch for `{}`", branch.label));
        }
        if conditional.condition.is_some() && conditional.by_node.is_some() {
            return bad("is decided by a parameter and by a node".into());
        }
        // Its value has to be there to decide.
        if let Some(condition) = conditional.condition.and_then(|p| self.parameter(p))
            && condition.optional
        {
            return bad(format!(
                "is decided by `{}`, which its node may leave unused (returning None)",
                condition.display_name()
            ));
        }
        if conditional.by_node == Some(node.id) {
            return bad("is decided by its own node".into());
        }
        // What the result of a node says is the label of a branch, whatever it is.
        if conditional.by_node.is_some() {
            return Ok(());
        }
        let options = match conditional.condition {
            // Which the input has as choices, whatever it is typed as.
            None => input.choices.as_ref().map(|c| &c.options),
            Some(parameter) => self
                .parameter(parameter)
                .and_then(|p| p.choices.as_ref())
                .map(|c| &c.options),
        };
        match (conditional.condition, options) {
            (None, None) => return bad("has no choices to choose a branch by".into()),
            (None, Some(options)) => {
                let labels = conditional.branches.iter().map(|b| &b.label);
                if !labels.eq(options.iter()) {
                    return bad("has choices which are not its branches".into());
                }
            }
            (Some(_), Some(options)) => {
                if let Some(b) = conditional
                    .branches
                    .iter()
                    .find(|b| !options.contains(&b.label))
                {
                    return bad(format!(
                        "has a branch for `{}`, which its condition cannot be",
                        b.label
                    ));
                }
            }
            (Some(_), None) => {}
        }
        Ok(())
    }

    /// That only browser nodes are bound to browser nodes, and that those do
    /// nothing which needs the server.
    fn check_browser(&self, node: &Node) -> Result<(), GraphError> {
        let name = || node.name.clone();
        if node.browser && node.worker.is_some() {
            return Err(GraphError::BrowserWorker(name()));
        }
        if !node.browser {
            let from = node.edges().find_map(|edge| {
                let (from, _) = edge.nodes()?;
                let needed = matches!(
                    edge.kind,
                    EdgeKind::Data
                        | EdgeKind::Override
                        | EdgeKind::Branch
                        | EdgeKind::DisplayData
                        | EdgeKind::Decision
                );
                self.node(from).filter(|from| needed && from.browser)
            });
            return match from {
                Some(from) => Err(GraphError::BrowserInput {
                    node: name(),
                    from: from.name.clone(),
                }),
                None => Ok(()),
            };
        }
        let has = |wanted: fn(EdgeKind) -> bool| node.edges().any(|e| wanted(e.kind));
        if has(|kind| kind == EdgeKind::Query(Query::History)) {
            return Err(GraphError::BrowserHistory(name()));
        }
        let queries_table = node
            .inputs
            .iter()
            .any(|i| matches!(i.binding, Binding::Table { .. }));
        if node.annotate.is_some() || queries_table {
            return Err(GraphError::BrowserAnnotations(name()));
        }
        // What a plugin draws, and what its callbacks set, is for the server's
        // worker. A plugin may show a result in the tab of a plot, so that the view
        // does not say it: the annotation does.
        let plugin = match node.view {
            Some(ViewKind::Plugin(plugin)) => Some(plugin.as_str()),
            _ => crate::plugin::claimed(&node.returns).map(|(plugin, _)| plugin.name()),
        };
        if let Some(plugin) = plugin {
            return Err(GraphError::BrowserPlugin {
                node: name(),
                plugin: plugin.into(),
            });
        }
        if has(|kind| {
            matches!(
                kind,
                EdgeKind::Setter | EdgeKind::Select | EdgeKind::Feedback
            )
        }) {
            return Err(GraphError::BrowserSelect(name()));
        }
        Ok(())
    }
}

/// That no parameter `node` sets is upstream of it, counting all edges which
/// order, those of setting among them.
fn check_targets(index: &Index, node: &Node, parameters: &[Parameter]) -> Result<(), GraphError> {
    let ordering = node.edges().filter(|e| e.kind.orders());
    let set: Vec<ParamId> = ordering.filter_map(|e| e.to.parameter()).collect();
    if set.is_empty() {
        return Ok(());
    }
    let upstream = reach(
        [Vertex::Node(node.id)],
        Direction::Upstream,
        |vertex| index.incoming(vertex),
        |kind| kind.orders(),
    );
    match set
        .into_iter()
        .find(|&p| upstream.contains(&Vertex::Parameter(p)))
    {
        Some(parameter) => Err(GraphError::SelectUpstream {
            node: node.name.clone(),
            parameter: parameters[parameter.0].display_name(),
        }),
        None => Ok(()),
    }
}
