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
mod tests;
