// What is kept in memory of `cache` nodes over a reload: the results whose node,
// and everything upstream of it, has the same code and is wired the same. The
// objects are with the old worker: the session copies them into the new one and
// gives the engine what arrived.

use super::{Engine, NodeState};
use crate::cache::{Entry, Key, TrackedData};
use crate::database;
use crate::graph::{Graph, NodeId, ParamKey};
use crate::protocol::RunId;
use std::collections::{BTreeSet, HashMap};

/// A result kept in memory, in the terms of the graph which is to have it.
#[derive(Clone, Debug)]
pub struct Carried {
    pub node: NodeId,
    key: Key,
    theme: Option<bool>,
    entry: Entry,
}

impl Carried {
    /// The run the worker has the object under.
    pub fn run(&self) -> RunId {
        self.entry.run
    }
}

/// `key` of a result of the graph `old`, as one of `new`: parameters are found
/// by name and type, nodes and tables by name.
fn translated(old: &Graph, new: &Graph, node: NodeId, key: &Key) -> Option<Key> {
    let identities: HashMap<_, ParamKey> = new
        .key_parameters(node)
        .iter()
        .map(|&param| (new.parameter_identity(param), param))
        .collect();
    // Two which are called the same cannot be told apart.
    if identities.len() != new.key_parameters(node).len() {
        return None;
    }
    let param = |param| identities.get(&old.parameter_identity(param)).copied();
    let node_of = |of: NodeId| {
        let name = &old.node(of)?.name;
        new.nodes().iter().find(|n| &n.name == name).map(|n| n.id)
    };
    let mut params = key
        .params
        .iter()
        .map(|(key, value)| Some((param(*key)?, value.clone())))
        .collect::<Option<Vec<_>>>()?;
    params.sort_by_key(|&(param, _)| param);
    let data = key
        .data
        .iter()
        .map(|(source, digest)| {
            let source = match *source {
                TrackedData::Query(node) => TrackedData::Query(node_of(node)?),
                TrackedData::File(of) => TrackedData::File(param(of)?),
                TrackedData::Value { node, tag } => TrackedData::Value {
                    node: node_of(node)?,
                    tag,
                },
                TrackedData::Table { table, all } => {
                    let name = &old.table(table)?.name;
                    let table = new.metadata().iter().find(|t| &t.name == name)?.id;
                    TrackedData::Table { table, all }
                }
            };
            Some((source, digest.clone()))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Key { params, data })
}

impl Engine {
    /// The results kept in memory which hold for `graph` too, the most recently
    /// used last. Not those of named workers, whose processes go with the graph.
    pub fn kept_for(&self, graph: &Graph) -> Vec<Carried> {
        let old = &self.graph;
        let mut lineages = HashMap::new();
        self.memory
            .entries()
            .into_iter()
            .filter_map(|(id, key, theme, entry)| {
                let node = old.node(id)?;
                let new = graph.nodes().iter().find(|n| n.name == node.name)?;
                if node.worker.is_some() || new.worker.is_some() || !new.storage.cache {
                    return None;
                }
                let same = *lineages.entry(id).or_insert_with(|| {
                    let lineage = database::lineage(old, id);
                    lineage.is_some() && lineage == database::lineage(graph, new.id)
                });
                Some(Carried {
                    node: new.id,
                    key: translated(old, graph, new.id, key).filter(|_| same)?,
                    theme,
                    entry: entry.clone(),
                })
            })
            .collect()
    }

    /// Keeps `carried`, of [`Self::kept_for`] and now with the worker of the
    /// graph which is set next.
    pub fn carry_over(&mut self, carried: Vec<Carried>) {
        self.carried = carried;
    }

    pub(super) fn take_over(&mut self) {
        for Carried {
            node,
            key,
            theme,
            entry,
        } in std::mem::take(&mut self.carried)
        {
            self.memory.put_back(node, key, theme, entry);
        }
    }

    /// The worker could not take the result of `run` over after all: what has
    /// it, and what takes from that, is computed.
    pub fn not_taken_over(&mut self, run: RunId) {
        self.memory.drop_run(run);
        let affected: Vec<_> = self
            .contexts
            .ids()
            .into_iter()
            .map(|context| {
                let graph = self.chosen.graph(context);
                let mut nodes = BTreeSet::new();
                for node in graph.nodes() {
                    let state = self.instances.state_in(context, node.id);
                    if matches!(state, NodeState::Done { run: of, .. } if *of == run) {
                        nodes.insert(node.id);
                        nodes.extend(graph.downstream_nodes(node.id));
                    }
                }
                (context, nodes)
            })
            .collect();
        for (context, nodes) in affected {
            self.invalidate_in(context, nodes);
        }
        self.schedule();
    }
}
