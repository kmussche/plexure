//! Decides what to compute. The [`Engine`] holds the graph, the values given to its
//! parameters and the state of every node. It runs nothing itself: it emits
//! [`Request`]s for a worker and is told the outcomes, so it needs no Python, threads
//! or clock.

use crate::cache::DataSource;
use crate::cache::{Cache, Entry, Key};
use crate::database::{self, Database, ResultType, Stored};
use crate::graph::Query;
use crate::graph::{
    Binding, BranchSource, Conditional, EdgeKind, Graph, MetadataId, NodeId, ParamId, ParamKey,
    Vertex,
};
use crate::history::{Outcome, RunParam};
use crate::progress::Tracker;
use crate::protocol::{
    AnnotationForm, Arg, Displayed, Failure, Output, QueryData, Request, RunId, StoreTo, Written,
};
use crate::table::DATAFRAME;

mod annotating;
mod remembering;
use crate::recent::RecentValues;
use crate::saved::SavedValue;
use crate::select::{
    self, CellValue, Mark, PickedRow, RowQuery, SavedSelection, Selected, TableRef,
};
use crate::state::StoredTable;
use crate::table::{Column, MAX_PAGE, Page, PageQuery, Rows, TableInfo};
use crate::value::{Kind, Limits, ValueType};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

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

/// What a conditional binding is for now.
enum Resolved {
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

/// A run that has not finished yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Active {
    pub run: RunId,
    pub node: NodeId,
    /// Its result will be discarded.
    pub stale: bool,
    /// It draws figures in dark colors.
    pub dark: bool,
    /// What its result is stored by, if the node keeps results.
    key: Option<Key>,
    /// Its result is not to be stored, as one computed later replaces it.
    discard: bool,
    /// It only takes the result from the database.
    loading: bool,
    /// What the worker keeps what it displays as, if that is kept.
    debug: Option<RunId>,
    /// It was asked to stop.
    pub cancelling: bool,
    /// What it said about how far it is.
    pub progress: Option<Tracker>,
    /// The name of the node and the parameters upstream of it when it started;
    /// empty for what is only loaded.
    name: String,
    pub params: Vec<RunParam>,
    /// The worker it runs in is being given up.
    ending: bool,
}

/// A run which has ended, as [`Engine::take_ended`] tells.
#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    pub run: RunId,
    pub node: String,
    pub params: Vec<RunParam>,
    pub outcome: Outcome,
}

#[derive(Debug, Default)]
pub struct Engine {
    place: Place,
    graph: Graph,
    params: BTreeMap<ParamKey, ParamState>,
    /// See [`Param::limits`]; those without any are not there.
    limits: BTreeMap<ParamKey, Limits>,
    /// See [`Param::recent`], by what identifies parameters across reloads.
    recent: BTreeMap<(String, String), Vec<String>>,
    recent_store: Option<Box<dyn RecentValues>>,
    nodes: Vec<NodeState>,
    /// The selected rows of data frames.
    selected: Vec<Selected>,
    /// Unfinished runs, by id.
    active: BTreeMap<RunId, Active>,
    next_run: RunId,
    /// The names of the nodes whose results are in view, for the lazy ones.
    demanded: BTreeSet<String>,
    /// Lazy nodes asked to be computed once, until their inputs change.
    wanted: BTreeSet<NodeId>,
    /// The names of the nodes whose displays are kept. Their results are neither
    /// cached nor stored, as what a run displays is only there if it runs.
    debug: BTreeSet<String>,
    /// What those have displayed, by node.
    displays: BTreeMap<NodeId, Display>,
    /// The node whose call was just confirmed.
    confirmed: Option<NodeId>,
    requests: Vec<Request>,
    ended: Vec<Ended>,
    /// Set when there is no worker to run anything: the reason.
    broken: Option<Failure>,
    /// Nodes with parameters are not run yet.
    held: bool,
    /// Figures are drawn in dark colors.
    dark: bool,
    /// A [`Place::Server`] engine computes the browser nodes too, as browsers are
    /// not to.
    without_browsers: bool,
    /// The results kept of nodes with `cache`.
    memory: BTreeMap<NodeId, Cache>,
    /// Keys of nodes whose stored results are not to be used, as they are being
    /// computed again.
    fresh: BTreeMap<NodeId, Key>,
    flushes: Flushes,
    database: Option<Database>,
    /// Keys the database had nothing for.
    missed: BTreeMap<NodeId, Key>,
    /// The runs whose results the database has, of those stored by this engine.
    saved: HashMap<(NodeId, Key), RunId>,
    /// About the results of nodes and the database.
    warnings: BTreeMap<NodeId, String>,
    /// What the database has of the nodes whose results can be seen as a table.
    tables: BTreeMap<NodeId, StoredTable>,
    /// What queries of a node get, or why nothing.
    queries: BTreeMap<NodeId, Result<QueryData, String>>,
    /// Digests of those, see [`Key::data`].
    digests: BTreeMap<NodeId, String>,
    /// All records and drafts of the tables of metadata of the database, or why
    /// there are none.
    annotations: BTreeMap<MetadataId, Result<annotating::Records, String>>,
    /// What can be taken back, by node and parameter values.
    history: BTreeMap<(NodeId, String), annotating::History>,
    /// The revision given to those last; apart between engines, like run ids.
    revision: u64,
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
            nodes: vec![NodeState::Waiting; graph.nodes().len()],
            graph,
            next_run: first_run,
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
        if states.len() != self.nodes.len() {
            return;
        }
        let before = self.resolved_all();
        self.params = params.iter().map(|p| (p.key, p.state.clone())).collect();
        self.limits = params
            .iter()
            .filter_map(|p| Some((p.key, p.limits.clone()?)))
            .collect();
        let mut changed = BTreeSet::new();
        for (i, state) in states.iter().enumerate() {
            if !self.owns(NodeId(i)) && self.nodes[i] != *state {
                // Only a result can have been used.
                if matches!(self.nodes[i], NodeState::Done { .. }) {
                    changed.extend(self.graph.downstream_nodes(NodeId(i)));
                }
                self.nodes[i] = state.clone();
            }
        }
        for (key, value) in self.resolved_all() {
            if before.get(&key).is_some_and(|old| *old != value) {
                changed.extend(self.graph.downstream_set(key));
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
        self.next_run = self.next_run.max(first_run);
        self.revision = self.revision.max(first_run);
    }

    /// The next run id that has not been used.
    pub fn next_run(&self) -> RunId {
        self.next_run
    }

    /// Whether an unfinished run can be asked to stop.
    pub fn is_cancellable(&self, run: RunId) -> bool {
        // Browsers have no way to tell a run, and loading calls no function.
        self.place != Place::Browser
            && self.active.get(&run).is_some_and(|active| {
                let node = self.graph.node(active.node);
                !active.loading && node.is_some_and(|n| n.cancellable())
            })
    }

    /// Asks an unfinished run to stop, if it can be.
    fn ask_to_stop(&mut self, run: RunId) {
        if !self.is_cancellable(run) {
            return;
        }
        if let Some(active) = self.active.get_mut(&run)
            && !std::mem::replace(&mut active.cancelling, true)
        {
            self.requests.push(Request::Cancel { runs: vec![run] });
        }
    }

    /// Asks every run which can be to stop, as before the worker is given up;
    /// returns whether there is any to wait for.
    pub fn cancel_all(&mut self) -> bool {
        let runs: Vec<RunId> = self.active.keys().copied().collect();
        for &run in &runs {
            self.ask_to_stop(run);
            if let Some(active) = self.active.get_mut(&run) {
                active.ending = true;
            }
        }
        self.stopping()
    }

    /// Whether a run which was asked to stop has not finished yet.
    pub fn stopping(&self) -> bool {
        self.active.values().any(|a| a.cancelling)
    }

    /// The user wants a run stopped.
    pub fn cancel(&mut self, run: RunId) {
        self.ask_to_stop(run);
    }

    /// A run stopped as it was told to.
    pub fn cancelled(&mut self, run: RunId) {
        if let Some(active) = self.active.remove(&run) {
            let outcome = if active.ending {
                Outcome::Interrupted
            } else {
                Outcome::Cancelled
            };
            let (node, stale) = (active.node, active.stale);
            self.end(active, outcome);
            if !stale {
                self.nodes[node.0] = NodeState::Cancelled { node };
            }
        }
        self.schedule();
    }

    /// The runs which ended since the last call. Loading a stored result is no
    /// run.
    pub fn take_ended(&mut self) -> Vec<Ended> {
        std::mem::take(&mut self.ended)
    }

    /// Ends every unfinished run, as the graph or the worker is given up.
    pub fn interrupt(&mut self) {
        for active in std::mem::take(&mut self.active).into_values() {
            self.end(active, Outcome::Interrupted);
        }
    }

    /// Notes how a run ended. That of a stale one does not matter: its result
    /// is discarded.
    fn end(&mut self, active: Active, outcome: Outcome) {
        self.end_display(&active);
        if !active.loading {
            self.ended.push(Ended {
                run: active.run,
                node: active.name,
                params: active.params,
                outcome: if active.stale {
                    Outcome::Discarded
                } else {
                    outcome
                },
            });
        }
    }

    /// Has the worker forget what a run displayed, unless it is what is shown. A
    /// run which displayed nothing replaces what an earlier one did.
    fn end_display(&mut self, active: &Active) {
        let Some(source) = active.debug else {
            return;
        };
        if self
            .displays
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
        let asked = |(i, state): (usize, &NodeState)| {
            let this = NodeState::Blocked {
                node: NodeId(i),
                run,
            };
            (*state == this).then_some(NodeId(i))
        };
        let Some(node) = self.nodes.iter().enumerate().find_map(asked) else {
            return;
        };
        self.nodes[node.0] = NodeState::Waiting;
        self.confirmed = Some(node);
        self.schedule();
        self.confirmed = None;
    }

    /// Runs a node the user stopped after all, or a lazy one which nothing
    /// else would.
    pub fn resume(&mut self, node: NodeId) {
        let Some(state) = self.nodes.get(node.0) else {
            return;
        };
        if *state == (NodeState::Cancelled { node }) {
            self.nodes[node.0] = NodeState::Waiting;
        }
        // Also of a node computed elsewhere, for what it needs of this engine.
        if self.graph.on_demand(node) {
            self.wanted.insert(node);
        }
        self.schedule();
    }

    /// Says which nodes have their results in view, by name.
    pub fn set_demand(&mut self, demanded: &BTreeSet<String>) {
        if self.demanded != *demanded {
            self.demanded.clone_from(demanded);
            self.schedule();
        }
    }

    /// Says which nodes keep what they display, by name. Computes those which
    /// are new to it again, and what depends on them, as their results lack it.
    pub fn set_debug(&mut self, names: &BTreeSet<String>) {
        if self.debug == *names {
            return;
        }
        let old = std::mem::replace(&mut self.debug, names.clone());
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
                .is_some_and(|n| self.debug.contains(&n.name))
    }

    /// Forgets what `node` displayed; returns the runs to have the worker forget.
    fn drop_display(&mut self, node: NodeId) -> Vec<RunId> {
        match self.displays.remove(&node) {
            Some(display) => vec![display.run, display.source],
            None => Vec::new(),
        }
    }

    /// What nodes have displayed.
    pub fn displays(&self) -> &BTreeMap<NodeId, Display> {
        &self.displays
    }

    /// A run, which was asked to keep what it displays, has displayed something
    /// new.
    pub fn displayed(&mut self, run: RunId, shown: Displayed) {
        let Some(active) = self.active.get(&run) else {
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
        let tree = self.next_run;
        self.next_run += 1;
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
        if let Some(old) = self.displays.insert(node, display) {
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
        let mut needed = vec![false; self.nodes.len()];
        for &id in order.iter().rev() {
            let node = &self.graph.nodes()[id.0];
            needed[id.0] = !self.graph.on_demand(id)
                || self.demanded.contains(&node.name)
                || self.wanted.contains(&id)
                || self.graph.outgoing(Vertex::Node(id)).any(|edge| {
                    edge.nodes().is_some_and(|(_, to)| match edge.kind {
                        EdgeKind::Data | EdgeKind::Decision => needed[to.0] && !self.settled(to),
                        // Drawn on something in view.
                        EdgeKind::DisplayData => {
                            self.demanded.contains(&self.graph.nodes()[to.0].name)
                        }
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
        match self.nodes[node.0] {
            NodeState::Done { .. } | NodeState::Running { .. } | NodeState::Failed { .. } => true,
            NodeState::Cancelled { node: cancelled } if cancelled == node => true,
            _ => (0..self.graph.nodes()[node.0].inputs.len()).any(|i| {
                self.graph.input_parameter(node, i).is_some_and(|key| {
                    self.graph.parameter_kind(key).is_some()
                        && self.graph.parameter_source(key).is_none()
                        && self.resolved(key).is_none()
                })
            }),
        }
    }

    /// A run says how far it is, `at` seconds after it started.
    pub fn progress(&mut self, run: RunId, n: f64, total: Option<f64>, at: f64) {
        if let Some(active) = self.active.get_mut(&run) {
            match &mut active.progress {
                Some(tracker) => tracker.update(n, total, at),
                None => active.progress = Some(Tracker::new(n, total, at)),
            }
        }
    }

    /// Whether the result of an unfinished run will be discarded.
    pub fn is_stale(&self, run: RunId) -> bool {
        self.active.get(&run).is_none_or(|a| a.stale)
    }

    /// Forgets a stale run which was requested but never started.
    pub fn abandon(&mut self, run: RunId) {
        if self.is_stale(run) {
            self.active.remove(&run);
        }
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

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    pub fn node_states(&self) -> &[NodeState] {
        &self.nodes
    }

    pub fn params(&self) -> Vec<Param> {
        self.graph
            .parameter_keys()
            .into_iter()
            .map(|key| Param {
                key,
                state: self.params.get(&key).cloned().unwrap_or_default(),
                limits: self.limits.get(&key).cloned(),
                pending: self.pending(key),
                recent: self.recent_of(key),
            })
            .collect()
    }

    /// Whether the node defining a parameter has no current result.
    fn pending(&self, key: ParamKey) -> bool {
        self.graph
            .parameter_source(key)
            .is_some_and(|source| !matches!(self.nodes.get(source.0), Some(NodeState::Done { .. })))
    }

    /// What functions get for a parameter, if it has a value. While what it is
    /// like is not known, as it was last, without checking the limits.
    fn resolved(&self, key: ParamKey) -> Option<String> {
        let state = self.params.get(&key)?;
        if self.pending(key) {
            return self.last_resolved(key);
        }
        if state.error.is_some() {
            return None;
        }
        self.last_resolved(key)
    }

    /// What the entered text stands for by what was last known.
    fn last_resolved(&self, key: ParamKey) -> Option<String> {
        let text = self.params.get(&key)?.text.as_deref()?;
        let kind = self.graph.parameter_kind(key)?;
        match self.limits.get(&key) {
            Some(limits) => limits.value(kind, text),
            // It might be one of choices which are not known yet.
            None if self.graph.parameter_source(key).is_some() => None,
            None => kind.parse(text).ok().map(|_| text.to_owned()),
        }
    }

    fn resolved_all(&self) -> BTreeMap<ParamKey, Option<String>> {
        let keys = self.params.keys();
        keys.map(|&key| (key, self.resolved(key))).collect()
    }

    /// Takes over what the node `node` returned for the parameter it defines.
    fn apply(&mut self, node: NodeId) {
        let Some(key) = self.graph.defined_parameter(node) else {
            return;
        };
        let Some(NodeState::Done { output, .. }) = self.nodes.get(node.0) else {
            return;
        };
        let limits = output.parameter.as_deref().cloned().unwrap_or_default();
        // What may have been computed with meanwhile.
        let before = self.last_resolved(key);
        self.limits.insert(key, limits);
        self.load_recent(key);
        let Some(state) = self.params.get(&key) else {
            return;
        };
        let new = if state.entered {
            let kind = self.graph.parameter_kind(key);
            let limits = self.limits.get(&key);
            kind.map(|kind| checked(kind, limits, state.text.clone()))
        } else {
            Some(prefill(&self.graph, key, self.limits.get(&key)))
        };
        if let Some(new) = new {
            self.params.insert(key, new);
        }
        if before != self.resolved(key) {
            self.invalidate(self.graph.downstream_set(key));
        }
        self.prune_selections();
    }

    /// Unfinished runs of functions, oldest first.
    pub fn active(&self) -> impl Iterator<Item = &Active> {
        self.active.values().filter(|a| !a.loading)
    }

    /// Gives the database of the graph which is about to be set.
    pub fn set_database(&mut self, database: Option<Database>) {
        self.database = database;
    }

    /// Why `persist` nodes keep nothing in the database.
    pub fn disabled(&self) -> BTreeMap<NodeId, String> {
        let tables = self.database.iter().flat_map(|d| &d.tables);
        tables
            .filter_map(|(&node, table)| Some((node, table.as_ref().err()?.clone())))
            .collect()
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
        self.params.clear();
        self.limits.clear();
        self.recent.clear();
        self.selected.clear();
        self.nodes.clear();
        self.demanded.clear();
        self.wanted.clear();
        self.active.clear();
        self.requests.clear();
        self.database = None;
        self.forget_stored();
    }

    /// Everything about stored results, which another graph or worker has none of.
    fn forget_stored(&mut self) {
        self.memory.clear();
        self.fresh.clear();
        self.flushes = Flushes::default();
        self.missed.clear();
        self.saved.clear();
        self.warnings.clear();
        self.tables.clear();
        self.queries.clear();
        self.digests.clear();
        self.annotations.clear();
        self.history.clear();
    }

    /// The stored results which can be seen as tables.
    pub fn stored_tables(&self) -> &BTreeMap<NodeId, StoredTable> {
        &self.tables
    }

    /// See [`Key::data`].
    pub fn digests(&self) -> &BTreeMap<NodeId, String> {
        &self.digests
    }

    /// Takes the digests of a server, for a [`Place::Browser`] engine, which has
    /// no database.
    pub fn follow_digests(&mut self, digests: &BTreeMap<NodeId, String>) {
        self.digests.clone_from(digests);
    }

    /// Reads what queries of `node` get. What is computed from other data than
    /// that is computed again.
    fn read_queried(&mut self, node: NodeId) {
        let data = match &mut self.database {
            None => Err("there is no database".to_owned()),
            Some(database) => match database.tables.get(&node) {
                None => Err("it keeps nothing in the database".to_owned()),
                Some(Err(why)) => Err(why.clone()),
                Some(Ok(table)) if table.fields.is_empty() => {
                    Err("its results cannot be queried".to_owned())
                }
                Some(Ok(table)) => database
                    .results
                    .read(table, None, 0, None)
                    .and_then(|rows| table.data(&rows))
                    .map_err(|error| format!("cannot read the database: {error}")),
            },
        };
        if self.queries.get(&node) == Some(&data) {
            return;
        }
        match &data {
            Ok(data) => self.digests.insert(node, database::digest(data)),
            Err(_) => self.digests.remove(&node),
        };
        self.queries.insert(node, data);
        self.invalidate(self.graph.history_dependents(node));
    }

    /// Looks at what the database has of `node` again.
    fn refresh(&mut self, node: NodeId) {
        if self.place != Place::Browser && self.graph.queried().contains(&node) {
            self.read_queried(node);
        }
        let Some(database) = &mut self.database else {
            return;
        };
        let Some(Ok(table)) = database.tables.get(&node) else {
            return;
        };
        if table.fields.is_empty() {
            return;
        }
        let columns = columns_of(table);
        let info = database
            .results
            .count(table)
            .map(|rows| TableInfo {
                rows,
                array: false,
                columns: columns.into(),
            })
            .map_err(|error| format!("cannot read the database: {error}"));
        self.revision += 1;
        let revision = self.revision;
        self.tables.insert(node, StoredTable { revision, info });
    }

    fn refresh_all(&mut self) {
        self.read_annotations();
        let mut nodes = self.graph.queried();
        nodes.extend(self.database.iter().flat_map(|d| d.tables.keys()));
        for node in nodes {
            self.refresh(node);
        }
    }

    /// Rows of the stored results of a node, see [`PageQuery::stored`].
    pub fn stored_page(&mut self, query: PageQuery) -> Page {
        let rows = self.stored_rows(&query);
        let (marked, outdated) = self.stored_marks(&query);
        Page {
            query,
            rows,
            marked,
            outdated,
        }
    }

    /// Where the row of the mark is, and which rows of the page are outdated.
    fn stored_marks(&mut self, query: &PageQuery) -> (Option<u64>, Vec<u64>) {
        let none = (None, Vec::new());
        let Some(database) = &mut self.database else {
            return none;
        };
        let table = query.stored.and_then(|node| database.tables.get(&node));
        let Some(Ok(table)) = table else {
            return none;
        };
        let sort = query.sort.map(|s| (s.column, s.descending));
        let results = &mut database.results;
        let limit = u64::from(query.limit.min(MAX_PAGE));
        let keys = results.read_keys(table, sort, query.offset, Some(limit));
        let outdated = (query.offset..)
            .zip(keys.unwrap_or_default())
            .filter(|(_, key)| table.outdated(key, &self.digests))
            .map(|(position, _)| position)
            .collect();
        // All rows are looked through: there are not so many.
        let marked = query.mark.as_ref().and_then(|mark| {
            let keys = results.read_keys(table, sort, 0, None).ok()?;
            let found = keys.iter().position(|key| {
                key_values(table, key).iter().all(|(column, value)| {
                    let wanted = mark.values.iter().find(|(c, _)| c == column);
                    wanted.is_some_and(|(_, wanted)| select::same(wanted, value))
                })
            })?;
            Some(found as u64)
        });
        (marked, outdated)
    }

    fn stored_rows(&mut self, query: &PageQuery) -> Result<Rows, String> {
        let none = || "there are no stored results to show".to_owned();
        let database = self.database.as_mut().ok_or_else(none)?;
        let table = query.stored.and_then(|node| database.tables.get(&node));
        let Some(Ok(table)) = table else {
            return Err(none());
        };
        let sort = query.sort.map(|s| (s.column, s.descending));
        let limit = u64::from(query.limit.min(MAX_PAGE));
        let rows = database
            .results
            .read(table, sort, query.offset, Some(limit))
            .map_err(|error| format!("cannot read the database: {error}"))?;
        rows.iter()
            .map(|row| {
                let cells = table.fields.iter().zip(row);
                cells
                    .map(|(field, cell)| field.text(cell).map(Some))
                    .collect()
            })
            .collect()
    }

    /// The values of all parameters, to be kept across restarts.
    pub fn saved_values(&self) -> Vec<SavedValue> {
        self.params
            .iter()
            .map(|(&key, state)| {
                let (label, ty) = identity(&self.graph, key);
                let defined = self.graph.parameter_source(key).is_some();
                SavedValue {
                    label,
                    ty,
                    text: state.text.clone(),
                    entered: state.entered,
                    limits: self.limits.get(&key).filter(|_| defined).cloned(),
                }
            })
            .collect()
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
        let saved = by_identity(saved);
        let keys: Vec<ParamKey> = self.params.keys().copied().collect();
        for key in keys {
            let Some((old, limits)) = saved.get(&identity(&self.graph, key)) else {
                continue;
            };
            if let Some(limits) = limits
                && self.graph.parameter_source(key).is_some()
            {
                self.limits.entry(key).or_insert_with(|| limits.clone());
                self.load_recent(key);
            }
            let limits = self.limits.get(&key);
            if let Some(state) = restored(&self.graph, key, limits, old.clone()) {
                self.params.insert(key, state);
            }
        }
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
        let mut old: HashMap<(String, String), Remembered> = self
            .params
            .iter()
            .map(|(&key, state)| {
                let limits = self.limits.get(&key).cloned();
                (identity(&self.graph, key), (state.clone(), limits))
            })
            .collect();
        for (identity, (state, limits)) in by_identity(saved) {
            let current = old.remove(&identity).and_then(|(_, limits)| limits);
            old.insert(identity, (state, limits.or(current)));
        }
        // By name: the graph they are of is about to go.
        let selected = self.saved_selections();
        self.selected.clear();
        self.params.clear();
        self.limits.clear();
        for key in graph.parameter_keys() {
            let (state, last) = old.remove(&identity(&graph, key)).unzip();
            let limits = match key {
                _ if graph.parameter_source(key).is_some() => last.flatten(),
                ParamKey::Explicit { parameter } => graph
                    .parameter(parameter)
                    .map(|p| p.limits.clone())
                    .filter(|limits| !limits.is_empty()),
                ParamKey::Implicit { .. } => None,
            };
            let state = state
                .and_then(|s| restored(&graph, key, limits.as_ref(), s))
                .unwrap_or_else(|| prefill(&graph, key, limits.as_ref()));
            self.params.insert(key, state);
            if let Some(limits) = limits {
                self.limits.insert(key, limits);
            }
        }
        self.nodes = vec![NodeState::Waiting; graph.nodes().len()];
        self.graph = graph;
        self.wanted.clear();
        self.interrupt();
        self.displays.clear();
        self.requests.clear();
        self.broken = None;
        for key in self.graph.parameter_keys() {
            self.load_recent(key);
        }
        self.forget_stored();
        self.refresh_all();
        self.schedule();
        self.restore_selections(&selected);
    }

    /// Gives a parameter a value (`None` unsets it) and recomputes what it affects.
    pub fn set_parameter(&mut self, key: ParamKey, text: Option<String>) {
        let Some(kind) = self.graph.parameter_kind(key) else {
            return;
        };
        let Some(old) = self.params.get(&key) else {
            return;
        };
        let new = checked(kind, self.limits.get(&key), text);
        if *old == new {
            return;
        }
        let before = self.resolved(key);
        self.params.insert(key, new);
        self.remember(key);
        if before == self.resolved(key) {
            self.prune_selections();
            return;
        }
        self.invalidate(self.graph.downstream_set(key));
        self.prune_selections();
        self.schedule();
    }

    /// Why `text` could not be entered for a parameter; `Ok` also if that is only
    /// known once the node saying what it is like has run.
    pub fn check_entry(&self, key: ParamKey, text: Option<&str>) -> Result<(), String> {
        let Some(kind) = self.graph.parameter_kind(key) else {
            return Err("it cannot be given a value".into());
        };
        if self.pending(key) {
            return Ok(());
        }
        let state = checked(kind, self.limits.get(&key), text.map(str::to_owned));
        state.error.map_or(Ok(()), Err)
    }

    /// Gives several parameters a value at once, so that what depends on them is
    /// only computed once.
    pub fn set_parameters(&mut self, changes: Vec<(ParamKey, Option<String>)>) {
        let mut changed = Vec::new();
        for (key, text) in changes {
            let Some(kind) = self.graph.parameter_kind(key) else {
                continue;
            };
            if !self.params.contains_key(&key) {
                continue;
            }
            let before = self.resolved(key);
            let new = checked(kind, self.limits.get(&key), text);
            self.params.insert(key, new);
            self.remember(key);
            changed.push((key, before));
        }
        // Compared once all are there: what defines one may depend on another.
        let mut nodes = BTreeSet::new();
        for (key, before) in &changed {
            if *before != self.resolved(*key) {
                nodes.extend(self.graph.downstream_set(*key));
            }
        }
        self.invalidate(nodes);
        // What a node about to run again says is what counts.
        for (key, _) in changed {
            if self.graph.parameter_source(key).is_some()
                && self.pending(key)
                && let Some(state) = self.params.get_mut(&key)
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
        let keys = self.graph.parameter_keys();
        let before: Vec<_> = keys.iter().map(|&k| self.resolved(k)).collect();
        for &key in &keys {
            let state = prefill(&self.graph, key, self.limits.get(&key));
            self.params.insert(key, state);
        }
        self.selected.clear();
        let mut nodes = BTreeSet::new();
        for (&key, before) in keys.iter().zip(before) {
            if before != self.resolved(key) {
                nodes.extend(self.graph.downstream_set(key));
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
        let shown =
            |state: &NodeState| matches!(state, NodeState::Done { run: r, .. } if *r == run);
        // Else the plot is of a result which is gone.
        if set.is_empty() || !self.nodes.iter().any(shown) {
            return;
        }
        let changes = set.into_iter().filter_map(|(parameter, value)| {
            // Only what there is a setter of.
            self.graph.setting(parameter).next()?;
            let key = ParamKey::Explicit { parameter };
            let kind = self.graph.parameter_kind(key)?;
            Some((key, select::entry(kind, self.limits.get(&key), &value)))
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
            .tables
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
        let database = self.database.as_mut()?;
        let Some(Ok(table)) = database.tables.get(&node) else {
            return None;
        };
        let results = &mut database.results;
        let key = results.read_keys(table, sort, position, Some(1)).ok()?;
        let row = results.read(table, sort, position, Some(1)).ok()?;
        let mut values = key_values(table, key.first()?);
        // The result is the last field.
        let (field, cell) = table.fields.iter().zip(row.first()?).next_back()?;
        values.push((field.column.clone(), typed_value(field.ty, cell)));
        Some(values)
    }

    /// What selecting in `table` sets: by column, which for stored results is
    /// that of the database.
    fn targets_of(&self, table: &TableRef) -> Vec<(String, ParamKey)> {
        if !table.stored {
            return select::targets(&self.graph, table.node);
        }
        let database = self.database.as_ref();
        let found = database.and_then(|d| d.tables.get(&table.node));
        let Some(Ok(found)) = found else {
            return Vec::new();
        };
        let restored = found
            .parameter_columns()
            .map(|(column, key)| (column.to_owned(), key));
        let mut targets: Vec<_> = restored.collect();
        // Mapped by name, unless a column is missing or does not fit.
        if select::problem(&self.graph, table.node, &columns_of(found)).is_none() {
            let mapped = select::targets(&self.graph, table.node);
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
            self.nodes.get(table.node.0),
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
        let entry = |(column, key): &(String, ParamKey)| {
            let (_, value) = values.iter().find(|(c, _)| c == column)?;
            let kind = self.graph.parameter_kind(*key)?;
            let text = select::entry(kind, self.limits.get(key), value);
            Some((*key, text))
        };
        targets.iter().filter_map(entry).collect()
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
        let text = |key| self.params.get(key).and_then(|s| s.text.clone());
        keys.iter().map(|key| (*key, text(key))).collect()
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
                .all(|(key, text)| params.get(key).is_some_and(|s| s.text == *text))
        });
    }

    /// The selected rows, to be kept across restarts.
    pub fn saved_selections(&self) -> Vec<SavedSelection> {
        let saved = |selected: &Selected| {
            let node = self.graph.node(selected.table.node)?;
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
            let mut nodes = self.graph.nodes().iter();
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
        let stored = self.tables.iter().filter_map(|(&node, table)| {
            let columns = &table.info.as_ref().ok()?.columns;
            Some((node, select::stored_problem(&self.graph, node, columns)?))
        });
        let warning = |(i, state): (usize, &NodeState)| {
            let NodeState::Done { output, .. } = state else {
                return None;
            };
            let columns = &output.table.as_ref()?.columns;
            let problem = select::problem(&self.graph, NodeId(i), columns)?;
            Some((NodeId(i), problem))
        };
        let shown = self.nodes.iter().enumerate().filter_map(warning);
        stored.chain(shown).collect()
    }

    /// Draws figures in dark or light colors from now on, computing those drawn in
    /// the other ones again, and what depends on them.
    pub fn set_dark(&mut self, dark: bool) {
        if std::mem::replace(&mut self.dark, dark) == dark || self.broken.is_some() {
            return;
        }
        let mut nodes = BTreeSet::new();
        for (i, state) in self.nodes.iter().enumerate() {
            let displayed = self
                .displays
                .get(&NodeId(i))
                .is_some_and(|d| d.shown.figures);
            if self.owns(NodeId(i))
                && (displayed || matches!(state, NodeState::Done { output, .. } if output.figures))
            {
                nodes.insert(NodeId(i));
                nodes.extend(self.graph.downstream_nodes(NodeId(i)));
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
            for node in &browser {
                self.nodes[node.0] = NodeState::Waiting;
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
            self.wanted.remove(&node);
            if !self.owns(node) {
                continue;
            }
            self.warnings.remove(&node);
            self.missed.remove(&node);
            match std::mem::take(&mut self.nodes[node.0]) {
                NodeState::Running { run } => {
                    if let Some(active) = self.active.get_mut(&run) {
                        active.stale = true;
                    }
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
        runs.retain(|&run| {
            let shown = self
                .nodes
                .iter()
                .any(|state| matches!(state, NodeState::Done { run: done, .. } if *done == run));
            !shown && !self.memory.values().any(|cache| cache.contains(run))
        });
        if !runs.is_empty() {
            self.requests.push(Request::Forget { runs });
        }
    }

    /// Drops all that is kept in memory of `nodes`; returns the runs of it.
    fn drop_memory(&mut self, nodes: BTreeSet<NodeId>) -> Vec<RunId> {
        let caches = nodes.iter().filter_map(|node| self.memory.remove(node));
        let caches: Vec<Cache> = caches.collect();
        caches.iter().flat_map(Cache::runs).collect()
    }

    /// Has `nodes` compute their current values without looking at what is
    /// stored for them, and replace that. Returns the runs no longer stored.
    fn redo(&mut self, nodes: &BTreeSet<NodeId>) -> Vec<RunId> {
        let mut dropped = Vec::new();
        for &node in nodes {
            for active in self.active.values_mut().filter(|a| a.node == node) {
                active.discard = true;
            }
            let Some(key) = self.key(node) else {
                continue;
            };
            if let Some(cache) = self.memory.get_mut(&node) {
                dropped.extend(cache.remove(&key));
            }
            self.fresh.insert(node, key);
        }
        dropped
    }

    /// What the result of `node` is stored by for the current values; `None` if
    /// it keeps none, or a value is missing.
    fn key(&self, node: NodeId) -> Option<Key> {
        // What a run displays is only there if the function is called.
        if !self.graph.node(node)?.storage.any() || self.is_debugged(node) {
            return None;
        }
        let mut key = Key::of(&self.graph, node, |param| self.resolved(param))?;
        for queried in self.graph.history_set(node) {
            let digest = self.digests.get(&queried)?.clone();
            key.data.push((DataSource::Query(queried), digest));
        }
        for (of, all) in self.graph.table_set(node) {
            // A browser does not have them.
            if self.place == Place::Browser {
                return None;
            }
            let (data, _) = self.annotation_data(of, all).ok()??;
            let source = DataSource::Table { table: of, all };
            key.data.push((source, database::digest(&data)));
        }
        Some(key)
    }

    /// `node` and everything depending on it.
    fn with_downstream(&self, node: NodeId) -> BTreeSet<NodeId> {
        let mut nodes = self.graph.downstream_nodes(node);
        nodes.insert(node);
        nodes
    }

    /// Computes `node` and everything downstream of it again, replacing what is
    /// stored for the current values.
    pub fn recompute(&mut self, node: NodeId) {
        if node.0 >= self.nodes.len() {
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
        let queried = owned.iter().flat_map(|&n| self.graph.history_set(n));
        let queried: BTreeSet<NodeId> = queried.collect();
        for &node in owned.union(&queried) {
            self.refresh(node);
        }
        // What is there of a lazy node is to be there again.
        let had = matches!(
            self.nodes[node.0],
            NodeState::Done { .. } | NodeState::Running { .. } | NodeState::Failed { .. }
        );
        let dropped = self.redo(&owned);
        self.invalidate(owned);
        if had && self.graph.on_demand(node) {
            self.wanted.insert(node);
        }
        self.forget_unused(dropped);
        self.schedule();
    }

    /// Removes everything stored of `node` and what is downstream of it. What is
    /// shown stays.
    pub fn clear_results(&mut self, node: NodeId) {
        if node.0 >= self.nodes.len() {
            return;
        }
        let nodes = self.with_downstream(node);
        for &node in &nodes {
            *self.flushes.cleared.entry(node).or_default() += 1;
            let Some(database) = &mut self.database else {
                continue;
            };
            // A table of a node which keeps nothing there is left alone.
            if let Some(Ok(table)) = database.tables.get(&node) {
                if let Err(error) = database.results.clear(table) {
                    let warning = format!("cannot clear the database: {error}");
                    self.warnings.insert(node, warning);
                }
                self.saved.retain(|(saved, _), _| *saved != node);
                self.refresh(node);
            }
        }
        let dropped = self.drop_memory(nodes);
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
        let Some(active) = self.active.remove(&run) else {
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
                .displays
                .get(&active.node)
                .is_some_and(|d| d.of == run && d.shown.figures);
        let outdated = drawn && active.dark != self.dark;
        if !active.stale {
            if let Some(warning) = warning {
                self.warnings.insert(active.node, warning);
            }
            self.nodes[active.node.0] = if outdated {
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
                self.discard(active.node, value);
            }
            return (Vec::new(), None);
        };
        let node = active.node;
        if self.fresh.get(&node) == Some(&key) {
            self.fresh.remove(&node);
        }
        // What was loaded is there already.
        let warning = if active.loading {
            None
        } else {
            self.save(active.run, node, &key, output.mismatch, value)
        };
        let storage = &self.graph.nodes()[node.0].storage;
        if !storage.cache {
            return (Vec::new(), warning);
        }
        let entry = Entry {
            run: active.run,
            output: output.clone(),
            warning: warning.clone(),
        };
        let cache = self.memory.entry(node).or_default();
        let dropped = cache.insert(key, active.dark, entry, storage.cache_size);
        (dropped, warning)
    }

    /// Removes what the worker wrote for a result which is not stored.
    fn discard(&mut self, node: NodeId, value: Option<Written>) {
        let Some(database) = &mut self.database else {
            return;
        };
        let Some(Ok(table)) = database.tables.get(&node) else {
            return;
        };
        let result = match value {
            Some(Written::File(path)) => Stored::File(path),
            Some(Written::Json(text)) => Stored::Json(text),
            _ => return,
        };
        database.results.discard(table, &result);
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
        let database = self.database.as_mut()?;
        let Some(Ok(table)) = database.tables.get(&node) else {
            return None;
        };
        // A newer result, as when a stale run finishes late.
        let at = (node, key.clone());
        if self.saved.get(&at).is_some_and(|&newer| newer > run) {
            self.discard(node, value);
            return None;
        }
        let row = if mismatch {
            Err("the result does not match the annotation".to_owned())
        } else {
            table.row(key)
        };
        let result = match &value {
            None => Err("the result cannot be written".to_owned()),
            Some(Written::Error(why)) => Err(why.clone()),
            Some(Written::Value(text)) => table.cell(text).map(Stored::Value),
            Some(Written::File(path)) => Ok(Stored::File(path.clone())),
            Some(Written::Npy(data)) => Ok(Stored::Npy(data.clone())),
            Some(Written::Json(text)) => Ok(Stored::Json(text.clone())),
        };
        let (row, result) = match row.and_then(|row| Ok((row, result?))) {
            Ok(found) => found,
            Err(why) => {
                self.discard(node, value);
                return Some(format!("not stored: {why}"));
            }
        };
        if let Err(error) = database.results.save(table, &row, &result) {
            database.results.discard(table, &result);
            return Some(format!("cannot write the database: {error}"));
        }
        self.saved.insert(at, run);
        // It may be what the node is waiting for.
        self.missed.remove(&node);
        self.refresh(node);
        None
    }

    /// What the database has for the current values of `node`, as the worker takes
    /// it; each key is only asked for once.
    fn load(&mut self, node: NodeId, key: &Key) -> Option<Written> {
        let database = self.database.as_mut()?;
        let Some(Ok(table)) = database.tables.get(&node) else {
            return None;
        };
        if self.missed.get(&node) == Some(key) {
            return None;
        }
        let found = match table.row(key) {
            Err(why) => Err(format!("not stored: {why}")),
            Ok(row) => database
                .results
                .load(table, &row)
                .and_then(|found| {
                    let written = |result| {
                        Ok(match result {
                            Stored::Value(cell) => Written::Value(table.text(&cell)?),
                            Stored::File(path) => Written::File(path),
                            Stored::Npy(data) => Written::Npy(data),
                            Stored::Json(text) => Written::Json(text),
                        })
                    };
                    found.map(written).transpose()
                })
                .map_err(|error| format!("cannot read the database: {error}")),
        };
        match found {
            Ok(Some(value)) => return Some(value),
            Ok(None) => {}
            Err(warning) => {
                self.warnings.insert(node, warning);
            }
        }
        self.missed.insert(node, key.clone());
        None
    }

    /// A run raised an exception.
    pub fn failed(&mut self, run: RunId, failure: Failure) {
        if let Some(active) = self.active.remove(&run) {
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
                    self.missed.insert(active.node, key);
                    self.nodes[active.node.0] = NodeState::Waiting;
                }
                None => self.nodes[active.node.0] = NodeState::Failed { failure },
            }
        }
        self.schedule();
    }

    /// The worker is gone: running nodes fail, as will any run from now on.
    pub fn worker_lost(&mut self, failure: Failure) {
        for active in std::mem::take(&mut self.active).into_values() {
            let outcome = Outcome::Failed {
                message: failure.message.clone(),
                details: failure.details.clone(),
            };
            self.end(active, outcome);
        }
        self.requests.clear();
        // And with it what it kept.
        self.memory.clear();
        self.missed.clear();
        for i in 0..self.nodes.len() {
            let owned = self.owns(NodeId(i));
            let state = &mut self.nodes[i];
            if owned && matches!(state, NodeState::Running { .. }) {
                *state = NodeState::Failed {
                    failure: failure.clone(),
                };
            }
        }
        self.broken = Some(failure);
        self.schedule();
    }

    /// Whether the state of a node stays until something changes it.
    fn is_settled(&self, id: NodeId) -> bool {
        matches!(
            self.nodes[id.0],
            NodeState::Running { .. } | NodeState::Done { .. } | NodeState::Failed { .. }
        ) || self.nodes[id.0] == (NodeState::Cancelled { node: id })
    }

    /// Brings every node that is not running or finished up to date, starting runs
    /// for those that are ready.
    fn schedule(&mut self) {
        self.use_branches();
        let graph = self.graph.clone();
        let order = graph.topological_order();
        // What is stored needs nothing upstream, which decides what lazy nodes
        // are needed.
        if self.graph.has_lazy() {
            for &id in order {
                if !self.owns(id) || self.is_settled(id) {
                    continue;
                }
                if let Some(key) = self.key(id)
                    && let Some(state) = self.stored(id, &key)
                {
                    self.nodes[id.0] = state;
                    self.apply(id);
                }
            }
        }
        let needed = self.needed(order);
        for &id in order {
            if !self.owns(id) {
                if self.place == Place::Server {
                    self.nodes[id.0] = NodeState::Browser;
                }
                continue;
            }
            if self.is_settled(id) {
                continue;
            }
            self.nodes[id.0] = self.next_state(id, needed[id.0]);
            // A kept result of a node defining a parameter.
            self.apply(id);
        }
    }

    /// Puts in use the branches which the values of the conditions of conditional
    /// bindings choose. What follows from the edges comes with them: which
    /// parameters affect a node, and what a node waits for.
    fn use_branches(&mut self) {
        let chosen: Vec<_> = self
            .graph
            .conditionals()
            .map(|(node, input, conditional)| {
                let value = match (conditional.condition_key(node, input), conditional.by_node) {
                    (Some(key), _) => self.resolved(key),
                    (None, Some(decider)) => self.decision(decider),
                    (None, None) => None,
                };
                let branch = value.and_then(|value| conditional.branch_for(&value));
                (node, input, branch)
            })
            .collect();
        self.graph = self.graph.choose(&chosen);
    }

    /// The label of the branch the result of `node` chooses, once it has one.
    fn decision(&self, node: NodeId) -> Option<String> {
        match self.nodes.get(node.0)? {
            NodeState::Done { output, .. } => output.decision.clone(),
            _ => None,
        }
    }

    /// What is stored for the current values of `id`, which can be shown without
    /// waiting for the nodes upstream.
    fn stored(&mut self, id: NodeId, key: &Key) -> Option<NodeState> {
        let held = self.held && !self.graph.parameter_set(id).is_empty();
        if held || self.broken.is_some() || self.fresh.get(&id) == Some(key) {
            return None;
        }
        let cache = self.memory.get_mut(&id);
        if let Some(entry) = cache.and_then(|cache| cache.get(key, self.dark)) {
            if let Some(warning) = entry.warning {
                self.warnings.insert(id, warning);
            }
            return Some(NodeState::Done {
                run: entry.run,
                output: entry.output,
                origin: Origin::Cache,
            });
        }
        // The worker is given it, which is not worth listing as running.
        let value = self.load(id, key)?;
        let data = self.data();
        let run = self.start(id, Some(key.clone()), true);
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
        let data = self.database.as_ref()?.data.as_ref()?;
        Some(data.to_str()?.to_owned())
    }

    /// Where the worker is to write the result of `node` for `key`, if it is to.
    fn store_to(&self, node: NodeId, key: Option<&Key>) -> Option<StoreTo> {
        let Some(Ok(table)) = self.database.as_ref()?.tables.get(&node) else {
            return None;
        };
        // Else it cannot be stored, which is said when it is done.
        if table.result != ResultType::Object || table.row(key?).is_err() {
            return None;
        }
        Some(StoreTo {
            data: self.data()?,
            folder: table.folder.clone(),
        })
    }

    /// Notes a run which is about to be requested.
    fn start(&mut self, node: NodeId, key: Option<Key>, loading: bool) -> RunId {
        let run = self.next_run;
        self.next_run += 1;
        let debug = (!loading && self.is_debugged(node)).then(|| {
            self.next_run += 1;
            self.next_run - 1
        });
        let (name, params) = if loading {
            Default::default()
        } else {
            let name = self.graph.nodes()[node.0].name.clone();
            (name, self.run_params(node))
        };
        self.active.insert(
            run,
            Active {
                run,
                node,
                stale: false,
                dark: self.dark,
                key,
                discard: false,
                loading,
                debug,
                cancelling: false,
                progress: None,
                name,
                params,
                ending: false,
            },
        );
        run
    }

    /// What the parameters upstream of `node` are.
    pub fn run_params(&self, node: NodeId) -> Vec<RunParam> {
        let keys = self.graph.parameter_set(node);
        keys.iter()
            .map(|&key| RunParam {
                name: self.graph.parameter_label(key),
                value: self.params.get(&key).and_then(|state| state.text.clone()),
            })
            .collect()
    }

    /// The result of node `from`, or what keeps a node from using it.
    fn result_of(&self, from: NodeId) -> Result<RunId, Wait> {
        match &self.nodes[from.0] {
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
        if let Some(source) = self.graph.parameter_source(key)
            && self.pending(key)
        {
            let mut waits = Vec::new();
            // A value the user took away is missing whatever the node says.
            let unset = |s: &ParamState| s.entered && s.text.is_none();
            if self.params.get(&key).is_some_and(unset) {
                waits.push(Wait::Waiting);
            }
            waits.push(match &self.nodes[source.0] {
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
    fn branch(&self, id: NodeId, input: usize, conditional: &Conditional) -> Resolved {
        let key = conditional.condition_key(id, input);
        // What says it, for telling the user.
        let (value, by) = match (key, conditional.by_node) {
            (Some(key), _) => {
                if self.graph.parameter_kind(key).is_none() {
                    return Resolved::Held(vec![Wait::Waiting]);
                }
                match self.value_of(key) {
                    Ok(value) => (value, self.graph.parameter_label(key)),
                    Err(waits) => return Resolved::Held(waits),
                }
            }
            (None, Some(decider)) => {
                if let Err(wait) = self.result_of(decider) {
                    return Resolved::Held(vec![wait]);
                }
                let name = self.graph.nodes()[decider.0].name.clone();
                match &self.nodes[decider.0] {
                    NodeState::Done { output, .. } => match &output.decision {
                        Some(label) => (label.clone(), name),
                        // What the node returned, which none of the branches is for.
                        None => (output.text.clone(), name),
                    },
                    _ => return Resolved::Held(vec![Wait::Waiting]),
                }
            }
            (None, None) => return Resolved::Held(vec![Wait::Waiting]),
        };
        let found = conditional.branch_for(&value);
        match found.and_then(|b| Some((b, conditional.branches.get(b)?))) {
            Some((b, branch)) => match branch.source {
                BranchSource::Node { node } => Resolved::Binding(Binding::Node { node }),
                BranchSource::Parameter { parameter } => {
                    Resolved::Binding(Binding::Parameter { parameter })
                }
                BranchSource::Constant => Resolved::Constant(b),
            },
            None if conditional.optional => Resolved::Absent,
            None => {
                let node = &self.graph.nodes()[id.0];
                let name = &node.inputs[input].name;
                Resolved::Missing(format!(
                    "`{}.{name}` has no source when `{by}` is `{value}`",
                    node.name
                ))
            }
        }
    }

    fn next_state(&mut self, id: NodeId, needed: bool) -> NodeState {
        let key = self.key(id);
        if let Some(key) = &key
            && let Some(state) = self.stored(id, key)
        {
            return state;
        }
        let node = &self.graph.nodes()[id.0];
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
            let binding = match &input.binding {
                Binding::Conditional(conditional) => match self.branch(id, i, conditional) {
                    Resolved::Binding(binding) => {
                        chosen = binding;
                        &chosen
                    }
                    Resolved::Constant(index) => {
                        args.push(Arg::Constant {
                            name: input.name.clone(),
                            index: u32::try_from(index).unwrap_or(u32::MAX),
                        });
                        continue;
                    }
                    Resolved::Absent => {
                        args.push(Arg::Absent {
                            name: input.name.clone(),
                        });
                        continue;
                    }
                    Resolved::Missing(why) => {
                        unavailable = Some(why);
                        continue;
                    }
                    Resolved::Held(waits) => {
                        for wait in waits {
                            hold!(wait);
                        }
                        continue;
                    }
                },
                other => other,
            };
            if let Binding::Query {
                node: from,
                what: Query::History,
            } = *binding
            {
                match self.queries.get(&from) {
                    Some(Ok(data)) => args.push(Arg::History {
                        name: input.name.clone(),
                        data: data.clone(),
                    }),
                    other => {
                        let why = match other {
                            Some(Err(why)) => why.as_str(),
                            _ => "there is no database",
                        };
                        let name = &self.graph.nodes()[from.0].name;
                        unavailable = Some(format!("cannot query `{name}`: {why}"));
                    }
                }
                continue;
            }
            if let Binding::Table { table, all } = *binding {
                let key = match all {
                    true => Default::default(),
                    false => self.graph.table_key(table),
                };
                for key in key {
                    if self.graph.parameter_kind(key).is_none()
                        || (self.resolved(key).is_some() && !self.pending(key))
                    {
                        continue;
                    }
                    let source = self.graph.parameter_source(key);
                    match source.map(|s| &self.nodes[s.0]) {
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
                        let name = self.graph.table(table).map_or("", |t| t.name.as_str());
                        unavailable = Some(format!("cannot read the records of `{name}`: {why}"));
                    }
                }
                continue;
            }
            if let Binding::Setter { parameter } = *binding {
                if let Some(p) = self.graph.parameter(parameter) {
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
            let ty = self.graph.parameter_type(key);
            let Some(kind) = self.graph.parameter_kind(key) else {
                // It cannot be filled; Python's defaults may still do.
                let all_default = self
                    .graph
                    .parameter_inputs(key)
                    .all(|(n, i)| self.graph.nodes()[n.0].inputs[i].default.is_some());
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
        } else if self.held && !self.graph.parameter_set(id).is_empty() {
            NodeState::Pending
        } else if node.confirm && self.confirmed != Some(id) {
            let run = match self.nodes[id.0] {
                NodeState::Blocked { node, run } if node == id => run,
                _ => {
                    self.next_run += 1;
                    self.next_run - 1
                }
            };
            NodeState::Blocked { node: id, run }
        } else {
            let store = self.store_to(id, key.as_ref());
            let run = self.start(id, key, false);
            let debug = self.active.get(&run).and_then(|a| a.debug);
            self.requests.push(Request::Run {
                run,
                node: id.0,
                args,
                dark: self.dark,
                store,
                debug,
            });
            NodeState::Running { run }
        }
    }
}

/// The columns of stored results as a data frame has them.
fn columns_of(table: &database::Table) -> Vec<Column> {
    let column = |f: &database::Field| Column {
        name: f.name.clone(),
        dtype: f.dtype().to_owned(),
    };
    table.fields.iter().map(column).collect()
}

/// What a row of stored results is found by, as a selection has it: by the names
/// of the columns of the database.
fn key_values(table: &database::Table, key: &[database::Cell]) -> Vec<(String, CellValue)> {
    let value = |(column, cell): (&database::Column, &database::Cell)| {
        // Bools are integers in the database.
        let field = table.fields.iter().find(|f| f.column == column.name);
        let value = match field {
            Some(field) => typed_value(field.ty, cell),
            None => value_of(cell),
        };
        (column.name.clone(), value)
    };
    table.columns.iter().zip(key).map(value).collect()
}

/// A cell of the database as a selection has it.
fn value_of(cell: &database::Cell) -> CellValue {
    match cell {
        database::Cell::Int(number) => (*number).into(),
        // JSON has no infinity.
        database::Cell::Real(number) if !number.is_finite() => format!("{number:?}").into(),
        database::Cell::Real(number) => (*number).into(),
        database::Cell::Text(text) => text.clone().into(),
        database::Cell::Null => CellValue::Null,
    }
}

/// The same of a column of type `ty`.
fn typed_value(ty: ValueType, cell: &database::Cell) -> CellValue {
    match (ty, cell) {
        (ValueType::Bool, database::Cell::Int(number)) => (*number == 1).into(),
        _ => value_of(cell),
    }
}

/// What makes a parameter "the same" across reloads.
fn identity(graph: &Graph, key: ParamKey) -> (String, String) {
    (
        graph.parameter_label(key),
        graph.parameter_type(key).to_owned(),
    )
}

/// The state a parameter had, and what it was like.
type Remembered = (ParamState, Option<Limits>);

fn by_identity(saved: &[SavedValue]) -> HashMap<(String, String), Remembered> {
    saved
        .iter()
        .map(|s| {
            let state = ParamState {
                text: s.text.clone(),
                error: None,
                entered: s.entered,
            };
            ((s.label.clone(), s.ty.clone()), (state, s.limits.clone()))
        })
        .collect()
}

/// An earlier state of a parameter, for `key` in `graph`; `None` if it no longer
/// applies: it was the default, or the choices have changed.
fn restored(
    graph: &Graph,
    key: ParamKey,
    limits: Option<&Limits>,
    old: ParamState,
) -> Option<ParamState> {
    if !old.entered {
        return None;
    }
    let Some(kind) = graph.parameter_kind(key) else {
        return Some(old);
    };
    // Of a parameter a node defines, the choices are still to come.
    let fixed = graph.parameter_source(key).is_none()
        && (matches!(kind, Kind::Choice(_)) || limits.is_some_and(|l| l.choices.is_some()));
    // Checked again: whether text is valid is not stored.
    let state = checked(kind, limits, old.text);
    (!fixed || state.error.is_none()).then_some(state)
}

/// The state for text the user entered.
fn checked(kind: Kind<'_>, limits: Option<&Limits>, text: Option<String>) -> ParamState {
    let chosen = matches!(kind, Kind::Choice(_)) || limits.is_some_and(|l| l.choices.is_some());
    // An empty field is unset, except where the empty text is a value.
    let text = text.filter(|t| match kind {
        Kind::Value(ty) => chosen || ty.takes_empty() || !t.trim().is_empty(),
        Kind::Choice(_) => true,
    });
    let error = text.as_deref().and_then(|t| match limits {
        Some(limits) => limits.parse(kind, t).err(),
        None => kind.parse(t).err(),
    });
    ParamState {
        text,
        error,
        entered: true,
    }
}

/// The state until a value is entered: the default of the parameter, else the
/// Python default if all inputs with one agree.
fn prefill(graph: &Graph, key: ParamKey, limits: Option<&Limits>) -> ParamState {
    let state = |text| ParamState {
        text,
        error: None,
        entered: false,
    };
    let Some(kind) = graph.parameter_kind(key) else {
        return state(None);
    };
    // What chooses among branches starts with the first.
    if let ParamKey::Implicit { node, input } = key
        && let Some(Binding::Conditional(c)) = graph
            .node(node)
            .and_then(|n| n.inputs.get(input))
            .map(|i| &i.binding)
        && c.selects_itself()
    {
        return state(c.branches.first().map(|b| b.label.clone()));
    }
    if let Some(default) = limits.and_then(|l| l.default.clone()) {
        return state(Some(default));
    }
    let mut defaults = graph
        .parameter_inputs(key)
        .filter_map(|(n, i)| graph.nodes()[n.0].inputs[i].default.as_ref())
        .map(|d| d.text.as_deref());
    let Some(Some(first)) = defaults.next() else {
        return state(None);
    };
    if !defaults.all(|d| d == Some(first)) {
        return state(None);
    }
    let text = match (limits, kind) {
        (Some(limits), Kind::Value(ty)) => limits
            .entry(ty, first)
            .filter(|text| limits.parse(kind, text).is_ok()),
        _ => kind.parse(first).is_ok().then(|| first.to_owned()),
    };
    state(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{Cell, Results, Stored, Table};
    use crate::graph::GraphBuilder;
    use crate::graph::ResultKind;
    use crate::graph::{DefaultValue, Input, Storage};
    use crate::value::Choices;
    use std::sync::{Arc, Mutex};

    fn input(name: &str, ty: &str, binding: Binding) -> Input {
        Input {
            name: name.into(),
            ty: ty.into(),
            binding,
            default: None,
            choices: None,
        }
    }

    const P: ParamKey = ParamKey::Explicit {
        parameter: ParamId(0),
    };

    /// compute; bar(p); baz(p, bar); after(baz)
    fn sample() -> Graph {
        let mut g = GraphBuilder::new();
        g.add_node("compute", None, vec![], "int").unwrap();
        let p = g.add_parameter("float", None);
        let bound = Binding::Parameter { parameter: p };
        let bar = g
            .add_node(
                "bar",
                None,
                vec![input("x", "float", bound.clone())],
                "float",
            )
            .unwrap();
        let baz = g
            .add_node(
                "baz",
                None,
                vec![
                    input("y", "float", bound),
                    input("z", "float", Binding::Node { node: bar }),
                ],
                "float",
            )
            .unwrap();
        g.add_node(
            "after",
            None,
            vec![input("v", "float", Binding::Node { node: baz })],
            "float",
        )
        .unwrap();
        g.build().unwrap()
    }

    fn engine(graph: Graph) -> Engine {
        let mut e = Engine::default();
        e.set_graph(graph);
        e
    }

    fn output(text: &str) -> Output {
        Output {
            text: text.into(),
            ty: "float".into(),
            mismatch: false,
            ..Output::default()
        }
    }

    fn failure() -> Failure {
        Failure {
            message: "boom".into(),
            details: "trace".into(),
        }
    }

    /// `(run, node)` of the run requests.
    fn runs(e: &mut Engine) -> Vec<(RunId, usize)> {
        e.take_requests()
            .into_iter()
            .filter_map(|r| match r {
                Request::Run { run, node, .. } => Some((run, node)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn runs_nodes_in_dependency_order_once_values_are_there() {
        let mut e = engine(sample());
        assert_eq!(runs(&mut e), [(0, 0)]); // no parameters: runs on load
        assert_eq!(e.node_states()[1], NodeState::Waiting);
        assert_eq!(e.node_states()[3], NodeState::Waiting);

        e.set_parameter(P, Some("2".into()));
        assert_eq!(runs(&mut e), [(1, 1)]);
        assert_eq!(e.node_states()[2], NodeState::Pending);
        assert_eq!(e.node_states()[3], NodeState::Pending);

        e.done(1, output("4.0"));
        assert_eq!(
            e.take_requests(),
            [Request::Run {
                run: 2,
                node: 2,
                args: vec![
                    Arg::Value {
                        name: "y".into(),
                        ty: "float".into(),
                        text: "2".into()
                    },
                    Arg::Result {
                        name: "z".into(),
                        run: 1
                    },
                ],
                dark: false,
                store: None,
                debug: None,
            }]
        );
        // Entering the same value again changes nothing.
        e.set_parameter(P, Some("2".into()));
        assert!(e.take_requests().is_empty());
    }

    #[test]
    fn changed_input_makes_runs_stale_and_discards_their_results() {
        let mut e = engine(sample());
        e.set_parameter(P, Some("1".into()));
        runs(&mut e);
        e.set_parameter(P, Some("2".into()));
        assert_eq!(runs(&mut e), [(2, 1)]);
        let stale: Vec<_> = e.active().filter(|a| a.stale).map(|a| a.run).collect();
        assert_eq!(stale, [1]);

        e.done(1, output("old"));
        assert_eq!(e.take_requests(), [Request::Forget { runs: vec![1] }]);
        assert_eq!(e.node_states()[1], NodeState::Running { run: 2 });
        assert_eq!(e.node_states()[2], NodeState::Pending);
    }

    #[test]
    fn failures_stop_downstream_nodes() {
        let mut e = engine(sample());
        e.set_parameter(P, Some("1".into()));
        runs(&mut e);
        e.failed(1, failure());
        assert!(runs(&mut e).is_empty());
        let upstream = NodeState::UpstreamFailed { node: NodeId(1) };
        assert_eq!(e.node_states()[2], upstream);
        assert_eq!(e.node_states()[3], upstream);
        // A new value tries again.
        e.set_parameter(P, Some("3".into()));
        assert_eq!(runs(&mut e), [(2, 1)]);
        assert_eq!(e.node_states()[3], NodeState::Pending);
    }

    #[test]
    fn invalid_and_unset_values_clear_the_outputs() {
        let mut e = engine(sample());
        e.set_parameter(P, Some("1".into()));
        runs(&mut e);
        e.done(1, output("2.0"));
        e.set_parameter(P, Some("abc".into()));
        assert!(e.params()[0].state.error.is_some());
        assert_eq!(e.node_states()[1], NodeState::Waiting);
        assert_eq!(e.node_states()[3], NodeState::Waiting);
        e.set_parameter(P, Some("".into()));
        let unset = ParamState {
            entered: true,
            ..ParamState::default()
        };
        assert_eq!(e.params()[0].state, unset);
    }

    #[test]
    fn lost_worker_fails_running_and_later_nodes() {
        let mut e = engine(sample());
        e.set_parameter(P, Some("1".into()));
        e.worker_lost(failure());
        assert!(matches!(e.node_states()[0], NodeState::Failed { .. }));
        assert_eq!(e.active().count(), 0);
        e.set_parameter(P, Some("2".into()));
        assert!(matches!(e.node_states()[1], NodeState::Failed { .. }));
        assert!(e.take_requests().is_empty());
    }

    fn with_default(ty: &str, texts: &[Option<&str>]) -> Graph {
        let mut g = GraphBuilder::new();
        let p = g.add_parameter(ty, Some("p".into()));
        for (i, text) in texts.iter().enumerate() {
            let mut x = input("x", ty, Binding::Parameter { parameter: p });
            x.default = Some(DefaultValue {
                text: text.map(str::to_owned),
                repr: None,
            });
            g.add_node(format!("n{i}"), None, vec![x], ty).unwrap();
        }
        g.build().unwrap()
    }

    #[test]
    fn defaults_prefill_when_they_agree() {
        let e = engine(with_default("int", &[Some("3"), Some("3")]));
        assert_eq!(e.params()[0].state.text.as_deref(), Some("3"));
        let e = engine(with_default("int", &[Some("3"), Some("4")]));
        assert_eq!(e.params()[0].state.text, None);
        let e = engine(with_default("str", &[Some("")]));
        assert_eq!(e.params()[0].state.text.as_deref(), Some(""));
        assert!(matches!(e.node_states()[0], NodeState::Running { .. }));
    }

    #[test]
    fn unsupported_parameters_rely_on_python_defaults() {
        let mut e = engine(with_default("list", &[None]));
        assert_eq!(
            e.take_requests(),
            [Request::Run {
                run: 0,
                node: 0,
                args: vec![],
                dark: false,
                store: None,
                debug: None,
            }]
        );
        let mut g = GraphBuilder::new();
        g.add_node(
            "n",
            None,
            vec![input("x", "list", Binding::Implicit)],
            "int",
        )
        .unwrap();
        assert_eq!(
            engine(g.build().unwrap()).node_states(),
            [NodeState::Waiting]
        );
    }

    fn with_choices(options: &[&str], multiple: bool) -> Graph {
        let mut g = GraphBuilder::new();
        let p = g.add_parameter("Color", Some("p".into()));
        g.parameters[p.0].choices = Some(Choices {
            options: options.iter().map(|&o| o.to_owned()).collect(),
            multiple,
        });
        let x = input("x", "Color", Binding::Parameter { parameter: p });
        g.add_node("n", None, vec![x], "int").unwrap();
        g.build().unwrap()
    }

    #[test]
    fn choices_are_sent_as_indices() {
        let mut e = engine(with_choices(&["R", "G", "B"], false));
        assert!(runs(&mut e).is_empty());
        e.set_parameter(P, Some("G".into()));
        let choice = |indices: &[u32], multiple| Request::Run {
            run: 0,
            node: 0,
            args: vec![Arg::Choice {
                name: "x".into(),
                indices: indices.to_vec(),
                multiple,
            }],
            dark: false,
            store: None,
            debug: None,
        };
        assert_eq!(e.take_requests(), [choice(&[1], false)]);
        e.set_parameter(P, Some("X".into()));
        assert!(e.params()[0].state.error.is_some());

        // For flags, choosing none is a value.
        let mut e = engine(with_choices(&["R", "W"], true));
        e.set_parameter(P, Some("".into()));
        assert_eq!(e.take_requests(), [choice(&[], true)]);
        e.set_parameter(P, None);
        assert_eq!(e.node_states(), [NodeState::Waiting]);
    }

    #[test]
    fn reload_drops_choices_that_are_gone() {
        let mut e = engine(with_choices(&["R", "G"], false));
        e.set_parameter(P, Some("G".into()));
        e.set_graph(with_choices(&["G", "B"], false));
        assert_eq!(e.params()[0].state.text.as_deref(), Some("G"));
        e.set_graph(with_choices(&["B"], false));
        assert_eq!(e.params()[0].state, ParamState::default());
    }

    #[test]
    fn forgotten_values_are_not_carried_over_and_run_ids_stay_unique() {
        let mut e = engine(sample());
        e.set_parameter(P, Some("5".into()));
        let before = runs(&mut e);
        e.forget_values();
        e.set_graph(sample());
        assert_eq!(e.params()[0].state.text, None);
        let after = runs(&mut e);
        assert!(after[0].0 > before.last().unwrap().0);
    }

    fn saved(label: &str, ty: &str, text: Option<&str>) -> SavedValue {
        SavedValue {
            label: label.into(),
            ty: ty.into(),
            text: text.map(str::to_owned),
            entered: true,
            limits: None,
        }
    }

    #[test]
    fn saved_values_replace_defaults_of_a_new_graph() {
        let graph = || with_default("int", &[Some("3")]);
        let mut e = Engine::default();
        e.set_graph_with(graph(), &[saved("p", "int", Some("7"))]);
        assert_eq!(e.saved_values(), [saved("p", "int", Some("7"))]);
        assert_eq!(runs(&mut e), [(0, 0)]);

        // Unset stays unset, invalid stays invalid, another type does not apply.
        for (text, ty, expected) in [
            (None, "int", None),
            (Some("x"), "int", Some("x")),
            (Some("9"), "float", Some("3")),
        ] {
            let mut e = Engine::default();
            e.set_graph_with(graph(), &[saved("p", ty, text)]);
            assert_eq!(e.params()[0].state.text.as_deref(), expected);
            assert_eq!(e.params()[0].state.error.is_some(), text == Some("x"));
        }
    }

    #[test]
    fn nodes_with_parameters_are_held_until_released() {
        let mut e = Engine::default();
        e.hold();
        e.set_graph(sample());
        assert_eq!(runs(&mut e), [(0, 0)]); // no parameters
        e.release(&[saved("scale", "float", Some("1"))]);
        assert!(runs(&mut e).is_empty()); // no parameter of that name

        let mut e = Engine::default();
        e.hold();
        e.set_graph(with_default("int", &[Some("3")]));
        assert!(runs(&mut e).is_empty());
        assert_eq!(e.node_states(), [NodeState::Pending]);
        e.release(&[saved("p", "int", Some("5"))]);
        assert!(matches!(
            e.take_requests().as_slice(),
            [Request::Run { args, .. }]
                if matches!(args.as_slice(), [Arg::Value { text, .. }] if text == "5")
        ));
        // Only the first release restores.
        e.release(&[saved("p", "int", Some("6"))]);
        assert_eq!(e.params()[0].state.text.as_deref(), Some("5"));
    }

    #[test]
    fn reload_keeps_values_of_matching_parameters() {
        let mut e = engine(sample());
        e.set_parameter(P, Some("5".into()));
        e.set_graph(sample());
        assert_eq!(e.params()[0].state.text.as_deref(), Some("5"));
        assert!(matches!(e.node_states()[1], NodeState::Running { .. }));

        let mut other_type = GraphBuilder::new();
        other_type.add_parameter("int", None);
        e.set_graph(other_type.build().unwrap());
        assert_eq!(e.params()[0].state.text, None);
    }

    #[test]
    fn figures_are_drawn_again_in_other_colors() {
        let mut e = engine(sample());
        e.set_parameter(P, Some("2".into()));
        let figures = |text: &str| Output {
            figures: true,
            ..output(text)
        };
        assert_eq!(runs(&mut e), [(0, 0), (1, 1)]);
        e.done(0, output("42"));
        e.done(1, figures("plot"));
        assert_eq!(runs(&mut e), [(2, 2)]);
        e.done(2, output("1.0"));
        assert_eq!(runs(&mut e), [(3, 3)]);

        // The node with the figure and what depends on it, not the others.
        e.set_dark(true);
        let requests = e.take_requests();
        assert!(matches!(
            requests[..],
            [
                Request::Forget { .. },
                Request::Run {
                    node: 1,
                    dark: true,
                    ..
                }
            ]
        ));
        assert!(matches!(e.node_states()[0], NodeState::Done { .. }));
        assert_eq!(e.node_states()[2], NodeState::Pending);
        assert!(e.active().any(|a| a.node == NodeId(3) && a.stale));
        e.set_dark(true);
        assert!(e.take_requests().is_empty());

        // Colors changing while drawing: drawn again.
        e.set_dark(false);
        e.done(4, figures("plot"));
        assert!(matches!(
            e.take_requests()[..],
            [
                Request::Forget { .. },
                Request::Run {
                    node: 1,
                    dark: false,
                    ..
                }
            ]
        ));
    }

    /// compute; bar(p); and in the browser: show(bar, p); more(show); free()
    fn browser_sample() -> Graph {
        let mut g = GraphBuilder::new();
        let p = g.add_parameter("float", None);
        let bound = Binding::Parameter { parameter: p };
        g.add_node("compute", None, vec![], "int").unwrap();
        let bar = g
            .add_node(
                "bar",
                None,
                vec![input("x", "float", bound.clone())],
                "float",
            )
            .unwrap();
        let show = g
            .add_node(
                "show",
                None,
                vec![
                    input("a", "float", Binding::Node { node: bar }),
                    input("b", "float", bound),
                ],
                "float",
            )
            .unwrap();
        g.nodes[show.0].browser = true;
        let more = input("v", "float", Binding::Node { node: show });
        let more = g.add_node("more", None, vec![more], "float");
        g.nodes[more.unwrap().0].browser = true;
        let free = g.add_node("free", None, vec![], "float").unwrap();
        g.nodes[free.0].browser = true;
        g.build().unwrap()
    }

    #[test]
    fn the_server_leaves_browser_nodes_to_browsers() {
        let mut e = Engine::new(Place::Server);
        e.set_graph(browser_sample());
        assert_eq!(runs(&mut e), [(0, 0)]);
        assert_eq!(e.node_states()[2..], [const { NodeState::Browser }; 3]);
        e.set_parameter(P, Some("1".into()));
        assert_eq!(runs(&mut e), [(1, 1)]);
        e.done(1, output("1"));
        assert!(runs(&mut e).is_empty());
        e.worker_lost(failure());
        assert_eq!(e.node_states()[2], NodeState::Browser);

        // Without browsers, as in the native UI, all run in one place.
        let mut e = engine(browser_sample());
        assert_eq!(runs(&mut e), [(0, 4), (1, 0)]);
    }

    #[test]
    fn a_browser_computes_browser_nodes_from_what_the_server_says() {
        let mut server = Engine::new(Place::Server);
        server.set_graph(browser_sample());
        let mut e = Engine::follower(browser_sample(), 100);
        assert!(runs(&mut e).is_empty());
        let follow = |e: &mut Engine, server: &Engine, held| {
            e.follow(
                &server.params(),
                server.node_states(),
                held,
                false,
                server.flushes(),
            );
        };

        follow(&mut e, &server, false);
        assert_eq!(runs(&mut e), [(100, 4)]); // without inputs
        assert_eq!(e.node_states()[2], NodeState::Waiting);

        server.set_parameter(P, Some("1".into()));
        follow(&mut e, &server, false);
        assert_eq!(e.node_states()[2], NodeState::Pending);
        assert!(runs(&mut e).is_empty());
        server.done(1, output("2"));
        follow(&mut e, &server, false);
        let requests = e.take_requests();
        assert!(matches!(
            requests.as_slice(),
            [Request::Run { run: 101, node: 2, args, .. }]
                if matches!(args[0], Arg::Result { run: 1, .. })
        ));
        e.done(101, output("3"));
        assert_eq!(runs(&mut e), [(102, 3)]);
        // Nothing changed.
        follow(&mut e, &server, false);
        assert!(e.take_requests().is_empty());

        // A new value: what depends on it is dropped, and stale runs can be too.
        server.set_parameter(P, Some("5".into()));
        follow(&mut e, &server, false);
        assert_eq!(e.take_requests(), [Request::Forget { runs: vec![101] }]);
        assert_eq!(e.node_states()[2], NodeState::Pending);
        assert!(e.is_stale(102) && !e.is_stale(100));
        e.abandon(102);
        assert_eq!(e.active().count(), 1);

        // Held back as long as the server is.
        let mut held = Engine::follower(browser_sample(), 0);
        follow(&mut held, &engine_with_value(), true);
        assert_eq!(runs(&mut held), [(0, 4)]);
    }

    fn engine_with_value() -> Engine {
        let mut e = Engine::new(Place::Server);
        e.set_graph(browser_sample());
        e.set_parameter(P, Some("1".into()));
        e.done(1, output("2"));
        e
    }

    #[test]
    fn a_server_computes_browser_nodes_only_without_browsers() {
        let mut graph = GraphBuilder::new();
        let data = graph.add_node("data", None, vec![], "int").unwrap();
        let input = crate::graph::Input {
            name: "data".into(),
            ty: "int".into(),
            binding: Binding::Node { node: data },
            default: None,
            choices: None,
        };
        let show = graph.add_node("show", None, vec![input], "int").unwrap();
        graph.nodes[show.0].browser = true;
        let mut engine = Engine::new(Place::Server);
        engine.set_graph(graph.build().unwrap());
        engine.done(0, Output::default());
        engine.take_requests();
        assert_eq!(engine.node_states()[1], NodeState::Browser);

        engine.set_without_browsers(true);
        let run = match engine.node_states()[1] {
            NodeState::Running { run } => run,
            ref other => panic!("{other:?}"),
        };
        assert!(matches!(engine.take_requests()[..], [Request::Run { .. }]));
        engine.done(run, Output::default());
        assert!(matches!(engine.node_states()[1], NodeState::Done { .. }));

        // Back to the browsers: the server forgets its result.
        engine.set_without_browsers(false);
        assert_eq!(engine.node_states()[1], NodeState::Browser);
        assert_eq!(
            engine.take_requests(),
            [Request::Forget { runs: vec![run] }]
        );
        assert!(matches!(engine.node_states()[0], NodeState::Done { .. }));
    }

    /// `first(x)` and `second(first)`, keeping results as said.
    fn chain(first: Option<usize>, second: bool) -> Graph {
        let mut g = GraphBuilder::new();
        let x = input("x", "float", Binding::Implicit);
        let a = g.add_node("first", None, vec![x], "float").unwrap();
        let v = input("v", "float", Binding::Node { node: a });
        let b = g.add_node("second", None, vec![v], "float").unwrap();
        let storage = |cache, cache_size| Storage {
            cache,
            cache_size,
            ..Storage::default()
        };
        g.nodes[a.0].storage = storage(first.is_some(), first.filter(|&n| n > 0));
        g.nodes[b.0].storage = storage(second, None);
        g.build().unwrap()
    }

    const X: ParamKey = ParamKey::Implicit {
        node: NodeId(0),
        input: 0,
    };

    fn set(e: &mut Engine, text: &str) {
        e.set_parameter(X, Some(text.into()));
    }

    /// Where each node's result came from, with its text; `None` if not done.
    fn results(e: &Engine) -> Vec<Option<(Origin, String)>> {
        e.node_states()
            .iter()
            .map(|state| match state {
                NodeState::Done { output, origin, .. } => Some((*origin, output.text.clone())),
                _ => None,
            })
            .collect()
    }

    fn computed(text: &str) -> Option<(Origin, String)> {
        Some((Origin::Computed, text.into()))
    }

    fn cached(text: &str) -> Option<(Origin, String)> {
        Some((Origin::Cache, text.into()))
    }

    /// Finishes every run, with the node and value as the text; returns the nodes
    /// which ran.
    fn work(e: &mut Engine) -> Vec<usize> {
        let mut ran = Vec::new();
        loop {
            let new = runs(e);
            if new.is_empty() {
                return ran;
            }
            for (run, node) in new {
                let x = e.params()[0].state.text.clone().unwrap_or_default();
                e.done(run, output(&format!("{node}@{x}")));
                ran.push(node);
            }
        }
    }

    fn forgotten(requests: &[Request]) -> Vec<RunId> {
        let runs = requests.iter().filter_map(|r| match r {
            Request::Forget { runs } => Some(runs.clone()),
            _ => None,
        });
        runs.flatten().collect()
    }

    #[test]
    fn kept_results_are_used_instead_of_calling_the_function() {
        let mut e = engine(chain(Some(0), false));
        set(&mut e, "1");
        assert_eq!(work(&mut e), [0, 1]);
        set(&mut e, "2");
        // What is kept is not forgotten.
        assert_eq!(forgotten(&e.take_requests()), [1]);
        set(&mut e, "3");
        assert_eq!(runs(&mut e).len(), 1);
        set(&mut e, "1.0");
        // The same value; what depends on it is computed all the same.
        assert_eq!(results(&e), [cached("0@1"), None]);
        assert_eq!(work(&mut e), [1]);
        assert_eq!(results(&e), [cached("0@1"), computed("1@1.0")]);

        // A reload empties the cache.
        e.set_graph(chain(Some(0), false));
        assert_eq!(work(&mut e), [0, 1]);
    }

    #[test]
    fn a_kept_result_does_not_wait_for_what_is_upstream() {
        let mut e = engine(chain(None, true));
        set(&mut e, "1");
        work(&mut e);
        set(&mut e, "2");
        work(&mut e);
        set(&mut e, "1");
        // Not lazy: the first node runs again.
        assert_eq!(results(&e), [None, cached("1@1")]);
        let first = runs(&mut e);
        assert_eq!(first.len(), 1);
        e.failed(first[0].0, failure());
        assert_eq!(results(&e), [None, cached("1@1")]);
    }

    #[test]
    fn stale_results_are_kept_and_failures_are_not() {
        let mut e = engine(chain(Some(0), true));
        set(&mut e, "1");
        let one = runs(&mut e)[0].0;
        set(&mut e, "2");
        let two = runs(&mut e)[0].0;
        e.done(one, output("one"));
        assert!(forgotten(&e.take_requests()).is_empty());
        e.failed(two, failure());
        set(&mut e, "1");
        assert_eq!(results(&e)[0], cached("one"));
        set(&mut e, "2");
        assert_eq!(results(&e)[0], None);

        // One for the current values, computed for them before.
        let mut e = engine(chain(None, true));
        set(&mut e, "1");
        work(&mut e);
        set(&mut e, "2");
        let first = runs(&mut e)[0].0;
        e.done(first, output("a"));
        let second = runs(&mut e)[0].0;
        set(&mut e, "3");
        assert_eq!(results(&e), [None, None]);
        e.done(second, output("b"));
        set(&mut e, "2");
        assert_eq!(results(&e), [None, cached("b")]);
    }

    #[test]
    fn only_the_last_used_are_kept() {
        let mut e = engine(chain(Some(2), false));
        for x in ["1", "2", "1", "3"] {
            set(&mut e, x);
            work(&mut e);
        }
        set(&mut e, "1");
        assert_eq!(results(&e)[0], cached("0@1"));
        set(&mut e, "2");
        assert_eq!(results(&e)[0], None);
    }

    #[test]
    fn recomputing_does_not_use_what_is_kept() {
        let mut e = engine(chain(Some(0), true));
        set(&mut e, "1");
        work(&mut e);
        set(&mut e, "2");
        work(&mut e);
        e.recompute(NodeId(0));
        assert_eq!(e.flushes().recomputed.len(), 2);
        assert_eq!(results(&e), [None, None]);
        assert_eq!(work(&mut e), [0, 1]);
        // The other values are still there.
        set(&mut e, "1");
        assert_eq!(results(&e), [cached("0@1"), cached("1@1")]);

        // Only from the node on.
        e.recompute(NodeId(1));
        assert_eq!(work(&mut e), [1]);
        assert_eq!(results(&e), [cached("0@1"), computed("1@1")]);

        // Neither after failing.
        e.recompute(NodeId(0));
        let run = runs(&mut e)[0].0;
        e.failed(run, failure());
        set(&mut e, "2");
        set(&mut e, "1");
        assert_eq!(results(&e)[0], None);
    }

    #[test]
    fn a_run_from_before_recomputing_is_not_kept() {
        let mut e = engine(chain(Some(0), false));
        set(&mut e, "1");
        let old = runs(&mut e)[0].0;
        e.recompute(NodeId(0));
        let new = runs(&mut e)[0].0;
        e.done(new, output("new"));
        e.done(old, output("old"));
        set(&mut e, "2");
        set(&mut e, "1");
        assert_eq!(results(&e)[0], cached("new"));
    }

    #[test]
    fn clearing_removes_what_is_kept_but_not_what_is_shown() {
        let mut e = engine(chain(Some(0), true));
        set(&mut e, "1");
        work(&mut e);
        set(&mut e, "2");
        work(&mut e);
        e.take_requests();
        e.clear_results(NodeId(0));
        // Those not shown.
        assert_eq!(forgotten(&e.take_requests()), [0, 1]);
        assert_eq!(results(&e), [computed("0@2"), computed("1@2")]);
        set(&mut e, "1");
        assert_eq!(forgotten(&e.take_requests()), [2, 3]);
        assert_eq!(results(&e), [None, None]);
    }

    #[test]
    fn figures_are_kept_for_both_themes() {
        let mut e = engine(chain(Some(0), false));
        set(&mut e, "1");
        let draw = |e: &mut Engine, text: &str| {
            let (run, node) = runs(e)[0];
            assert_eq!(node, 0);
            let figures = Output {
                figures: true,
                ..output(text)
            };
            e.done(run, figures);
            runs(e);
        };
        draw(&mut e, "light");
        e.set_dark(true);
        draw(&mut e, "dark");
        e.set_dark(false);
        assert_eq!(results(&e)[0], cached("light"));
        e.set_dark(true);
        assert_eq!(results(&e)[0], cached("dark"));
    }

    #[test]
    fn a_lost_worker_loses_what_it_kept() {
        let mut e = engine(chain(Some(0), false));
        set(&mut e, "1");
        work(&mut e);
        e.worker_lost(failure());
        set(&mut e, "2");
        set(&mut e, "1");
        assert!(matches!(e.node_states()[0], NodeState::Failed { .. }));
    }

    #[test]
    fn nothing_kept_is_used_while_held() {
        let mut e = Engine::default();
        e.hold();
        e.set_graph(chain(Some(0), false));
        assert_eq!(e.node_states()[0], NodeState::Waiting);
        e.release(&[]);
        set(&mut e, "1");
        assert_eq!(work(&mut e), [0, 1]);
    }

    #[test]
    fn a_browser_follows_what_the_server_was_told_to_drop() {
        let mut graph = browser_sample().to_builder();
        graph.nodes[4].storage = Storage {
            cache: true,
            ..Storage::default()
        };
        let mut server = Engine::new(Place::Server);
        server.set_graph(graph.clone().build().unwrap());
        let mut e = Engine::follower(graph.build().unwrap(), 100);
        let follow = |e: &mut Engine, server: &Engine| {
            e.follow(
                &server.params(),
                server.node_states(),
                false,
                false,
                server.flushes(),
            );
        };
        follow(&mut e, &server);
        let run = runs(&mut e)[0].0;
        e.done(run, output("free"));

        server.recompute(NodeId(4));
        follow(&mut e, &server);
        let again = runs(&mut e)[0].0;
        assert_ne!(again, run);
        assert!(forgotten(&e.take_requests()).is_empty());
        e.done(again, output("again"));
        // Only once.
        follow(&mut e, &server);
        assert!(runs(&mut e).is_empty());

        // A browser computing again does not count.
        e.recompute(NodeId(4));
        assert_eq!(e.flushes(), server.flushes());
        let third = runs(&mut e)[0].0;
        e.done(third, output("third"));
        e.take_requests();
        server.clear_results(NodeId(4));
        follow(&mut e, &server);
        assert!(runs(&mut e).is_empty());
    }

    /// A database in memory, by table name and row.
    #[derive(Clone, Debug, Default)]
    struct Fake(Arc<Mutex<FakeState>>);

    #[derive(Debug, Default)]
    struct FakeState {
        rows: Vec<(String, Vec<Cell>, Stored)>,
        /// Results whose files were to be removed.
        discarded: Vec<Stored>,
        loads: usize,
        broken: bool,
        memory: crate::annotations::Memory,
    }

    impl Fake {
        fn check(&self) -> Result<std::sync::MutexGuard<'_, FakeState>, String> {
            let state = self.0.lock().unwrap();
            if state.broken {
                return Err("broken".into());
            }
            Ok(state)
        }
    }

    impl Results for Fake {
        fn annotations(
            &mut self,
            _: &crate::annotations::Table,
        ) -> Result<Vec<crate::annotations::Row>, String> {
            Ok(self.0.lock().unwrap().memory.saved.clone())
        }

        fn drafts(
            &mut self,
            _: &crate::annotations::Table,
        ) -> Result<Vec<crate::annotations::Draft>, String> {
            Ok(self.0.lock().unwrap().memory.drafts.clone())
        }

        fn put_draft(
            &mut self,
            _: &crate::annotations::Table,
            draft: &crate::annotations::Draft,
        ) -> Result<i64, String> {
            Ok(self.0.lock().unwrap().memory.put_draft(draft))
        }

        fn remove_draft(&mut self, _: &crate::annotations::Table, id: i64) -> Result<(), String> {
            self.0.lock().unwrap().memory.remove_draft(id);
            Ok(())
        }

        fn save_drafts(
            &mut self,
            _: &crate::annotations::Table,
        ) -> Result<Vec<crate::annotations::Row>, String> {
            Ok(self.0.lock().unwrap().memory.save_drafts())
        }

        fn revert_drafts(&mut self, _: &crate::annotations::Table) -> Result<(), String> {
            self.0.lock().unwrap().memory.drafts.clear();
            Ok(())
        }

        fn load(&mut self, table: &Table, row: &[Cell]) -> Result<Option<Stored>, String> {
            self.0.lock().unwrap().loads += 1;
            let state = self.check()?;
            let mut rows = state.rows.iter();
            let found = rows.find(|(name, r, _)| *name == table.name && r == row);
            Ok(found.map(|(.., result)| result.clone()))
        }

        fn save(&mut self, table: &Table, row: &[Cell], result: &Stored) -> Result<(), String> {
            let mut state = self.check()?;
            state
                .rows
                .retain(|(name, r, _)| *name != table.name || r != row);
            let name = table.name.clone();
            state.rows.push((name, row.to_vec(), result.clone()));
            Ok(())
        }

        fn discard(&mut self, _: &Table, result: &Stored) {
            self.0.lock().unwrap().discarded.push(result.clone());
        }

        fn count(&mut self, table: &Table) -> Result<u64, String> {
            let state = self.check()?;
            let rows = state.rows.iter().filter(|(name, ..)| *name == table.name);
            Ok(rows.count() as u64)
        }

        fn read(
            &mut self,
            table: &Table,
            _: Option<(usize, bool)>,
            offset: u64,
            limit: Option<u64>,
        ) -> Result<Vec<Vec<Cell>>, String> {
            let state = self.check()?;
            let rows = state.rows.iter().filter(|(name, ..)| *name == table.name);
            let rows = rows.filter_map(|(_, row, result)| {
                let Stored::Value(cell) = result else {
                    return None;
                };
                Some(row.iter().chain([cell]).cloned().collect())
            });
            let limit = limit.map_or(usize::MAX, |l| l as usize);
            Ok(rows.skip(offset as usize).take(limit).collect())
        }

        fn read_keys(
            &mut self,
            table: &Table,
            _: Option<(usize, bool)>,
            offset: u64,
            limit: Option<u64>,
        ) -> Result<Vec<Vec<Cell>>, String> {
            let state = self.check()?;
            let rows = state.rows.iter().filter(|(name, ..)| *name == table.name);
            let rows = rows.map(|(_, row, _)| row.clone());
            let limit = limit.map_or(usize::MAX, |l| l as usize);
            Ok(rows.skip(offset as usize).take(limit).collect())
        }

        fn clear(&mut self, table: &Table) -> Result<(), String> {
            self.check()?.rows.retain(|(name, ..)| *name != table.name);
            Ok(())
        }
    }

    /// `first(x)` and `second(first)`, the second one kept in `fake`.
    fn persisted(fake: &Fake, cache: bool) -> Engine {
        let mut g = chain(None, false).to_builder();
        let storage = Storage {
            cache,
            persist: true,
            version: Some("1".into()),
            ..Storage::default()
        };
        g.nodes[1].storage = storage;
        let g = g.build().unwrap();
        let table = crate::database::table(&g, NodeId(1), "a.py").unwrap();
        let mut e = Engine::default();
        e.set_database(Some(Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::new(fake.clone()),
            tables: [(NodeId(1), Ok(table))].into(),
            data: None,
        }));
        e.set_graph(g);
        e
    }

    /// As the worker answers for the second node.
    fn stored(value: &str) -> Output {
        Output {
            value: Some(Written::Value(value.into())),
            ..output(value)
        }
    }

    /// The value the database gave for the second node, with its run.
    fn loaded(e: &mut Engine) -> Option<(RunId, Written)> {
        e.take_requests().into_iter().find_map(|r| match r {
            Request::Load {
                run,
                node: 1,
                value,
                ..
            } => Some((run, value)),
            _ => None,
        })
    }

    /// Computes both nodes, the second one to `value`.
    fn both(e: &mut Engine, value: &str) {
        let first = runs(e);
        e.done(first[0].0, output("first"));
        let second = runs(e);
        e.done(second[0].0, stored(value));
    }

    /// `experiment(x)`, kept in `fake`; `summary`, which queries it and keeps its
    /// own results in memory and there; and `report(summary)`, cached.
    fn queried(fake: &Fake) -> Engine {
        let mut g = GraphBuilder::new();
        let x = input("x", "float", Binding::Implicit);
        let experiment = g.add_node("experiment", None, vec![x], "float").unwrap();
        let all = input(
            "all",
            "polars.DataFrame",
            Binding::Query {
                node: experiment,
                what: Query::History,
            },
        );
        let summary = g.add_node("summary", None, vec![all], "float").unwrap();
        let s = input("s", "float", Binding::Node { node: summary });
        let report = g.add_node("report", None, vec![s], "float").unwrap();
        let storage = |cache, persist: bool| Storage {
            cache,
            persist,
            version: persist.then(|| "1".into()),
            ..Storage::default()
        };
        g.nodes[experiment.0].storage = storage(false, true);
        g.nodes[summary.0].storage = storage(true, true);
        g.nodes[report.0].storage = storage(true, false);
        let tables = [experiment, summary].map(|n| {
            (
                n,
                Ok(crate::database::table(&g.clone().build().unwrap(), n, "a.py").unwrap()),
            )
        });
        let mut e = Engine::default();
        e.set_database(Some(Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::new(fake.clone()),
            tables: tables.into(),
            data: None,
        }));
        e.set_graph(g.build().unwrap());
        e
    }

    /// The runs asked for, by node, with how many rows a query gave each; loads
    /// are `None`.
    fn asked(e: &mut Engine) -> BTreeMap<usize, (RunId, Option<usize>)> {
        let requests = e.take_requests().into_iter();
        requests
            .filter_map(|request| match request {
                Request::Run {
                    run, node, args, ..
                } => {
                    let rows = args.iter().find_map(|arg| match arg {
                        Arg::History { data, .. } => Some(data.values[0].len()),
                        _ => None,
                    });
                    Some((node, (run, Some(rows.unwrap_or_default()))))
                }
                Request::Load { run, node, .. } => Some((node, (run, None))),
                _ => None,
            })
            .collect()
    }

    fn answer(e: &mut Engine, run: RunId, value: &str) {
        e.done(run, stored(value));
    }

    #[test]
    fn queries_do_not_wait_and_run_again_when_the_data_changes() {
        let fake = Fake::default();
        let mut e = queried(&fake);
        // Without a value for `x`, with nothing stored.
        let first = asked(&mut e);
        assert_eq!(first.keys().collect::<Vec<_>>(), [&1]);
        assert_eq!(first[&1].1, Some(0));
        answer(&mut e, first[&1].0, "0.0");
        let report = asked(&mut e);
        answer(&mut e, report[&2].0, "0.0");

        // Not while it is computed.
        set(&mut e, "1");
        let experiment = asked(&mut e);
        assert_eq!(experiment.keys().collect::<Vec<_>>(), [&0]);
        assert!(matches!(e.node_states()[1], NodeState::Done { .. }));
        answer(&mut e, experiment[&0].0, "10.0");
        assert!(matches!(e.node_states()[2], NodeState::Pending));
        let summary = asked(&mut e);
        assert_eq!(summary[&1].1, Some(1));
        answer(&mut e, summary[&1].0, "1.0");
        let report = asked(&mut e);
        answer(&mut e, report[&2].0, "1.0");

        // The same result again: what is computed from it stays.
        set(&mut e, "2");
        set(&mut e, "1");
        let again = asked(&mut e);
        assert!(!again.contains_key(&1), "{again:?}");
        assert!(matches!(e.node_states()[1], NodeState::Done { .. }));
        assert_eq!(e.digests().len(), 1);
    }

    #[test]
    fn results_computed_from_data_are_kept_by_it() {
        let fake = Fake::default();
        let mut e = queried(&fake);
        let first = asked(&mut e);
        answer(&mut e, first[&1].0, "0.0");
        let report = asked(&mut e);
        answer(&mut e, report[&2].0, "0.0");
        set(&mut e, "1");
        let experiment = asked(&mut e);
        answer(&mut e, experiment[&0].0, "10.0");
        let summary = asked(&mut e);
        answer(&mut e, summary[&1].0, "1.0");
        let report = asked(&mut e);
        answer(&mut e, report[&2].0, "1.0");

        // Clearing the queried node brings back the data there was at first, and
        // with it what was kept in memory, also downstream. Summary's own
        // stored results are cleared only with itself.
        e.clear_results(NodeId(0));
        assert_eq!(
            results(&e)[1..],
            [cached("0.0"), cached("0.0")],
            "{:?}",
            e.node_states()
        );
        assert!(asked(&mut e).is_empty());

        // And the database finds them across graphs.
        let mut e = queried(&fake);
        let loaded = asked(&mut e);
        assert_eq!(loaded[&1].1, None);
    }

    #[test]
    fn a_node_which_cannot_be_queried_fails_the_query() {
        let fake = Fake::default();
        let mut e = queried(&fake);
        let graph = e.graph().clone();
        e.set_database(Some(Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::new(fake.clone()),
            tables: [(NodeId(0), Err("no".into()))].into(),
            data: None,
        }));
        e.set_graph(graph);
        let NodeState::Failed { failure } = &e.node_states()[1] else {
            panic!("{:?}", e.node_states());
        };
        assert_eq!(failure.message, "cannot query `experiment`: no");
        assert!(matches!(
            e.node_states()[2],
            NodeState::UpstreamFailed { .. }
        ));
    }

    #[test]
    fn the_database_keeps_results_across_graphs() {
        let fake = Fake::default();
        let mut e = persisted(&fake, false);
        set(&mut e, "1");
        both(&mut e, "10.0");
        assert_eq!(fake.0.lock().unwrap().rows.len(), 1);
        // The value is not shown to UIs.
        assert!(matches!(
            &e.node_states()[1],
            NodeState::Done { output, .. } if output.value.is_none()
        ));

        let mut e = persisted(&fake, false);
        set(&mut e, "1.0");
        let (run, value) = loaded(&mut e).unwrap();
        assert_eq!(value, Written::Value("10.0".into()));
        // Loading is not running a function.
        assert_eq!(e.active().count(), 1);
        assert!(matches!(e.node_states()[1], NodeState::Running { .. }));
        e.done(run, output("10.0"));
        assert_eq!(results(&e)[1], Some((Origin::Database, "10.0".into())));
        assert!(e.warnings().is_empty());
        // Without a cache it is read again.
        set(&mut e, "2");
        set(&mut e, "1");
        assert!(loaded(&mut e).is_some());
    }

    #[test]
    fn what_the_database_had_is_cached_and_it_is_asked_once() {
        let fake = Fake::default();
        both(
            &mut {
                let mut e = persisted(&fake, false);
                set(&mut e, "1");
                e
            },
            "10.0",
        );
        let mut e = persisted(&fake, true);
        set(&mut e, "1");
        let (run, _) = loaded(&mut e).unwrap();
        e.done(run, output("10.0"));
        set(&mut e, "2");
        let asked = fake.0.lock().unwrap().loads;
        // Not again while nothing changes.
        e.set_dark(true);
        e.set_dark(false);
        assert_eq!(fake.0.lock().unwrap().loads, asked);
        set(&mut e, "1");
        assert_eq!(results(&e)[1], cached("10.0"));
        assert_eq!(fake.0.lock().unwrap().loads, asked);
    }

    #[test]
    fn recomputing_replaces_and_clearing_removes_rows() {
        let fake = Fake::default();
        let mut e = persisted(&fake, false);
        set(&mut e, "1");
        both(&mut e, "10.0");
        e.recompute(NodeId(1));
        let again = runs(&mut e);
        assert_eq!(again.len(), 1);
        e.done(again[0].0, stored("11.0"));
        assert_eq!(
            fake.0.lock().unwrap().rows[0].2,
            Stored::Value(Cell::Real(11.0))
        );
        e.clear_results(NodeId(0));
        assert!(fake.0.lock().unwrap().rows.is_empty());
    }

    #[test]
    fn results_which_cannot_be_stored_say_why() {
        let fake = Fake::default();
        let mut e = persisted(&fake, true);
        let warning = |e: &Engine| e.warnings().get(&NodeId(1)).cloned().unwrap_or_default();
        set(&mut e, "nan");
        assert!(warning(&e).contains("NaN"), "{}", warning(&e));
        both(&mut e, "1.0");
        assert!(warning(&e).contains("NaN"), "{}", warning(&e));
        set(&mut e, "1");
        assert_eq!(warning(&e), "");
        let first = runs(&mut e);
        e.done(first[0].0, output("first"));
        let second = runs(&mut e);
        let mismatch = Output {
            mismatch: true,
            ..output("x")
        };
        e.done(second[0].0, mismatch);
        assert!(warning(&e).contains("annotation"), "{}", warning(&e));
        // Said again with the result from the cache.
        set(&mut e, "2");
        set(&mut e, "1");
        assert!(warning(&e).contains("annotation"), "{}", warning(&e));
        assert!(fake.0.lock().unwrap().rows.is_empty());

        fake.0.lock().unwrap().broken = true;
        runs(&mut e);
        set(&mut e, "3");
        assert!(warning(&e).contains("cannot read"), "{}", warning(&e));
        both(&mut e, "3.0");
        assert!(warning(&e).contains("cannot write"), "{}", warning(&e));
        e.clear_results(NodeId(1));
        assert!(warning(&e).contains("cannot clear"), "{}", warning(&e));
    }

    #[test]
    fn a_stale_run_is_stored_for_its_values() {
        let fake = Fake::default();
        let mut e = persisted(&fake, false);
        set(&mut e, "1");
        let first = runs(&mut e);
        e.done(first[0].0, output("first"));
        let slow = runs(&mut e)[0].0;
        set(&mut e, "2");
        runs(&mut e);
        set(&mut e, "1");
        runs(&mut e);
        // It is what the node is waiting for.
        e.done(slow, stored("10.0"));
        let (run, value) = loaded(&mut e).unwrap();
        assert_eq!(value, Written::Value("10.0".into()));
        e.done(run, output("10.0"));
        assert!(results(&e)[1].is_some());
    }

    /// `first(x)` and `second(first)`, the second one an array kept in `fake`.
    fn persisted_array(fake: &Fake) -> Engine {
        let mut g = chain(None, false).to_builder();
        g.nodes[1].returns = "numpy.ndarray".into();
        g.nodes[1].stored_as = Some(ResultKind::Array);
        let storage = Storage {
            persist: true,
            version: Some("1".into()),
            ..Storage::default()
        };
        g.nodes[1].storage = storage;
        let g = g.build().unwrap();
        let table = crate::database::table(&g, NodeId(1), "a.py").unwrap();
        let mut e = Engine::default();
        e.set_database(Some(Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::new(fake.clone()),
            tables: [(NodeId(1), Ok(table))].into(),
            data: Some("/data".into()),
        }));
        e.set_graph(g);
        e
    }

    fn written(value: Written) -> Output {
        Output {
            value: Some(value),
            ..output("array")
        }
    }

    /// Runs the first node and returns the run of the second and where it is to
    /// write.
    fn run_second(e: &mut Engine) -> (RunId, Option<StoreTo>) {
        let first = runs(e);
        e.done(first[0].0, output("first"));
        e.take_requests()
            .into_iter()
            .find_map(|r| match r {
                Request::Run {
                    run,
                    node: 1,
                    store,
                    ..
                } => Some((run, store)),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn other_types_are_written_by_the_worker() {
        let fake = Fake::default();
        let mut e = persisted_array(&fake);
        set(&mut e, "1");
        let (run, store) = run_second(&mut e);
        let store = store.unwrap();
        assert_eq!(store.data, "/data");
        assert!(store.folder.starts_with("second@1-"), "{}", store.folder);
        e.done(run, written(Written::File("x".into())));
        assert_eq!(fake.0.lock().unwrap().rows[0].2, Stored::File("x".into()));

        let mut e = persisted_array(&fake);
        set(&mut e, "1");
        let load = e.take_requests().into_iter().find_map(|r| match r {
            Request::Load { value, data, .. } => Some((value, data)),
            _ => None,
        });
        assert_eq!(
            load,
            Some((Written::File("x".into()), Some("/data".into())))
        );
    }

    #[test]
    fn a_result_which_cannot_be_loaded_is_computed_instead() {
        let fake = Fake::default();
        let mut e = persisted_array(&fake);
        set(&mut e, "1");
        let (run, _) = run_second(&mut e);
        e.done(run, written(Written::File("old".into())));

        let mut e = persisted_array(&fake);
        set(&mut e, "1");
        let requests = e.take_requests();
        let load = requests.iter().find_map(|r| match r {
            Request::Load { run, .. } => Some(*run),
            _ => None,
        });
        e.failed(load.unwrap(), failure());
        // The first node was already running.
        let first = requests.iter().find_map(|r| match r {
            Request::Run { run, node: 0, .. } => Some(*run),
            _ => None,
        });
        assert_eq!(e.node_states()[1], NodeState::Pending);
        let warning = &e.warnings()[&NodeId(1)];
        assert!(warning.contains("cannot load") && warning.contains("boom"));
        e.done(first.unwrap(), output("first"));
        let again = runs(&mut e);
        assert_eq!(again[0].1, 1);
        e.done(again[0].0, written(Written::File("new".into())));
        assert_eq!(fake.0.lock().unwrap().rows[0].2, Stored::File("new".into()));
        // Said until the values change.
        assert!(e.warnings().contains_key(&NodeId(1)));
    }

    #[test]
    fn files_of_results_which_are_not_stored_are_discarded() {
        let fake = Fake::default();
        let mut e = persisted_array(&fake);
        set(&mut e, "1");
        let (run, _) = run_second(&mut e);
        // Computed again meanwhile: the run's result is not wanted.
        e.recompute(NodeId(1));
        e.done(run, written(Written::File("early".into())));
        assert_eq!(
            fake.0.lock().unwrap().discarded,
            [Stored::File("early".into())]
        );
        let (run, _) = runs(&mut e).pop().unwrap();
        e.done(run, written(Written::Error("too odd".into())));
        assert_eq!(e.warnings()[&NodeId(1)], "not stored: too odd");

        e.recompute(NodeId(1));
        let (run, _) = runs(&mut e).pop().unwrap();
        fake.0.lock().unwrap().broken = true;
        e.done(run, written(Written::File("late".into())));
        let state = fake.0.lock().unwrap();
        assert_eq!(state.discarded.last(), Some(&Stored::File("late".into())));
        assert!(state.rows.is_empty());
    }

    /// load(); bounds(load) -> Parameter[float]; select(t: bounds); show(select)
    fn defined(cache: bool) -> Graph {
        let mut g = GraphBuilder::new();
        let load = g.add_node("load", None, vec![], "float").unwrap();
        let x = input("x", "float", Binding::Node { node: load });
        let bounds = g
            .add_node("bounds", None, vec![x], "Parameter[float]")
            .unwrap();
        let p = g.add_parameter("float", Some("bounds".into()));
        g.parameters[p.0].source = Some(bounds);
        let t = input("t", "float", Binding::Parameter { parameter: p });
        let select = g.add_node("select", None, vec![t], "float").unwrap();
        g.nodes[select.0].storage = Storage {
            cache,
            ..Storage::default()
        };
        let v = input("v", "float", Binding::Node { node: select });
        g.add_node("show", None, vec![v], "float").unwrap();
        g.build().unwrap()
    }

    /// Finishes the run of a node defining a parameter.
    fn bounds(e: &mut Engine, run: RunId, max: &str, default: Option<&str>) {
        let limits = Limits {
            min: Some("0.0".into()),
            max: Some(max.into()),
            default: default.map(str::to_owned),
            ..Limits::default()
        };
        let output = Output {
            parameter: Some(Box::new(limits)),
            ..Output::default()
        };
        e.done(run, output);
    }

    /// Runs `load` and `bounds` (anew); returns the run of `bounds`.
    fn run_bounds(e: &mut Engine) -> RunId {
        let [(load, 0)] = runs(e)[..] else {
            panic!("load runs first");
        };
        e.done(load, Output::default());
        let [(run, 1)] = runs(e)[..] else {
            panic!("then bounds");
        };
        run
    }

    #[test]
    fn a_value_waits_for_the_node_saying_what_it_may_be() {
        let mut e = engine(defined(false));
        e.set_parameter(P, Some("2".into()));
        assert!(e.params()[0].pending);
        assert_eq!(e.node_states()[2], NodeState::Pending);
        let run = run_bounds(&mut e);
        bounds(&mut e, run, "3.0", None);
        assert!(!e.params()[0].pending);
        let [(select, 2)] = runs(&mut e)[..] else {
            panic!("select runs");
        };
        e.done(select, Output::default());
        let [(_, 3)] = runs(&mut e)[..] else {
            panic!("show runs");
        };

        // The node runs again: the result of the same value stays.
        e.recompute(NodeId(0));
        assert!(e.params()[0].pending);
        assert!(matches!(e.node_states()[2], NodeState::Done { .. }));
        let run = run_bounds(&mut e);
        bounds(&mut e, run, "5.0", None);
        assert!(runs(&mut e).is_empty());
        assert!(matches!(e.node_states()[2], NodeState::Done { .. }));

        // Until the value is not allowed any more, and again once it is.
        e.recompute(NodeId(0));
        let run = run_bounds(&mut e);
        bounds(&mut e, run, "1.0", None);
        assert!(e.params()[0].state.error.is_some());
        assert_eq!(e.node_states()[2], NodeState::Waiting);
        assert_eq!(e.node_states()[3], NodeState::Waiting);
        e.recompute(NodeId(0));
        let run = run_bounds(&mut e);
        bounds(&mut e, run, "2.0", None);
        assert_eq!(e.params()[0].state.error, None);
        assert!(matches!(runs(&mut e)[..], [(_, 2)]));
    }

    #[test]
    fn a_default_is_followed_until_a_value_is_entered() {
        let mut e = engine(defined(false));
        let run = run_bounds(&mut e);
        bounds(&mut e, run, "9.0", Some("4.0"));
        assert_eq!(e.params()[0].state.text.as_deref(), Some("4.0"));
        e.take_requests();
        e.recompute(NodeId(0));
        let run = run_bounds(&mut e);
        bounds(&mut e, run, "9.0", Some("5.0"));
        assert_eq!(e.params()[0].state.text.as_deref(), Some("5.0"));
        e.take_requests();

        e.set_parameter(P, Some("1".into()));
        e.take_requests();
        e.recompute(NodeId(0));
        let run = run_bounds(&mut e);
        bounds(&mut e, run, "9.0", Some("6.0"));
        assert_eq!(e.params()[0].state.text.as_deref(), Some("1"));

        // What is saved restores both.
        let saved = e.saved_values();
        let mut e = Engine::default();
        e.set_graph_with(defined(false), &saved);
        assert_eq!(e.params()[0].state.text.as_deref(), Some("1"));
        assert!(e.params()[0].limits.is_some() && e.params()[0].pending);
    }

    #[test]
    fn kept_results_do_not_wait_for_the_limits() {
        let mut e = engine(defined(true));
        e.set_parameter(P, Some("2".into()));
        let run = run_bounds(&mut e);
        bounds(&mut e, run, "3.0", None);
        let [(select, 2)] = runs(&mut e)[..] else {
            panic!("select runs");
        };
        e.done(select, Output::default());
        e.take_requests();
        e.set_parameter(P, Some("1".into()));
        e.take_requests();
        // The limits are being found again: what was kept is still shown.
        e.recompute(NodeId(0));
        e.set_parameter(P, Some("2".into()));
        assert!(e.params()[0].pending);
        assert!(matches!(
            e.node_states()[2],
            NodeState::Done {
                origin: Origin::Cache,
                ..
            }
        ));
    }

    #[test]
    fn a_failed_node_defining_a_parameter_fails_what_needs_it() {
        let mut e = engine(defined(false));
        e.set_parameter(P, Some("2".into()));
        let run = run_bounds(&mut e);
        e.failed(run, failure());
        assert_eq!(
            e.node_states()[2],
            NodeState::UpstreamFailed { node: NodeId(1) }
        );
    }

    /// `frame`, whose column `id` sets `sample`, and `detail` computed from that.
    fn selecting() -> Engine {
        let mut graph = GraphBuilder::new();
        let sample = graph.add_parameter("int", Some("sample".into()));
        let frame = graph
            .add_node("frame", None, vec![], "polars.DataFrame")
            .unwrap();
        let selector = crate::graph::Selector {
            column: "id".into(),
            parameter: sample,
        };
        graph.nodes[frame.0].select = vec![selector];
        let which = input("which", "int", Binding::Parameter { parameter: sample });
        graph.add_node("detail", None, vec![which], "int").unwrap();
        engine(graph.build().unwrap())
    }

    fn table_of(column: &str, dtype: &str) -> Output {
        Output {
            table: Some(TableInfo {
                rows: 3,
                array: false,
                columns: [Column {
                    name: column.into(),
                    dtype: dtype.into(),
                }]
                .into(),
            }),
            ..Output::default()
        }
    }

    /// Recent values kept in a list shared with the test.
    #[derive(Debug, Default)]
    struct Recents(Arc<Mutex<Vec<String>>>);

    impl crate::recent::RecentValues for Recents {
        fn values(&mut self, _: &str, _: &str) -> Result<Vec<String>, String> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn used(&mut self, _: &str, _: &str, value: &str, keep: u32) -> Result<(), String> {
            crate::recent::add(&mut self.0.lock().unwrap(), value, keep);
            Ok(())
        }

        fn forget(&mut self, _: &str, _: &str, value: &str) -> Result<(), String> {
            self.0.lock().unwrap().retain(|v| v != value);
            Ok(())
        }
    }

    #[test]
    fn values_used_are_remembered() {
        let mut graph = GraphBuilder::new();
        let p = graph.add_parameter("str", Some("p".into()));
        graph
            .add_node(
                "a",
                None,
                vec![input("x", "str", Binding::Parameter { parameter: p })],
                "int",
            )
            .unwrap();
        graph.parameters[p.0].limits = Limits {
            keep_recent: Some(2),
            max_length: Some(3),
            ..Limits::default()
        };
        let graph = graph.build().unwrap();
        let stored = Arc::new(Mutex::new(vec!["old".to_owned()]));
        let mut e = Engine::default();
        e.set_recent_values(Some(Box::new(Recents(stored.clone()))));
        e.set_graph(graph.clone());
        let key = e.graph().parameter_keys()[0];
        assert_eq!(e.params()[0].recent, ["old"]);
        // What cannot be used is not, nor the empty text or unsetting.
        for text in [Some("long text"), Some(""), None, Some("a"), Some("b")] {
            e.set_parameter(key, text.map(str::to_owned));
        }
        assert_eq!(e.params()[0].recent, ["b", "a"]);
        e.set_parameters(vec![(key, Some("a".into()))]);
        assert_eq!(*stored.lock().unwrap(), ["a", "b"]);
        e.forget_recent(key, "a");
        assert_eq!(e.params()[0].recent, ["b"]);
        // Another engine reads them.
        let mut other = Engine::default();
        other.set_recent_values(Some(Box::new(Recents(stored))));
        other.set_graph(graph.clone());
        assert_eq!(other.params()[0].recent, ["b"]);
        // Without a database they last as long as the engine.
        let mut e = engine(graph.clone());
        e.set_parameter(key, Some("c".into()));
        e.set_graph(graph);
        assert_eq!(e.params()[0].recent, ["c"]);
    }

    #[test]
    fn reset_gives_the_defaults_again_which_are_followed() {
        let mut e = engine(with_default("int", &[Some("3")]));
        let p = e.graph().parameter_keys()[0];
        let first = runs(&mut e)[0].0;
        e.set_parameter(p, Some("4".into()));
        runs(&mut e);
        e.reset_parameters();
        assert_eq!(e.params()[0].state.text.as_deref(), Some("3"));
        assert!(!e.params()[0].state.entered);
        let again = runs(&mut e);
        assert_eq!(again.len(), 1);
        assert!(again[0].0 > first);
        // Nothing to compute for what had the default already.
        e.reset_parameters();
        assert!(runs(&mut e).is_empty());
        // Which counts when the default changes.
        let saved = e.saved_values();
        let mut e = Engine::default();
        e.set_graph_with(with_default("int", &[Some("5")]), &saved);
        assert_eq!(e.params()[0].state.text.as_deref(), Some("5"));
    }

    #[test]
    fn runs_which_end_say_what_they_were_of() {
        let mut e = engine(with_default("int", &[Some("3")]));
        let p = e.graph().parameter_keys()[0];
        let first = runs(&mut e)[0].0;
        e.set_parameter(p, Some("4".into()));
        let second = runs(&mut e)[0].0;
        assert!(e.take_ended().is_empty());
        // Its input changed while it ran.
        e.done(first, output("a"));
        e.failed(
            second,
            Failure {
                message: "no".into(),
                details: String::new(),
            },
        );
        let ended = e.take_ended();
        let value = |i: usize| ended[i].params[0].value.as_deref();
        assert_eq!((ended[0].run, value(0)), (first, Some("3")));
        assert_eq!(ended[0].outcome, Outcome::Discarded);
        assert_eq!((ended[1].run, value(1)), (second, Some("4")));
        assert!(matches!(ended[1].outcome, Outcome::Failed { .. }));
        assert_eq!(ended[1].node, "n0");

        // A new graph ends what is underway.
        e.set_parameter(p, Some("5".into()));
        e.set_graph(with_default("int", &[Some("3")]));
        assert_eq!(e.take_ended()[0].outcome, Outcome::Interrupted);
    }

    #[test]
    fn reset_clears_selections() {
        let mut e = selecting();
        let table = TableRef {
            node: NodeId(0),
            path: Vec::new(),
            stored: false,
        };
        let frame = runs(&mut e)[0].0;
        e.done(frame, table_of("id", "Int64"));
        let picked = PickedRow {
            row: 1,
            values: vec![5u64.into()],
        };
        e.select_row(table, frame, picked);
        e.reset_parameters();
        assert!(e.selected().is_empty());
        assert_eq!(e.params()[0].state.text, None);
    }

    #[test]
    fn selecting_a_row_sets_parameters_until_they_change() {
        let mut e = selecting();
        let sample = ParamKey::Explicit {
            parameter: ParamId(0),
        };
        let table = TableRef {
            node: NodeId(0),
            path: Vec::new(),
            stored: false,
        };
        let frame = runs(&mut e)[0].0;
        e.done(frame, table_of("id", "Int64"));
        assert!(e.selection_warnings().is_empty());
        let picked = |row: u64, value: u64| PickedRow {
            row,
            values: vec![value.into()],
        };
        e.select_row(table.clone(), frame, picked(1, 5));
        let detail = runs(&mut e);
        assert_eq!(detail.iter().map(|r| r.1).collect::<Vec<_>>(), [1]);
        assert_eq!(e.params()[0].state.text.as_deref(), Some("5"));
        assert_eq!(e.selected()[0].mark.row, Some(1));

        // The same value by hand keeps it, another one does not.
        e.set_parameter(sample, Some("5".into()));
        assert_eq!(e.selected().len(), 1);
        let saved = e.saved_selections();
        let values = e.saved_values();
        e.set_parameter(sample, Some("6".into()));
        assert!(e.selected().is_empty());

        // A new session selects it again if the values are still those.
        let mut again = selecting();
        again.restore_selections(&saved);
        assert!(again.selected().is_empty());
        again.set_graph_with(again.graph().clone(), &values);
        again.restore_selections(&saved);
        assert_eq!(again.selected()[0].mark.row, None);

        e.select_row(table.clone(), frame, picked(2, 7));
        e.unselect(&table);
        assert_eq!(e.params()[0].state.text, None);
        assert!(e.selected().is_empty());
        // Of a run which is gone.
        e.select_row(table, frame + 100, picked(0, 1));
        assert!(e.selected().is_empty());
    }

    #[test]
    fn columns_which_cannot_set_their_parameter_are_warned_about() {
        for (output, warning) in [
            (table_of("name", "Int64"), "no column `id`"),
            (table_of("id", "String"), "does not fit"),
        ] {
            let mut e = selecting();
            let frame = runs(&mut e)[0].0;
            e.done(frame, output);
            assert!(e.selection_warnings()[&NodeId(0)].contains(warning));
        }
    }

    #[test]
    fn stored_results_restore_their_parameters_and_set_what_is_mapped() {
        let fake = Fake::default();
        let mut graph = GraphBuilder::new();
        let baseline = graph.add_parameter("float", Some("baseline".into()));
        let x = input("x", "float", Binding::Implicit);
        let node = graph
            .add_node("experiment", None, vec![x], "float")
            .unwrap();
        graph.nodes[node.0].storage = Storage {
            persist: true,
            version: Some("1".into()),
            ..Storage::default()
        };
        let selector = crate::graph::Selector {
            column: "result".into(),
            parameter: baseline,
        };
        graph.nodes[node.0].select = vec![selector];
        let table = crate::database::table(&graph.clone().build().unwrap(), node, "a.py").unwrap();
        let mut e = Engine::default();
        e.set_database(Some(Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::new(fake.clone()),
            tables: [(node, Ok(table))].into(),
            data: None,
        }));
        e.set_graph(graph.build().unwrap());
        let x = ParamKey::Implicit { node, input: 0 };
        for (value, result) in [("1.0", "10.0"), ("2.0", "20.0")] {
            e.set_parameter(x, Some(value.into()));
            let run = runs(&mut e)[0].0;
            e.done(run, stored(result));
        }
        let table = TableRef {
            node,
            path: Vec::new(),
            stored: true,
        };
        let revision = e.stored_tables()[&node].revision;
        let query = RowQuery {
            table: table.clone(),
            run: revision,
            sort: None,
            position: 0,
        };
        e.select_stored(&query);
        let texts = |e: &Engine| {
            e.params()
                .into_iter()
                .map(|p| p.state.text)
                .collect::<Vec<_>>()
        };
        // `baseline` gets the result of the row, and `x` is restored.
        assert_eq!(texts(&e), [Some("10.0".into()), Some("1.0".into())]);
        let page = e.stored_page(PageQuery {
            run: revision,
            path: Vec::new(),
            stored: Some(node),
            sort: None,
            offset: 0,
            limit: 10,
            mark: Some(e.selected()[0].mark.clone()),
        });
        assert_eq!(page.marked, Some(0));
        assert!(page.outdated.is_empty());
        e.unselect(&table);
        assert_eq!(texts(&e), [None, None]);
        // Of rows which changed meanwhile.
        e.select_stored(&RowQuery {
            run: revision + 100,
            ..query
        });
        assert!(e.selected().is_empty());
    }

    #[test]
    fn setters_set_parameters_for_the_plot_of_a_current_result() {
        let mut graph = GraphBuilder::new();
        let sample = graph.add_parameter("int", Some("sample".into()));
        let setter = input("choose", "object", Binding::Setter { parameter: sample });
        graph.add_node("plot", None, vec![setter], "int").unwrap();
        let which = input("which", "int", Binding::Parameter { parameter: sample });
        graph.add_node("detail", None, vec![which], "int").unwrap();
        let mut e = engine(graph.build().unwrap());
        // It does not wait for the value of what it sets.
        let requests = e.take_requests();
        let [Request::Run { run, args, .. }] = &requests[..] else {
            panic!("{requests:?}");
        };
        assert!(matches!(&args[..], [Arg::Setter { ty, .. }] if ty == "int"));
        let run = *run;
        e.done(run, output("plot"));
        e.set_by_plot(run + 100, vec![(sample, 3.into())]);
        assert_eq!(e.params()[0].state.text, None);
        e.set_by_plot(run, vec![(sample, 3.into())]);
        assert_eq!(e.params()[0].state.text.as_deref(), Some("3"));
        // Only what depends on it runs.
        assert_eq!(runs(&mut e).iter().map(|r| r.1).collect::<Vec<_>>(), [1]);
        e.set_by_plot(run, vec![(sample, CellValue::Null)]);
        assert_eq!(e.params()[0].state.text, None);
    }

    /// slow(x, progress, cancel); after(slow)
    fn long_running() -> Engine {
        let mut graph = GraphBuilder::new();
        let x = input("x", "int", Binding::Implicit);
        let report = input("report", "object", Binding::Progress);
        let stop = input("stop", "object", Binding::Cancel);
        let slow = graph
            .add_node("slow", None, vec![x, report, stop], "int")
            .unwrap();
        let from = input("slow", "int", Binding::Node { node: slow });
        graph.add_node("after", None, vec![from], "int").unwrap();
        engine(graph.build().unwrap())
    }

    const SLOW_X: ParamKey = ParamKey::Implicit {
        node: NodeId(0),
        input: 0,
    };

    fn started(e: &mut Engine) -> RunId {
        let requests = e.take_requests();
        let Some(Request::Run { run, args, .. }) = requests.last() else {
            panic!("{requests:?}");
        };
        assert!(matches!(args[1], Arg::Progress { .. }), "{args:?}");
        assert!(matches!(args[2], Arg::Cancel { .. }), "{args:?}");
        *run
    }

    #[test]
    fn stale_runs_are_told_to_stop() {
        let mut e = long_running();
        e.set_parameter(SLOW_X, Some("1".into()));
        let first = started(&mut e);
        e.set_parameter(SLOW_X, Some("2".into()));
        let requests = e.take_requests();
        assert_eq!(requests[0], Request::Cancel { runs: vec![first] });
        e.cancelled(first);
        // That a stale run stopped says nothing about the node.
        assert!(matches!(e.node_states()[0], NodeState::Running { .. }));
    }

    #[test]
    fn cancelled_nodes_do_not_run_again_on_their_own() {
        let mut e = long_running();
        e.set_parameter(SLOW_X, Some("1".into()));
        let run = started(&mut e);
        e.cancel(run);
        // Told once.
        e.cancel(run);
        assert_eq!(e.take_requests(), [Request::Cancel { runs: vec![run] }]);
        assert!(e.stopping());
        e.cancelled(run);
        assert!(!e.stopping());
        let cancelled = NodeState::Cancelled { node: NodeId(0) };
        assert_eq!(e.node_states(), [cancelled.clone(), cancelled.clone()]);
        e.set_dark(true);
        assert_eq!(e.node_states()[0], cancelled);
        assert!(e.take_requests().is_empty());

        e.resume(NodeId(0));
        let run = started(&mut e);
        assert_eq!(e.node_states()[1], NodeState::Pending);
        e.cancel(run);
        e.cancelled(run);
        // Another value is another computation.
        e.take_requests();
        e.set_parameter(SLOW_X, Some("2".into()));
        started(&mut e);
    }

    #[test]
    fn a_run_which_does_not_stop_keeps_its_result() {
        let mut e = long_running();
        e.set_parameter(SLOW_X, Some("1".into()));
        let run = started(&mut e);
        e.cancel(run);
        e.done(run, output("1"));
        assert!(matches!(e.node_states()[0], NodeState::Done { .. }));
    }

    #[test]
    fn progress_is_kept_by_run() {
        let mut e = long_running();
        e.set_parameter(SLOW_X, Some("1".into()));
        let run = started(&mut e);
        e.progress(run, 1.0, Some(4.0), 1.0);
        e.progress(run, 2.0, Some(4.0), 2.0);
        let active = e.active().next().unwrap();
        let progress = active.progress.unwrap().progress(2.0);
        assert_eq!(progress.remaining_secs, Some(2.0));
    }

    #[test]
    fn only_cancellable_runs_are_waited_for() {
        let mut e = engine(sample());
        assert!(!e.cancel_all());
        let mut e = long_running();
        e.set_parameter(SLOW_X, Some("1".into()));
        assert!(e.cancel_all());
    }

    /// costly(x), which is to be confirmed; after(costly)
    fn confirming() -> Engine {
        let mut graph = GraphBuilder::new();
        let x = input("x", "int", Binding::Implicit);
        let costly = graph.add_node("costly", None, vec![x], "int").unwrap();
        graph.nodes[costly.0].confirm = true;
        let from = input("costly", "int", Binding::Node { node: costly });
        graph.add_node("after", None, vec![from], "int").unwrap();
        engine(graph.build().unwrap())
    }

    fn ticket(e: &Engine) -> RunId {
        let NodeState::Blocked { node, run } = e.node_states()[0] else {
            panic!("{:?}", e.node_states());
        };
        assert_eq!(node, NodeId(0));
        // What is downstream waits with it.
        assert_eq!(e.node_states()[1], NodeState::Blocked { node, run });
        run
    }

    #[test]
    fn calls_wait_until_confirmed() {
        let mut e = confirming();
        e.set_parameter(SLOW_X, Some("1".into()));
        let first = ticket(&e);
        assert!(e.take_requests().is_empty());
        // Nothing about the inputs changed, so the question is the same.
        e.set_dark(true);
        assert_eq!(ticket(&e), first);

        e.confirm(first);
        let run = runs(&mut e)[0].0;
        e.done(run, output("1"));
        assert!(matches!(e.node_states()[0], NodeState::Done { .. }));
        // What is downstream runs, being none to ask about.
        assert_eq!(runs(&mut e).len(), 1);
        // Every call is asked about.
        e.recompute(NodeId(0));
        ticket(&e);
        assert!(runs(&mut e).is_empty());
    }

    #[test]
    fn a_confirmation_is_of_the_inputs_asked_about() {
        let mut e = confirming();
        e.set_parameter(SLOW_X, Some("1".into()));
        let old = ticket(&e);
        e.set_parameter(SLOW_X, Some("2".into()));
        assert_ne!(ticket(&e), old);
        e.confirm(old);
        assert!(runs(&mut e).is_empty());
    }

    /// a(x), lazy; b(a), lazy unless `eager`
    fn lazy(eager: bool) -> Engine {
        let mut graph = GraphBuilder::new();
        let x = input("x", "int", Binding::Implicit);
        let a = graph.add_node("a", None, vec![x], "int").unwrap();
        graph.nodes[a.0].lazy = true;
        let from = input("a", "int", Binding::Node { node: a });
        let b = graph.add_node("b", None, vec![from], "int").unwrap();
        if !eager {
            graph.nodes[b.0].lazy = true;
        }
        engine(graph.build().unwrap())
    }

    fn demand(e: &mut Engine, names: &[&str]) {
        e.set_demand(&names.iter().map(|&n| n.to_owned()).collect());
    }

    fn started_nodes(e: &mut Engine) -> Vec<usize> {
        runs(e).into_iter().map(|(_, node)| node).collect()
    }

    #[test]
    fn lazy_nodes_wait_until_in_view() {
        let mut e = lazy(false);
        e.set_parameter(SLOW_X, Some("1".into()));
        assert_eq!(e.node_states(), [NodeState::Idle, NodeState::Idle]);
        assert!(runs(&mut e).is_empty());

        // What is needed for what is in view too.
        demand(&mut e, &["b"]);
        assert_eq!(e.node_states()[1], NodeState::Pending);
        let run = runs(&mut e)[0].0;
        e.done(run, output("1"));
        let run = runs(&mut e)[0].0;
        // No longer in view: what is underway finishes, what is not stays.
        demand(&mut e, &[]);
        e.done(run, output("2"));
        assert!(matches!(e.node_states()[1], NodeState::Done { .. }));
        e.set_parameter(SLOW_X, Some("2".into()));
        assert_eq!(e.node_states(), [NodeState::Idle, NodeState::Idle]);
        assert!(started_nodes(&mut e).is_empty());
    }

    #[test]
    fn overlays_are_needed_by_what_is_in_view_and_not_waited_for() {
        let mut graph = GraphBuilder::new();
        let boxes = graph.add_node("boxes", None, vec![], "list").unwrap();
        graph.nodes[boxes.0].lazy = true;
        let img = graph.add_node("img", None, vec![], "ndarray").unwrap();
        graph.nodes[img.0].overlays = vec![boxes];
        let graph = graph.build().unwrap();
        assert_eq!(graph.upstream_nodes(img), Default::default());
        let mut e = engine(graph);
        assert_eq!(started_nodes(&mut e), [1]);
        demand(&mut e, &["img"]);
        assert_eq!(started_nodes(&mut e), [0]);
    }

    #[test]
    fn a_node_which_is_not_lazy_needs_what_it_is_bound_to() {
        let mut e = lazy(true);
        e.set_parameter(SLOW_X, Some("1".into()));
        assert_eq!(started_nodes(&mut e), [0]);
    }

    #[test]
    fn lazy_nodes_can_be_computed_once() {
        let mut e = lazy(false);
        e.set_parameter(SLOW_X, Some("1".into()));
        e.resume(NodeId(0));
        let run = runs(&mut e)[0].0;
        e.done(run, output("1"));
        assert_eq!(e.node_states()[1], NodeState::Idle);
        e.recompute(NodeId(0));
        assert_eq!(started_nodes(&mut e), [0]);
        e.set_parameter(SLOW_X, Some("2".into()));
        assert_eq!(e.node_states()[0], NodeState::Idle);
    }

    #[test]
    fn kept_results_of_lazy_nodes_are_shown_unasked() {
        let mut graph = GraphBuilder::new();
        let x = input("x", "int", Binding::Implicit);
        let a = graph.add_node("a", None, vec![x], "int").unwrap();
        graph.nodes[a.0].lazy = true;
        let storage = crate::graph::Storage {
            cache: true,
            ..Default::default()
        };
        graph.nodes[a.0].storage = storage;
        let mut e = engine(graph.build().unwrap());
        e.set_parameter(SLOW_X, Some("1".into()));
        demand(&mut e, &["a"]);
        let run = runs(&mut e)[0].0;
        e.done(run, output("1"));
        demand(&mut e, &[]);
        e.set_parameter(SLOW_X, Some("2".into()));
        assert_eq!(e.node_states(), [NodeState::Idle]);
        e.set_parameter(SLOW_X, Some("1".into()));
        assert!(matches!(e.node_states()[0], NodeState::Done { .. }));
    }

    #[test]
    fn a_lazy_node_without_its_value_is_waiting() {
        let e = lazy(true);
        assert_eq!(e.node_states()[0], NodeState::Waiting);
    }

    /// `a(p)`, `b(q)` and `pick(v)`, which takes one of them by `which`, where
    /// `all` says whether both are branches.
    fn picking(all: bool, optional: bool) -> Engine {
        let g = picking_graph(all, optional);
        let mut e = engine(g.build().unwrap());
        let key = |parameter| ParamKey::Explicit { parameter };
        e.set_parameter(key(ParamId(0)), Some("1".into()));
        e.set_parameter(key(ParamId(1)), Some("2".into()));
        e.set_parameter(key(ParamId(2)), Some("a".into()));
        e
    }

    fn picking_graph(all: bool, optional: bool) -> GraphBuilder {
        use crate::graph::{Branch, BranchSource, Conditional};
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
                vec![input("p", "int", Binding::Parameter { parameter: p })],
                "int",
            )
            .unwrap();
        let b = g
            .add_node(
                "b",
                None,
                vec![input("q", "int", Binding::Parameter { parameter: q })],
                "int",
            )
            .unwrap();
        let branch = |label: &str, node| Branch {
            label: label.into(),
            source: BranchSource::Node { node },
        };
        let mut branches = vec![branch("a", a)];
        branches.extend(all.then(|| branch("b", b)));
        let by = Binding::Conditional(Conditional {
            condition: Some(which),
            by_node: None,
            branches,
            optional,
            chosen: None,
        });
        let pick = g
            .add_node("pick", None, vec![input("v", "int", by)], "int")
            .unwrap();
        g.nodes[pick.0].storage.cache = true;
        g
    }

    fn explicit(parameter: usize) -> ParamKey {
        ParamKey::Explicit {
            parameter: ParamId(parameter),
        }
    }

    /// The arguments of the next run of `node`.
    fn args_of(e: &mut Engine, node: usize) -> Vec<Arg> {
        let found = e.take_requests().into_iter().find_map(|r| match r {
            Request::Run { node: n, args, .. } if n == node => Some(args),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("node {node} was not run"))
    }

    #[test]
    fn only_the_branch_in_use_is_computed_and_given() {
        let mut e = picking(true, false);
        // `b` is only taken as a branch which is not in use.
        assert_eq!(e.node_states()[1], NodeState::Idle);
        let started = runs(&mut e);
        assert_eq!(started.iter().map(|r| r.1).collect::<Vec<_>>(), [0]);
        e.done(started[0].0, output("1"));
        let args = args_of(&mut e, 2);
        assert!(
            matches!(args[..], [Arg::Result { run, .. }] if run == started[0].0),
            "{args:?}"
        );
    }

    #[test]
    fn what_only_another_branch_has_changes_nothing() {
        let mut e = picking(true, false);
        let a = runs(&mut e)[0].0;
        e.done(a, output("1"));
        let pick = runs(&mut e)[0].0;
        e.done(pick, output("1"));
        assert!(matches!(e.node_states()[2], NodeState::Done { .. }));
        // `q` is for the branch which is not in use.
        e.set_parameter(explicit(1), Some("5".into()));
        assert!(runs(&mut e).is_empty());
        assert!(matches!(e.node_states()[2], NodeState::Done { .. }));
        // `p` is for the one in use.
        e.set_parameter(explicit(0), Some("7".into()));
        assert_eq!(e.node_states()[2], NodeState::Pending);
        assert_eq!(started_nodes(&mut e), [0]);
    }

    #[test]
    fn choosing_another_branch_computes_it_and_the_old_one_is_not_in_use() {
        let mut e = picking(true, false);
        let a = runs(&mut e)[0].0;
        e.done(a, output("1"));
        let pick = runs(&mut e)[0].0;
        e.done(pick, output("1"));

        e.set_parameter(explicit(2), Some("b".into()));
        assert_eq!(started_nodes(&mut e), [1]);
        assert_eq!(e.node_states()[2], NodeState::Pending);
        let b = e.take_requests();
        assert!(b.is_empty());
        // `a` is not in use now.
        assert!(e.graph().inactive(NodeId(0)));
    }

    #[test]
    fn a_kept_result_is_found_by_the_branch_and_not_by_the_parameters_alone() {
        let mut e = picking(true, false);
        let a = runs(&mut e)[0].0;
        e.done(a, output("1"));
        let pick = runs(&mut e)[0].0;
        e.done(pick, output("from a"));
        e.set_parameter(explicit(2), Some("b".into()));
        let b = runs(&mut e)[0].0;
        e.done(b, output("2"));
        let second = runs(&mut e)[0].0;
        e.done(second, output("from b"));
        // Back: what was kept for `a`, not what `b` gave.
        e.set_parameter(explicit(2), Some("a".into()));
        assert!(runs(&mut e).is_empty());
        let NodeState::Done { output, .. } = &e.node_states()[2] else {
            panic!("{:?}", e.node_states());
        };
        assert_eq!(output.text, "from a");
    }

    #[test]
    fn without_a_branch_the_input_does_without_or_it_is_an_error() {
        let mut e = picking(false, true);
        e.set_parameter(explicit(2), Some("b".into()));
        let args = args_of(&mut e, 2);
        assert!(matches!(args[..], [Arg::Absent { .. }]), "{args:?}");

        let mut e = picking(false, false);
        e.set_parameter(explicit(2), Some("b".into()));
        let NodeState::Failed { failure } = &e.node_states()[2] else {
            panic!("{:?}", e.node_states());
        };
        assert!(
            failure
                .message
                .contains("`pick.v` has no source when `which` is `b`"),
            "{failure:?}"
        );
    }

    #[test]
    fn stored_results_of_conditional_bindings_restore_only_what_counted() {
        let fake = Fake::default();
        let mut g = picking_graph(true, false);
        let pick = NodeId(2);
        g.nodes[pick.0].storage = Storage {
            persist: true,
            version: Some("1".into()),
            ..Storage::default()
        };
        let table = crate::database::table(&g.clone().build().unwrap(), pick, "a.py").unwrap();
        let mut e = Engine::default();
        e.set_database(Some(Database {
            annotations: Default::default(),
            disabled: Default::default(),
            results: Box::new(fake.clone()),
            tables: [(pick, Ok(table))].into(),
            data: None,
        }));
        e.set_graph(g.build().unwrap());
        let (p, q, which) = (explicit(0), explicit(1), explicit(2));
        for (choice, value, other, result) in [("a", p, q, "7"), ("b", q, p, "8")] {
            e.set_parameter(which, Some(choice.into()));
            e.set_parameter(value, Some("4".into()));
            // The one which is not in use counts for nothing.
            e.set_parameter(other, Some("99".into()));
            for run in runs(&mut e) {
                e.done(run.0, output("4"));
            }
            for run in runs(&mut e) {
                e.done(run.0, stored(result));
            }
        }
        let rows = fake.0.lock().unwrap().rows.clone();
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows.iter().all(|(_, row, _)| row.contains(&Cell::Null)));

        e.set_parameter(p, Some("1".into()));
        e.set_parameter(q, Some("2".into()));
        e.set_parameter(which, Some("a".into()));
        let table = TableRef {
            node: pick,
            path: Vec::new(),
            stored: true,
        };
        let revision = e.stored_tables()[&pick].revision;
        let query = |position| RowQuery {
            table: table.clone(),
            run: revision,
            sort: None,
            position,
        };
        let texts = |e: &Engine| {
            e.params()
                .into_iter()
                .map(|p| p.state.text)
                .collect::<Vec<_>>()
        };
        // The row of `b`: `q` and the condition come back, `p` stays as it was.
        e.select_stored(&query(1));
        assert_eq!(
            texts(&e)[..3],
            [Some("1".into()), Some("4".into()), Some("b".into())]
        );
        e.select_stored(&query(0));
        assert_eq!(
            texts(&e)[..3],
            [Some("4".into()), Some("4".into()), Some("a".into())]
        );
    }

    /// `decide(r)`, `a(p)`, `b(q)` and `pick(v)` taking `a` or `b` by what
    /// `decide` returns; `optional` if `pick` does without.
    fn deciding(optional: bool) -> Engine {
        use crate::graph::{Branch, BranchSource, Conditional};
        let mut g = GraphBuilder::new();
        let r = g.add_parameter("int", Some("r".into()));
        let p = g.add_parameter("int", Some("p".into()));
        let q = g.add_parameter("int", Some("q".into()));
        let one = |name: &str, parameter| input(name, "int", Binding::Parameter { parameter });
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
            optional,
            chosen: None,
        });
        let pick = g
            .add_node("pick", None, vec![input("v", "int", by)], "int")
            .unwrap();
        g.nodes[pick.0].storage.cache = true;
        let mut e = engine(g.build().unwrap());
        for (parameter, value) in [(r, "1"), (p, "10"), (q, "20")] {
            e.set_parameter(ParamKey::Explicit { parameter }, Some(value.into()));
        }
        e
    }

    fn decided(label: &str) -> Output {
        Output {
            decision: Some(label.into()),
            ..output(label)
        }
    }

    #[test]
    fn a_node_waits_for_the_result_which_decides_and_takes_the_branch_it_chooses() {
        let mut e = deciding(false);
        // Only what decides is computed first.
        let started = runs(&mut e);
        assert_eq!(started.iter().map(|r| r.1).collect::<Vec<_>>(), [0]);
        assert!(!matches!(e.node_states()[3], NodeState::Done { .. }));
        e.done(started[0].0, decided("b"));
        // Not `a`, which is not in use.
        let started = runs(&mut e);
        assert_eq!(started.iter().map(|r| r.1).collect::<Vec<_>>(), [2]);
        assert!(e.graph().inactive(NodeId(1)) && !e.graph().inactive(NodeId(2)));
        e.done(started[0].0, output("20"));
        let args = args_of(&mut e, 3);
        assert!(
            matches!(args[..], [Arg::Result { run, .. }] if run == started[0].0),
            "{args:?}"
        );
    }

    #[test]
    fn what_only_the_other_branch_has_changes_nothing_for_what_a_result_decides() {
        let mut e = deciding(false);
        let decide = runs(&mut e)[0].0;
        e.done(decide, decided("a"));
        let a = runs(&mut e)[0].0;
        e.done(a, output("10"));
        let pick = runs(&mut e)[0].0;
        e.done(pick, output("10"));
        // `q` is of the branch which is not in use.
        e.set_parameter(explicit(2), Some("5".into()));
        assert!(runs(&mut e).is_empty());
        assert!(matches!(e.node_states()[3], NodeState::Done { .. }));
        // What decides, and its parameters, count: it decides again.
        e.set_parameter(explicit(0), Some("2".into()));
        assert_eq!(started_nodes(&mut e), [0]);
        assert!(!matches!(e.node_states()[3], NodeState::Done { .. }));
    }

    #[test]
    fn another_result_takes_another_branch_and_the_first_is_found_again() {
        let mut e = deciding(false);
        let decide = runs(&mut e)[0].0;
        e.done(decide, decided("a"));
        let a = runs(&mut e)[0].0;
        e.done(a, output("10"));
        let pick = runs(&mut e)[0].0;
        e.done(pick, output("from a"));

        e.set_parameter(explicit(0), Some("2".into()));
        let decide = runs(&mut e)[0].0;
        e.done(decide, decided("b"));
        let b = runs(&mut e)[0].0;
        e.done(b, output("20"));
        let pick = runs(&mut e)[0].0;
        e.done(pick, output("from b"));

        // Back to what decided for `a`: what was kept for it.
        e.set_parameter(explicit(0), Some("1".into()));
        let decide = runs(&mut e)[0].0;
        e.done(decide, decided("a"));
        assert!(runs(&mut e).is_empty());
        let NodeState::Done { output, .. } = &e.node_states()[3] else {
            panic!("{:?}", e.node_states());
        };
        assert_eq!(output.text, "from a");
    }

    #[test]
    fn a_result_which_chooses_no_branch_leaves_the_input_without_or_fails() {
        let mut e = deciding(true);
        let decide = runs(&mut e)[0].0;
        e.done(
            decide,
            Output {
                decision: None,
                ..output("c")
            },
        );
        let args = args_of(&mut e, 3);
        assert!(matches!(args[..], [Arg::Absent { .. }]), "{args:?}");

        let mut e = deciding(false);
        let decide = runs(&mut e)[0].0;
        e.done(
            decide,
            Output {
                decision: None,
                ..output("c")
            },
        );
        let NodeState::Failed { failure } = &e.node_states()[3] else {
            panic!("{:?}", e.node_states());
        };
        assert!(
            failure
                .message
                .contains("`pick.v` has no source when `decide` is `c`"),
            "{failure:?}"
        );
    }

    #[test]
    fn a_failing_node_which_decides_fails_what_waits_for_it() {
        let mut e = deciding(false);
        let decide = runs(&mut e)[0].0;
        e.failed(decide, failure());
        assert!(
            matches!(e.node_states()[3], NodeState::UpstreamFailed { node } if node == NodeId(0))
        );
        // Nothing of the branches is computed.
        assert!(runs(&mut e).is_empty());
    }

    #[test]
    fn a_node_waits_for_the_value_which_chooses() {
        let mut e = picking(true, false);
        e.set_parameter(explicit(2), None);
        assert_eq!(e.node_states()[2], NodeState::Waiting);
    }

    fn names(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|&n| n.to_owned()).collect()
    }

    fn shown(count: u64) -> Displayed {
        Displayed {
            count,
            text: format!("{count} things"),
            figures: false,
        }
    }

    /// The `debug` of the run requests, with the run.
    fn debugs(requests: &[Request]) -> Vec<(RunId, Option<RunId>)> {
        let found = requests.iter().filter_map(|r| match r {
            Request::Run { run, debug, .. } => Some((*run, *debug)),
            _ => None,
        });
        found.collect()
    }

    #[test]
    fn debug_display_computes_the_node_again_with_a_place_for_what_it_displays() {
        let mut e = engine(chain(None, false));
        set(&mut e, "1");
        work(&mut e);
        assert!(e.take_requests().is_empty());

        e.set_debug(&names(&["first"]));
        let requests = e.take_requests();
        // Without debug display, runs ask for none.
        let (run, tree) = debugs(&requests)[0];
        assert!(tree.is_some_and(|tree| tree > run));
        // And what depends on it is computed with its new result.
        assert_eq!(e.node_states()[1], NodeState::Pending);
        assert!(e.displays().is_empty());

        // Nothing changes for a node which is not debugged.
        e.done(run, output("0@1"));
        assert_eq!(runs(&mut e).len(), 1);
        assert!(debugs(&e.take_requests()).is_empty());
    }

    #[test]
    fn what_a_run_displays_is_asked_for_by_a_run_of_its_own_each_time() {
        let mut e = engine(chain(None, false));
        set(&mut e, "1");
        work(&mut e);
        e.set_debug(&names(&["first"]));
        let (run, tree) = debugs(&e.take_requests())[0];
        let tree = tree.unwrap();

        e.displayed(run, shown(1));
        let first = e.displays()[&NodeId(0)].clone();
        assert_eq!((first.source, first.of), (tree, run));
        assert_eq!(
            e.take_requests(),
            [Request::Alias {
                run: first.run,
                of: tree
            }]
        );

        // Another report is asked for by another run, and the former is forgotten.
        e.displayed(run, shown(2));
        let second = e.displays()[&NodeId(0)].clone();
        assert_ne!(second.run, first.run);
        assert_eq!(second.shown.count, 2);
        assert_eq!(
            e.take_requests(),
            [
                Request::Alias {
                    run: second.run,
                    of: tree
                },
                Request::Forget {
                    runs: vec![first.run]
                }
            ]
        );

        // It is there when the run is over, and when it fails.
        e.done(run, output("0@1"));
        assert_eq!(e.displays()[&NodeId(0)], second);
        assert!(forgotten(&e.take_requests()).is_empty());
        e.recompute(NodeId(0));
        let (again, new_tree) = debugs(&e.take_requests())[0];
        e.displayed(again, shown(1));
        e.failed(again, failure());
        assert_eq!(e.displays()[&NodeId(0)].source, new_tree.unwrap());
        assert_eq!(e.displays()[&NodeId(0)].of, again);
        // What the former run displayed went with its replacement.
        let gone = forgotten(&e.take_requests());
        assert!(gone.contains(&second.run) && gone.contains(&tree));
    }

    #[test]
    fn a_run_which_displays_nothing_replaces_what_the_one_before_did() {
        let mut e = engine(chain(None, false));
        set(&mut e, "1");
        work(&mut e);
        e.set_debug(&names(&["first"]));
        let (run, tree) = debugs(&e.take_requests())[0];
        e.displayed(run, shown(1));
        e.done(run, output("0@1"));
        let shown_run = e.displays()[&NodeId(0)].run;
        e.take_requests();

        e.recompute(NodeId(0));
        let (again, new_tree) = debugs(&e.take_requests())[0];
        // Until it displays something, what there was stays.
        assert_eq!(e.displays()[&NodeId(0)].run, shown_run);
        e.done(again, output("0@1"));
        assert!(e.displays().is_empty());
        let gone = forgotten(&e.take_requests());
        for run in [shown_run, tree.unwrap(), new_tree.unwrap()] {
            assert!(gone.contains(&run), "{run} {gone:?}");
        }
    }

    #[test]
    fn displays_of_stale_runs_and_of_nodes_without_debug_display_are_dropped() {
        let mut e = engine(chain(None, false));
        set(&mut e, "1");
        work(&mut e);
        e.set_debug(&names(&["first"]));
        let (old, old_tree) = debugs(&e.take_requests())[0];
        // The inputs change while it runs.
        set(&mut e, "2");
        e.displayed(old, shown(1));
        assert!(e.displays().is_empty());
        e.done(old, output("old"));
        assert!(forgotten(&e.take_requests()).contains(&old_tree.unwrap()));

        let (run, _) = debugs(&e.take_requests())
            .first()
            .copied()
            .unwrap_or_else(|| (runs_of(&e), None));
        e.displayed(run, shown(1));
        assert_eq!(e.displays().len(), 1);
        let shown_run = e.displays()[&NodeId(0)].run;
        e.take_requests();

        // Turning it off drops them, and does not compute anything again.
        e.set_debug(&names(&[]));
        assert!(e.displays().is_empty());
        let gone = forgotten(&e.take_requests());
        assert!(gone.contains(&shown_run));
        // Reports of a run still going are not kept.
        e.displayed(run, shown(2));
        assert!(e.displays().is_empty());
    }

    /// The run of the first node, which is running.
    fn runs_of(e: &Engine) -> RunId {
        match e.node_states()[0] {
            NodeState::Running { run } => run,
            ref other => panic!("{other:?}"),
        }
    }

    #[test]
    fn nodes_with_debug_display_neither_use_nor_make_kept_results() {
        let mut e = engine(chain(Some(0), false));
        set(&mut e, "1");
        work(&mut e);
        set(&mut e, "2");
        work(&mut e);
        set(&mut e, "1");
        // The first value is kept.
        assert_eq!(results(&e)[0], cached("0@1"));
        work(&mut e);

        e.set_debug(&names(&["first"]));
        assert_eq!(work(&mut e), [0, 1]);
        assert_eq!(results(&e)[0], computed("0@1"));
        set(&mut e, "2");
        // Not from the cache, which had it.
        assert_eq!(work(&mut e), [0, 1]);
        assert_eq!(results(&e)[0], computed("0@2"));

        // What was kept before is used again once it is off.
        e.set_debug(&names(&[]));
        set(&mut e, "1");
        assert_eq!(results(&e)[0], cached("0@1"));
    }

    #[test]
    fn figures_displayed_are_drawn_again_when_the_colors_change() {
        let mut e = engine(chain(None, false));
        set(&mut e, "1");
        work(&mut e);
        e.set_debug(&names(&["first"]));
        let (run, _) = debugs(&e.take_requests())[0];
        e.displayed(
            run,
            Displayed {
                figures: true,
                ..shown(1)
            },
        );
        e.done(run, output("0@1"));
        runs(&mut e);
        e.set_dark(true);
        assert_eq!(debugs(&e.take_requests()).len(), 1);
        assert_eq!(e.node_states()[0], NodeState::Running { run: runs_of(&e) });
    }

    #[test]
    fn a_new_graph_has_no_displays() {
        let mut e = engine(chain(None, false));
        set(&mut e, "1");
        work(&mut e);
        e.set_debug(&names(&["first"]));
        let (run, _) = debugs(&e.take_requests())[0];
        e.displayed(run, shown(1));
        e.set_graph(chain(None, false));
        assert!(e.displays().is_empty());
        // The names stay, as the user chose them.
        set(&mut e, "1");
        assert!(debugs(&e.take_requests())[0].1.is_some());
    }

    #[test]
    fn nodes_with_debug_display_neither_load_nor_store_results() {
        let fake = Fake::default();
        let mut e = persisted(&fake, false);
        set(&mut e, "1");
        both(&mut e, "10.0");
        assert_eq!(fake.0.lock().unwrap().rows.len(), 1);

        let mut e = persisted(&fake, false);
        e.set_debug(&names(&["second"]));
        set(&mut e, "1.0");
        let first = runs(&mut e);
        e.done(first[0].0, output("first"));
        // What the database has is not loaded: the function is called.
        let requests = e.take_requests();
        assert!(requests.iter().all(|r| !matches!(r, Request::Load { .. })));
        let (run, tree) = debugs(&requests)[0];
        assert!(tree.is_some());
        e.done(run, stored("20.0"));
        assert_eq!(results(&e)[1], computed("20.0"));
        // Nor is the result stored.
        assert_eq!(fake.0.lock().unwrap().rows.len(), 1);
    }
}
