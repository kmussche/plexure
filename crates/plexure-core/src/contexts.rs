//! The contexts frontends make in the engine of a file (see `engine.rs`): what
//! a UI calls a context is its own, numbered as it likes, and the session gives
//! it an id of the engine. Clients of one session (the browser tabs of a web
//! server, the command line) so never meet each other's contexts, and what one
//! made goes when it does. The values of a context are kept by the engine; here
//! is who made it, what it has in view, and how it is set again after a reload,
//! by the identity of its parameters (as saved values are, see
//! [`crate::SavedValue`]).
//!
//! What a client calls the root ([`ROOT`]) is the main context of the engine
//! (see [`Engine::set_main`]), which a session makes its main scope, `Default`
//! (see [`crate::scopes`]). A client names any scope by the id of its context
//! ([`crate::ScopeTree::context`], from [`FIRST_SCOPE_CONTEXT`] on): the
//! contexts of clients are below a scope, or below other contexts of theirs.

use crate::engine::{ContextId, Engine, Priority, ROOT};
use crate::graph::{Graph, ParamKey};
use crate::scopes::{FIRST_SCOPE_CONTEXT, Identity};
use crate::state::ContextSnapshot;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Contexts with this id and above are those a session makes itself, such as
/// the combinations of a job: no context of a client is given one of them.
/// Those from [`crate::engine::FIRST_HIDDEN_CONTEXT`] on are the engine's own,
/// and those from [`FIRST_SCOPE_CONTEXT`] up to here are of scopes.
pub const FIRST_SESSION_CONTEXT: ContextId = 1 << 31;

/// The values a context sets, by the identity of the parameters.
type Values = Vec<(Identity, Option<String>)>;

/// A context a client made.
#[derive(Clone, Debug)]
struct Made {
    client: u64,
    /// What the client calls it.
    id: ContextId,
    /// The engine's id of its parent.
    parent: ContextId,
    /// The nodes it has in view, by name.
    demand: BTreeSet<String>,
    /// Of those, the ones in a tab in front.
    visible: BTreeSet<String>,
}

/// The values of the contexts clients made, by the identity of their
/// parameters, to set them again after the graph changed (see
/// [`ClientContexts::keep`]).
#[derive(Debug, Default)]
pub struct Kept(Vec<(ContextId, Values)>);

/// The contexts the clients of a session made in the engine of one file.
#[derive(Debug, Default)]
pub struct ClientContexts {
    /// By the engine's id.
    made: BTreeMap<ContextId, Made>,
    /// The last engine id given.
    last: ContextId,
    /// The engine's context which is the root of every client: its main
    /// context.
    main: ContextId,
    /// The contexts of the scopes there are, which clients name as they are.
    scopes: BTreeSet<ContextId>,
}

impl ClientContexts {
    /// Makes `main` the engine's context which is the root of every client
    /// (see [`Engine::set_main`]).
    pub fn set_main(&mut self, main: ContextId) {
        self.main = main;
    }

    /// The engine's context which is the root of every client.
    pub fn main(&self) -> ContextId {
        self.main
    }

    /// Says which contexts of the engine are those of scopes: clients name
    /// them by their own ids.
    pub fn set_scope_contexts(&mut self, scopes: impl IntoIterator<Item = ContextId>) {
        self.scopes = scopes.into_iter().collect();
    }

    /// Whether `engine_id` is the context of a scope.
    pub fn is_scope(&self, engine_id: ContextId) -> bool {
        self.scopes.contains(&engine_id)
    }

    /// The engine's id of what `client` calls `id`, if it made such a context
    /// or it is that of a scope; the root is the main context, the root of
    /// every client.
    pub fn engine_id(&self, client: u64, id: ContextId) -> Option<ContextId> {
        if id == ROOT {
            return Some(self.main);
        }
        if self.scopes.contains(&id) {
            return Some(id);
        }
        let found = self
            .made
            .iter()
            .find(|(_, m)| m.client == client && m.id == id);
        found.map(|(&engine_id, _)| engine_id)
    }

    /// What `client` calls the engine's context `engine_id`, if it made it or
    /// it is that of a scope; the main context is the root of every client.
    pub fn client_id(&self, client: u64, engine_id: ContextId) -> Option<ContextId> {
        if engine_id == self.main {
            return Some(ROOT);
        }
        if self.scopes.contains(&engine_id) {
            return Some(engine_id);
        }
        let made = self.made.get(&engine_id)?;
        (made.client == client).then_some(made.id)
    }

    /// Makes context `id` of `client` below `parent` (the root, or another of its
    /// contexts), or replaces it, with `values` set there (as text; `None` is no
    /// value). Returns the engine's id of it.
    pub fn set(
        &mut self,
        engine: &mut Engine,
        client: u64,
        id: ContextId,
        parent: ContextId,
        values: Vec<(ParamKey, Option<String>)>,
    ) -> Result<ContextId, String> {
        if id == ROOT {
            return Err("the root context has the values of the inputs".into());
        }
        if id >= FIRST_SCOPE_CONTEXT {
            return Err(format!(
                "context {id} is one of those of scopes or the session"
            ));
        }
        let parent = self
            .engine_id(client, parent)
            .ok_or_else(|| format!("there is no context {parent}"))?;
        let existing = self.engine_id(client, id);
        let engine_id = match existing {
            Some(engine_id) => engine_id,
            None if self.last + 1 >= FIRST_SCOPE_CONTEXT => {
                return Err("there are too many contexts".into());
            }
            None => self.last + 1,
        };
        let values = values.into_iter().collect();
        engine.set_context(
            engine_id,
            parent,
            values,
            Priority::Foreground,
            BTreeSet::new(),
        )?;
        self.last = self.last.max(engine_id);
        let (demand, visible) = existing
            .and_then(|e| self.made.get(&e))
            .map(|m| (m.demand.clone(), m.visible.clone()))
            .unwrap_or_default();
        self.made.insert(
            engine_id,
            Made {
                client,
                id,
                parent,
                demand,
                visible,
            },
        );
        Ok(engine_id)
    }

    /// Whether a client has a context right below the engine's context
    /// `engine_id`.
    pub fn has_below(&self, engine_id: ContextId) -> bool {
        self.made.values().any(|m| m.parent == engine_id)
    }

    /// Moves the contexts clients made right below the engine's context
    /// `from` (a scope about to go) below `to`, with their values and what
    /// they have in view.
    pub fn reparent(&mut self, engine: &mut Engine, from: ContextId, to: ContextId) {
        let below: Vec<ContextId> = self
            .made
            .iter()
            .filter(|(_, m)| m.parent == from)
            .map(|(&engine_id, _)| engine_id)
            .collect();
        for engine_id in below {
            let values = engine
                .context_values(engine_id)
                .cloned()
                .unwrap_or_default();
            let moved =
                engine.set_context(engine_id, to, values, Priority::Foreground, BTreeSet::new());
            if moved.is_ok()
                && let Some(made) = self.made.get_mut(&engine_id)
            {
                made.parent = to;
            }
        }
    }

    /// Drops context `id` of `client` and those below it.
    pub fn drop(&mut self, engine: &mut Engine, client: u64, id: ContextId) {
        if let Some(engine_id) = self
            .engine_id(client, id)
            .filter(|e| self.made.contains_key(e))
        {
            engine.drop_context(engine_id);
            self.prune(engine);
        }
    }

    /// Drops the contexts of a client which is gone; whether it had any.
    pub fn leave(&mut self, engine: &mut Engine, client: u64) -> bool {
        let of_it: Vec<ContextId> = self
            .made
            .iter()
            .filter(|(_, m)| m.client == client)
            .map(|(&engine_id, _)| engine_id)
            .collect();
        for &engine_id in &of_it {
            engine.drop_context(engine_id);
        }
        self.prune(engine);
        !of_it.is_empty()
    }

    /// Says which nodes context `id` of `client` has in view, by name: what is
    /// computed there, and which of them are in a tab in front: what they need
    /// is computed first.
    pub fn demand(
        &mut self,
        engine: &mut Engine,
        client: u64,
        id: ContextId,
        nodes: BTreeSet<String>,
        visible: BTreeSet<String>,
    ) {
        let Some(engine_id) = self
            .engine_id(client, id)
            .filter(|e| self.made.contains_key(e))
        else {
            return;
        };
        if let Some(made) = self.made.get_mut(&engine_id) {
            engine.set_demand_in(engine_id, &nodes);
            engine.set_visible_in(engine_id, &visible);
            made.demand = nodes;
            made.visible = visible;
        }
    }

    /// Gives the engine another graph, which drops the contexts below the root,
    /// and sets those made here again with the same ids: their values go to the
    /// parameters of the same label and type. A context one of whose parameters
    /// is no longer there is dropped, with those below it. Of a session with
    /// scopes, which are to be made again before, [`Self::keep`] and
    /// [`Self::set_again`] are the parts.
    pub fn set_graph(&mut self, engine: &mut Engine, graph: Graph) {
        let kept = self.keep(engine);
        engine.set_graph(graph);
        self.set_again(engine, kept);
    }

    /// The values of the contexts made here, before the engine is given
    /// another graph.
    pub fn keep(&self, engine: &Engine) -> Kept {
        let order = self.parents_first(|_| true);
        let saved = order.iter().map(|&engine_id| {
            let values = engine.context_values(engine_id).into_iter().flatten();
            let values = values
                .map(|(&key, text)| (engine.parameter_identity(key), text.clone()))
                .collect();
            (engine_id, values)
        });
        Kept(saved.collect())
    }

    /// Sets the contexts made here again with the same ids, once the engine
    /// has another graph (and the contexts they are below are there again):
    /// see [`Self::set_graph`].
    pub fn set_again(&mut self, engine: &mut Engine, kept: Kept) {
        let saved = kept.0;
        let keys: HashMap<Identity, ParamKey> = engine
            .graph()
            .parameter_keys()
            .into_iter()
            .map(|key| (engine.parameter_identity(key), key))
            .collect();
        for (engine_id, values) in saved {
            let made = &self.made[&engine_id];
            let values: Option<BTreeMap<ParamKey, Option<String>>> = values
                .into_iter()
                .map(|(identity, text)| {
                    let key = *keys.get(&identity)?;
                    // What is no longer allowed gives way to the default.
                    let default = |t: &String| engine.replacement(key, t);
                    let text = text.map(|t| default(&t).unwrap_or(t));
                    Some((key, text))
                })
                .collect();
            // Below one which is gone, it goes too.
            let Some(values) = values.filter(|_| engine.has_context(made.parent)) else {
                continue;
            };
            let parent = made.parent;
            let set = engine.set_context(
                engine_id,
                parent,
                values,
                Priority::Foreground,
                BTreeSet::new(),
            );
            if set.is_ok() {
                engine.set_demand_in(engine_id, &made.demand);
                engine.set_visible_in(engine_id, &made.visible);
            }
        }
        self.prune(engine);
    }

    /// The contexts `client` made, as it calls them, parents first.
    pub fn snapshots(&self, engine: &Engine, client: u64) -> Vec<ContextSnapshot> {
        let client_id = |engine_id: ContextId| match self.made.get(&engine_id) {
            Some(made) => made.id,
            None if engine_id != self.main && self.scopes.contains(&engine_id) => engine_id,
            // The root of the client is the main scope.
            None => ROOT,
        };
        self.parents_first(|m| m.client == client)
            .into_iter()
            .map(|engine_id| {
                let made = &self.made[&engine_id];
                let values = engine.context_values(engine_id).into_iter().flatten();
                ContextSnapshot {
                    id: made.id,
                    parent: client_id(made.parent),
                    values: values.map(|(&key, text)| (key, text.clone())).collect(),
                    params: engine.params_in(engine_id).unwrap_or_default(),
                    nodes: engine.node_states_in(engine_id).unwrap_or_default(),
                    cached: engine.cached_in(engine_id),
                    selected: engine.selected_in(engine_id).to_vec(),
                    annotations: BTreeMap::new(),
                    displays: engine.displays_in(engine_id),
                }
            })
            .collect()
    }

    /// The engine's ids of the contexts made here which `which` accepts, each
    /// after its parent.
    fn parents_first(&self, which: impl Fn(&Made) -> bool) -> Vec<ContextId> {
        // Those below a context which is not made here (the main one, say).
        let tops = self
            .made
            .iter()
            .filter(|(_, m)| !self.made.contains_key(&m.parent));
        let mut order: Vec<ContextId> = tops.map(|(&engine_id, _)| engine_id).collect();
        let mut i = 0;
        while i < order.len() {
            let parent = order[i];
            let children = self.made.iter().filter(|(_, m)| m.parent == parent);
            order.extend(children.map(|(&engine_id, _)| engine_id));
            i += 1;
        }
        order.retain(|engine_id| which(&self.made[engine_id]));
        order
    }

    /// Forgets the contexts the engine no longer has.
    fn prune(&mut self, engine: &Engine) {
        self.made
            .retain(|&engine_id, _| engine.has_context(engine_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::NodeState;
    use crate::graph::{Binding, GraphBuilder, Input, NodeId};
    use crate::protocol::{Output, Request};

    fn input(name: &str) -> Input {
        Input {
            name: name.into(),
            ty: "int".into(),
            binding: Binding::Implicit,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        }
    }

    /// `f(p)`, and with `extra` also `g(q)`.
    fn graph(extra: bool) -> Graph {
        let mut graph = GraphBuilder::new();
        graph.add_node("f", None, vec![input("p")], "int").unwrap();
        if extra {
            graph.add_node("g", None, vec![input("q")], "int").unwrap();
        }
        graph.build().unwrap()
    }

    const P: ParamKey = ParamKey::Implicit {
        node: NodeId(0),
        input: 0,
    };
    const Q: ParamKey = ParamKey::Implicit {
        node: NodeId(1),
        input: 0,
    };

    fn engine(extra: bool) -> Engine {
        let mut engine = Engine::default();
        engine.set_graph(graph(extra));
        engine.set_parameter(P, Some("1".into()));
        engine
    }

    fn value(text: &str) -> Option<String> {
        Some(text.into())
    }

    #[test]
    fn clients_have_ids_of_their_own() {
        let mut engine = engine(false);
        let mut contexts = ClientContexts::default();
        let a = contexts.set(&mut engine, 1, 1, ROOT, vec![(P, value("2"))]);
        let b = contexts.set(&mut engine, 2, 1, ROOT, vec![(P, value("3"))]);
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_ne!(a, b);
        assert!(a < FIRST_SESSION_CONTEXT && b < FIRST_SESSION_CONTEXT);
        assert_eq!(contexts.snapshots(&engine, 1).len(), 1);
        assert_eq!(contexts.snapshots(&engine, 1)[0].id, 1);
        assert_eq!(contexts.snapshots(&engine, 1)[0].values, [(P, value("2"))]);
        assert_eq!(contexts.snapshots(&engine, 2)[0].values, [(P, value("3"))]);
        assert_eq!(
            contexts.snapshots(&engine, 2)[0].params[0].state.text,
            value("3")
        );
        // Replacing keeps the id.
        let again = contexts.set(&mut engine, 1, 1, ROOT, vec![(P, value("4"))]);
        assert_eq!(again, Ok(a));
        // A parent is one of the client's own.
        let below = contexts.set(&mut engine, 2, 2, 1, Vec::new()).unwrap();
        assert_eq!(contexts.snapshots(&engine, 2)[1].parent, 1);
        assert_eq!(
            contexts.snapshots(&engine, 2)[1].params[0].state.text,
            value("3")
        );
        assert!(contexts.set(&mut engine, 1, 3, 7, Vec::new()).is_err());
        assert!(
            contexts
                .set(&mut engine, 1, ROOT, ROOT, Vec::new())
                .is_err()
        );

        assert!(contexts.leave(&mut engine, 2));
        assert!(contexts.snapshots(&engine, 2).is_empty());
        assert!(!engine.has_context(b) && !engine.has_context(below));
        assert_eq!(contexts.snapshots(&engine, 1).len(), 1);
        contexts.drop(&mut engine, 1, 1);
        assert!(contexts.snapshots(&engine, 1).is_empty() && !engine.has_context(a));
        assert!(!contexts.leave(&mut engine, 1));
    }

    #[test]
    fn scopes_are_named_by_their_contexts_and_what_is_below_one_which_goes_moves_up() {
        let mut engine = engine(false);
        let mut contexts = ClientContexts::default();
        let (above, below) = (FIRST_SCOPE_CONTEXT, FIRST_SCOPE_CONTEXT + 1);
        let empty = || BTreeMap::new();
        let made = |engine: &mut Engine, id, parent| {
            engine.set_context(id, parent, empty(), Priority::Foreground, BTreeSet::new())
        };
        made(&mut engine, above, ROOT).unwrap();
        made(&mut engine, below, above).unwrap();
        // Not a scope yet: it is not a context a client may name.
        assert!(contexts.set(&mut engine, 1, 1, above, Vec::new()).is_err());
        contexts.set_scope_contexts([above, below]);
        assert_eq!(contexts.engine_id(1, below), Some(below));
        assert_eq!(contexts.client_id(2, below), Some(below));
        // Ids of scopes are not for clients to make contexts of.
        assert!(
            contexts
                .set(&mut engine, 1, above, ROOT, Vec::new())
                .is_err()
        );

        let a = contexts.set(&mut engine, 1, 1, below, vec![(P, value("2"))]);
        let b = contexts.set(&mut engine, 2, 1, below, Vec::new());
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!(engine.context_parent(a), Some(below));
        assert_eq!(contexts.snapshots(&engine, 1)[0].parent, below);
        // The main scope is what a client calls the root.
        contexts.set_main(above);
        assert_eq!(contexts.engine_id(1, ROOT), Some(above));
        assert_eq!(contexts.engine_id(1, above), Some(above));

        contexts.reparent(&mut engine, below, above);
        assert_eq!(engine.context_parent(a), Some(above));
        assert_eq!(engine.context_parent(b), Some(above));
        assert_eq!(contexts.snapshots(&engine, 1)[0].parent, ROOT);
        assert_eq!(contexts.snapshots(&engine, 1)[0].values, [(P, value("2"))]);
        // The scope goes, the contexts do not.
        engine.drop_context(below);
        contexts.set_scope_contexts([above]);
        assert!(engine.has_context(a) && engine.has_context(b));
        assert_eq!(contexts.engine_id(1, below), None);
        assert_eq!(contexts.snapshots(&engine, 2)[0].values, []);
    }

    #[test]
    fn what_a_context_has_in_view_is_computed_there() {
        let mut engine = engine(false);
        engine.take_requests();
        let mut contexts = ClientContexts::default();
        contexts
            .set(&mut engine, 1, 5, ROOT, vec![(P, value("2"))])
            .unwrap();
        contexts.demand(&mut engine, 1, 5, ["f".to_owned()].into(), BTreeSet::new());
        let runs = engine.take_requests();
        let runs: Vec<&Request> = runs
            .iter()
            .filter(|r| matches!(r, Request::Run { .. }))
            .collect();
        assert_eq!(runs.len(), 1, "{runs:?}");
        let Request::Run { run, .. } = runs[0] else {
            unreachable!()
        };
        engine.done(*run, Output::default());
        let nodes = &contexts.snapshots(&engine, 1)[0].nodes;
        assert!(matches!(nodes[0], NodeState::Done { .. }), "{nodes:?}");
        // The root is as it was.
        assert_eq!(engine.params()[0].state.text, value("1"));
    }

    #[test]
    fn contexts_are_set_again_after_a_reload_or_dropped_with_their_parameters() {
        let mut engine = engine(true);
        let mut contexts = ClientContexts::default();
        let a = contexts.set(&mut engine, 1, 1, ROOT, vec![(P, value("2"))]);
        let b = contexts.set(&mut engine, 1, 2, 1, vec![(Q, value("3"))]);
        let c = contexts.set(&mut engine, 1, 3, ROOT, vec![(Q, value("4"))]);
        let (a, b, c) = (a.unwrap(), b.unwrap(), c.unwrap());
        contexts.demand(&mut engine, 1, 1, ["f".to_owned()].into(), BTreeSet::new());

        // The same graph again: everything is there.
        contexts.set_graph(&mut engine, graph(true));
        assert!(engine.has_context(a) && engine.has_context(b) && engine.has_context(c));
        assert_eq!(contexts.snapshots(&engine, 1).len(), 3);

        // `q` is gone, and with it 2 and 3; 1 keeps its value.
        contexts.set_graph(&mut engine, graph(false));
        let seen = contexts.snapshots(&engine, 1);
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].id, 1);
        assert_eq!(seen[0].values, [(P, value("2"))]);
        assert_eq!(seen[0].params[0].state.text, value("2"));
        assert!(engine.has_context(a) && !engine.has_context(b) && !engine.has_context(c));
        // What it had in view is still computed there.
        let pending = engine.node_states_in(a).unwrap();
        assert!(!matches!(pending[0], NodeState::Idle), "{pending:?}");
    }
}
