//! What is derived from a [`Graph`] once, when it is built, as it does not change
//! after that.

use super::{
    Binding, Edge, EdgeKind, Graph, GraphError, Node, NodeId, ParamKey, Parameter, Passes, Vertex,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// Parameters with values given in the graph, by [`super::Input::overrides`].
type Fixed = BTreeMap<ParamKey, String>;

/// What results of a node are found by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct KeySet {
    /// See [`Graph::key_parameters`].
    pub(super) params: BTreeSet<ParamKey>,
    /// See [`Graph::key_values`].
    pub(super) values: BTreeSet<(NodeId, u64)>,
}

/// What affects the result of a node.
#[derive(Clone, Debug, Default)]
struct Sets {
    /// All parameters.
    all: BTreeSet<ParamKey>,
    key: KeySet,
}

impl Sets {
    /// Adds a parameter which the node takes itself.
    fn insert(&mut self, param: ParamKey) {
        self.all.insert(param);
        self.key.params.insert(param);
    }
}

/// The edges by their ends, and what follows from them.
#[derive(Debug, Default)]
pub(super) struct Index {
    edges: Vec<Edge>,
    /// The number of nodes: the position of parameter 0.
    nodes: usize,
    /// The number of parameters: the tables of metadata come after them.
    parameters: usize,
    /// The number of tables of metadata.
    tables: usize,
    /// Indices into `edges`, by the position of the vertex they go to.
    incoming: Vec<Vec<usize>>,
    /// The same, by the one they come from.
    outgoing: Vec<Vec<usize>>,
    /// The nodes in topological order.
    pub(super) order: Vec<NodeId>,
    /// The parameters which affect the result of each node.
    pub(super) parameter_sets: Vec<BTreeSet<ParamKey>>,
    /// What the results of each node are found by.
    pub(super) key_sets: Vec<KeySet>,
    /// Whether a node is only used as a branch of conditional bindings, or by
    /// nodes which are: it is computed when one of them takes it, not on its own.
    pub(super) branch_fed: Vec<bool>,
    /// Whether nothing which is in use takes from a node: it is only used as a
    /// branch which is not chosen, or by nodes which are not in use.
    pub(super) inactive: Vec<bool>,
    /// Whether every branch counts as in use, see [`Graph::all_branches`].
    wide: bool,
}

impl Index {
    /// The edges of a graph whose references all resolve, by their ends. What
    /// follows from them is for [`Self::sort`] to find.
    pub(super) fn new(nodes: &[Node], parameters: &[Parameter], tables: usize, wide: bool) -> Self {
        let edges: Vec<Edge> = super::edges::declared(nodes, parameters, wide).collect();
        let mut index = Self {
            wide,
            nodes: nodes.len(),
            parameters: parameters.len(),
            tables,
            incoming: vec![Vec::new(); nodes.len() + parameters.len() + tables],
            outgoing: vec![Vec::new(); nodes.len() + parameters.len() + tables],
            ..Self::default()
        };
        for (i, edge) in edges.iter().enumerate() {
            let (from, to) = (index.position(edge.from), index.position(edge.to));
            index.outgoing[from].push(i);
            index.incoming[to].push(i);
        }
        index.edges = edges;
        index
    }

    fn position(&self, vertex: Vertex) -> usize {
        match vertex {
            Vertex::Node(node) => node.0,
            Vertex::Parameter(parameter) => self.nodes + parameter.0,
            Vertex::Table(table) => self.nodes + self.parameters + table.0,
        }
    }

    pub(super) fn edges(&self) -> &[Edge] {
        &self.edges
    }

    fn at<'a>(
        &'a self,
        lists: &'a [Vec<usize>],
        vertex: Vertex,
    ) -> impl Iterator<Item = Edge> + 'a {
        let known = match vertex {
            Vertex::Node(node) => node.0 < self.nodes,
            Vertex::Parameter(_) => true,
            Vertex::Table(table) => table.0 < self.tables,
        };
        let list = lists.get(self.position(vertex)).filter(|_| known);
        list.into_iter().flatten().map(|&i| self.edges[i])
    }

    pub(super) fn incoming(&self, vertex: Vertex) -> impl Iterator<Item = Edge> + '_ {
        self.at(&self.incoming, vertex)
    }

    pub(super) fn outgoing(&self, vertex: Vertex) -> impl Iterator<Item = Edge> + '_ {
        self.at(&self.outgoing, vertex)
    }

    /// Finds the order and the parameter sets; fails if there is a cycle.
    pub(super) fn sort(&mut self, graph: &Graph) -> Result<(), GraphError> {
        let count = self.incoming.len();
        let ordering = |list: &Vec<usize>| {
            let edges = list.iter().filter(|&&i| self.edges[i].kind.orders());
            edges.count()
        };
        let mut pending: Vec<usize> = self.incoming.iter().map(ordering).collect();
        let mut ready: Vec<usize> = (0..count).filter(|&i| pending[i] == 0).collect();
        let mut sorted = 0;
        self.order = Vec::with_capacity(self.nodes);
        self.parameter_sets = vec![BTreeSet::new(); self.nodes];
        self.key_sets = vec![KeySet::default(); self.nodes];
        while let Some(i) = ready.pop() {
            sorted += 1;
            // What it takes from is done, so its parameters can be found.
            if i < self.nodes {
                self.order.push(NodeId(i));
                let sets = self.sets_of(graph, &graph.nodes[i]);
                self.parameter_sets[i] = sets.all;
                self.key_sets[i] = sets.key;
            }
            let outgoing = self.outgoing[i].iter();
            for &edge in outgoing.filter(|&&e| self.edges[e].kind.orders()) {
                let to = self.position(self.edges[edge].to);
                pending[to] -= 1;
                if pending[to] == 0 {
                    ready.push(to);
                }
            }
        }
        if sorted != count {
            return Err(GraphError::Cycle);
        }
        self.find_use(graph);
        Ok(())
    }

    /// Finds [`Self::branch_fed`] and [`Self::inactive`], from the last node on.
    fn find_use(&mut self, graph: &Graph) {
        self.branch_fed = vec![false; self.nodes];
        self.inactive = vec![false; self.nodes];
        for &id in self.order.iter().rev() {
            let outgoing: Vec<Edge> = self.outgoing(Vertex::Node(id)).collect();
            let mut branch = false;
            let mut other = false;
            let mut used = false;
            for edge in outgoing {
                let Some(to) = edge.to.node() else {
                    // Defines or is selected from: it is itself of use.
                    other = true;
                    used = true;
                    continue;
                };
                let conditional = edge.input.is_some_and(|i| {
                    matches!(graph.nodes[to.0].inputs[i].binding, Binding::Conditional(_))
                });
                match edge.kind {
                    EdgeKind::Branch => branch = true,
                    // Decides what is taken: that is of use whichever is.
                    EdgeKind::Decision => {
                        other = true;
                        used = true;
                    }
                    _ if conditional => {
                        branch = true;
                        used |= !self.inactive[to.0];
                    }
                    EdgeKind::Data | EdgeKind::Override if self.branch_fed[to.0] => {
                        branch = true;
                        used |= !self.inactive[to.0];
                    }
                    _ => {
                        other = true;
                        used = true;
                    }
                }
            }
            self.branch_fed[id.0] = branch && !other;
            // A node nothing takes from is used for itself.
            self.inactive[id.0] = self.branch_fed[id.0] && !used;
        }
    }

    /// What affects the result of `node`, given that of what it takes from.
    fn sets_of(&self, graph: &Graph, node: &Node) -> Sets {
        self.sets_under(graph, node, &Fixed::new(), &mut HashMap::new())
    }

    /// What affects the result of `node` where the parameters of `fixed`
    /// have the values it says (those of overrides downstream): a conditional
    /// binding decided by one of them takes the branch its value chooses.
    /// Without any, that of the nodes it takes from is known; else it is
    /// found again, and kept in `found` (by node, for `fixed`).
    fn sets_under(
        &self,
        graph: &Graph,
        node: &Node,
        fixed: &Fixed,
        found: &mut HashMap<NodeId, Arc<Sets>>,
    ) -> Sets {
        let mut set = Sets::default();
        for (i, input) in node.inputs.iter().enumerate() {
            if let Binding::Table { table, all: false } = input.binding {
                for param in graph.table_key(table) {
                    set.insert(param);
                }
                continue;
            }
            // A branch chosen by a value the graph gives, whatever the choice.
            let mut input = std::borrow::Cow::Borrowed(input);
            if let Binding::Conditional(conditional) = &input.binding
                && !self.wide
                && let Some(value) = conditional
                    .condition_key(node.id, i)
                    .and_then(|key| fixed.get(&key))
            {
                let chosen = conditional.branch_for(value);
                if let Binding::Conditional(c) = &mut input.to_mut().binding {
                    c.chosen = chosen;
                }
            }
            let edges = input.edges_in(node.id, i, self.wide);
            let parameters = &graph.parameters;
            let edges: Vec<Edge> = edges
                .into_iter()
                .map(|edge| super::edges::in_use(edge, parameters, self.wide))
                .collect();
            if edges.is_empty() {
                // An implicit one, if it is a parameter at all.
                if let Some(param) = graph.input_parameter(node.id, i) {
                    set.insert(param);
                }
            }
            // The one which decides, by itself.
            if let Binding::Conditional(conditional) = &input.binding
                && conditional.selects_itself()
            {
                set.insert(ParamKey::Implicit {
                    node: node.id,
                    input: i,
                });
            }
            for edge in edges {
                match (edge.kind.passes(), edge.from) {
                    (Passes::All, Vertex::Node(from)) => {
                        let upstream = self.under(graph, from, fixed, found);
                        set.all.extend(&upstream.all);
                        if graph.nodes[from.0].by_value {
                            set.key.values.insert((from, 0));
                        } else {
                            set.key.params.extend(&upstream.key.params);
                            set.key.values.extend(&upstream.key.values);
                        }
                    }
                    (Passes::Overridden, Vertex::Node(from)) => {
                        let overridden = input.overrides.iter();
                        let mut inner = fixed.clone();
                        inner.extend(overridden.map(|o| (o.key, o.value.clone())));
                        let upstream = self.under(graph, from, &inner, &mut HashMap::new());
                        let kept =
                            |key: &&ParamKey| !input.overrides.iter().any(|o| o.key == **key);
                        set.all.extend(upstream.all.iter().filter(kept));
                        if graph.nodes[from.0].by_value {
                            set.key.values.insert((from, graph.tag_through(&input, 0)));
                        } else {
                            let params = &upstream.key.params;
                            set.key.params.extend(params.iter().filter(kept));
                            let values = upstream.key.values.iter();
                            let values =
                                values.map(|&(node, tag)| (node, graph.tag_through(&input, tag)));
                            set.key.values.extend(values);
                        }
                    }
                    (Passes::Itself, Vertex::Parameter(parameter)) => {
                        set.insert(ParamKey::Explicit { parameter });
                    }
                    _ => {}
                }
            }
        }
        set
    }

    /// What affects the result of `node` where the parameters of `fixed` have the
    /// values it says, see [`Self::sets_under`].
    fn under(
        &self,
        graph: &Graph,
        node: NodeId,
        fixed: &Fixed,
        found: &mut HashMap<NodeId, Arc<Sets>>,
    ) -> Arc<Sets> {
        // What decides no branch is as without.
        let decides = |key: &ParamKey| {
            graph
                .conditionals()
                .any(|(n, i, c)| c.condition_key(n, i) == Some(*key))
        };
        if !fixed.keys().any(decides) {
            return Arc::new(Sets {
                all: self.parameter_sets[node.0].clone(),
                key: self.key_sets[node.0].clone(),
            });
        }
        if let Some(set) = found.get(&node) {
            return set.clone();
        }
        let set = Arc::new(self.sets_under(graph, &graph.nodes[node.0], fixed, found));
        found.insert(node, set.clone());
        set
    }
}
