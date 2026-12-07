//! Decides what to compute. The [`Engine`] holds the graph, the values given to its
//! parameters, the graphs in use by the branches they choose (see
//! `engine/chosen.rs`) and the state of every instance of a node (see
//! `engine/instances.rs`). It runs nothing itself: it emits [`Request`]s for a
//! worker and is told the outcomes, so it needs no Python, threads or clock.

use crate::cache::DataSource;
use crate::cache::{Entry, Key};
use crate::database::{self, Database};
use crate::graph::Query;
use crate::graph::{
    Binding, BranchSource, Conditional, EdgeKind, Graph, NodeId, ParamId, ParamKey, Vertex,
};
use crate::history::{Outcome, RunParam};
use crate::protocol::{
    AnnotationForm, Arg, Displayed, Failure, Output, Request, RunId, StoreTo, Written,
};
use crate::table::DATAFRAME;

mod annotating;
mod chosen;
mod demand;
mod instances;
mod memory;
mod params;
mod runs;
mod stored;
use crate::recent::RecentValues;
use crate::saved::SavedValue;
use crate::select::{
    self, CellValue, Mark, PickedRow, RowQuery, SavedSelection, Selected, TableRef,
};
use crate::state::StoredTable;
use crate::table::{Page, PageQuery};
use crate::value::{Kind, Limits};
use chosen::{Choice, Chosen};
use demand::Demand;
use instances::{Instance, Instances, ROOT, Resolved};
use memory::Memory;
use params::Params;
use runs::Runs;
pub use runs::{Active, Ended};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use stored::{Cleared, Stored, columns_of};

/// The value of a parameter as the user sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParamState {
    /// What was entered; `None` is unset.
    pub text: Option<String>,
    /// Why `text` is not usable (it then counts as unset).
    pub error: Option<String>,
    /// Whether the user chose `text`: else it is the default, and follows it.
    #[serde(default)]
    pub entered: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    pub key: ParamKey,
    #[serde(flatten)]
    pub state: ParamState,
    /// What the values have to be beyond their type; of a parameter a node
    /// defines, what it last returned, `None` if it never did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
    /// The node defining it has no current result, so no value can be entered.
    #[serde(default)]
    pub pending: bool,
    /// The node defining it returned `None` last: it is not used, and what is
    /// bound to it is given nothing ([`crate::graph::Parameter::unused`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unused: bool,
    /// With `keep_recent`, the values used, the latest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<String>,
}

/// Where the computation of a node stands.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum NodeState {
    /// Not everything in its parameter set has a value.
    #[default]
    Waiting,
    /// Underway: waiting for nodes it depends on.
    Pending,
    /// Underway: its function is running.
    Running {
        run: RunId,
    },
    Done {
        run: RunId,
        output: Output,
        #[serde(default)]
        origin: Origin,
    },
    Failed {
        failure: Failure,
    },
    /// Not run because `node` (directly or indirectly upstream) failed.
    UpstreamFailed {
        node: NodeId,
    },
    /// Computed by every browser on its own (see [`Place::Server`]).
    Browser,
    /// The user stopped `node`, which is this one or (directly or indirectly)
    /// upstream of it. It does not run again on its own.
    Cancelled {
        node: NodeId,
    },
    /// Waiting for the user to confirm the call of `node`, which is this one or
    /// (directly or indirectly) upstream of it. `run` tells confirmations apart:
    /// it is another one once the inputs of `node` change.
    Blocked {
        node: NodeId,
        run: RunId,
    },
    /// A lazy node which nothing shows or needs.
    Idle,
}

/// Where a result came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// The function was called for it.
    #[default]
    Computed,
    /// Kept in memory.
    Cache,
    /// Kept in the database.
    Database,
}

/// How often the stored results of each node were to be dropped, which tells those
/// computing browser nodes to do so too.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flushes {
    /// To compute them again.
    #[serde(default)]
    pub recomputed: BTreeMap<NodeId, u64>,
    /// All of them.
    #[serde(default)]
    pub cleared: BTreeMap<NodeId, u64>,
}

/// What a node has displayed with `plexure.display`, while debug display is on for
/// it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Display {
    /// What it is asked for by, as a structured value (see [`crate::tree`]) whose
    /// children are named by the labels. It changes with every report, so that
    /// everything fetched is fetched again.
    pub run: RunId,
    /// What the worker keeps it as.
    pub source: RunId,
    /// The run which displayed it.
    pub of: RunId,
    pub shown: Displayed,
}

/// What keeps a node from being computed with what it is bound to.
enum Wait {
    /// A value is missing, or a node which is to run is not yet.
    Waiting,
    /// A node it takes from is to run, or is running.
    Pending,
    Failed(NodeId),
    Cancelled(NodeId),
    Blocked(NodeId, RunId),
}

/// What a conditional binding (or one to a parameter which may be unused) is
/// for now.
enum Feed {
    /// What the branch in use is: a node or a parameter.
    Binding(Binding),
    /// A value Python keeps, by the position of the branch.
    Constant(usize),
    /// No branch is in use, and the input does without.
    Absent,
    /// No branch is in use, which is an error: why.
    Missing(String),
    /// Not known yet.
    Held(Vec<Wait>),
}

/// Which nodes an [`Engine`] computes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// All of them.
    #[default]
    All,
    /// All but the browser nodes, which browsers compute.
    Server,
    /// The browser nodes; what the others do it is told by [`Engine::follow`].
    Browser,
}

#[derive(Debug, Default)]
pub struct Engine {
    place: Place,
    /// As it was given: what the engine chose is in [`Self::chosen`]. What
    /// is the same with every choice may be read from it.
    graph: Graph,
    /// The graph in use in each context, with the branches its values choose.
    chosen: Chosen,
    params: Params,
    /// The states of what is computed, and what the nodes are.
    instances: Instances,
    /// The selected rows of data frames.
    selected: Vec<Selected>,
    runs: Runs,
    demand: Demand,
    /// The node whose call was just confirmed.
    confirmed: Option<NodeId>,
    requests: Vec<Request>,
    /// Set when there is no worker to run anything: the reason.
    broken: Option<Failure>,
    /// Nodes with parameters are not run yet.
    held: bool,
    /// Figures are drawn in dark colors.
    dark: bool,
    /// A [`Place::Server`] engine computes the browser nodes too, as browsers are
    /// not to.
    without_browsers: bool,
    memory: Memory,
    flushes: Flushes,
    stored: Stored,
    /// About the results of nodes and the database.
    warnings: BTreeMap<NodeId, String>,
    metadata: annotating::Metadata,
}

impl Engine {
    /// An engine for a graph that does not run anything yet.
    pub fn new(place: Place) -> Self {
        Self {
            place,
            ..Self::default()
        }
    }

    /// The [`Place::Browser`] engine of `graph`, which runs nothing before it is
    /// told to [`Self::follow`]. Its runs are numbered from `first_run`.
    pub fn follower(graph: Graph, first_run: RunId) -> Self {
        Self {
            place: Place::Browser,
            instances: Instances::new(graph.nodes().len()),
            chosen: Chosen::new(&graph),
            graph,
            runs: Runs::numbered_from(first_run),
            ..Self::default()
        }
    }

    /// Takes over what the server says about the parameters and the nodes it
    /// computes, and runs what that makes possible. `held` as long as the server
    /// holds nodes back itself.
    pub fn follow(
        &mut self,
        params: &[Param],
        states: &[NodeState],
        held: bool,
        dark: bool,
        flushes: &Flushes,
    ) {
        if states.len() != self.instances.len() {
            return;
        }
        let before = self.resolved_all();
        self.params.replace(params);
        let mut changed = BTreeSet::new();
        for (i, state) in states.iter().enumerate() {
            let node = NodeId(i);
            if !self.owns(node) && self.instances.state(node) != state {
                // Only a result can have been used.
                if matches!(self.instances.state(node), NodeState::Done { .. }) {
                    changed.extend(self.chosen.graph(ROOT).downstream_nodes(node));
                }
                self.resolve(node);
                self.instances.set(node, state.clone());
            }
        }
        for (key, value) in self.resolved_all() {
            if before.get(&key).is_some_and(|old| *old != value) {
                changed.extend(self.chosen.graph(ROOT).downstream_set(key));
            }
        }
        self.held = held;
        // What the server was told to drop or compute again.
        let old = std::mem::replace(&mut self.flushes, flushes.clone());
        let raised =
            |new: &BTreeMap<NodeId, u64>, old: &BTreeMap<NodeId, u64>| -> BTreeSet<NodeId> {
                let raised = new.iter().filter(|(n, count)| old.get(n) < Some(count));
                raised.map(|(&node, _)| node).collect()
            };
        let mut dropped = self.drop_memory(raised(&flushes.cleared, &old.cleared));
        let again = raised(&flushes.recomputed, &old.recomputed);
        let again = again.into_iter().filter(|&n| self.owns(n)).collect();
        dropped.extend(self.redo(&again));
        changed.extend(again);
        self.invalidate(changed);
        self.forget_unused(dropped);
        self.set_dark(dark);
        self.schedule();
    }

    /// Numbers runs from `first_run` on, to keep them apart from those of other
    /// engines.
    pub fn number_from(&mut self, first_run: RunId) {
        self.runs.number_from(first_run);
        self.stored.number_from(first_run);
    }

    /// The next run id that has not been used.
    pub fn next_run(&self) -> RunId {
        self.runs.next_run()
    }

    /// Whether an unfinished run can be asked to stop.
    pub fn is_cancellable(&self, run: RunId) -> bool {
        self.runs
            .is_cancellable(self.chosen.graph(ROOT), self.place, run)
    }

    /// Asks an unfinished run to stop, if it can be.
    fn ask_to_stop(&mut self, run: RunId) {
        let request = self
            .runs
            .ask_to_stop(self.chosen.graph(ROOT), self.place, run);
        self.requests.extend(request);
    }

    /// Asks every run which can be to stop, as before the worker is given up;
    /// returns whether there is any to wait for.
    pub fn cancel_all(&mut self) -> bool {
        let requests = self.runs.cancel_all(self.chosen.graph(ROOT), self.place);
        self.requests.extend(requests);
        self.stopping()
    }

    /// Whether a run which was asked to stop has not finished yet.
    pub fn stopping(&self) -> bool {
        self.runs.stopping()
    }

    /// The user wants a run stopped.
    pub fn cancel(&mut self, run: RunId) {
        self.ask_to_stop(run);
    }

    /// A run stopped as it was told to.
    pub fn cancelled(&mut self, run: RunId) {
        if let Some(active) = self.runs.remove(run) {
            let outcome = if active.ending {
                Outcome::Interrupted
            } else {
                Outcome::Cancelled
            };
            let (instance, stale) = (active.instance.clone(), active.stale);
            self.end(active, outcome);
            if !stale {
                let node = instance.node;
                self.instances
                    .set_of(&instance, NodeState::Cancelled { node });
            }
        }
        self.schedule();
    }

    /// The runs which ended since the last call. Loading a stored result is no
    /// run.
    pub fn take_ended(&mut self) -> Vec<Ended> {
        self.runs.take_ended()
    }

    /// Ends every unfinished run, as the graph or the worker is given up.
    pub fn interrupt(&mut self) {
        for active in self.runs.take_all() {
            self.end(active, Outcome::Interrupted);
        }
    }

    /// Notes how a run ended. That of a stale one does not matter: its result
    /// is discarded.
    fn end(&mut self, active: Active, outcome: Outcome) {
        self.end_display(&active);
        self.runs.note_ended(active, outcome);
    }

    /// Has the worker forget what a run displayed, unless it is what is shown. A
    /// run which displayed nothing replaces what an earlier one did.
    fn end_display(&mut self, active: &Active) {
        let Some(source) = active.debug else {
            return;
        };
        if self
            .displays()
            .get(&active.node)
            .is_some_and(|d| d.source == source)
        {
            return;
        }
        let mut runs = vec![source];
        if !active.stale {
            runs.extend(self.drop_display(active.node));
        }
        self.requests.push(Request::Forget { runs });
    }

    /// The user confirms the call asked about as `run`; nothing happens if the
    /// inputs have changed since.
    pub fn confirm(&mut self, run: RunId) {
        let asked = |(node, state): (NodeId, &NodeState)| {
            let this = NodeState::Blocked { node, run };
            (*state == this).then_some(node)
        };
        let Some(node) = self.instances.iter().find_map(asked) else {
            return;
        };
        self.instances.set(node, NodeState::Waiting);
        self.confirmed = Some(node);
        self.schedule();
        self.confirmed = None;
    }

    /// Runs a node the user stopped after all, or a lazy one which nothing
    /// else would.
    pub fn resume(&mut self, node: NodeId) {
        let Some(state) = self.instances.get(node) else {
            return;
        };
        if *state == (NodeState::Cancelled { node }) {
            self.instances.set(node, NodeState::Waiting);
        }
        // Also of a node computed elsewhere, for what it needs of this engine.
        if self.chosen.graph(ROOT).on_demand(node) {
            self.demand.want(node);
        }
        self.schedule();
    }

    /// Says which nodes have their results in view, by name.
    pub fn set_demand(&mut self, demanded: &BTreeSet<String>) {
        if self.demand.set_demanded(demanded) {
            self.schedule();
        }
    }

    /// Says which nodes keep what they display, by name. Computes those which
    /// are new to it again, and what depends on them, as their results lack it.
    pub fn set_debug(&mut self, names: &BTreeSet<String>) {
        let Some(old) = self.demand.set_debug(names) else {
            return;
        };
        let mut again = BTreeSet::new();
        let mut dropped = Vec::new();
        let nodes: Vec<(NodeId, bool, bool)> = self
            .graph
            .nodes()
            .iter()
            .map(|n| (n.id, old.contains(&n.name), names.contains(&n.name)))
            .collect();
        for (node, was, is) in nodes {
            if !self.owns(node) || was == is {
                continue;
            }
            if is {
                again.extend(self.with_downstream(node));
            } else {
                dropped.extend(self.drop_display(node));
            }
        }
        if !dropped.is_empty() {
            self.requests.push(Request::Forget { runs: dropped });
        }
        self.invalidate(again);
        self.schedule();
    }

    /// Whether what `node` displays is kept: debug display is on for it, and this
    /// engine computes it.
    fn is_debugged(&self, node: NodeId) -> bool {
        self.owns(node)
            && self
                .graph
                .node(node)
                .is_some_and(|n| self.demand.is_debug(&n.name))
    }

    /// Forgets what `node` displayed; returns the runs to have the worker forget.
    fn drop_display(&mut self, node: NodeId) -> Vec<RunId> {
        self.demand.drop_display(node)
    }

    /// What nodes have displayed.
    pub fn displays(&self) -> &BTreeMap<NodeId, Display> {
        self.demand.displays()
    }

    /// A run, which was asked to keep what it displays, has displayed something
    /// new.
    pub fn displayed(&mut self, run: RunId, shown: Displayed) {
        let Some(active) = self.runs.get(run) else {
            return;
        };
        let (node, stale) = (active.node, active.stale);
        let Some(source) = active.debug else {
            return;
        };
        if stale || !self.is_debugged(node) {
            return;
        }
        // Fetched anew by those who look at it, which asks for another run.
        let tree = self.runs.reserve();
        self.requests.push(Request::Alias {
            run: tree,
            of: source,
        });
        let display = Display {
            run: tree,
            source,
            of: run,
            shown,
        };
        if let Some(old) = self.demand.show(node, display) {
            let mut runs = vec![old.run];
            if old.source != source {
                runs.push(old.source);
            }
            self.requests.push(Request::Forget { runs });
        }
    }

    /// Which nodes are to be computed: all but the lazy ones which nothing
    /// shows and no node to be computed needs. `order` is a topological one.
    fn needed(&self, order: &[NodeId]) -> Vec<bool> {
        let mut needed = vec![false; self.instances.len()];
        for &id in order.iter().rev() {
            let node = &self.chosen.graph(ROOT).nodes()[id.0];
            needed[id.0] = !self.chosen.graph(ROOT).on_demand(id)
                || self.demand.is_demanded(&node.name)
                || self.demand.is_wanted(id)
                || self
                    .chosen
                    .graph(ROOT)
                    .outgoing(Vertex::Node(id))
                    .any(|edge| {
                        edge.nodes().is_some_and(|(_, to)| match edge.kind {
                            EdgeKind::Data | EdgeKind::Decision => {
                                needed[to.0] && !self.settled(to)
                            }
                            // Drawn on something in view.
                            EdgeKind::DisplayData => self
                                .demand
                                .is_demanded(&self.chosen.graph(ROOT).nodes()[to.0].name),
                            // Neither waits for it.
                            EdgeKind::Query(_) | EdgeKind::Table => false,
                            // Not between nodes.
                            EdgeKind::Argument
                            | EdgeKind::Definition
                            | EdgeKind::Setter
                            | EdgeKind::Feedback
                            | EdgeKind::Select
                            | EdgeKind::Condition => false,
                            // Another one is in use.
                            EdgeKind::Branch => false,
                        })
                    });
        }
        needed
    }

    /// Whether `node` will not be computed with what it is bound to now: it has
    /// been, is being, or a value of its own is missing.
    fn settled(&self, node: NodeId) -> bool {
        match *self.instances.state(node) {
            NodeState::Done { .. } | NodeState::Running { .. } | NodeState::Failed { .. } => true,
            NodeState::Cancelled { node: cancelled } if cancelled == node => true,
            _ => (0..self.chosen.graph(ROOT).nodes()[node.0].inputs.len()).any(|i| {
                self.chosen
                    .graph(ROOT)
                    .input_parameter(node, i)
                    .is_some_and(|key| {
                        self.chosen.graph(ROOT).parameter_kind(key).is_some()
                            && self.chosen.graph(ROOT).parameter_source(key).is_none()
                            && self.resolved(key).is_none()
                    })
            }),
        }
    }

    /// A run says how far it is, `at` seconds after it started.
    pub fn progress(&mut self, run: RunId, n: f64, total: Option<f64>, at: f64) {
        self.runs.progress(run, n, total, at);
    }

    /// Whether the result of an unfinished run will be discarded.
    pub fn is_stale(&self, run: RunId) -> bool {
        self.runs.is_stale(run)
    }

    /// Forgets a stale run which was requested but never started.
    pub fn abandon(&mut self, run: RunId) {
        self.runs.abandon(run);
    }

    /// Whether this engine computes `node`.
    pub fn owns(&self, node: NodeId) -> bool {
        let browser = self.graph.node(node).is_some_and(|n| n.browser);
        match self.place {
            Place::All => true,
            Place::Server => self.without_browsers || !browser,
            Place::Browser => browser,
        }
    }

    /// The graph in use in the root context: with the branches its values
    /// choose, and without the optional parameters which are not used.
    pub fn graph(&self) -> &Graph {
        self.chosen.graph(ROOT)
    }

    /// The state of every node, by node: that of the instance the root context
    /// resolves it to.
    pub fn node_states(&self) -> &[NodeState] {
        self.instances.states()
    }

    pub fn params(&self) -> Vec<Param> {
        self.chosen
            .graph(ROOT)
            .parameter_keys()
            .into_iter()
            .map(|key| {
                self.params
                    .view(self.chosen.graph(ROOT), key, self.pending(key))
            })
            .collect()
    }

    /// Whether the node defining a parameter has no current result.
    fn pending(&self, key: ParamKey) -> bool {
        self.graph.parameter_source(key).is_some_and(|source| {
            !matches!(self.instances.get(source), Some(NodeState::Done { .. }))
        })
    }

    /// What functions get for a parameter, if it has a value. While what it is
    /// like is not known, as it was last, without checking the limits.
    fn resolved(&self, key: ParamKey) -> Option<String> {
        self.params
            .resolved(self.chosen.graph(ROOT), key, self.pending(key))
    }

    /// What the entered text stands for by what was last known.
    fn last_resolved(&self, key: ParamKey) -> Option<String> {
        self.params.last_resolved(self.chosen.graph(ROOT), key)
    }

    fn resolved_all(&self) -> BTreeMap<ParamKey, Option<String>> {
        let keys = self.params.keys();
        keys.map(|&key| (key, self.resolved(key))).collect()
    }

    /// Takes over what the node `node` returned for the parameter it defines.
    fn apply(&mut self, node: NodeId) {
        let Some(key) = self.chosen.graph(ROOT).defined_parameter(node) else {
            return;
        };
        let Some(NodeState::Done { output, .. }) = self.instances.get(node) else {
            return;
        };
        let returned = output.parameter.as_deref().cloned();
        // `None`: not used, until it returns a parameter again. What it was like
        // and the value stay.
        let optional = matches!(key, ParamKey::Explicit { parameter }
            if self.chosen.graph(ROOT).parameter(parameter).is_some_and(|p| p.optional));
        let unused = optional && returned.is_none();
        if self.params.set_unused(key, unused) {
            self.use_branches();
        }
        if unused {
            return;
        }
        let limits = returned.unwrap_or_default();
        // What may have been computed with meanwhile.
        let before = self.last_resolved(key);
        if !self.params.define(self.chosen.graph(ROOT), key, limits) {
            return;
        }
        if before != self.resolved(key) {
            self.invalidate(self.chosen.graph(ROOT).downstream_set(key));
        }
        self.prune_selections();
    }

    /// Unfinished runs of functions, oldest first.
    pub fn active(&self) -> impl Iterator<Item = &Active> {
        self.runs.active()
    }

    /// Gives the database of the graph which is about to be set.
    pub fn set_database(&mut self, database: Option<Database>) {
        self.stored.set_database(database);
    }

    /// Why `persist` nodes keep nothing in the database.
    pub fn disabled(&self) -> BTreeMap<NodeId, String> {
        self.stored.disabled()
    }

    /// Of those, the ones whose table no longer fits, with how many rows it has:
    /// clearing them makes a new one.
    pub fn resettable(&self) -> BTreeMap<NodeId, u64> {
        self.stored.resettable()
    }

    /// What is to be said about results and the database, by node.
    pub fn warnings(&self) -> &BTreeMap<NodeId, String> {
        &self.warnings
    }

    /// The requests to send to the worker, in order.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// Forgets the graph and the values of its parameters, before switching to an
    /// unrelated graph. Run ids stay unique.
    pub fn forget_values(&mut self) {
        self.graph = Graph::default();
        self.chosen = Chosen::default();
        self.params.clear();
        self.selected.clear();
        self.instances = Instances::default();
        self.demand.forget();
        self.runs.clear();
        self.requests.clear();
        self.stored.set_database(None);
        self.forget_stored();
    }

    /// Everything about stored results, which another graph or worker has none of.
    fn forget_stored(&mut self) {
        self.memory.clear();
        self.flushes = Flushes::default();
        self.stored.clear();
        self.warnings.clear();
        self.metadata.clear();
    }

    /// The stored results which can be seen as tables.
    pub fn stored_tables(&self) -> &BTreeMap<NodeId, StoredTable> {
        self.stored.tables()
    }

    /// See [`Key::data`].
    pub fn digests(&self) -> &BTreeMap<NodeId, String> {
        self.stored.digests()
    }

    /// Takes the digests of a server, for a [`Place::Browser`] engine, which has
    /// no database.
    pub fn follow_digests(&mut self, digests: &BTreeMap<NodeId, String>) {
        self.stored.follow_digests(digests);
    }

    /// Reads what queries of `node` get. What is computed from other data than
    /// that is computed again.
    fn read_queried(&mut self, node: NodeId) {
        if self.stored.read_queried(node) {
            self.invalidate(self.chosen.graph(ROOT).history_dependents(node));
        }
    }

    /// Looks at what the database has of `node` again.
    fn refresh(&mut self, node: NodeId) {
        if self.place != Place::Browser && self.chosen.graph(ROOT).queried().contains(&node) {
            self.read_queried(node);
        }
        self.stored.refresh_table(node);
    }

    fn refresh_all(&mut self) {
        self.read_annotations();
        let mut nodes = self.chosen.graph(ROOT).queried();
        nodes.extend(self.stored.table_nodes());
        for node in nodes {
            self.refresh(node);
        }
    }

    /// Rows of the stored results of a node, see [`PageQuery::stored`].
    pub fn stored_page(&mut self, query: PageQuery) -> Page {
        self.stored.page(query)
    }

    /// The values of all parameters, to be kept across restarts.
    pub fn saved_values(&self) -> Vec<SavedValue> {
        self.params.saved_values(self.chosen.graph(ROOT))
    }

    /// Does not run nodes with parameters until [`Self::release`], while the
    /// values they had in an earlier session may still arrive.
    pub fn hold(&mut self) {
        self.held = true;
    }

    /// Gives parameters the values they had, where label and type match, and runs
    /// what was held back.
    pub fn release(&mut self, saved: &[SavedValue]) {
        if !std::mem::take(&mut self.held) {
            return;
        }
        self.params.release(self.chosen.graph(ROOT), saved);
        self.schedule();
        // A default which changed may have made one outdated.
        self.prune_selections();
    }

    /// Switches to a (re)loaded graph with a fresh worker: values are kept for
    /// parameters with the same label and type, and everything is recomputed.
    pub fn set_graph(&mut self, graph: Graph) {
        self.set_graph_with(graph, &[]);
    }

    /// Like [`Self::set_graph`], with the values in `saved` taking precedence over
    /// the current ones.
    pub fn set_graph_with(&mut self, graph: Graph, saved: &[SavedValue]) {
        // By name: the graph they are of is about to go.
        let selected = self.saved_selections();
        self.selected.clear();
        self.params.switch(self.chosen.graph(ROOT), &graph, saved);
        self.instances = Instances::new(graph.nodes().len());
        self.chosen = Chosen::new(&graph);
        self.graph = graph;
        self.demand.clear_wanted();
        self.interrupt();
        self.demand.clear_displays();
        self.requests.clear();
        self.broken = None;
        self.params.load_all_recent(self.chosen.graph(ROOT));
        self.forget_stored();
        self.refresh_all();
        self.schedule();
        self.restore_selections(&selected);
    }

    /// Gives a parameter a value (`None` unsets it) and recomputes what it affects.
    pub fn set_parameter(&mut self, key: ParamKey, text: Option<String>) {
        let Some(new) = self.params.changed_by(self.chosen.graph(ROOT), key, text) else {
            return;
        };
        let before = self.resolved(key);
        self.params.put(key, new);
        self.remember(key);
        if before == self.resolved(key) {
            self.prune_selections();
            return;
        }
        self.invalidate(self.chosen.graph(ROOT).downstream_set(key));
        self.prune_selections();
        self.schedule();
    }

    /// Why `text` could not be entered for a parameter; `Ok` also if that is only
    /// known once the node saying what it is like has run.
    pub fn check_entry(&self, key: ParamKey, text: Option<&str>) -> Result<(), String> {
        let Some(kind) = self.chosen.graph(ROOT).parameter_kind(key) else {
            return Err("it cannot be given a value".into());
        };
        if self.pending(key) {
            return Ok(());
        }
        self.params.check_text(kind, key, text)
    }

    /// Gives several parameters a value at once, so that what depends on them is
    /// only computed once.
    pub fn set_parameters(&mut self, changes: Vec<(ParamKey, Option<String>)>) {
        let mut changed = Vec::new();
        for (key, text) in changes {
            if self.chosen.graph(ROOT).parameter_kind(key).is_none() || !self.params.contains(key) {
                continue;
            }
            let before = self.resolved(key);
            self.params.enter(self.chosen.graph(ROOT), key, text);
            self.remember(key);
            changed.push((key, before));
        }
        // Compared once all are there: what defines one may depend on another.
        let mut nodes = BTreeSet::new();
        for (key, before) in &changed {
            if *before != self.resolved(*key) {
                nodes.extend(self.chosen.graph(ROOT).downstream_set(*key));
            }
        }
        self.invalidate(nodes);
        // What a node about to run again says is what counts.
        for (key, _) in changed {
            if self.chosen.graph(ROOT).parameter_source(key).is_some()
                && self.pending(key)
                && let Some(state) = self.params.state_mut(key)
            {
                state.error = None;
            }
        }
        self.prune_selections();
        self.schedule();
    }

    /// Gives every parameter the value it had before any was entered: its
    /// default, which it follows again, or none. Nothing stays selected.
    pub fn reset_parameters(&mut self) {
        let keys = self.chosen.graph(ROOT).parameter_keys();
        let before: Vec<_> = keys.iter().map(|&k| self.resolved(k)).collect();
        self.params.reset(self.chosen.graph(ROOT), &keys);
        self.selected.clear();
        let mut nodes = BTreeSet::new();
        for (&key, before) in keys.iter().zip(before) {
            if before != self.resolved(key) {
                nodes.extend(self.chosen.graph(ROOT).downstream_set(key));
            }
        }
        self.invalidate(nodes);
        self.schedule();
    }

    /// The selected rows of data frames.
    pub fn selected(&self) -> &[Selected] {
        &self.selected
    }

    /// Takes what callbacks of the plot of run `run` set.
    pub fn set_by_plot(&mut self, run: RunId, set: Vec<(ParamId, CellValue)>) {
        // Else the plot is of a result which is gone.
        if set.is_empty() || !self.instances.shows(run) {
            return;
        }
        let changes = set.into_iter().filter_map(|(parameter, value)| {
            // Only what there is a setter of.
            self.chosen.graph(ROOT).setting(parameter).next()?;
            let key = ParamKey::Explicit { parameter };
            let kind = self.chosen.graph(ROOT).parameter_kind(key)?;
            Some((key, select::entry(kind, self.params.limits(key), &value)))
        });
        let changes = changes.collect();
        self.set_parameters(changes);
    }

    /// Selects a row of the stored results of a node: gives the parameters
    /// upstream the values it was computed with, and those `select` maps its
    /// columns to.
    pub fn select_stored(&mut self, query: &RowQuery) {
        let node = query.table.node;
        // The rows may have changed meanwhile.
        let current = self
            .stored
            .tables()
            .get(&node)
            .is_some_and(|t| t.revision == query.run);
        if !current || !query.table.stored {
            return;
        }
        let sort = query.sort.map(|s| (s.column, s.descending));
        let Some(values) = self.stored_row(node, sort, query.position) else {
            return;
        };
        // What the choices made for the row left out is not restored: it had no say.
        let counts = |column: &str| {
            values
                .iter()
                .any(|(name, value)| name == column && !value.is_null())
        };
        let targets: Vec<_> = self
            .targets_of(&query.table)
            .into_iter()
            .filter(|(column, _)| counts(column))
            .collect();
        // Without parameters upstream there is nothing to restore.
        if targets.is_empty() {
            return;
        }
        let changes = self.entries(&targets, &values);
        let mark = Mark {
            run: query.run,
            row: None,
            values,
        };
        self.choose(query.table.clone(), mark, changes);
    }

    /// A stored result: what it is found by and the result, by the names of the
    /// columns of the database.
    fn stored_row(
        &mut self,
        node: NodeId,
        sort: Option<(usize, bool)>,
        position: u64,
    ) -> Option<Vec<(String, CellValue)>> {
        self.stored.stored_row(node, sort, position)
    }

    /// What selecting in `table` sets: by column, which for stored results is
    /// that of the database.
    fn targets_of(&self, table: &TableRef) -> Vec<(String, ParamKey)> {
        if !table.stored {
            return select::targets(self.chosen.graph(ROOT), table.node);
        }
        let Some(found) = self.stored.table(table.node) else {
            return Vec::new();
        };
        let restored = found
            .parameter_columns()
            .map(|(column, key)| (column.to_owned(), key));
        let mut targets: Vec<_> = restored.collect();
        // Mapped by name, unless a column is missing or does not fit.
        if select::problem(self.chosen.graph(ROOT), table.node, &columns_of(found)).is_none() {
            let mapped = select::targets(self.chosen.graph(ROOT), table.node);
            targets.extend(mapped.into_iter().filter_map(|(name, key)| {
                let field = found.fields.iter().find(|f| f.name == name)?;
                Some((field.column.clone(), key))
            }));
        }
        targets
    }

    /// Selects the row of `table`, as the worker answered for run `run`: `row`
    /// has the values of the mapped columns (see [`select::targets`]).
    pub fn select_row(&mut self, table: TableRef, run: RunId, row: PickedRow) {
        let targets = self.targets_of(&table);
        // The node may have been computed again meanwhile.
        let current = matches!(
            self.instances.get(table.node),
            Some(NodeState::Done { run: done, .. }) if *done == run
        );
        if !current || table.stored || targets.is_empty() || targets.len() != row.values.len() {
            return;
        }
        let columns = targets.iter().map(|(column, _)| column.clone());
        let values: Vec<_> = columns.zip(row.values).collect();
        let changes = self.entries(&targets, &values);
        let mark = Mark {
            run,
            row: Some(row.row),
            values,
        };
        self.choose(table, mark, changes);
    }

    /// What selecting these values enters.
    fn entries(
        &self,
        targets: &[(String, ParamKey)],
        values: &[(String, select::CellValue)],
    ) -> Vec<(ParamKey, Option<String>)> {
        self.params
            .entries(self.chosen.graph(ROOT), targets, values)
    }

    /// Enters `changes` and notes that `mark` of `table` was selected.
    fn choose(&mut self, table: TableRef, mark: Mark, changes: Vec<(ParamKey, Option<String>)>) {
        let keys: Vec<ParamKey> = changes.iter().map(|(key, _)| *key).collect();
        self.selected.retain(|s| s.table != table);
        self.set_parameters(changes);
        let set = self.texts(&keys);
        self.selected.push(Selected { table, mark, set });
    }

    fn texts(&self, keys: &[ParamKey]) -> Vec<(ParamKey, Option<String>)> {
        self.params.texts(keys)
    }

    /// Unsets the parameters selecting in `table` sets.
    pub fn unselect(&mut self, table: &TableRef) {
        let Some(found) = self.selected.iter().position(|s| s.table == *table) else {
            return;
        };
        let selected = self.selected.remove(found);
        let unset = selected.set.into_iter().map(|(key, _)| (key, None));
        self.set_parameters(unset.collect());
    }

    /// Drops the selections whose parameters no longer have what they set.
    fn prune_selections(&mut self) {
        let params = &self.params;
        self.selected.retain(|selected| {
            selected
                .set
                .iter()
                .all(|(key, text)| params.has_text(*key, text))
        });
    }

    /// The selected rows, to be kept across restarts.
    pub fn saved_selections(&self) -> Vec<SavedSelection> {
        let saved = |selected: &Selected| {
            let node = self.chosen.graph(ROOT).node(selected.table.node)?;
            Some(SavedSelection {
                node: node.name.clone(),
                path: selected.table.path.clone(),
                stored: selected.table.stored,
                values: selected.mark.values.clone(),
            })
        };
        self.selected.iter().filter_map(saved).collect()
    }

    /// Selects again what was selected, where the parameters still have the
    /// values it set.
    pub fn restore_selections(&mut self, saved: &[SavedSelection]) {
        if self.held {
            return;
        }
        for selection in saved {
            let mut nodes = self.chosen.graph(ROOT).nodes().iter();
            let Some(node) = nodes.find(|n| n.name == selection.node).map(|n| n.id) else {
                continue;
            };
            let table = TableRef {
                node,
                path: selection.path.clone(),
                stored: selection.stored,
            };
            let targets = self.targets_of(&table);
            if targets.is_empty() || self.selected.iter().any(|s| s.table == table) {
                continue;
            }
            let set = self.entries(&targets, &selection.values);
            if set.len() != targets.len() {
                continue;
            }
            // Of a run there never was: the row is looked for.
            let mark = Mark {
                run: 0,
                row: None,
                values: selection.values.clone(),
            };
            self.selected.push(Selected { table, mark, set });
        }
        self.prune_selections();
    }

    /// What to say about results nothing can be selected in, by node.
    pub fn selection_warnings(&self) -> BTreeMap<NodeId, String> {
        let stored = self.stored.tables().iter().filter_map(|(&node, table)| {
            let columns = &table.info.as_ref().ok()?.columns;
            Some((
                node,
                select::stored_problem(self.chosen.graph(ROOT), node, columns)?,
            ))
        });
        let warning = |(node, state): (NodeId, &NodeState)| {
            let NodeState::Done { output, .. } = state else {
                return None;
            };
            let columns = &output.table.as_ref()?.columns;
            let problem = select::problem(self.chosen.graph(ROOT), node, columns)?;
            Some((node, problem))
        };
        let shown = self.instances.iter().filter_map(warning);
        stored.chain(shown).collect()
    }

    /// Draws figures in dark or light colors from now on, computing those drawn in
    /// the other ones again, and what depends on them.
    pub fn set_dark(&mut self, dark: bool) {
        if std::mem::replace(&mut self.dark, dark) == dark || self.broken.is_some() {
            return;
        }
        let mut nodes = BTreeSet::new();
        for (node, state) in self.instances.iter() {
            let displayed = self.displays().get(&node).is_some_and(|d| d.shown.figures);
            if self.owns(node)
                && (displayed || matches!(state, NodeState::Done { output, .. } if output.figures))
            {
                nodes.insert(node);
                nodes.extend(self.chosen.graph(ROOT).downstream_nodes(node));
            }
        }
        self.invalidate(nodes);
        self.schedule();
    }

    /// Has a [`Place::Server`] engine compute the browser nodes itself from now
    /// on, or leave them to browsers (as at first).
    pub fn set_without_browsers(&mut self, without: bool) {
        if self.place != Place::Server || self.without_browsers == without {
            return;
        }
        let browser: BTreeSet<NodeId> = self
            .graph
            .nodes()
            .iter()
            .filter(|n| n.browser)
            .map(|n| n.id)
            .collect();
        if without {
            self.without_browsers = true;
            for &node in &browser {
                self.instances.set(node, NodeState::Waiting);
            }
        } else {
            // They are computed anew in the other place, also later again.
            let dropped = self.drop_memory(browser.clone());
            // While they are still owned: results are forgotten, runs are stale.
            self.invalidate(browser);
            self.forget_unused(dropped);
            self.without_browsers = false;
        }
        self.schedule();
    }

    /// Drops the results of `nodes`, so that they are computed again.
    fn invalidate(&mut self, nodes: BTreeSet<NodeId>) {
        let mut forget = Vec::new();
        for node in nodes {
            self.demand.unwant(node);
            if !self.owns(node) {
                continue;
            }
            self.warnings.remove(&node);
            self.stored.forget_miss(node);
            match self.instances.take(node) {
                NodeState::Running { run } => {
                    self.runs.make_stale(run);
                    self.ask_to_stop(run);
                }
                NodeState::Done { run, .. } => forget.push(run),
                _ => {}
            }
        }
        self.forget_unused(forget);
    }

    /// Has the worker drop those of `runs` which are neither shown nor stored.
    fn forget_unused(&mut self, mut runs: Vec<RunId>) {
        runs.sort_unstable();
        runs.dedup();
        runs.retain(|&run| !self.instances.shows(run) && !self.memory.holds(run));
        if !runs.is_empty() {
            self.requests.push(Request::Forget { runs });
        }
    }

    /// Drops all that is kept in memory of `nodes`; returns the runs of it.
    fn drop_memory(&mut self, nodes: BTreeSet<NodeId>) -> Vec<RunId> {
        self.memory.drop_nodes(&nodes)
    }

    /// Has `nodes` compute their current values without looking at what is
    /// stored for them, and replace that. Returns the runs no longer stored.
    fn redo(&mut self, nodes: &BTreeSet<NodeId>) -> Vec<RunId> {
        let mut dropped = Vec::new();
        for &node in nodes {
            self.runs.discard_of(node);
            let Some(key) = self.key(node) else {
                continue;
            };
            dropped.extend(self.memory.redo(node, key));
        }
        dropped
    }

    /// What the result of `node` is stored by for the current values; `None` if
    /// it keeps none, or a value is missing.
    fn key(&self, node: NodeId) -> Option<Key> {
        self.identify(node).1
    }

    /// What the root resolves `node` to for the current values, and what its
    /// result is stored by: `None` if it keeps none, or something is missing.
    ///
    /// A node waiting for a decision has a key already, of the values so far: a
    /// result kept by it is one whose choice added nothing (the key of a result
    /// has the parameter set of the branches it was computed with), which the
    /// same values chose again. So it may be found (see [`Self::found`]).
    fn identify(&self, node: NodeId) -> (Resolved, Option<Key>) {
        let graph = self.chosen.graph(ROOT);
        let debug = self.is_debugged(node);
        let Some(mut key) = Key::of(graph, node, |param| self.resolved(param)) else {
            let missing = Key::missing(graph, node, |param| self.resolved(param));
            return (Resolved::Missing(missing), None);
        };
        let mut complete = true;
        for queried in graph.history_set(node) {
            match self.stored.digest(queried) {
                Some(digest) => key.data.push((DataSource::Query(queried), digest.clone())),
                None => complete = false,
            }
        }
        for (of, all) in graph.table_set(node) {
            // A browser does not have them.
            if self.place == Place::Browser {
                complete = false;
                continue;
            }
            match self.annotation_data(of, all) {
                Ok(Some((data, _))) => {
                    let source = DataSource::Table { table: of, all };
                    key.data.push((source, database::digest(&data)));
                }
                _ => complete = false,
            }
        }
        // What a run displays is only there if the function is called.
        let kept = self.graph.node(node).is_some_and(|n| n.storage.any()) && !debug;
        let stored = (kept && complete).then(|| key.clone());
        if let Some(decider) = self.deciding(node) {
            return (Resolved::Deciding(decider), stored);
        }
        let instance = Instance { node, key, debug };
        (Resolved::Is(instance), stored)
    }

    /// Resolves `node` for the current values; returns what its result is
    /// stored by, as [`Self::key`]. Only done while its state is not settled,
    /// or is replaced: a result stays with the instance it is of, even as the
    /// values change, until it is dropped (see [`Self::invalidate`]).
    fn resolve(&mut self, node: NodeId) -> Option<Key> {
        let (resolved, key) = self.identify(node);
        self.instances.resolve(node, resolved);
        key
    }

    /// A result of `node` kept by `key` is found: that is the instance it is,
    /// also if it waited for a decision (see [`Self::identify`]).
    fn found(&mut self, node: NodeId, key: &Key) {
        if let Some(Resolved::Deciding(_)) = self.instances.resolved(node) {
            let instance = Instance {
                node,
                key: key.clone(),
                debug: false,
            };
            self.instances.resolve(node, Resolved::Is(instance));
        }
    }

    /// `node` and everything depending on it.
    fn with_downstream(&self, node: NodeId) -> BTreeSet<NodeId> {
        let mut nodes = self.chosen.graph(ROOT).downstream_nodes(node);
        nodes.insert(node);
        nodes
    }

    /// Computes `node` and everything downstream of it again, replacing what is
    /// stored for the current values.
    pub fn recompute(&mut self, node: NodeId) {
        if node.0 >= self.instances.len() {
            return;
        }
        let nodes = self.with_downstream(node);
        // A browser keeps the counts of the server.
        if self.place != Place::Browser {
            for &node in &nodes {
                *self.flushes.recomputed.entry(node).or_default() += 1;
            }
        }
        let owned: BTreeSet<NodeId> = nodes.into_iter().filter(|&n| self.owns(n)).collect();
        // Others may have written to the database meanwhile.
        let queried = owned
            .iter()
            .flat_map(|&n| self.chosen.graph(ROOT).history_set(n));
        let queried: BTreeSet<NodeId> = queried.collect();
        for &node in owned.union(&queried) {
            self.refresh(node);
        }
        // What is there of a lazy node is to be there again.
        let had = matches!(
            self.instances.state(node),
            NodeState::Done { .. } | NodeState::Running { .. } | NodeState::Failed { .. }
        );
        let dropped = self.redo(&owned);
        self.invalidate(owned);
        if had && self.chosen.graph(ROOT).on_demand(node) {
            self.demand.want(node);
        }
        self.forget_unused(dropped);
        self.schedule();
    }

    /// Removes everything stored of `node` and what is downstream of it. What is
    /// shown stays, but for nodes whose table no longer fitted: they are computed
    /// again, as they keep their results now.
    pub fn clear_results(&mut self, node: NodeId) {
        if node.0 >= self.instances.len() {
            return;
        }
        let nodes = self.with_downstream(node);
        let mut replaced = BTreeSet::new();
        for &node in &nodes {
            *self.flushes.cleared.entry(node).or_default() += 1;
            let Some(cleared) = self.stored.clear_node(node) else {
                continue;
            };
            match cleared {
                Cleared::Emptied => {}
                Cleared::Replaced => {
                    replaced.insert(node);
                }
                Cleared::Failed(warning) => {
                    self.warnings.insert(node, warning);
                }
            }
            self.refresh(node);
        }
        let mut dropped = self.drop_memory(nodes);
        replaced.retain(|&n| self.owns(n));
        let wanted: Vec<NodeId> = replaced
            .iter()
            .copied()
            .filter(|&n| {
                self.chosen.graph(ROOT).on_demand(n)
                    && matches!(
                        self.instances.state(n),
                        NodeState::Done { .. }
                            | NodeState::Running { .. }
                            | NodeState::Failed { .. }
                    )
            })
            .collect();
        dropped.extend(self.redo(&replaced));
        self.invalidate(replaced);
        // What is there of a lazy node is to be there again.
        for node in wanted {
            self.demand.want(node);
        }
        self.forget_unused(dropped);
        // What queries something cleared runs again.
        self.schedule();
    }

    /// See [`Flushes`].
    pub fn flushes(&self) -> &Flushes {
        &self.flushes
    }

    /// A run succeeded.
    pub fn done(&mut self, run: RunId, mut output: Output) {
        let value = output.value.take();
        let Some(active) = self.runs.remove(run) else {
            self.requests.push(Request::Forget { runs: vec![run] });
            self.schedule();
            return;
        };
        let mut unused = vec![run];
        // Also that of a stale run, for the values it ran with.
        let (dropped, warning) = self.store(&active, &output, value);
        unused.extend(dropped);
        // Figures drawn before the colors changed are drawn again.
        let drawn = output.figures
            || self
                .displays()
                .get(&active.node)
                .is_some_and(|d| d.of == run && d.shown.figures);
        let outdated = drawn && active.dark != self.dark;
        if !active.stale {
            if let Some(warning) = warning {
                self.warnings.insert(active.node, warning);
            }
            let state = if outdated {
                NodeState::Waiting
            } else {
                let origin = if active.loading {
                    Origin::Database
                } else {
                    Origin::Computed
                };
                NodeState::Done {
                    run,
                    output,
                    origin,
                }
            };
            self.instances.set_of(&active.instance, state);
            self.apply(active.node);
        }
        self.end(active, Outcome::Done);
        self.forget_unused(unused);
        self.schedule();
    }

    /// Keeps a result if its node wants that. Returns the runs no longer kept in
    /// memory, and why the database did not take it, if it should have.
    fn store(
        &mut self,
        active: &Active,
        output: &Output,
        value: Option<Written>,
    ) -> (Vec<RunId>, Option<String>) {
        let Some(key) = active.key.clone().filter(|_| !active.discard) else {
            // What was loaded stays where it is.
            if !active.loading {
                self.stored.discard(active.node, value);
            }
            return (Vec::new(), None);
        };
        let node = active.node;
        self.memory.is_done(node, &key);
        // What was loaded is there already.
        let warning = if active.loading {
            None
        } else {
            self.save(active.run, node, &key, output.mismatch, value)
        };
        let storage = &self.chosen.graph(ROOT).nodes()[node.0].storage;
        if !storage.cache {
            return (Vec::new(), warning);
        }
        let entry = Entry {
            run: active.run,
            output: output.clone(),
            warning: warning.clone(),
        };
        let dropped = self
            .memory
            .insert(node, key, active.dark, entry, storage.cache_size);
        (dropped, warning)
    }

    /// Stores the result of a run in the database; why not, if it should have.
    fn save(
        &mut self,
        run: RunId,
        node: NodeId,
        key: &Key,
        mismatch: bool,
        value: Option<Written>,
    ) -> Option<String> {
        let (warning, saved) = self.stored.save(run, node, key, mismatch, value);
        if saved {
            self.refresh(node);
        }
        warning
    }

    /// What the database has for the current values of `node`, as the worker takes
    /// it; each key is only asked for once.
    fn load(&mut self, node: NodeId, key: &Key) -> Option<Written> {
        let (value, warning) = self.stored.load(node, key);
        if let Some(warning) = warning {
            self.warnings.insert(node, warning);
        }
        value
    }

    /// A run raised an exception.
    pub fn failed(&mut self, run: RunId, failure: Failure) {
        if let Some(active) = self.runs.remove(run) {
            self.end(
                active.clone(),
                Outcome::Failed {
                    message: failure.message.clone(),
                    details: failure.details.clone(),
                },
            );
            if active.stale {
                self.schedule();
                return;
            }
            match active.key.filter(|_| active.loading) {
                // What is stored cannot be used: the node computes it instead,
                // which replaces it.
                Some(key) => {
                    let warning = format!("cannot load the stored result: {}", failure.message);
                    self.warnings.insert(active.node, warning);
                    self.stored.miss(active.node, key);
                    self.instances.set_of(&active.instance, NodeState::Waiting);
                }
                None => {
                    let failed = NodeState::Failed { failure };
                    self.instances.set_of(&active.instance, failed);
                }
            }
        }
        self.schedule();
    }

    /// The worker is gone: running nodes fail, as will any run from now on.
    pub fn worker_lost(&mut self, failure: Failure) {
        for active in self.runs.take_all() {
            let outcome = Outcome::Failed {
                message: failure.message.clone(),
                details: failure.details.clone(),
            };
            self.end(active, outcome);
        }
        self.requests.clear();
        // And with it what it kept.
        self.memory.drop_all();
        self.stored.forget_misses();
        for i in 0..self.instances.len() {
            let node = NodeId(i);
            if self.owns(node) && matches!(self.instances.state(node), NodeState::Running { .. }) {
                let failure = failure.clone();
                self.instances.set(node, NodeState::Failed { failure });
            }
        }
        self.broken = Some(failure);
        self.schedule();
    }

    /// Whether the state of a node stays until something changes it.
    fn is_settled(&self, id: NodeId) -> bool {
        let state = self.instances.state(id);
        matches!(
            state,
            NodeState::Running { .. } | NodeState::Done { .. } | NodeState::Failed { .. }
        ) || *state == (NodeState::Cancelled { node: id })
    }

    /// Brings every node that is not running or finished up to date, starting runs
    /// for those that are ready.
    fn schedule(&mut self) {
        self.use_branches();
        let graph = self.chosen.graph(ROOT).clone();
        let order = graph.topological_order();
        // What is stored needs nothing upstream, which decides what lazy nodes
        // are needed.
        if self.chosen.graph(ROOT).has_lazy() {
            for &id in order {
                if !self.owns(id) || self.is_settled(id) {
                    continue;
                }
                if let Some(key) = self.resolve(id)
                    && let Some(state) = self.stored(id, &key)
                {
                    self.instances.set(id, state);
                    self.apply(id);
                }
            }
        }
        let needed = self.needed(order);
        for &id in order {
            if !self.owns(id) {
                if self.place == Place::Server {
                    self.resolve(id);
                    self.instances.set(id, NodeState::Browser);
                }
                continue;
            }
            if self.is_settled(id) {
                continue;
            }
            let key = self.resolve(id);
            let state = self.next_state(id, needed[id.0], key);
            self.instances.set(id, state);
            // A kept result of a node defining a parameter.
            self.apply(id);
        }
    }

    /// Puts in use the branches which the values of the conditions of conditional
    /// bindings choose. What follows from the edges comes with them: which
    /// parameters affect a node, and what a node waits for.
    ///
    /// So are the optional parameters whose nodes returned `None`
    /// ([`crate::graph::Parameter::unused`]): the inputs bound to one coming
    /// into use or out of it are given something else, so they are computed
    /// again.
    fn use_branches(&mut self) {
        let choice = self.choice();
        let before = self.chosen.graph(ROOT).clone();
        if !self.chosen.choose(&self.graph, ROOT, choice) {
            return;
        }
        let after = self.chosen.graph(ROOT);
        let changed = before
            .parameters()
            .iter()
            .zip(after.parameters())
            .filter(|(old, new)| old.unused != new.unused);
        let mut nodes = BTreeSet::new();
        for (_, parameter) in changed {
            let key = ParamKey::Explicit {
                parameter: parameter.id,
            };
            nodes.extend(before.downstream_set(key));
            nodes.extend(after.downstream_set(key));
        }
        if !nodes.is_empty() {
            self.invalidate(nodes);
        }
    }

    /// What the root context chooses: the branches the values of the conditions
    /// choose, those which are parameters by its values and the others by the
    /// results which decide, once they are there; and which optional parameters
    /// are not used.
    fn choice(&self) -> Choice {
        let branch = |(node, input, conditional): (NodeId, usize, &Conditional)| {
            let value = match (conditional.condition_key(node, input), conditional.by_node) {
                (Some(key), _) => self.resolved(key),
                (None, Some(decider)) => self.decision(decider),
                (None, None) => None,
            };
            value.and_then(|value| conditional.branch_for(&value))
        };
        Choice::new(&self.graph, branch, self.params.unused())
    }

    /// The node whose result decides a conditional binding of `node`, if one
    /// is not there yet: what `node` is computed with is not known before.
    fn deciding(&self, node: NodeId) -> Option<NodeId> {
        let inputs = &self.graph.node(node)?.inputs;
        inputs
            .iter()
            .enumerate()
            .find_map(|(i, input)| match &input.binding {
                Binding::Conditional(conditional)
                    if conditional.condition_key(node, i).is_none() =>
                {
                    let decider = conditional.by_node?;
                    let done = matches!(self.instances.get(decider), Some(NodeState::Done { .. }));
                    (!done).then_some(decider)
                }
                _ => None,
            })
    }

    /// The label of the branch the result of `node` chooses, once it has one.
    fn decision(&self, node: NodeId) -> Option<String> {
        match self.instances.get(node)? {
            NodeState::Done { output, .. } => output.decision.clone(),
            _ => None,
        }
    }

    /// What is stored for the current values of `id`, which can be shown without
    /// waiting for the nodes upstream.
    fn stored(&mut self, id: NodeId, key: &Key) -> Option<NodeState> {
        let held = self.held && !self.chosen.graph(ROOT).parameter_set(id).is_empty();
        if held || self.broken.is_some() || self.memory.is_fresh(id, key) {
            return None;
        }
        if let Some(entry) = self.memory.get(id, key, self.dark) {
            if let Some(warning) = entry.warning {
                self.warnings.insert(id, warning);
            }
            self.found(id, key);
            return Some(NodeState::Done {
                run: entry.run,
                output: entry.output,
                origin: Origin::Cache,
            });
        }
        // The worker is given it, which is not worth listing as running.
        let value = self.load(id, key)?;
        self.found(id, key);
        // Resolved just before, and found.
        let instance = self.instances.instance(id).expect("an instance").clone();
        let data = self.data();
        let run = self.start(instance, Some(key.clone()), true);
        self.requests.push(Request::Load {
            run,
            node: id.0,
            value,
            data,
        });
        Some(NodeState::Running { run })
    }

    /// The data storage, as the worker is told.
    fn data(&self) -> Option<String> {
        self.stored.data()
    }

    /// Where the worker is to write the result of `node` for `key`, if it is to.
    fn store_to(&self, node: NodeId, key: Option<&Key>) -> Option<StoreTo> {
        self.stored.store_to(node, key)
    }

    /// Notes a run which is about to be requested.
    fn start(&mut self, instance: Instance, key: Option<Key>, loading: bool) -> RunId {
        let node = instance.node;
        let debugged = !loading && self.is_debugged(node);
        let (name, params) = if loading {
            Default::default()
        } else {
            let name = self.chosen.graph(ROOT).nodes()[node.0].name.clone();
            (name, self.run_params(node))
        };
        self.runs
            .start(instance, key, loading, self.dark, debugged, name, params)
    }

    /// What the parameters upstream of `node` are.
    pub fn run_params(&self, node: NodeId) -> Vec<RunParam> {
        self.params.run_params(self.chosen.graph(ROOT), node)
    }

    /// The result of node `from`, or what keeps a node from using it.
    fn result_of(&self, from: NodeId) -> Result<RunId, Wait> {
        match self.instances.state(from) {
            NodeState::Done { run, .. } => Ok(*run),
            NodeState::Waiting => Err(Wait::Waiting),
            // An idle one is needed by now, if the node using it is.
            NodeState::Pending | NodeState::Running { .. } | NodeState::Idle => Err(Wait::Pending),
            NodeState::Failed { .. } => Err(Wait::Failed(from)),
            NodeState::UpstreamFailed { node } => Err(Wait::Failed(*node)),
            NodeState::Cancelled { node } => Err(Wait::Cancelled(*node)),
            NodeState::Blocked { node, run } => Err(Wait::Blocked(*node, *run)),
            // A server node cannot be bound to a browser node.
            NodeState::Browser => Err(Wait::Waiting),
        }
    }

    /// What a function gets for a parameter, or what keeps a node from having it.
    fn value_of(&self, key: ParamKey) -> Result<String, Vec<Wait>> {
        if let Some(source) = self.chosen.graph(ROOT).parameter_source(key)
            && self.pending(key)
        {
            let mut waits = Vec::new();
            // A value the user took away is missing whatever the node says.
            let unset = |s: &ParamState| s.entered && s.text.is_none();
            if self.params.state(key).is_some_and(unset) {
                waits.push(Wait::Waiting);
            }
            waits.push(match self.instances.state(source) {
                NodeState::Pending | NodeState::Running { .. } => Wait::Pending,
                NodeState::Failed { .. } => Wait::Failed(source),
                NodeState::UpstreamFailed { node } => Wait::Failed(*node),
                NodeState::Cancelled { node } => Wait::Cancelled(*node),
                NodeState::Blocked { node, run } => Wait::Blocked(*node, *run),
                _ => Wait::Waiting,
            });
            return Err(waits);
        }
        self.resolved(key).ok_or_else(|| vec![Wait::Waiting])
    }

    /// What input `input` of `id`, bound by `conditional`, is for now.
    fn branch(&self, id: NodeId, input: usize, conditional: &Conditional) -> Feed {
        let key = conditional.condition_key(id, input);
        // What says it, for telling the user.
        let (value, by) = match (key, conditional.by_node) {
            (Some(key), _) => {
                if self.chosen.graph(ROOT).parameter_kind(key).is_none() {
                    return Feed::Held(vec![Wait::Waiting]);
                }
                match self.value_of(key) {
                    Ok(value) => (value, self.chosen.graph(ROOT).parameter_label(key)),
                    Err(waits) => return Feed::Held(waits),
                }
            }
            (None, Some(decider)) => {
                if let Err(wait) = self.result_of(decider) {
                    return Feed::Held(vec![wait]);
                }
                let name = self.chosen.graph(ROOT).nodes()[decider.0].name.clone();
                match self.instances.state(decider) {
                    NodeState::Done { output, .. } => match &output.decision {
                        Some(label) => (label.clone(), name),
                        // What the node returned, which none of the branches is for.
                        None => (output.text.clone(), name),
                    },
                    _ => return Feed::Held(vec![Wait::Waiting]),
                }
            }
            (None, None) => return Feed::Held(vec![Wait::Waiting]),
        };
        let found = conditional.branch_for(&value);
        match found.and_then(|b| Some((b, conditional.branches.get(b)?))) {
            Some((b, branch)) => match branch.source {
                BranchSource::Node { node } => Feed::Binding(Binding::Node { node }),
                // Also a parameter its node said is not used: nothing then.
                BranchSource::Parameter { parameter } => self
                    .unused(parameter)
                    .unwrap_or(Feed::Binding(Binding::Parameter { parameter })),
                BranchSource::Constant => Feed::Constant(b),
            },
            None if conditional.optional => Feed::Absent,
            None => {
                let node = &self.chosen.graph(ROOT).nodes()[id.0];
                let name = &node.inputs[input].name;
                Feed::Missing(format!(
                    "`{}.{name}` has no source when `{by}` is `{value}`",
                    node.name
                ))
            }
        }
    }

    /// What an input bound to `parameter` is, if its node returned `None` for it
    /// ([`crate::graph::Parameter::unused`]): nothing, as an input whose
    /// conditional binding chose nothing, once the node is done.
    fn unused(&self, parameter: ParamId) -> Option<Feed> {
        let key = ParamKey::Explicit { parameter };
        self.chosen.graph(ROOT).unused_parameter(key)?;
        Some(match self.value_of(key) {
            Err(waits) if self.pending(key) => Feed::Held(waits),
            _ => Feed::Absent,
        })
    }

    /// The state `id` has now, with `key` what its result is kept by (see
    /// [`Self::resolve`]), starting its run if it is ready.
    fn next_state(&mut self, id: NodeId, needed: bool, key: Option<Key>) -> NodeState {
        if let Some(key) = &key
            && let Some(state) = self.stored(id, key)
        {
            return state;
        }
        let node = &self.chosen.graph(ROOT).nodes()[id.0];
        let mut args = Vec::new();
        let mut waiting = false;
        let mut pending = false;
        let mut failed = None;
        let mut cancelled = None;
        let mut blocked = None;
        let mut unavailable = None;
        macro_rules! hold {
            ($wait:expr) => {
                match $wait {
                    Wait::Waiting => waiting = true,
                    Wait::Pending => pending = true,
                    Wait::Failed(node) => failed = Some(node),
                    Wait::Cancelled(node) => cancelled = Some(node),
                    Wait::Blocked(node, run) => blocked = Some((node, run)),
                }
            };
        }
        for (i, input) in node.inputs.iter().enumerate() {
            // A conditional binding is what its branch in use is, once the value
            // of its condition is known.
            let chosen;
            let resolved = match &input.binding {
                Binding::Conditional(conditional) => Some(self.branch(id, i, conditional)),
                // As one whose conditional chose nothing.
                Binding::Parameter { parameter } => self.unused(*parameter),
                _ => None,
            };
            let binding = match resolved {
                Some(resolved) => match resolved {
                    Feed::Binding(binding) => {
                        chosen = binding;
                        &chosen
                    }
                    Feed::Constant(index) => {
                        args.push(Arg::Constant {
                            name: input.name.clone(),
                            index: u32::try_from(index).unwrap_or(u32::MAX),
                        });
                        continue;
                    }
                    Feed::Absent => {
                        args.push(Arg::Absent {
                            name: input.name.clone(),
                        });
                        continue;
                    }
                    Feed::Missing(why) => {
                        unavailable = Some(why);
                        continue;
                    }
                    Feed::Held(waits) => {
                        for wait in waits {
                            hold!(wait);
                        }
                        continue;
                    }
                },
                None => &input.binding,
            };
            if let Binding::Query {
                node: from,
                what: Query::History,
            } = *binding
            {
                match self.stored.query_data(from) {
                    Some(Ok(data)) => args.push(Arg::History {
                        name: input.name.clone(),
                        data: data.clone(),
                    }),
                    other => {
                        let why = match other {
                            Some(Err(why)) => why.as_str(),
                            _ => "there is no database",
                        };
                        let name = &self.chosen.graph(ROOT).nodes()[from.0].name;
                        unavailable = Some(format!("cannot query `{name}`: {why}"));
                    }
                }
                continue;
            }
            if let Binding::Table { table, all } = *binding {
                let key = match all {
                    true => Default::default(),
                    false => self.chosen.graph(ROOT).table_key(table),
                };
                for key in key {
                    if self.chosen.graph(ROOT).parameter_kind(key).is_none()
                        || (self.resolved(key).is_some() && !self.pending(key))
                    {
                        continue;
                    }
                    let source = self.chosen.graph(ROOT).parameter_source(key);
                    match source.map(|s| self.instances.state(s)) {
                        Some(NodeState::Pending | NodeState::Running { .. }) => pending = true,
                        _ => waiting = true,
                    }
                }
                match self.annotation_data(table, all) {
                    Ok(Some((data, found))) => args.push(Arg::Annotations {
                        name: input.name.clone(),
                        form: match (input.ty == DATAFRAME, found.many, found.batch) {
                            (true, ..) => AnnotationForm::Frame,
                            (false, false, _) => AnnotationForm::One,
                            (false, true, false) => AnnotationForm::List,
                            (false, true, true) => AnnotationForm::Nested,
                        },
                        data,
                    }),
                    // A missing value, which is waited for above.
                    Ok(None) => {}
                    Err(why) => {
                        let name = self
                            .chosen
                            .graph(ROOT)
                            .table(table)
                            .map_or("", |t| t.name.as_str());
                        unavailable = Some(format!("cannot read the records of `{name}`: {why}"));
                    }
                }
                continue;
            }
            if let Binding::Setter { parameter } = *binding {
                if let Some(p) = self.chosen.graph(ROOT).parameter(parameter) {
                    args.push(Arg::Setter {
                        name: input.name.clone(),
                        parameter,
                        ty: p.ty.clone(),
                        choices: p.choices.clone(),
                    });
                }
                continue;
            }
            if matches!(binding, Binding::Progress) {
                args.push(Arg::Progress {
                    name: input.name.clone(),
                });
                continue;
            }
            if matches!(binding, Binding::Cancel) {
                args.push(Arg::Cancel {
                    name: input.name.clone(),
                });
                continue;
            }
            if matches!(binding, Binding::Run) {
                args.push(Arg::Run {
                    name: input.name.clone(),
                });
                continue;
            }
            if let Binding::Node { node: from } = *binding {
                match self.result_of(from) {
                    Ok(run) => args.push(Arg::Result {
                        name: input.name.clone(),
                        run,
                    }),
                    Err(wait) => hold!(wait),
                }
                continue;
            }
            let key = match *binding {
                Binding::Parameter { parameter } => ParamKey::Explicit { parameter },
                Binding::Implicit => ParamKey::Implicit { node: id, input: i },
                _ => continue,
            };
            let ty = self.chosen.graph(ROOT).parameter_type(key);
            let Some(kind) = self.chosen.graph(ROOT).parameter_kind(key) else {
                // It cannot be filled; Python's defaults may still do.
                let all_default = self.graph.parameter_inputs(key).all(|(n, i)| {
                    self.chosen.graph(ROOT).nodes()[n.0].inputs[i]
                        .default
                        .is_some()
                });
                waiting |= !all_default;
                continue;
            };
            let text = match self.value_of(key) {
                Ok(text) => text,
                Err(waits) => {
                    for wait in waits {
                        hold!(wait);
                    }
                    continue;
                }
            };
            let name = input.name.clone();
            match kind {
                Kind::Value(_) => args.push(Arg::Value {
                    name,
                    ty: ty.to_owned(),
                    text,
                }),
                Kind::Choice(choices) => match choices.indices(&text) {
                    Some(indices) => args.push(Arg::Choice {
                        name,
                        indices,
                        multiple: choices.multiple,
                    }),
                    None => waiting = true,
                },
            }
        }
        // A missing value comes first: filling it in is up to the user.
        if waiting {
            NodeState::Waiting
        } else if let Some(node) = failed {
            NodeState::UpstreamFailed { node }
        } else if let Some(node) = cancelled {
            NodeState::Cancelled { node }
        } else if let Some((node, run)) = blocked {
            NodeState::Blocked { node, run }
        } else if !needed {
            NodeState::Idle
        } else if pending {
            NodeState::Pending
        } else if let Some(failure) = &self.broken {
            NodeState::Failed {
                failure: failure.clone(),
            }
        } else if let Some(message) = unavailable {
            NodeState::Failed {
                failure: Failure {
                    details: message.clone(),
                    message,
                },
            }
        } else if self.held && !self.chosen.graph(ROOT).parameter_set(id).is_empty() {
            NodeState::Pending
        } else if node.confirm && self.confirmed != Some(id) {
            let run = match *self.instances.state(id) {
                NodeState::Blocked { node, run } if node == id => run,
                _ => self.runs.reserve(),
            };
            NodeState::Blocked { node: id, run }
        } else if let Some(instance) = self.instances.instance(id).cloned() {
            let store = self.store_to(id, key.as_ref());
            let run = self.start(instance, key, false);
            let debug = self.runs.get(run).and_then(|a| a.debug);
            self.requests.push(Request::Run {
                run,
                node: id.0,
                args,
                dark: self.dark,
                store,
                debug,
            });
            NodeState::Running { run }
        } else {
            // What has all its values and decisions is an instance.
            debug_assert!(false, "a node ready to run is an instance");
            NodeState::Waiting
        }
    }
}

impl Engine {
    /// Gives where recent values are kept, of the graph which is about to be set.
    pub fn set_recent_values(&mut self, store: Option<Box<dyn RecentValues>>) {
        self.params.set_store(store);
    }

    /// Removes a value from the recent ones of a parameter.
    pub fn forget_recent(&mut self, key: ParamKey, value: &str) {
        self.params
            .forget_recent(self.chosen.graph(ROOT), key, value);
    }

    /// Notes the value entered for a parameter as used, if it is one which can be.
    fn remember(&mut self, key: ParamKey) {
        // What it is like may be about to change: not known to be usable.
        let pending = self.pending(key);
        self.params.remember(self.chosen.graph(ROOT), key, pending);
    }
}

#[cfg(test)]
mod tests;
