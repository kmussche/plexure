//! The graphs in use. Which branch each conditional binding takes, and which
//! optional parameters are not used (their nodes returned `None`), is a
//! [`Choice`]; the graph of a choice has the edges that follow from it
//! ([`Graph::choose_with`]). Contexts making the same choice share its graph,
//! which is made once and dropped when no context makes that choice any more.

use super::instances::{ContextId, ROOT};
use crate::graph::{Conditional, Graph, NodeId, ParamId, ParamKey};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What a context has in use of the graph.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct Choice {
    /// The branch in use of each conditional binding, in the order of
    /// [`Graph::conditionals`]; `None` while the value of its condition is not
    /// known, or chooses none.
    branches: Vec<Option<usize>>,
    /// The optional parameters which are not used.
    unused: BTreeSet<ParamId>,
}

impl Choice {
    /// The choice `graph` has made, as it was given.
    fn of(graph: &Graph) -> Self {
        Self {
            branches: graph.conditionals().map(|(.., c)| c.chosen).collect(),
            unused: graph
                .parameters()
                .iter()
                .filter(|p| p.unused)
                .map(|p| p.id)
                .collect(),
        }
    }

    /// The choice of the branches `branch` says for each conditional binding of
    /// `graph`, and with the optional parameters of `unused` not used.
    pub(super) fn new(
        graph: &Graph,
        branch: impl FnMut((NodeId, usize, &Conditional)) -> Option<usize>,
        unused: &BTreeSet<ParamKey>,
    ) -> Self {
        let optional = |parameter: ParamId| graph.parameter(parameter).is_some_and(|p| p.optional);
        let unused = unused.iter().filter_map(|key| match *key {
            ParamKey::Explicit { parameter } => optional(parameter).then_some(parameter),
            ParamKey::Implicit { .. } => None,
        });
        Self {
            branches: graph.conditionals().map(branch).collect(),
            unused: unused.collect(),
        }
    }

    /// The graph `graph` is with this choice.
    fn apply(&self, graph: &Graph) -> Graph {
        let chosen: Vec<_> = graph
            .conditionals()
            .zip(&self.branches)
            .map(|((node, input, _), &branch)| (node, input, branch))
            .collect();
        graph.choose_with(&chosen, &self.unused)
    }
}

/// The graph in use in each context, by its choice.
#[derive(Debug)]
pub(super) struct Chosen {
    /// The graph of every choice some context makes.
    graphs: HashMap<Choice, Graph>,
    /// The choice of each context. There is always the root.
    contexts: BTreeMap<ContextId, Choice>,
}

impl Default for Chosen {
    fn default() -> Self {
        Self::new(&Graph::default())
    }
}

impl Chosen {
    /// Every context uses `graph` as it was given, until it chooses.
    pub(super) fn new(graph: &Graph) -> Self {
        let choice = Choice::of(graph);
        Self {
            graphs: HashMap::from([(choice.clone(), graph.clone())]),
            contexts: BTreeMap::from([(ROOT, choice)]),
        }
    }

    /// The graph `context` has in use.
    ///
    /// # Panics
    ///
    /// If there is no such context.
    pub(super) fn graph(&self, context: ContextId) -> &Graph {
        let choice = &self.contexts[&context];
        &self.graphs[choice]
    }

    /// Has a new context `context` use the graph `like` uses, until it
    /// chooses; nothing if it is there.
    pub(super) fn add(&mut self, context: ContextId, like: ContextId) {
        if self.contexts.contains_key(&context) {
            return;
        }
        let choice = self.contexts[&like].clone();
        self.contexts.insert(context, choice);
    }

    /// Forgets a context (not the root), and the graph only it used.
    pub(super) fn remove(&mut self, context: ContextId) {
        if context == ROOT || self.contexts.remove(&context).is_none() {
            return;
        }
        let contexts = &self.contexts;
        self.graphs
            .retain(|choice, _| contexts.values().any(|c| c == choice));
    }

    /// Has `context` use the graph of `choice`, made from `graph` (with all
    /// branches, as it was given) unless another context uses it already.
    /// Drops the graphs no context uses any more. Whether that is another
    /// graph than before.
    pub(super) fn choose(&mut self, graph: &Graph, context: ContextId, choice: Choice) -> bool {
        if self.contexts.get(&context) == Some(&choice) {
            return false;
        }
        if !self.graphs.contains_key(&choice) {
            self.graphs.insert(choice.clone(), choice.apply(graph));
        }
        self.contexts.insert(context, choice);
        let contexts = &self.contexts;
        self.graphs
            .retain(|choice, _| contexts.values().any(|c| c == choice));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Binding, Branch, BranchSource, GraphBuilder, Input};

    /// `a(p)`, `b(q)` and `pick(v)` taking one of them by the value of `which`.
    fn picking() -> Graph {
        let mut g = GraphBuilder::new();
        let input = |name: &str, binding| Input {
            name: name.into(),
            ty: "int".into(),
            binding,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        };
        let p = g.add_parameter("int", Some("p".into()));
        let q = g.add_parameter("int", Some("q".into()));
        let which = g.add_parameter("str", Some("which".into()));
        let one = |parameter| vec![input("x", Binding::Parameter { parameter })];
        let a = g.add_node("a", None, one(p), "int").unwrap();
        let b = g.add_node("b", None, one(q), "int").unwrap();
        let branch = |label: &str, node| Branch {
            label: label.into(),
            source: BranchSource::Node { node },
        };
        let by = Binding::Conditional(Conditional {
            condition: Some(which),
            by_node: None,
            branches: vec![branch("a", a), branch("b", b)],
            optional: false,
            chosen: None,
        });
        g.add_node("pick", None, vec![input("v", by)], "int")
            .unwrap();
        g.build().unwrap()
    }

    fn taking(graph: &Graph, branch: Option<usize>) -> Choice {
        Choice::new(graph, |_| branch, &BTreeSet::new())
    }

    const PICK: NodeId = NodeId(2);

    #[test]
    fn contexts_making_the_same_choice_share_its_graph() {
        let graph = picking();
        let mut chosen = Chosen::new(&graph);
        assert_eq!(chosen.graph(ROOT), &graph);
        // Nothing chosen is what the graph was given as.
        assert!(!chosen.choose(&graph, ROOT, taking(&graph, None)));

        assert!(chosen.choose(&graph, ROOT, taking(&graph, Some(0))));
        assert!(chosen.choose(&graph, 1, taking(&graph, Some(1))));
        // Two choices, two graphs, with the edges of each.
        assert_eq!(chosen.graphs.len(), 2);
        let (root, other) = (chosen.graph(ROOT), chosen.graph(1));
        assert_ne!(root.parameter_set(PICK), other.parameter_set(PICK));
        assert!(root.inactive(NodeId(1)) && other.inactive(NodeId(0)));

        // The same choice, the same graph, made once.
        let made = chosen.graph(1).clone();
        assert!(chosen.choose(&graph, 2, taking(&graph, Some(1))));
        assert_eq!(chosen.graphs.len(), 2);
        assert!(std::ptr::eq(chosen.graph(2).nodes(), made.nodes()));
    }

    #[test]
    fn a_graph_no_context_uses_is_dropped() {
        let graph = picking();
        let mut chosen = Chosen::new(&graph);
        chosen.choose(&graph, ROOT, taking(&graph, Some(0)));
        chosen.choose(&graph, 1, taking(&graph, Some(1)));
        assert_eq!(chosen.graphs.len(), 2);
        chosen.choose(&graph, 1, taking(&graph, Some(0)));
        assert_eq!(chosen.graphs.len(), 1);
        assert_eq!(chosen.graph(1), chosen.graph(ROOT));
        assert!(!chosen.choose(&graph, 1, taking(&graph, Some(0))));
        // What the other context still uses stays.
        chosen.choose(&graph, ROOT, taking(&graph, None));
        assert_eq!(chosen.graphs.len(), 2);
        assert!(chosen.graph(1).inactive(NodeId(1)));
    }
}
