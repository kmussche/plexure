//! Decides what to compute. The [`Engine`] holds the graph, the values given to its
//! parameters in a tree of contexts (the root, and contexts below it which set
//! some values and take the others from their parent, see
//! `engine/contexts.rs`; one of them is the main context, see
//! [`Engine::set_main`]), the graphs in use by the branches they
//! choose (see `engine/chosen.rs`) and the state of every instance of a node
//! (see `engine/instances.rs`), which contexts agreeing on what it depends on
//! share. It runs nothing itself: it emits [`Request`]s for a worker and is told
//! the outcomes, so it needs no Python, threads or clock.

use crate::FIRST_SESSION_CONTEXT;
use crate::cache::TrackedData;
use crate::cache::{Entry, Key};
use crate::database::{self, Database};
use crate::graph::Query;
use crate::graph::{
    Binding, BranchSource, Conditional, Direction, EdgeKind, Graph, Input, NodeId, ParamId,
    ParamKey, Vertex,
};
use crate::history::{Outcome, RunContext, RunParam};
use crate::protocol::{
    AnnotationForm, Arg, Digest, Displayed, Failure, FileStates, Files, Output, ParamArg, Request,
    RunId, StoreTo, Written,
};
use crate::table::is_dataframe;

mod annotating;
mod carry;
mod chosen;
mod contexts;
mod demand;
mod disabled;
mod instances;
mod memory;
mod params;
mod queue;
mod runs;
mod stamps;
mod stored;
use crate::recent::RecentValues;
use crate::saved::SavedValue;
use crate::select::{
    self, CellValue, Mark, PickedRow, RowQuery, SavedSelection, Selected, TableRef,
};
use crate::state::{Confirmation, StoredTable, Upcoming};
use crate::table::{Page, PageQuery};
use crate::value::{Kind, Limits};
use chosen::{Choice, Chosen};
use contexts::{Context, Contexts, Overrides};
pub use carry::Carried;
pub use stamps::{DIRECTORY, FileStamps};
pub use contexts::{FIRST_HIDDEN_CONTEXT, Priority};
use demand::Demand;
pub use instances::{ContextId, ROOT};
use instances::{Instance, Instances, Resolved};
use memory::Memory;
use params::Params;
pub use queue::DEFAULT_MAX_RUNS;
use queue::{Level, Queue, Rank};
use runs::Runs;
pub use runs::{Active, Ended};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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

/// What a parameter is, as text, where nothing sets it: its default, else that
/// of the inputs it feeds. `limits` are those it has now.
pub fn default_text(graph: &Graph, key: ParamKey, limits: Option<&Limits>) -> Option<String> {
    params::prefill(graph, key, limits).text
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
    /// Not computed, as `node` is switched off, which is this one or
    /// (directly or indirectly) upstream of it (see
    /// [`Engine::set_disabled_nodes`]).
    Disabled {
        node: NodeId,
    },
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
    Disabled(NodeId),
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

/// Whether `text`, which a parameter had before, is still one it can have as
/// far as the graph says: not if it is no longer one of the choices it has.
pub fn value_fits(graph: &Graph, key: ParamKey, text: &str) -> bool {
    let limits = match key {
        ParamKey::Explicit { parameter } => graph.parameter(parameter).map(|p| &p.limits),
        ParamKey::Implicit { .. } => None,
    };
    let state = ParamState {
        text: Some(text.to_owned()),
        error: None,
        entered: true,
    };
    params::restored(graph, key, limits, state).is_some()
}

#[derive(Debug, Default)]
pub struct Engine {
    place: Place,
    /// As it was given: what the engine chose is in [`Self::chosen`]. What
    /// is the same with every choice may be read from it.
    graph: Graph,
    /// The graph in use in each context, with the branches its values choose.
    chosen: Chosen,
    /// The values of the root context.
    params: Params,
    /// The contexts below the root.
    contexts: Contexts,
    /// The main context (see [`Self::set_main`]).
    main: ContextId,
    /// The states of what is computed, and what the nodes are in each context.
    instances: Instances,
    /// The selected rows of data frames, in the root.
    selected: Vec<Selected>,
    runs: Runs,
    /// What is ready to run but for a place, see [`Self::set_max_runs`].
    queue: Queue,
    demand: Demand,
    /// The names of the nodes the user switched off (see
    /// [`Self::set_disabled_nodes`]).
    disabled_names: BTreeSet<String>,
    /// The instance whose call was just confirmed.
    confirmed: Option<Instance>,
    requests: Vec<Request>,
    /// Which worker the requests are for: counted up whenever one replaces
    /// another (see [`Self::worker_replaced`]).
    worker: u64,
    /// The runs were asked to stop, as the worker is about to be given up:
    /// nothing new is started meanwhile.
    winding: bool,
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
    /// What was kept in memory for the graph before the next one, to be kept
    /// for that too.
    carried: Vec<Carried>,
    stamps: stamps::Stamps,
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
            // Pyodide has no threads: one run at a time.
            queue: Queue::limited(1),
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
                self.resolve(ROOT, node);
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
        dropped.extend(self.redo(ROOT, &again));
        changed.extend(again);
        self.invalidate_in(ROOT, changed);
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
        self.runs.is_cancellable(&self.graph, self.place, run)
    }

    /// Asks an unfinished run to stop, if it can be.
    fn ask_to_stop(&mut self, run: RunId) {
        let request = self.runs.ask_to_stop(&self.graph, self.place, run);
        self.requests.extend(request);
    }

    /// Asks every run which can be to stop, as before the worker is given up;
    /// returns whether there is any to wait for.
    pub fn cancel_all(&mut self) -> bool {
        let requests = self.runs.cancel_all(&self.graph, self.place);
        self.requests.extend(requests);
        self.winding = true;
        self.stopping()
    }

    /// The worker is not given up after all (the graph which was to replace it
    /// could not be loaded): what was stopped for that is computed again.
    pub fn reload_abandoned(&mut self) {
        if !std::mem::take(&mut self.winding) {
            return;
        }
        for active in self.runs.active_mut() {
            active.ending = false;
        }
        self.schedule();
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
            let (instance, stale, ending) = (active.instance.clone(), active.stale, active.ending);
            self.end(active, outcome);
            if !stale {
                let node = instance.node;
                // What was stopped as the worker goes is not what the user
                // stopped: it is computed again, by the next worker.
                let state = match ending {
                    true => NodeState::Waiting,
                    false => NodeState::Cancelled { node },
                };
                self.instances.set_of(&instance, state);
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

    /// Another worker replaces the one the requests were for: what it was doing
    /// is over ([`Outcome::Interrupted`]) and what it kept is gone. The requests
    /// not yet taken were for the one which goes, and are dropped. No run
    /// started before is counted as underway any more: whatever the engine
    /// wants of the new one it asks anew, so that a request lost on the way
    /// cannot leave a node computing for good.
    fn new_worker(&mut self) {
        self.worker += 1;
        self.winding = false;
        self.interrupt();
        self.requests.clear();
    }

    /// Another worker replaces the one the requests were for, for the same
    /// graph: every run underway is ended, and every node whose result the old
    /// worker kept is computed again, by the new one.
    pub fn worker_replaced(&mut self) {
        self.new_worker();
        self.broken = None;
        self.forget_stored();
        self.invalidate_everywhere(|graph| graph.nodes().iter().map(|n| n.id).collect());
        self.requests.clear();
        self.schedule();
    }

    /// Which worker the runs started now are for, see [`Self::worker_replaced`].
    pub fn worker(&self) -> u64 {
        self.worker
    }

    /// Every run which is underway, with those which only take a result from
    /// the database, which a worker is to know of.
    pub fn underway(&self) -> Vec<RunId> {
        self.runs.underway().map(|a| a.run).collect()
    }

    /// A run the worker was sent does not know: its request or its answer was
    /// lost. It ends as [`Outcome::Lost`] and what it computed is computed again.
    pub fn lost(&mut self, run: RunId) {
        let Some(active) = self.runs.remove(run) else {
            return;
        };
        let (instance, stale) = (active.instance.clone(), active.stale);
        self.end(active, Outcome::Lost);
        if !stale {
            self.instances.set_of(&instance, NodeState::Waiting);
        }
        self.schedule();
    }

    /// Notes how a run ended. That of a stale one does not matter: its result
    /// is discarded.
    fn end(&mut self, active: Active, outcome: Outcome) {
        self.end_display(&active);
        self.runs.note_ended(active, outcome);
    }

    /// Has the worker forget what a run displayed, unless it is what is shown.
    /// A run which displayed nothing replaces what an earlier one did, in the
    /// contexts which resolve the node to the instance it ran for.
    fn end_display(&mut self, active: &Active) {
        let Some(source) = active.debug else {
            return;
        };
        if self.demand.uses(source) {
            return;
        }
        let mut dropped = Vec::new();
        if !active.stale {
            for context in self.instances.resolving(&active.instance) {
                dropped.extend(self.drop_display(context, active.node));
            }
        }
        let mut runs = vec![source];
        runs.extend(self.unused_displays(dropped));
        self.requests.push(Request::Forget { runs });
    }

    /// The user confirms the call asked about as `run`; nothing happens if the
    /// inputs have changed since.
    pub fn confirm(&mut self, run: RunId) {
        self.confirm_in(self.main, run);
    }

    /// The user confirms the call asked about as `run` in `context`, which is
    /// that of every context resolving the node to the same instance.
    pub fn confirm_in(&mut self, context: ContextId, run: RunId) {
        let asked = |(node, state): (NodeId, &NodeState)| {
            let this = NodeState::Blocked { node, run };
            (*state == this).then_some(node)
        };
        // Also what an input overriding parameters waits for.
        let found = self.with_hidden(context).into_iter().find_map(|context| {
            let node = self.instances.iter_in(context).find_map(asked)?;
            Some((context, node))
        });
        let Some((context, node)) = found else {
            return;
        };
        self.confirmed = self.instances.instance_in(context, node).cloned();
        self.instances.set_in(context, node, NodeState::Waiting);
        self.schedule();
        self.confirmed = None;
    }

    /// The calls which wait to be confirmed, once for each context which
    /// shows them: the one which has the node waiting, or for an input
    /// overriding parameters the one of the node with that input. The main
    /// context comes first, and what a context has itself before what it asks
    /// for by overriding.
    pub fn confirmations(&self) -> Vec<Confirmation> {
        let mut ids = self.contexts.ids();
        ids.sort_by_key(|&c| (self.contexts.is_hidden(c), c != self.main, c));
        let mut found: Vec<Confirmation> = Vec::new();
        for context in ids.into_iter().filter(|&c| !self.dormant(c)) {
            let visible = self.contexts.visible(context);
            for (node, state) in self.instances.iter_in(context) {
                let NodeState::Blocked { node: asked, run } = *state else {
                    continue;
                };
                // Only where it is the node itself which asks.
                let known = |c: &Confirmation| c.run == run && c.context == visible;
                if asked != node || found.iter().any(known) {
                    continue;
                }
                let (consumer, overridden) = self.asked_by(context, node, run);
                found.push(Confirmation {
                    node,
                    run,
                    context: visible,
                    consumer,
                    overridden,
                    params: self.run_params_in(context, node),
                });
            }
        }
        found
    }

    /// What is going to run without the user doing anything: the calls ready
    /// but for a place, in the order they would get one, then those waiting
    /// for a node upstream, upstream first. One per instance, of every
    /// context; each with the context which shows it.
    pub fn upcoming(&self) -> Vec<(ContextId, Upcoming)> {
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        let upcoming = |context: ContextId, node: NodeId, waits_for: Option<NodeId>| {
            let entry = Upcoming {
                node,
                waits_for,
                params: self.run_params_in(context, node),
                job: None,
                context: RunContext::Root,
                hidden: self.contexts.is_hidden(context),
            };
            (self.contexts.visible(context), entry)
        };
        for (context, instance) in self.queue.waiting() {
            let pending = self.instances.state_of(instance) == Some(&NodeState::Pending);
            if pending && seen.insert(instance.clone()) {
                found.push(upcoming(*context, instance.node, None));
            }
        }
        let mut ids = self.contexts.ids();
        ids.sort_by_key(|&c| (self.contexts.is_hidden(c), c != self.main, c));
        let mut later = Vec::new();
        // Of what is no instance yet, by what would be listed.
        let mut unresolved = Vec::new();
        for context in ids.into_iter().filter(|&c| !self.dormant(c)) {
            let order = self.chosen.graph(context).topological_order();
            for (position, &node) in order.iter().enumerate() {
                let waits_for = match *self.instances.state_in(context, node) {
                    NodeState::Blocked { node: asked, .. } if asked != node => Some(asked),
                    NodeState::Pending => self.awaited(context, node),
                    _ => continue,
                };
                let entry = match self.instances.instance_in(context, node) {
                    Some(instance) if !seen.insert(instance.clone()) => continue,
                    Some(_) => upcoming(context, node, waits_for),
                    None => {
                        let entry = upcoming(context, node, waits_for);
                        let listed = (node, entry.1.params.clone());
                        if unresolved.contains(&listed) {
                            continue;
                        }
                        unresolved.push(listed);
                        entry
                    }
                };
                later.push((position, entry));
            }
        }
        later.sort_by_key(|(position, _)| *position);
        found.extend(later.into_iter().map(|(_, entry)| entry));
        found
    }

    /// A node `node` takes something from which is not there yet but on its
    /// way, one giving it data rather than one which only comes before it.
    fn awaited(&self, context: ContextId, node: NodeId) -> Option<NodeId> {
        let graph = self.chosen.graph(context);
        let underway = |context: ContextId, from: NodeId| {
            matches!(
                self.instances.state_in(context, from),
                NodeState::Pending | NodeState::Running { .. } | NodeState::Blocked { .. }
            )
        };
        // What an input overriding parameters takes is in a context below.
        let overridden = |from: NodeId| {
            graph.nodes()[node.0]
                .inputs
                .iter()
                .filter_map(overrides_of)
                .any(|overrides| {
                    self.contexts.ids().into_iter().any(|below| {
                        self.contexts.get(below).is_some_and(|c| {
                            c.parent == context && c.overrides.as_ref() == Some(&overrides)
                        }) && underway(below, from)
                    })
                })
        };
        let sources = |carrying: bool| {
            graph
                .incoming(Vertex::Node(node))
                .filter(move |e| e.kind.orders() && e.kind.carries_result() == carrying)
                .filter(|e| e.kind != EdgeKind::Branch)
                .filter_map(|e| Some((e.kind, e.nodes()?.0)))
        };
        sources(true)
            .chain(sources(false))
            .find(|&(kind, from)| match kind {
                EdgeKind::Override => overridden(from),
                _ => underway(context, from),
            })
            .map(|(_, from)| from)
    }

    /// For a hidden context: the node whose input overriding parameters waits
    /// for the call `run` of `asked` there, and what is overridden on the way.
    fn asked_by(
        &self,
        mut context: ContextId,
        asked: NodeId,
        run: RunId,
    ) -> (Option<NodeId>, Vec<RunParam>) {
        let mut consumer = None;
        let mut overridden = BTreeMap::new();
        let waits = NodeState::Blocked { node: asked, run };
        while let Some(found) = self.contexts.get(context)
            && let Some(overrides) = &found.overrides
        {
            let parent = found.parent;
            let graph = self.chosen.graph(parent);
            let asking = |node: &&crate::graph::Node| {
                *self.instances.state_in(parent, node.id) == waits
                    && node
                        .inputs
                        .iter()
                        .any(|i| overrides_of(i).as_ref() == Some(overrides))
            };
            consumer = graph.nodes().iter().find(asking).map(|n| n.id);
            for (&key, value) in overrides {
                // What is overridden nearer the node is in effect there.
                overridden.entry(key).or_insert_with(|| value.clone());
            }
            context = parent;
        }
        let graph = self.chosen.graph(context);
        let overridden = overridden.into_iter().map(|(key, value)| RunParam {
            name: graph.parameter_label(key),
            value: Some(value),
        });
        (consumer, overridden.collect())
    }

    /// Runs a node the user stopped after all, or a lazy one which nothing
    /// else would.
    pub fn resume(&mut self, node: NodeId) {
        self.resume_in(self.main, node);
    }

    /// Like [`Self::resume`], in `context`, where any node may be one which
    /// nothing else would run.
    pub fn resume_in(&mut self, context: ContextId, node: NodeId) {
        if self.instances.get_in(context, node).is_none() {
            return;
        }
        // Also where an input overriding parameters takes it from.
        for context in self.with_hidden(context) {
            if self.instances.get_in(context, node) == Some(&NodeState::Cancelled { node }) {
                self.instances.set_in(context, node, NodeState::Waiting);
            }
        }
        // Also of a node computed elsewhere, for what it needs of this engine.
        if !self.computes_all(context) || self.chosen.graph(context).on_demand(node) {
            self.demand.want(context, node);
        }
        self.schedule();
    }

    /// Says which nodes have their results in view, by name.
    pub fn set_demand(&mut self, demanded: &BTreeSet<String>) {
        self.set_demand_in(self.main, demanded);
    }

    /// Says which nodes have their results in view in `context`, by name. In
    /// the main context that matters for lazy nodes only, in the others for
    /// all: they compute what is in view and what that needs.
    pub fn set_demand_in(&mut self, context: ContextId, demanded: &BTreeSet<String>) {
        if self.contexts.contains(context) && self.demand.set_demanded(context, demanded) {
            self.schedule();
        }
    }

    /// Says which nodes have their results in a tab in front, by name: what
    /// they need runs first when there are more runs ready than may be underway.
    pub fn set_visible(&mut self, visible: &BTreeSet<String>) {
        self.set_visible_in(self.main, visible);
    }

    /// Like [`Self::set_visible`], in `context`.
    pub fn set_visible_in(&mut self, context: ContextId, visible: &BTreeSet<String>) {
        if self.contexts.contains(context) && self.demand.set_visible(context, visible) {
            self.schedule();
        }
    }

    /// Lets at most `max` (at least one) runs of node functions be underway at
    /// once, those of stale runs and of runs asked to stop included, until
    /// they end; loading stored results is no run of a function. When more
    /// are ready, those of what is in front come first (see
    /// [`Self::set_visible`]), then what is in view, then what is not
    /// (jobs last), upstream before downstream, and the oldest first. A run
    /// underway is never stopped for another.
    pub fn set_max_runs(&mut self, max: usize) {
        let before = self.queue.max();
        self.queue.set_max(max);
        if self.queue.max() > before && self.queue.left() > 0 {
            self.schedule();
        }
    }

    /// How many runs of functions may be underway at once.
    pub fn max_runs(&self) -> usize {
        self.queue.max()
    }

    /// How many runs are ready but wait for a place (see [`Self::set_max_runs`]).
    pub fn queued(&self) -> usize {
        self.queue.left()
    }

    /// Says which nodes keep what they display (in the main context), by name.
    /// See [`Self::set_debug_in`].
    pub fn set_debug(&mut self, names: &BTreeSet<String>) {
        self.set_debug_in(self.main, names);
    }

    /// Says which nodes keep what they display in `context`, by name: not in
    /// the contexts below it, which are told apart (a session names those
    /// below a scope which keeps them too). Computes those which are new to
    /// it again there, and what depends on them, as their results lack it.
    /// Contexts which agree on the values of a node and both keep its display
    /// share the run. Jobs (the session's own contexts) and hidden contexts
    /// never keep displays, so that what they compute is stored as usual.
    pub fn set_debug_in(&mut self, context: ContextId, names: &BTreeSet<String>) {
        if context >= FIRST_SESSION_CONTEXT {
            return;
        }
        let Some(old) = self.demand.set_debug(context, names) else {
            return;
        };
        if !self.contexts.contains(context) {
            return;
        }
        let mut again = BTreeSet::new();
        let mut dropped = Vec::new();
        let nodes: Vec<(NodeId, bool, bool)> = self
            .graph
            .nodes()
            .iter()
            .map(|n| (n.id, old.contains(&n.name), names.contains(&n.name)))
            .collect();
        for (node, was, is) in nodes {
            if !self.owns_in(context, node) || was == is {
                continue;
            }
            if is {
                again.extend(self.with_downstream(context, node));
            } else {
                dropped.extend(self.drop_display(context, node));
            }
        }
        let unused = self.unused_displays(dropped);
        if !unused.is_empty() {
            self.requests.push(Request::Forget { runs: unused });
        }
        // The context has other instances of them now; others keep theirs.
        self.let_go(context, again);
        self.schedule();
    }

    /// The nodes which keep what they display in `context`, by name.
    pub fn debug_in(&self, context: ContextId) -> BTreeSet<String> {
        self.demand.debug(context)
    }

    /// Whether what `node` displays is kept in `context`: debug display is on
    /// for it there, and this engine computes it.
    fn is_debugged_in(&self, context: ContextId, node: NodeId) -> bool {
        self.owns_in(context, node)
            && self
                .graph
                .node(node)
                .is_some_and(|n| self.demand.is_debug(context, &n.name))
    }

    /// The nodes debug display is on for in `context` among `node` and what it
    /// takes its results from, which an instance of it tells apart.
    fn debugged_upstream(&self, context: ContextId, node: NodeId) -> Vec<NodeId> {
        if !self.demand.is_debugging(context) {
            return Vec::new();
        }
        let upstream = self.chosen.graph(context).upstream_nodes(node);
        let found = upstream.into_iter().chain([node]);
        let mut found: Vec<NodeId> = found.filter(|&n| self.is_debugged_in(context, n)).collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// Forgets what `node` displayed in `context`; returns the display it was.
    fn drop_display(&mut self, context: ContextId, node: NodeId) -> Option<Display> {
        self.demand.drop_display(context, node)
    }

    /// Of displays which are no longer kept, the runs of them which no display
    /// kept still is made of, for the worker to forget.
    fn unused_displays(&self, dropped: impl IntoIterator<Item = Display>) -> Vec<RunId> {
        let mut runs: Vec<RunId> = dropped
            .into_iter()
            .flat_map(|d| [d.run, d.source])
            .collect();
        runs.sort_unstable();
        runs.dedup();
        runs.retain(|&run| !self.demand.uses(run));
        runs
    }

    /// What nodes have displayed in the main context.
    pub fn displays(&self) -> BTreeMap<NodeId, Display> {
        self.displays_in(self.here())
    }

    /// What nodes have displayed in `context`.
    pub fn displays_in(&self, context: ContextId) -> BTreeMap<NodeId, Display> {
        self.demand.displays(context)
    }

    /// A run, which was asked to keep what it displays, has displayed something
    /// new: in every context which resolves its node to the instance it is for
    /// and keeps its display.
    pub fn displayed(&mut self, run: RunId, shown: Displayed) {
        let Some(active) = self.runs.get(run) else {
            return;
        };
        let (node, stale, instance) = (active.node, active.stale, active.instance.clone());
        let Some(source) = active.debug else {
            return;
        };
        if stale {
            return;
        }
        let contexts: Vec<ContextId> = (self.instances.resolving(&instance).into_iter())
            .filter(|&context| self.is_debugged_in(context, node))
            .collect();
        if contexts.is_empty() {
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
        let mut old = Vec::new();
        for context in contexts {
            old.extend(self.demand.show(context, node, display.clone()));
        }
        // The source stays while what replaces it is of it.
        let runs = self.unused_displays(old);
        if !runs.is_empty() {
            self.requests.push(Request::Forget { runs });
        }
    }

    /// Which nodes are to be computed in `context`: in the main context all
    /// but the lazy ones which nothing shows and no node to be computed needs,
    /// in the others what they show and what that needs. `order` is a
    /// topological one.
    fn needed(&self, context: ContextId, order: &[NodeId], off: &[Option<NodeId>]) -> Vec<bool> {
        let graph = self.chosen.graph(context);
        let mut needed = vec![false; self.instances.len()];
        let demanded = |id: NodeId| self.demand.is_demanded(context, &graph.nodes()[id.0].name);
        let all = self.computes_all(context);
        for &id in order.iter().rev() {
            needed[id.0] = (all && !graph.on_demand(id))
                || demanded(id)
                || self.demand.is_wanted(context, id)
                // Elsewhere, what defines a parameter is needed by what takes
                // it, even if that has a result: the parameter may not allow
                // the value there.
                || (!all
                    && graph.defined_parameter(id).is_some_and(|key| {
                        graph.parameter_inputs(key).any(|(to, _)| needed[to.0])
                    }))
                || graph.outgoing(Vertex::Node(id)).any(|edge| {
                    edge.nodes().is_some_and(|(_, to)| match edge.kind {
                        EdgeKind::Data | EdgeKind::Decision => {
                            needed[to.0] && off[to.0].is_none() && !self.settled(context, to)
                        }
                        // What it takes is computed in a hidden context.
                        EdgeKind::Override => false,
                        // Drawn on something in view.
                        EdgeKind::DisplayData => demanded(to),
                        // Neither waits for it.
                        EdgeKind::Query(_) | EdgeKind::Table | EdgeKind::Edits => false,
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

    /// Whether `node` will not be computed with what it is bound to now in
    /// `context`: it has been, is being, or a value of its own is missing.
    fn settled(&self, context: ContextId, node: NodeId) -> bool {
        let graph = self.chosen.graph(context);
        match *self.instances.state_in(context, node) {
            NodeState::Done { .. } | NodeState::Running { .. } | NodeState::Failed { .. } => true,
            NodeState::Cancelled { node: cancelled } if cancelled == node => true,
            NodeState::Disabled { .. } => true,
            _ => (0..graph.nodes()[node.0].inputs.len()).any(|i| {
                graph.input_parameter(node, i).is_some_and(|key| {
                    graph.parameter_kind(key).is_some()
                        && graph.parameter_source(key).is_none()
                        && self.resolved_in(context, key).is_none()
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
        let before = self.runs.underway().count();
        self.runs.abandon(run);
        // It had a place.
        if self.runs.underway().count() != before {
            self.schedule();
        }
    }

    /// Whether this engine computes `node` (in the main context).
    pub fn owns(&self, node: NodeId) -> bool {
        self.owns_in(self.main, node)
    }

    /// Whether this engine computes `node` in `context`. Browsers compute the
    /// browser nodes of the main context only: in other contexts a server does.
    fn owns_in(&self, context: ContextId, node: NodeId) -> bool {
        let browser = self.graph.node(node).is_some_and(|n| n.browser);
        match self.place {
            Place::All => true,
            Place::Server => self.without_browsers || !browser || context != self.main,
            Place::Browser => browser && context == self.main,
        }
    }

    /// Makes `context` the main context: the one which computes every node
    /// not on demand, as the root does at first, and in which the methods
    /// without `_in` act (those which read, in the root while it is not
    /// there). A session names its scope `Default`, so that the root has no
    /// values of its own: it then cannot be given any, and computes only
    /// what is demanded in it, as any other context. The context need not be
    /// there yet: it is the main one once it is made (see
    /// [`Self::set_context`]), also again after [`Self::set_graph`], which
    /// keeps what it has in view. Debug display and the browser nodes
    /// browsers compute are of the main context.
    pub fn set_main(&mut self, context: ContextId) {
        if context == self.main || context >= FIRST_HIDDEN_CONTEXT {
            return;
        }
        let old = std::mem::replace(&mut self.main, context);
        self.instances.set_main(context);
        // The root keeps nothing alive from now on (see `Self::dormant`).
        if old == ROOT {
            let all = self.graph.nodes().iter().map(|n| n.id).collect();
            self.let_go(ROOT, all);
        }
        // What is told apart in the main context: they are other instances.
        let apart: BTreeSet<NodeId> = (self.graph.nodes().iter())
            .filter(|n| n.browser)
            .map(|n| n.id)
            .collect();
        if !apart.is_empty() {
            self.let_go(old, apart.clone());
            self.let_go(context, apart);
        }
        self.schedule();
    }

    /// The main context, see [`Self::set_main`].
    pub fn main(&self) -> ContextId {
        self.main
    }

    /// The main context if it is there, else the root: where the methods
    /// without `_in` which read look.
    fn here(&self) -> ContextId {
        match self.contexts.contains(self.main) {
            true => self.main,
            false => ROOT,
        }
    }

    /// Whether `context` computes every node not on demand: whether it is
    /// the main context.
    fn computes_all(&self, context: ContextId) -> bool {
        context == self.main
    }

    /// Whether `context` is the root while another context is the main one:
    /// it has no values of its own and nothing is computed in it, so it
    /// resolves no node, lest it keep results which nobody sees alive.
    fn dormant(&self, context: ContextId) -> bool {
        context == ROOT && self.main != ROOT
    }

    /// The graph in use in the main context: with the branches its values
    /// choose, and without the optional parameters which are not used.
    pub fn graph(&self) -> &Graph {
        self.chosen.graph(self.here())
    }

    /// The graph in use in `context`, if there is such a context.
    pub fn graph_in(&self, context: ContextId) -> Option<&Graph> {
        self.contexts
            .contains(context)
            .then(|| self.chosen.graph(context))
    }

    /// The state of every node, by node: that of the instance the main context
    /// resolves it to.
    pub fn node_states(&self) -> &[NodeState] {
        self.instances.states()
    }

    /// The state of every node in `context`, if there is such a context: that
    /// of the instance it resolves the node to, which every context resolving
    /// it to the same one has.
    pub fn node_states_in(&self, context: ContextId) -> Option<Vec<NodeState>> {
        if !self.contexts.contains(context) {
            return None;
        }
        let states = self.instances.iter_in(context);
        Some(states.map(|(_, state)| state.clone()).collect())
    }

    /// The lazy nodes with `cache` which nothing needs in `context` (state
    /// [`NodeState::Idle`]) and whose result for the values there is kept in
    /// memory: showing them would cost nothing.
    pub fn cached_in(&self, context: ContextId) -> BTreeSet<NodeId> {
        let graph = self.chosen.graph(context);
        let idle = self.instances.iter_in(context);
        let idle = idle.filter(|(_, state)| matches!(state, NodeState::Idle));
        idle.map(|(id, _)| id)
            .filter(|&id| graph.nodes()[id.0].storage.cache && !self.is_debugged_in(context, id))
            .filter(|&id| {
                let (_, key) = self.identify(context, id);
                key.is_some_and(|key| {
                    !self.memory.is_fresh(id, &key)
                        && (self.memory.peek(id, &key, self.dark))
                            .is_some_and(|entry| self.stamps.hold(&entry.output.files))
                })
            })
            .collect()
    }

    /// [`Self::cached_in`] the main context.
    pub fn cached(&self) -> BTreeSet<NodeId> {
        self.cached_in(self.here())
    }

    /// The parameters as the main context has them.
    pub fn params(&self) -> Vec<Param> {
        self.params_in(self.here()).unwrap_or_default()
    }

    /// The parameters as `context` has them, if there is such a context: the
    /// values it sets or takes from its parent, and of parameters nodes define
    /// what their instances in it said.
    pub fn params_in(&self, context: ContextId) -> Option<Vec<Param>> {
        let graph = self.chosen.graph(ROOT);
        if context == ROOT {
            let keys = graph.parameter_keys().into_iter();
            let view = |key| self.params.view(graph, key, self.pending_in(ROOT, key));
            return Some(keys.map(view).collect());
        }
        self.contexts.get(context)?;
        let graph = self.chosen.graph(context);
        let param = |key| {
            let limits = self.limits_in(context, key);
            Param {
                key,
                state: self.param_state(context, key).unwrap_or_default(),
                limits: limits.cloned(),
                pending: self.pending_in(context, key),
                unused: self.unused_in(context, key),
                recent: self.params.recent_of(graph, key, limits),
            }
        };
        Some(graph.parameter_keys().into_iter().map(param).collect())
    }

    /// The state of a parameter in `context`: what is entered in the root, the
    /// value a context below it sets, else what its parent has. A value a node
    /// defines the parameter by is checked against what that node returned in
    /// the context (not while it runs again: what it says then is what
    /// counts), and one which follows the default follows its default.
    fn param_state(&self, context: ContextId, key: ParamKey) -> Option<ParamState> {
        if context == ROOT {
            return self.params.state(key).cloned();
        }
        let found = self.contexts.get(context)?;
        let kind = self.graph.parameter_kind(key)?;
        let limits = self.limits_in(context, key);
        if let Some(text) = found.values.get(&key) {
            let mut state = params::checked(kind, limits, text.clone());
            if self.graph.parameter_source(key).is_some() && self.pending_in(context, key) {
                state.error = None;
            }
            return Some(state);
        }
        let inherited = self.param_state(found.parent, key)?;
        if self.graph.parameter_source(key).is_none() || limits == self.limits_in(found.parent, key)
        {
            return Some(inherited);
        }
        if !inherited.entered {
            return Some(params::prefill(&self.graph, key, limits));
        }
        let state = params::checked(kind, limits, inherited.text);
        if state.error.is_some() && inherited.error.is_none() {
            // What this context does not allow gives way to its default.
            let default = params::prefill(&self.graph, key, limits);
            if default.text.is_some() {
                return Some(default);
            }
        }
        Some(state)
    }

    /// What a parameter is limited to in `context`: of one a node defines,
    /// what that node last returned there, else in the parent.
    fn limits_in(&self, mut context: ContextId, key: ParamKey) -> Option<&Limits> {
        loop {
            if context == ROOT {
                return self.params.limits(key);
            }
            let found = self.contexts.get(context)?;
            if let Some(limits) = found.limits.get(&key) {
                return Some(limits);
            }
            context = found.parent;
        }
    }

    /// Whether the node defining an optional parameter last returned `None`
    /// in `context`, else in the parent.
    fn unused_in(&self, mut context: ContextId, key: ParamKey) -> bool {
        loop {
            if context == ROOT {
                return self.params.unused().contains(&key);
            }
            let Some(found) = self.contexts.get(context) else {
                return false;
            };
            if let Some(&unused) = found.unused.get(&key) {
                return unused;
            }
            context = found.parent;
        }
    }

    /// The optional parameters which are not used in `context`.
    fn unused_set(&self, context: ContextId) -> BTreeSet<ParamKey> {
        if context == ROOT {
            return self.params.unused().clone();
        }
        let keys = self.graph.parameter_keys().into_iter();
        keys.filter(|&key| self.unused_in(context, key)).collect()
    }

    /// Whether the node defining a parameter has no current result in
    /// `context`.
    fn pending_in(&self, context: ContextId, key: ParamKey) -> bool {
        self.graph.parameter_source(key).is_some_and(|source| {
            !matches!(
                self.instances.get_in(context, source),
                Some(NodeState::Done { .. })
            )
        })
    }

    /// What functions get for a parameter in `context`, if it has a value.
    /// While what it is like is not known, as it was last, without checking
    /// the limits.
    fn resolved_in(&self, context: ContextId, key: ParamKey) -> Option<String> {
        let graph = self.chosen.graph(context);
        let pending = self.pending_in(context, key);
        if context == ROOT {
            return self.params.resolved(graph, key, pending);
        }
        let state = self.param_state(context, key)?;
        params::value_of(graph, key, &state, self.limits_in(context, key), pending)
    }

    /// What the entered text stands for in `context` by what was last known.
    fn last_resolved_in(&self, context: ContextId, key: ParamKey) -> Option<String> {
        let graph = self.chosen.graph(context);
        if context == ROOT {
            return self.params.last_resolved(graph, key);
        }
        let state = self.param_state(context, key)?;
        params::last_value(graph, key, &state, self.limits_in(context, key))
    }

    fn resolved_all(&self) -> BTreeMap<ParamKey, Option<String>> {
        let keys = self.params.keys();
        keys.map(|&key| (key, self.resolved_in(ROOT, key)))
            .collect()
    }

    /// What `contexts` resolve `keys` to, by context.
    fn values_in(&self, contexts: &[ContextId], keys: &[ParamKey]) -> Vec<Vec<Option<String>>> {
        let values = |&context: &ContextId| {
            let resolved = keys.iter().map(|&key| self.resolved_in(context, key));
            resolved.collect()
        };
        contexts.iter().map(values).collect()
    }

    /// Has each of `contexts` let go of what depends on those of `keys` whose
    /// values changed since they were `before` (by [`Self::values_in`]).
    fn release_changed(
        &mut self,
        contexts: &[ContextId],
        keys: &[ParamKey],
        before: Vec<Vec<Option<String>>>,
    ) {
        for (&context, before) in contexts.iter().zip(before) {
            let mut nodes = BTreeSet::new();
            for (&key, before) in keys.iter().zip(before) {
                if before != self.resolved_in(context, key) {
                    nodes.extend(self.chosen.graph(context).downstream_set(key));
                }
            }
            if !nodes.is_empty() {
                self.let_go(context, nodes);
            }
        }
    }

    /// Takes over what the node `node` returned in `context` for the
    /// parameter it defines, there and in the contexts which take it from
    /// there.
    fn apply(&mut self, context: ContextId, node: NodeId) {
        let Some(key) = self.chosen.graph(context).defined_parameter(node) else {
            return;
        };
        let Some(NodeState::Done { output, .. }) = self.instances.get_in(context, node) else {
            return;
        };
        let returned = output.parameter.as_deref().cloned();
        // `None`: not used, until it returns a parameter again. What it was like
        // and the value stay.
        let optional = matches!(key, ParamKey::Explicit { parameter }
            if self.chosen.graph(context).parameter(parameter).is_some_and(|p| p.optional));
        let unused = optional && returned.is_none();
        let mut below = self.contexts.with_descendants(context);
        below.remove(0);
        if self.set_unused(context, key, unused) {
            self.use_branches(context);
            for &other in &below {
                self.use_branches(other);
            }
        }
        if unused {
            return;
        }
        let limits = returned.unwrap_or_default();
        // What may have been computed with meanwhile.
        let before = self.last_resolved_in(context, key);
        let others = self.values_in(&below, &[key]);
        let news = self.limits_in(context, key) != Some(&limits);
        if !self.define(context, key, limits) {
            return;
        }
        if news {
            self.give_way(context, &below, key);
        }
        if before != self.resolved_in(context, key) {
            self.let_go(context, self.chosen.graph(context).downstream_set(key));
        }
        self.release_changed(&below, &[key], others);
        self.prune_selections_in(context);
    }

    /// Replaces, by the default, what `context` (below the root) and those
    /// `below` it set for a parameter whose node now allows other values.
    fn give_way(&mut self, context: ContextId, below: &[ContextId], key: ParamKey) {
        for &id in std::iter::once(&context).chain(below) {
            if self.pending_in(id, key) {
                continue;
            }
            let value = (self.contexts.get(id)).and_then(|c| c.values.get(&key)?.as_deref());
            let replacement = value.and_then(|text| self.replacement_in(id, key, text));
            if let Some(default) = replacement
                && let Some(found) = self.contexts.get_mut(id)
            {
                found.values.insert(key, Some(default));
            }
        }
    }

    /// The default `text` gives way to in `context`, if it is not allowed there
    /// and there is one.
    fn replacement_in(&self, context: ContextId, key: ParamKey, text: &str) -> Option<String> {
        let kind = self.graph.parameter_kind(key)?;
        let limits = self.limits_in(context, key);
        params::checked(kind, limits, Some(text.to_owned())).error?;
        params::prefill(&self.graph, key, limits).text
    }

    /// The default which `text`, a value a parameter had before the graph was
    /// set, gives way to: `None` if it is allowed still, if there is no
    /// default, and for a parameter a node defines, whose limits are still to
    /// come.
    pub fn replacement(&self, key: ParamKey, text: &str) -> Option<String> {
        if self.graph.parameter_source(key).is_some() {
            return None;
        }
        self.replacement_in(ROOT, key, text)
    }

    /// Gives a context right below the root the defaults of the parameters it
    /// does not set, as values of its own: of a parameter a node defines only
    /// once that has returned in the context. Whether there was any.
    pub fn copy_defaults(&mut self, context: ContextId) -> bool {
        let Some(found) = self.contexts.get(context).filter(|c| c.parent == ROOT) else {
            return false;
        };
        let changes: Vec<(ParamKey, Option<String>)> = (self.graph.parameter_keys())
            .into_iter()
            .filter(|key| !found.values.contains_key(key))
            .filter(|&key| {
                self.graph.parameter_source(key).is_none() || found.limits.contains_key(&key)
            })
            .filter_map(|key| {
                let limits = self.limits_in(context, key);
                let default = params::prefill(&self.graph, key, limits).text?;
                Some((key, Some(default)))
            })
            .collect();
        let any = !changes.is_empty();
        self.set_values_below(context, changes, false);
        any
    }

    /// Whether entering `text` for a parameter in `context` enters nothing, as
    /// an empty field does.
    fn is_blank(&self, context: ContextId, key: ParamKey, text: &Option<String>) -> bool {
        self.graph.parameter_kind(key).is_some_and(|kind| {
            let limits = self.limits_in(context, key);
            params::checked(kind, limits, text.clone()).text.is_none()
        })
    }

    /// Notes whether the node defining `key` returned `None` in `context`;
    /// `true` if that is news there.
    fn set_unused(&mut self, context: ContextId, key: ParamKey, unused: bool) -> bool {
        if context == ROOT {
            return self.params.set_unused(key, unused);
        }
        let before = self.unused_in(context, key);
        if let Some(found) = self.contexts.get_mut(context) {
            found.unused.insert(key, unused);
        }
        before != unused
    }

    /// Takes what the node defining `key` returned for it in `context`.
    /// `false` if there is no such parameter.
    fn define(&mut self, context: ContextId, key: ParamKey, limits: Limits) -> bool {
        if context == ROOT {
            return self.params.define(self.chosen.graph(ROOT), key, limits);
        }
        let Some(found) = self.contexts.get_mut(context) else {
            return false;
        };
        self.params
            .load_recent_for(self.chosen.graph(ROOT), key, Some(&limits));
        found.limits.insert(key, limits);
        true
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
    /// unrelated graph, and the contexts below the root. Run ids stay unique.
    pub fn forget_values(&mut self) {
        self.graph = Graph::default();
        self.chosen = Chosen::default();
        self.params.clear();
        self.contexts.clear();
        self.selected.clear();
        self.instances = Instances::default();
        self.demand.forget();
        self.queue.reset();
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
            self.invalidate_everywhere(|graph| graph.history_dependents(node));
        }
    }

    /// Looks at what the database has of `node` again.
    fn refresh(&mut self, node: NodeId) {
        let queried = |context| self.chosen.graph(context).queried().contains(&node);
        if self.place != Place::Browser && self.contexts.ids().into_iter().any(queried) {
            self.read_queried(node);
        }
        self.stored.refresh_table(node);
    }

    /// Looks at what the database has of the nodes again, as something else
    /// changed it.
    pub fn refresh_stored(&mut self) {
        self.refresh_all();
    }

    fn refresh_all(&mut self) {
        self.read_annotations();
        // What is queried is the same with every choice.
        let mut nodes = self.graph.queried();
        nodes.extend(self.stored.table_nodes());
        for node in nodes {
            self.refresh(node);
        }
    }

    /// Rows of the stored results of a node, see [`PageQuery::stored`].
    pub fn stored_page(&mut self, query: PageQuery) -> Page {
        self.stored.page(query)
    }

    /// The values of all parameters in the main context, to be kept across
    /// restarts.
    pub fn saved_values(&self) -> Vec<SavedValue> {
        let context = self.here();
        if context == ROOT {
            return self.params.saved_values(self.chosen.graph(ROOT));
        }
        let graph = self.chosen.graph(context);
        let saved = |key| {
            let state = self.param_state(context, key)?;
            let (label, ty) = params::identity(graph, key);
            let defined = graph.parameter_source(key).is_some();
            let limits = self.limits_in(context, key).filter(|_| defined);
            Some(SavedValue {
                label,
                ty,
                text: state.text,
                entered: state.entered,
                limits: limits.cloned(),
            })
        };
        graph
            .parameter_keys()
            .into_iter()
            .filter_map(saved)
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
        self.restore_values(saved);
    }

    /// Gives the parameters of the main context the values they had (those
    /// which were entered), where label and type match. Of parameters nodes
    /// define, what they were like is taken until the nodes say it again.
    pub fn restore_values(&mut self, saved: &[SavedValue]) {
        if self.main == ROOT {
            let (below, keys, before) = self.before_root_changes(None);
            self.params.release(self.chosen.graph(ROOT), saved);
            self.release_changed(&below, &keys, before);
            self.schedule();
            // A default which changed may have made one outdated.
            self.prune_selections_in(ROOT);
            return;
        }
        if !self.contexts.contains(self.main) {
            return;
        }
        // In the root, which every context takes it from.
        let (below, keys, before) = self.before_root_changes(None);
        self.params.seed(self.chosen.graph(ROOT), saved);
        self.release_changed(&below, &keys, before);
        let context = self.main;
        let graph = self.chosen.graph(context);
        let saved = params::by_identity(saved);
        let changes = graph.parameter_keys().into_iter().filter_map(|key| {
            let (old, _) = saved.get(&params::identity(graph, key))?;
            let limits = self.limits_in(context, key);
            let state = params::restored(graph, key, limits, old.clone())?;
            Some((key, state.text))
        });
        let changes = changes.collect();
        self.set_values_below(context, changes, false);
        self.schedule();
    }

    /// The contexts below the root, the parameters (`keys`, else all) and
    /// their values there, to see what changes there with the values of the
    /// root (see [`Self::release_changed`]).
    #[allow(clippy::type_complexity)]
    fn before_root_changes(
        &self,
        keys: Option<Vec<ParamKey>>,
    ) -> (Vec<ContextId>, Vec<ParamKey>, Vec<Vec<Option<String>>>) {
        if self.contexts.is_empty() {
            return Default::default();
        }
        let mut below = self.contexts.with_descendants(ROOT);
        below.remove(0);
        let keys = keys.unwrap_or_else(|| self.graph.parameter_keys());
        let before = self.values_in(&below, &keys);
        (below, keys, before)
    }

    /// Switches to a (re)loaded graph with a fresh worker: values are kept for
    /// parameters with the same label and type, and everything is recomputed.
    pub fn set_graph(&mut self, graph: Graph) {
        self.set_graph_with(graph, &[]);
    }

    /// Like [`Self::set_graph`], with the values in `saved` taking precedence over
    /// the current ones. The contexts below the root are dropped: their values
    /// are of parameters of the graph which goes.
    ///
    /// The main context, if it is not the root, is dropped as well, and is the
    /// main one again once it is made again (what it has in view is kept);
    /// `saved` then only says what the parameters nodes define are like (see
    /// [`Self::restore_values`]).
    pub fn set_graph_with(&mut self, graph: Graph, saved: &[SavedValue]) {
        // By name: the graph they are of is about to go.
        let selected = self.saved_selections();
        self.selected.clear();
        let entered = match self.main {
            ROOT => saved,
            _ => &[],
        };
        self.params.switch(self.chosen.graph(ROOT), &graph, entered);
        self.contexts.clear();
        self.demand.drop_children(self.main);
        self.queue.reset();
        self.instances = Instances::new(graph.nodes().len());
        self.instances.set_main(self.main);
        self.chosen = Chosen::new(&graph);
        self.graph = graph;
        self.demand.clear_wanted();
        self.new_worker();
        self.demand.clear_displays();
        self.broken = None;
        self.params.load_all_recent(self.chosen.graph(ROOT));
        if self.main != ROOT {
            self.params.seed(self.chosen.graph(ROOT), saved);
        }
        self.forget_stored();
        self.take_over();
        self.refresh_all();
        self.schedule();
        self.restore_selections(&selected);
    }

    /// Gives a parameter a value in the main context and recomputes what it
    /// affects, see [`Self::set_parameter_in`].
    pub fn set_parameter(&mut self, key: ParamKey, text: Option<String>) {
        self.set_parameter_in(self.main, key, text);
    }

    /// Gives a parameter a value in `context` and recomputes what it affects
    /// there and in the contexts which take it from there. `None`, and text
    /// which is no value (an empty field), change nothing: a parameter is not
    /// unset again. Nothing in the root unless it is the main context.
    pub fn set_parameter_in(&mut self, context: ContextId, key: ParamKey, text: Option<String>) {
        if context != ROOT {
            return self.set_parameters_in(context, vec![(key, text)]);
        }
        if self.main != ROOT || self.is_blank(ROOT, key, &text) {
            return;
        }
        let Some(new) = self.params.changed_by(self.chosen.graph(ROOT), key, text) else {
            return;
        };
        let (below, keys, others) = self.before_root_changes(Some(vec![key]));
        let before = self.resolved_in(ROOT, key);
        self.params.put(key, new);
        self.remember(key);
        if before == self.resolved_in(ROOT, key) {
            self.prune_selections_in(ROOT);
            // What a context below which checks it otherwise may see is new.
            if !below.is_empty() {
                self.release_changed(&below, &keys, others);
                self.schedule();
            }
            return;
        }
        self.let_go(ROOT, self.chosen.graph(ROOT).downstream_set(key));
        self.release_changed(&below, &keys, others);
        self.prune_selections_in(ROOT);
        self.schedule();
    }

    /// Has a context below the root take the value of a parameter from its
    /// parent again; nothing in the root, which has all values.
    pub fn unset_parameter(&mut self, context: ContextId, key: ParamKey) {
        let set = self.contexts.get(context);
        if !set.is_some_and(|c| c.values.contains_key(&key)) {
            return;
        }
        let affected = self.contexts.with_descendants(context);
        let before = self.values_in(&affected, &[key]);
        if let Some(found) = self.contexts.get_mut(context) {
            found.values.remove(&key);
        }
        self.release_changed(&affected, &[key], before);
        self.prune_selections_in(context);
        self.schedule();
    }

    /// Why `text` could not be entered for a parameter in the main context;
    /// `Ok` also if that is only known once the node saying what it is like
    /// has run.
    pub fn check_entry(&self, key: ParamKey, text: Option<&str>) -> Result<(), String> {
        self.check_entry_in(self.here(), key, text)
    }

    /// Like [`Self::check_entry`], in `context`.
    pub fn check_entry_in(
        &self,
        context: ContextId,
        key: ParamKey,
        text: Option<&str>,
    ) -> Result<(), String> {
        let graph = self.graph_in(context).unwrap_or(self.chosen.graph(ROOT));
        let Some(kind) = graph.parameter_kind(key) else {
            return Err("it cannot be given a value".into());
        };
        if self.is_blank(context, key, &text.map(str::to_owned)) {
            return Err("it cannot be left without a value".into());
        }
        if self.pending_in(context, key) {
            return Ok(());
        }
        let limits = self.limits_in(context, key);
        let state = params::checked(kind, limits, text.map(str::to_owned));
        state.error.map_or(Ok(()), Err)
    }

    /// Gives several parameters a value at once in the main context, so that
    /// what depends on them is only computed once.
    pub fn set_parameters(&mut self, changes: Vec<(ParamKey, Option<String>)>) {
        self.set_parameters_in(self.main, changes);
    }

    /// Like [`Self::set_parameters`], in `context`.
    pub fn set_parameters_in(
        &mut self,
        context: ContextId,
        changes: Vec<(ParamKey, Option<String>)>,
    ) {
        if context != ROOT {
            return self.set_values_below(context, changes, true);
        }
        if self.main != ROOT {
            return;
        }
        let keys = changes.iter().map(|(key, _)| *key).collect();
        let (below, keys, others) = self.before_root_changes(Some(keys));
        let mut changed = Vec::new();
        for (key, text) in changes {
            if self.chosen.graph(ROOT).parameter_kind(key).is_none()
                || !self.params.contains(key)
                || self.is_blank(ROOT, key, &text)
            {
                continue;
            }
            let before = self.resolved_in(ROOT, key);
            self.params.enter(self.chosen.graph(ROOT), key, text);
            self.remember(key);
            changed.push((key, before));
        }
        // Compared once all are there: what defines one may depend on another.
        let mut nodes = BTreeSet::new();
        for (key, before) in &changed {
            if *before != self.resolved_in(ROOT, *key) {
                nodes.extend(self.chosen.graph(ROOT).downstream_set(*key));
            }
        }
        self.let_go(ROOT, nodes);
        self.release_changed(&below, &keys, others);
        // What a node about to run again says is what counts.
        for (key, _) in changed {
            if self.chosen.graph(ROOT).parameter_source(key).is_some()
                && self.pending_in(ROOT, key)
                && let Some(state) = self.params.state_mut(key)
            {
                state.error = None;
            }
        }
        self.prune_selections_in(ROOT);
        self.schedule();
    }

    /// Sets values in a context below the root, which are what it has from
    /// now on whatever its parent has; with `remember`, as used (see
    /// `keep_recent`).
    fn set_values_below(
        &mut self,
        context: ContextId,
        changes: Vec<(ParamKey, Option<String>)>,
        remember: bool,
    ) {
        let Some(found) = self.contexts.get(context) else {
            return;
        };
        let changes: Vec<_> = changes
            .into_iter()
            .filter(|(key, text)| {
                self.graph.parameter_kind(*key).is_some()
                    && found.values.get(key) != Some(text)
                    && !self.is_blank(context, *key, text)
            })
            .collect();
        if changes.is_empty() {
            return;
        }
        let affected = self.contexts.with_descendants(context);
        let keys: Vec<ParamKey> = changes.iter().map(|(key, _)| *key).collect();
        let before = self.values_in(&affected, &keys);
        let found = self.contexts.get_mut(context).expect("the context");
        found.values.extend(changes);
        if remember {
            for &key in &keys {
                self.remember_in(context, key);
            }
        }
        self.release_changed(&affected, &keys, before);
        self.prune_selections_in(context);
        self.schedule();
    }

    /// Gives every parameter of the main context the value it had before any
    /// was entered: its default, which it follows again, or none. Nothing
    /// stays selected.
    pub fn reset_parameters(&mut self) {
        if self.main != ROOT {
            return self.reset_parameters_in(self.main);
        }
        let keys = self.chosen.graph(ROOT).parameter_keys();
        let (below, all, others) = self.before_root_changes(Some(keys.clone()));
        let before: Vec<_> = keys.iter().map(|&k| self.resolved_in(ROOT, k)).collect();
        self.params.reset(self.chosen.graph(ROOT), &keys);
        self.selected.clear();
        let mut nodes = BTreeSet::new();
        for (&key, before) in keys.iter().zip(before) {
            if before != self.resolved_in(ROOT, key) {
                nodes.extend(self.chosen.graph(ROOT).downstream_set(key));
            }
        }
        self.let_go(ROOT, nodes);
        self.release_changed(&below, &all, others);
        self.schedule();
    }

    /// Has a context below the root take the values of all parameters from its
    /// parent again; one right below the root is given the defaults again (see
    /// [`Self::copy_defaults`]) and keeps what has none. Nothing stays selected
    /// there.
    pub fn reset_parameters_in(&mut self, context: ContextId) {
        let Some(found) = self.contexts.get(context) else {
            return;
        };
        let keys: Vec<ParamKey> = found.values.keys().copied().collect();
        let affected = self.contexts.with_descendants(context);
        let before = self.values_in(&affected, &keys);
        let top = found.parent == ROOT;
        let kept: BTreeMap<ParamKey, Option<String>> = (found.values.iter())
            .filter(|(key, _)| {
                let limits = self.limits_in(context, **key);
                top && params::prefill(&self.graph, **key, limits).text.is_none()
            })
            .map(|(&key, text)| (key, text.clone()))
            .collect();
        let found = self.contexts.get_mut(context).expect("the context");
        found.values = kept;
        found.selected.clear();
        self.release_changed(&affected, &keys, before);
        self.schedule();
    }

    /// The selected rows of data frames in the main context.
    pub fn selected(&self) -> &[Selected] {
        self.selected_in(self.here())
    }

    /// The selected rows of data frames in `context`.
    pub fn selected_in(&self, context: ContextId) -> &[Selected] {
        match self.contexts.get(context) {
            Some(found) => &found.selected,
            None if context == ROOT => &self.selected,
            None => &[],
        }
    }

    fn selected_mut(&mut self, context: ContextId) -> Option<&mut Vec<Selected>> {
        match context {
            ROOT => Some(&mut self.selected),
            _ => self.contexts.get_mut(context).map(|c| &mut c.selected),
        }
    }

    /// Takes what callbacks of the plot of run `run` set.
    pub fn set_by_plot(&mut self, run: RunId, set: Vec<(ParamId, CellValue)>) {
        self.set_by_plot_in(self.main, run, set);
    }

    /// Takes what callbacks of the plot of run `run` set, shown in `context`,
    /// whose values they are.
    pub fn set_by_plot_in(
        &mut self,
        context: ContextId,
        run: RunId,
        set: Vec<(ParamId, CellValue)>,
    ) {
        // Else the plot is of a result which is gone.
        if set.is_empty() || !self.instances.shows(run) || !self.contexts.contains(context) {
            return;
        }
        let graph = self.chosen.graph(context);
        let changes = set.into_iter().filter_map(|(parameter, value)| {
            // Only what there is a setter of.
            graph.setting(parameter).next()?;
            let key = ParamKey::Explicit { parameter };
            let kind = graph.parameter_kind(key)?;
            Some((
                key,
                select::entry(kind, self.limits_in(context, key), &value),
            ))
        });
        let changes = changes.collect();
        self.set_parameters_in(context, changes);
    }

    /// Selects a row of the stored results of a node: gives the parameters
    /// upstream the values it was computed with, and those `select` maps its
    /// columns to.
    pub fn select_stored(&mut self, query: &RowQuery) {
        self.select_stored_in(self.main, query);
    }

    /// Like [`Self::select_stored`], in `context`.
    pub fn select_stored_in(&mut self, context: ContextId, query: &RowQuery) {
        let node = query.table.node;
        // The rows may have changed meanwhile.
        let current = self
            .stored
            .tables()
            .get(&node)
            .is_some_and(|t| t.revision == query.run);
        if !current || !query.table.stored || !self.contexts.contains(context) {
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
            .targets_of(context, &query.table)
            .into_iter()
            .filter(|(column, _)| counts(column))
            .collect();
        // Without parameters upstream there is nothing to restore.
        if targets.is_empty() {
            return;
        }
        let changes = self.entries(context, &targets, &values);
        let mark = Mark {
            run: query.run,
            row: None,
            values,
        };
        self.choose(context, query.table.clone(), mark, changes);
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

    /// What selecting in `table` sets in `context`: by column, which for
    /// stored results is that of the database.
    fn targets_of(&self, context: ContextId, table: &TableRef) -> Vec<(String, ParamKey)> {
        let graph = self.chosen.graph(context);
        if !table.stored {
            return select::targets(graph, table.node);
        }
        let Some(found) = self.stored.table(table.node) else {
            return Vec::new();
        };
        let restored = found
            .parameter_columns()
            .map(|(column, key)| (column.to_owned(), key));
        let mut targets: Vec<_> = restored.collect();
        // Mapped by name, unless a column is missing or does not fit.
        if select::problem(graph, table.node, &columns_of(found)).is_none() {
            let mapped = select::targets(graph, table.node);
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
        self.select_row_in(self.main, table, run, row);
    }

    /// Like [`Self::select_row`], of the table shown in `context`, whose
    /// values it sets.
    pub fn select_row_in(
        &mut self,
        context: ContextId,
        table: TableRef,
        run: RunId,
        row: PickedRow,
    ) {
        if !self.contexts.contains(context) {
            return;
        }
        let targets = self.targets_of(context, &table);
        // The node may have been computed again meanwhile.
        let current = matches!(
            self.instances.get_in(context, table.node),
            Some(NodeState::Done { run: done, .. }) if *done == run
        );
        if !current || table.stored || targets.is_empty() || targets.len() != row.values.len() {
            return;
        }
        let columns = targets.iter().map(|(column, _)| column.clone());
        let values: Vec<_> = columns.zip(row.values).collect();
        let changes = self.entries(context, &targets, &values);
        let mark = Mark {
            run,
            row: Some(row.row),
            values,
        };
        self.choose(context, table, mark, changes);
    }

    /// What selecting these values enters in `context`.
    fn entries(
        &self,
        context: ContextId,
        targets: &[(String, ParamKey)],
        values: &[(String, select::CellValue)],
    ) -> Vec<(ParamKey, Option<String>)> {
        let graph = self.chosen.graph(context);
        if context == ROOT {
            return self.params.entries(graph, targets, values);
        }
        params::entries(graph, |key| self.limits_in(context, key), targets, values)
    }

    /// Enters `changes` in `context` and notes that `mark` of `table` was
    /// selected there.
    fn choose(
        &mut self,
        context: ContextId,
        table: TableRef,
        mark: Mark,
        changes: Vec<(ParamKey, Option<String>)>,
    ) {
        let keys: Vec<ParamKey> = changes.iter().map(|(key, _)| *key).collect();
        if let Some(selected) = self.selected_mut(context) {
            selected.retain(|s| s.table != table);
        }
        self.set_parameters_in(context, changes);
        let set = self.texts(context, &keys);
        if let Some(selected) = self.selected_mut(context) {
            selected.push(Selected { table, mark, set });
        }
    }

    /// The texts `context` has entered or set for these parameters.
    fn texts(&self, context: ContextId, keys: &[ParamKey]) -> Vec<(ParamKey, Option<String>)> {
        match self.contexts.get(context) {
            None => self.params.texts(keys),
            Some(found) => {
                let text = |key: &ParamKey| found.values.get(key).cloned().flatten();
                keys.iter().map(|key| (*key, text(key))).collect()
            }
        }
    }

    /// Ends the selection in `table` in the main context, see
    /// [`Self::unselect_in`].
    pub fn unselect(&mut self, table: &TableRef) {
        self.unselect_in(self.main, table);
    }

    /// Ends the selection in `table` in `context`: the parameters keep the
    /// values it gave them, and no row is highlighted.
    pub fn unselect_in(&mut self, context: ContextId, table: &TableRef) {
        if let Some(selected) = self.selected_mut(context) {
            selected.retain(|s| s.table != *table);
        }
    }

    /// Drops the selections in `context` whose parameters no longer have what
    /// they set.
    fn prune_selections_in(&mut self, context: ContextId) {
        if context == ROOT {
            let params = &self.params;
            self.selected.retain(|selected| {
                selected
                    .set
                    .iter()
                    .all(|(key, text)| text.is_none() || params.has_text(*key, text))
            });
        } else if let Some(found) = self.contexts.get_mut(context) {
            let values = &found.values;
            found.selected.retain(|selected| {
                let has = |(key, text): &(ParamKey, Option<String>)| {
                    text.is_none() || values.get(key) == Some(text)
                };
                selected.set.iter().all(has)
            });
        }
    }

    /// The selected rows of the main context, to be kept across restarts.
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
        self.selected().iter().filter_map(saved).collect()
    }

    /// Selects again what was selected in the main context, where the
    /// parameters still have the values it set.
    pub fn restore_selections(&mut self, saved: &[SavedSelection]) {
        let context = self.main;
        if self.held || !self.contexts.contains(context) {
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
            let targets = self.targets_of(context, &table);
            let selected = self.selected_in(context);
            if targets.is_empty() || selected.iter().any(|s| s.table == table) {
                continue;
            }
            let set = self.entries(context, &targets, &selection.values);
            if set.len() != targets.len() {
                continue;
            }
            // Of a run there never was: the row is looked for.
            let mark = Mark {
                run: 0,
                row: None,
                values: selection.values.clone(),
            };
            if let Some(selected) = self.selected_mut(context) {
                selected.push(Selected { table, mark, set });
            }
        }
        self.prune_selections_in(context);
    }

    /// What to say about results nothing can be selected in, by node, in the
    /// main context.
    pub fn selection_warnings(&self) -> BTreeMap<NodeId, String> {
        let context = self.here();
        let graph = self.chosen.graph(context);
        let stored = self.stored.tables().iter().filter_map(|(&node, table)| {
            let columns = &table.info.as_ref().ok()?.columns;
            Some((node, select::stored_problem(graph, node, columns)?))
        });
        let warning = |(node, state): (NodeId, &NodeState)| {
            let NodeState::Done { output, .. } = state else {
                return None;
            };
            let columns = &output.table.as_ref()?.columns;
            let problem = select::problem(graph, node, columns)?;
            Some((node, problem))
        };
        let shown = self.instances.iter_in(context).filter_map(warning);
        stored.chain(shown).collect()
    }

    /// Draws figures in dark or light colors from now on, computing those drawn in
    /// the other ones again, and what depends on them.
    pub fn set_dark(&mut self, dark: bool) {
        if std::mem::replace(&mut self.dark, dark) == dark || self.broken.is_some() {
            return;
        }
        // All found before any is dropped: contexts may share them.
        let mut found = Vec::new();
        for context in self.contexts.ids() {
            let graph = self.chosen.graph(context);
            let mut nodes = BTreeSet::new();
            for (node, state) in self.instances.iter_in(context) {
                let displayed = self
                    .demand
                    .display(context, node)
                    .is_some_and(|d| d.shown.figures);
                if self.owns_in(context, node)
                    && (displayed
                        || matches!(state, NodeState::Done { output, .. } if output.figures))
                {
                    nodes.insert(node);
                    nodes.extend(graph.downstream_nodes(node));
                }
            }
            found.push((context, nodes));
        }
        for (context, nodes) in found {
            self.invalidate_in(context, nodes);
        }
        self.schedule();
    }

    /// Has a [`Place::Server`] engine compute the browser nodes itself from now
    /// on, or leave them to browsers (as at first). Only the main context
    /// leaves them to browsers.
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
            let here = self.here();
            for &node in &browser {
                self.instances.set_in(here, node, NodeState::Waiting);
            }
        } else {
            // They are computed anew in the other place, also later again.
            let dropped = self.drop_memory(browser.clone());
            // While they are still owned: results are forgotten, runs are stale.
            self.let_go(self.main, browser);
            self.forget_unused(dropped);
            self.without_browsers = false;
        }
        self.schedule();
    }

    /// Has `context` let go of what it resolves `nodes` to, so that they are
    /// resolved again (for other values). What no other context resolves to
    /// any more is dropped: its runs are stale, and its results forgotten.
    fn let_go(&mut self, context: ContextId, nodes: BTreeSet<NodeId>) {
        let above = self.overriding_above(context, &nodes);
        let mut forget = Vec::new();
        for node in nodes {
            self.demand.unwant(context, node);
            if !self.owns_in(context, node) {
                continue;
            }
            if context == self.main {
                self.warnings.remove(&node);
                self.stored.forget_miss(node);
            }
            let state = self.instances.release_in(context, node);
            self.discard_states(state, &mut forget);
        }
        self.forget_unused(forget);
        if let Some((parent, nodes)) = above {
            self.let_go(parent, nodes);
        }
    }

    /// Drops the results of what `context` resolves `nodes` to, so that they
    /// are computed again: in every context resolving them to the same
    /// instances.
    fn invalidate_in(&mut self, context: ContextId, nodes: BTreeSet<NodeId>) {
        let above = self.overriding_above(context, &nodes);
        let mut forget = Vec::new();
        for node in nodes {
            self.demand.unwant(context, node);
            if !self.owns_in(context, node) {
                continue;
            }
            self.warnings.remove(&node);
            self.stored.forget_miss(node);
            let state = self.instances.take_in(context, node);
            self.discard_states(Some(state), &mut forget);
        }
        self.forget_unused(forget);
        if let Some((parent, nodes)) = above {
            self.invalidate_in(parent, nodes);
        }
    }

    /// Of a hidden context (see `engine/contexts.rs`), the context above it
    /// and the nodes there which take what it computes of `nodes`, with what
    /// is downstream of them there: what they took from it goes with it.
    fn overriding_above(
        &self,
        hidden: ContextId,
        nodes: &BTreeSet<NodeId>,
    ) -> Option<(ContextId, BTreeSet<NodeId>)> {
        let found = self.contexts.get(hidden)?;
        let overrides = found.overrides.as_ref()?;
        let parent = found.parent;
        let graph = self.chosen.graph(parent);
        let mut taking = BTreeSet::new();
        for node in graph.nodes() {
            let takes = node.inputs.iter().any(|input| {
                matches!(input.binding, Binding::Node { node: from } if nodes.contains(&from))
                    && overrides_of(input).as_ref() == Some(overrides)
            });
            if takes {
                taking.extend(self.with_downstream(parent, node.id));
            }
        }
        (!taking.is_empty()).then_some((parent, taking))
    }

    /// `context` and the hidden contexts below it, which compute for it what
    /// inputs overriding parameters take.
    fn with_hidden(&self, context: ContextId) -> Vec<ContextId> {
        let below = self.contexts.with_descendants(context).into_iter();
        below
            .filter(|&c| self.contexts.visible(c) == context)
            .collect()
    }

    /// Makes the hidden contexts which nodes of `context` take inputs
    /// overriding parameters from (see `engine/contexts.rs`): one for each set
    /// of overrides of a node it needs or has computed, which shows the
    /// sources of those of them still to be computed. Drops those no node
    /// takes from any more. Returns the hidden contexts below `context`.
    fn overriding(
        &mut self,
        context: ContextId,
        graph: &Graph,
        needed: &[bool],
        off: &[Option<NodeId>],
    ) -> Vec<ContextId> {
        let mut kept: BTreeMap<Overrides, BTreeSet<String>> = BTreeMap::new();
        for node in graph.nodes() {
            if !self.owns_in(context, node.id) || off[node.id.0].is_some() {
                continue;
            }
            let has = matches!(
                self.instances.state_in(context, node.id),
                NodeState::Done { .. } | NodeState::Running { .. } | NodeState::Failed { .. }
            );
            let needed = needed[node.id.0];
            // A hidden context keeps nothing for what it does not need: what
            // it has of a node is that of the context above it.
            if !needed && (!has || self.contexts.is_hidden(context)) {
                continue;
            }
            let computing = needed && !self.settled(context, node.id);
            for input in &node.inputs {
                let (Binding::Node { node: from }, Some(overrides)) =
                    (&input.binding, overrides_of(input))
                else {
                    continue;
                };
                let shown = kept.entry(overrides).or_default();
                if computing {
                    shown.insert(graph.nodes()[from.0].name.clone());
                }
            }
        }
        let mut forget = Vec::new();
        for (id, overrides) in self.contexts.hidden_below(context) {
            if !kept.contains_key(&overrides) {
                forget.extend(self.remove_context(id));
            }
        }
        self.forget_unused(forget);
        let (priority, confirmed) = match self.contexts.get(context) {
            Some(found) => (found.priority, found.confirmed.clone()),
            None => Default::default(),
        };
        let mut hidden = Vec::new();
        for (overrides, shown) in kept {
            let id = match self.contexts.hidden(context, &overrides) {
                Some(id) => {
                    // As urgent as what it computes for.
                    let found = self.contexts.get_mut(id).expect("the context");
                    found.priority = priority;
                    found.confirmed.clone_from(&confirmed);
                    id
                }
                None => {
                    let id = self.contexts.next_hidden();
                    let values = overrides.iter().map(|(&k, v)| (k, Some(v.clone())));
                    let mut made =
                        Context::new(context, values.collect(), priority, confirmed.clone());
                    made.overrides = Some(overrides);
                    self.contexts.insert(id, made);
                    self.instances.add_context(id);
                    self.chosen.add(id, context);
                    self.use_branches(id);
                    id
                }
            };
            self.demand.set_demanded(id, &shown);
            hidden.push(id);
        }
        hidden
    }

    /// Drops the results of what every context resolves the nodes `nodes`
    /// says (of the graph it has in use) to.
    fn invalidate_everywhere(&mut self, nodes: impl Fn(&Graph) -> BTreeSet<NodeId>) {
        let found: Vec<_> = self
            .contexts
            .ids()
            .into_iter()
            .map(|context| (context, nodes(self.chosen.graph(context))))
            .collect();
        for (context, nodes) in found {
            self.invalidate_in(context, nodes);
        }
    }

    /// Deals with states which are gone: their runs are stale and asked to
    /// stop, and their results are added to `forget`.
    fn discard_states(
        &mut self,
        states: impl IntoIterator<Item = NodeState>,
        forget: &mut Vec<RunId>,
    ) {
        for state in states {
            match state {
                NodeState::Running { run } => {
                    self.runs.make_stale(run);
                    self.ask_to_stop(run);
                }
                NodeState::Done { run, .. } => forget.push(run),
                _ => {}
            }
        }
    }

    /// The path `param` names in `context`, if it is of a path.
    fn file_of(&self, context: ContextId, graph: &Graph, param: ParamKey) -> Option<String> {
        match graph.parameter_kind(param)? {
            Kind::Value(crate::value::ValueType::Path) => self.resolved_in(context, param),
            _ => None,
        }
    }

    /// Keys results by what `stamps` says of the files which parameters of
    /// paths name.
    pub fn set_file_stamps(&mut self, stamps: Box<dyn FileStamps>) {
        self.stamps.set_source(stamps);
    }

    /// Takes from the states of the server's nodes what their files are like, as
    /// a [`Place::Browser`] engine does not see them;
    /// `unwatched` is what its [`Self::unwatched_files`] are.
    pub fn follow_files(&mut self, states: &[NodeState], unwatched: &FileStates) {
        let mut files = FileStates::new();
        for state in states {
            files.extend(files_of(state).watched.clone());
        }
        files.extend(unwatched.clone());
        self.stamps.follow(files);
    }

    /// The files of the results `node` takes in `context`.
    fn taken_files(&self, context: ContextId, node: NodeId) -> Files {
        let mut files = Files::new();
        for (context, from) in self.taken_from(context, node) {
            let state = self.instances.state_in(context, from);
            self.stamps.merge(&mut files, files_of(state));
        }
        files
    }

    /// The nodes whose results `node` takes in `context`, each with the context it
    /// takes it from, also one which decides what it is given. Not those tracked by
    /// value: only what they returned counts.
    fn taken_from(&self, context: ContextId, node: NodeId) -> Vec<(ContextId, NodeId)> {
        let mut found = Vec::new();
        let inputs = &self.chosen.graph(context).nodes()[node.0].inputs;
        for (i, input) in inputs.iter().enumerate() {
            match &input.binding {
                Binding::Node { node: from } => {
                    let source = match overrides_of(input) {
                        None => Some(context),
                        Some(overrides) => self.contexts.hidden(context, &overrides),
                    };
                    found.extend(source.map(|source| (source, *from)));
                }
                Binding::Conditional(conditional) => {
                    found.extend(conditional.by_node.map(|decider| (context, decider)));
                    if let Feed::Binding(Binding::Node { node: from }) =
                        self.branch(context, node, i, conditional)
                    {
                        found.push((context, from));
                    }
                }
                _ => {}
            }
        }
        found.retain(|(_, from)| !self.graph.nodes()[from.0].by_value);
        found
    }

    /// Lets go of the results upstream of `node` in `context` which are of
    /// unwatched files as they no longer are, in every context which has them, so
    /// that they are computed again too.
    fn let_go_of_outdated(&mut self, context: ContextId, node: NodeId) {
        let mut seen = HashSet::new();
        let mut todo = vec![(context, node)];
        let mut outdated = Vec::new();
        while let Some((context, node)) = todo.pop() {
            for (context, from) in self.taken_from(context, node) {
                let files = files_of(self.instances.state_in(context, from));
                // What is computed from an outdated result is outdated.
                if !self.stamps.changed_of(&files.unwatched).is_empty()
                    && seen.insert((context, from))
                {
                    outdated.extend(self.instances.instance_in(context, from).cloned());
                    todo.push((context, from));
                }
            }
        }
        for instance in outdated {
            for context in self.instances.resolving(&instance) {
                self.let_go(context, self.with_downstream(context, instance.node));
            }
        }
    }

    /// How the unwatched files (`track_file(path, watch=False)`) are now which there
    /// are results of: a result which has another stamp of one is outdated.
    pub fn unwatched_files(&self) -> FileStates {
        let mut found = FileStates::new();
        for context in self.contexts.ids() {
            for node in self.graph.nodes() {
                let files = files_of(self.instances.state_in(context, node.id));
                for path in files.unwatched.keys() {
                    if !found.contains_key(path) {
                        found.insert(path.clone(), self.stamps.now(path));
                    }
                }
            }
        }
        found
    }

    /// Whether `files`, which the result of a run is of, changed meanwhile, so that
    /// it is to be computed again. Not for ever: a node may write what it reads.
    fn read_outdated(&mut self, active: &Active, files: &Files) -> bool {
        // What is stored is not found again, but computed.
        if active.loading {
            return !self.stamps.hold(files);
        }
        let changed = self.stamps.changed_of(&files.watched);
        let mut again = false;
        for path in changed {
            if self.stamps.recompute(&path, true) {
                again = true;
            } else {
                self.warnings.insert(active.node, keeps_changing(&path));
            }
        }
        again
    }

    /// The files a run which read `own` depends on, with those of what it took.
    fn with_taken(&self, active: &Active, own: Files) -> Files {
        let mut files = own;
        self.stamps.merge(&mut files, &active.files);
        files
    }

    /// Looks at the files again which parameters name or runs read, and computes
    /// what was computed from one which changed. Says whether that changed anything:
    /// a file which is not watched may be written to all the time, but a result is
    /// outdated only once.
    pub fn check_files(&mut self) -> bool {
        let outdated = self.outdated();
        let changed = self.stamps.refresh();
        let mut acted = false;
        for path in &changed {
            let found: Vec<_> = self
                .contexts
                .ids()
                .into_iter()
                .map(|context| {
                    let graph = self.chosen.graph(context);
                    let mut nodes: BTreeSet<NodeId> = graph
                        .nodes()
                        .iter()
                        .filter(|node| {
                            graph.parameter_set(node.id).iter().any(|&param| {
                                self.file_of(context, graph, param).as_ref() == Some(path)
                            })
                        })
                        .map(|node| node.id)
                        .collect();
                    // Those which read it, and all which take from them.
                    let reading = graph.nodes().iter().filter(|node| {
                        let state = self.instances.state_in(context, node.id);
                        files_of(state).watched.get(path).is_some_and(|stamp| {
                            let file = FileStates::from([(path.clone(), stamp.clone())]);
                            !self.stamps.changed_of(&file).is_empty()
                        })
                    });
                    for node in reading {
                        nodes.extend(self.with_downstream(context, node.id));
                    }
                    (context, nodes)
                })
                .filter(|(_, nodes)| !nodes.is_empty())
                .collect();
            // Nobody waits for it, as while the one run which reads it is
            // underway: that is seen when it is done.
            if found.is_empty() {
                continue;
            }
            acted = true;
            let underway = found.iter().any(|(_, nodes)| {
                (self.runs.active()).any(|run| !run.stale && nodes.contains(&run.node))
            });
            if self.stamps.recompute(path, underway) {
                for (context, nodes) in found {
                    self.let_go(context, nodes);
                }
            } else {
                for node in found.into_iter().flat_map(|(_, nodes)| nodes) {
                    self.warnings.insert(node, keeps_changing(path));
                }
            }
        }
        if !changed.is_empty() {
            self.schedule();
        }
        acted || self.outdated() != outdated
    }

    /// The results of unwatched files as they no longer are.
    fn outdated(&self) -> BTreeSet<(ContextId, NodeId)> {
        let of_context = |context| {
            let nodes = self.graph.nodes().iter().map(|node| node.id);
            nodes.filter(move |&node| {
                let files = files_of(self.instances.state_in(context, node));
                !self.stamps.changed_of(&files.unwatched).is_empty()
            })
        };
        let contexts = self.contexts.ids().into_iter();
        contexts
            .flat_map(|context| of_context(context).map(move |node| (context, node)))
            .collect()
    }

    /// Has the worker drop those of `runs` which are neither shown nor stored.
    fn forget_unused(&mut self, mut runs: Vec<RunId>) {
        runs.sort_unstable();
        runs.dedup();
        runs.retain(|&run| {
            !self.instances.shows(run) && !self.memory.holds(run) && !self.demand.uses(run)
        });
        if !runs.is_empty() {
            self.requests.push(Request::Forget { runs });
        }
    }

    /// Drops all that is kept in memory of `nodes`; returns the runs of it.
    fn drop_memory(&mut self, nodes: BTreeSet<NodeId>) -> Vec<RunId> {
        self.memory.drop_nodes(&nodes)
    }

    /// Has `nodes` compute their current values in `context` without looking
    /// at what is stored for them, and replace that. Returns the runs no
    /// longer stored.
    fn redo(&mut self, context: ContextId, nodes: &BTreeSet<NodeId>) -> Vec<RunId> {
        let mut dropped = Vec::new();
        for &node in nodes {
            let Some(key) = self.identify(context, node).1 else {
                continue;
            };
            self.runs.discard_of(node, &key);
            dropped.extend(self.memory.redo(node, key));
        }
        dropped
    }

    /// What `context` resolves `node` to for the current values, and what its
    /// result is stored by: `None` if it keeps none, or something is missing.
    ///
    /// A node waiting for a decision has a key already, of the values so far: a
    /// result kept by it is one whose choice added nothing (the key of a result
    /// has the parameter set of the branches it was computed with), which the
    /// same values chose again. So it may be found (see [`Self::found`]).
    fn identify(&self, context: ContextId, node: NodeId) -> (Resolved, Option<Key>) {
        let graph = self.chosen.graph(context);
        let debug = self.debugged_upstream(context, node);
        let browser = context == self.main && self.place == Place::Server && !self.owns(node);
        let value = |param| self.resolved_in(context, param);
        let Some(mut key) = Key::of(graph, node, value) else {
            let missing = Key::missing(graph, node, value);
            return (Resolved::Missing(missing), None);
        };
        let mut complete = true;
        for queried in graph.history_set(node) {
            match self.stored.digest(queried) {
                Some(digest) => key.data.push((TrackedData::Query(queried), digest.clone())),
                None => complete = false,
            }
        }
        for (of, all) in graph.table_set(node) {
            // A browser does not have them.
            if self.place == Place::Browser {
                complete = false;
                continue;
            }
            match self.annotation_data(context, of, all) {
                Ok(Some((data, _))) => {
                    let source = TrackedData::Table { table: of, all };
                    key.data.push((source, database::digest(&data)));
                }
                _ => complete = false,
            }
        }
        for ((node, tag), digest) in match self.values_taken(context, node) {
            Ok(found) => found,
            Err(awaited) => return (Resolved::Awaiting(awaited), None),
        } {
            key.data.push((TrackedData::Value { node, tag }, digest));
        }
        // What a `confirm` node does is not done again because a file changed.
        if self.graph.node(node).is_some_and(|n| !n.confirm) {
            for &(param, _) in &key.params {
                let stamp = self.file_of(context, graph, param);
                if let Some(stamp) = stamp.and_then(|path| self.stamps.of(&path)) {
                    key.data.push((TrackedData::File(param), stamp));
                }
            }
        }
        // What a run displays is only there if the function is called.
        let kept = self.graph.node(node).is_some_and(|n| n.storage.any())
            && !self.is_debugged_in(context, node);
        let stored = (kept && complete).then(|| key.clone());
        if let Some(decider) = self.deciding(context, node) {
            return (Resolved::Deciding(decider), stored);
        }
        let instance = Instance {
            node,
            key,
            debug,
            browser,
        };
        (Resolved::Is(instance), stored)
    }

    /// Resolves `node` in `context` for the current values; returns what its
    /// result is stored by, as [`Self::identify`]. Only done while its state
    /// is not settled, or is replaced: a result stays with the instance it is
    /// of, even as the values change, until it is dropped (see
    /// [`Self::invalidate_in`]) or the context lets go of it (see
    /// [`Self::let_go`]).
    fn resolve(&mut self, context: ContextId, node: NodeId) -> Option<Key> {
        let (resolved, key) = self.identify(context, node);
        let gone = self.instances.resolve_in(context, node, resolved);
        if gone.is_some() {
            let mut forget = Vec::new();
            self.discard_states(gone, &mut forget);
            self.forget_unused(forget);
        }
        key
    }

    /// A result of `node` kept by `key` is found: that is the instance it is
    /// in `context`, also if it waited for a decision (see
    /// [`Self::identify`]).
    fn found(&mut self, context: ContextId, node: NodeId, key: &Key) {
        if let Some(Resolved::Deciding(_)) = self.instances.resolved_in(context, node) {
            let instance = Instance {
                node,
                key: key.clone(),
                debug: Vec::new(),
                browser: false,
            };
            let gone = self
                .instances
                .resolve_in(context, node, Resolved::Is(instance));
            let mut forget = Vec::new();
            self.discard_states(gone, &mut forget);
            self.forget_unused(forget);
        }
    }

    /// Why what is downstream of `node`, if it is tracked by value, is computed
    /// again whatever `output` it has.
    fn uncompared(&self, node: NodeId, output: &Output) -> Option<String> {
        if !self.graph.node(node)?.by_value {
            return None;
        }
        let why = match output.digest.as_deref() {
            Some(Digest::Of(_)) => return None,
            Some(Digest::None(why)) => why.as_str(),
            None => "it has no digest",
        };
        Some(format!("the result counts as a new value: {why}"))
    }

    /// The digests of the results tracked by value which those of `node` are found
    /// by in `context` ([`Graph::key_values`]); the node of one which is not there
    /// yet otherwise.
    fn values_taken(&self, context: ContextId, node: NodeId) -> Result<Values, NodeId> {
        self.values_under(context, node, &mut HashMap::new())
    }

    fn values_under(
        &self,
        context: ContextId,
        node: NodeId,
        found: &mut HashMap<(ContextId, NodeId), Values>,
    ) -> Result<Values, NodeId> {
        let graph = self.chosen.graph(context);
        let Some(&(first, _)) = graph.key_values(node).first() else {
            return Ok(Values::new());
        };
        if let Some(values) = found.get(&(context, node)) {
            return Ok(values.clone());
        }
        let mut values = Values::new();
        for edge in graph.incoming(Vertex::Node(node)) {
            let (true, Some(from), Some(input)) =
                (edge.kind.carries_result(), edge.from.node(), edge.input)
            else {
                continue;
            };
            let input = &graph.nodes()[node.0].inputs[input];
            // What an input overriding parameters takes is of a hidden context.
            let source = match overrides_of(input).filter(|_| edge.kind == EdgeKind::Override) {
                None => context,
                Some(overrides) => match self.contexts.hidden(context, &overrides) {
                    Some(hidden) => hidden,
                    // Made once the node is needed. Which values it has a part
                    // in is only known there, as it may choose other branches.
                    None => return Err(first),
                },
            };
            if self.graph.nodes()[from.0].by_value {
                let NodeState::Done { run, output, .. } = self.instances.state_in(source, from)
                else {
                    return Err(from);
                };
                let tag = graph.tag_through(input, 0);
                values.insert((from, tag), digest_of(*run, output));
                continue;
            }
            // While it is settled, what it is found by is known; the states of what
            // others compute are only followed.
            let settled = self.owns_in(source, from) && self.is_settled(source, from);
            let instance = self.instances.instance_in(source, from);
            let taken = match instance.filter(|_| settled) {
                Some(instance) => {
                    let data = instance.key.data.iter();
                    data.filter_map(|(of, digest)| match *of {
                        TrackedData::Value { node, tag } => Some(((node, tag), digest.clone())),
                        _ => None,
                    })
                    .collect()
                }
                None => self.values_under(source, from, found)?,
            };
            for ((node, tag), digest) in taken {
                values.insert((node, graph.tag_through(input, tag)), digest);
            }
        }
        found.insert((context, node), values.clone());
        Ok(values)
    }

    /// `node` and everything depending on it in `context`.
    fn with_downstream(&self, context: ContextId, node: NodeId) -> BTreeSet<NodeId> {
        let mut nodes = self.chosen.graph(context).downstream_nodes(node);
        nodes.insert(node);
        nodes
    }

    /// Computes `node` and everything downstream of it again, replacing what is
    /// stored for the current values.
    pub fn recompute(&mut self, node: NodeId) {
        self.recompute_in(self.main, node);
    }

    /// Computes what `context` resolves `node` to again, with what is
    /// downstream of it, replacing what is stored for it. Every context
    /// resolving the node to the same instance sees it computed again, and
    /// what it has downstream of it.
    pub fn recompute_in(&mut self, context: ContextId, node: NodeId) {
        if node.0 >= self.instances.len() || !self.contexts.contains(context) {
            return;
        }
        let nodes = self.with_downstream(context, node);
        // What is only downstream of nodes tracked by value may have a result for
        // the values these come to.
        let again = self.chosen.graph(context).downstream_to_values(node);
        // A browser keeps the counts of the server.
        if self.place != Place::Browser {
            for &node in &again {
                *self.flushes.recomputed.entry(node).or_default() += 1;
            }
        }
        let owned: BTreeSet<NodeId> = nodes
            .into_iter()
            .filter(|&n| self.owns_in(context, n))
            .collect();
        // Others may have written to the database meanwhile.
        let graph = self.chosen.graph(context);
        let queried = owned.iter().flat_map(|&n| graph.history_set(n));
        let queried: BTreeSet<NodeId> = queried.collect();
        for &node in owned.union(&queried) {
            self.refresh(node);
        }
        // What is there of a lazy node is to be there again.
        let had = matches!(
            self.instances.state_in(context, node),
            NodeState::Done { .. } | NodeState::Running { .. } | NodeState::Failed { .. }
        );
        let dropped = self.redo(context, &owned.intersection(&again).copied().collect());
        // The others resolving it to the same instance, with what they have
        // downstream of it.
        let mut found = vec![(context, owned)];
        if let Some(instance) = self.instances.instance_in(context, node) {
            for other in self.instances.resolving(instance) {
                if other == context {
                    continue;
                }
                let nodes = self.with_downstream(other, node).into_iter();
                let owned = nodes.filter(|&n| self.owns_in(other, n)).collect();
                found.push((other, owned));
            }
        }
        self.let_go_of_outdated(context, node);
        for (context, nodes) in found {
            self.invalidate_in(context, nodes);
        }
        if had && (!self.computes_all(context) || self.chosen.graph(context).on_demand(node)) {
            self.demand.want(context, node);
        }
        self.forget_unused(dropped);
        self.schedule();
    }

    /// Removes everything stored of `node` and what is downstream of it, for
    /// all values (whichever contexts they were computed in). What is shown
    /// stays, but for nodes whose table no longer fitted: they are computed
    /// again, as they keep their results now.
    pub fn clear_results(&mut self, node: NodeId) {
        if node.0 >= self.instances.len() {
            return;
        }
        let contexts = self.contexts.ids();
        let mut nodes = BTreeSet::new();
        for &context in &contexts {
            nodes.extend(self.with_downstream(context, node));
        }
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
        let mut found = Vec::new();
        for &context in &contexts {
            let owned: BTreeSet<NodeId> = replaced
                .iter()
                .copied()
                .filter(|&n| self.owns_in(context, n))
                .collect();
            let wanted: Vec<NodeId> = owned
                .iter()
                .copied()
                .filter(|&n| {
                    (!self.computes_all(context) || self.chosen.graph(context).on_demand(n))
                        && matches!(
                            self.instances.state_in(context, n),
                            NodeState::Done { .. }
                                | NodeState::Running { .. }
                                | NodeState::Failed { .. }
                        )
                })
                .collect();
            found.push((context, owned, wanted));
        }
        for (context, owned, _) in &found {
            dropped.extend(self.redo(*context, owned));
        }
        for (context, owned, _) in &found {
            self.invalidate_in(*context, owned.clone());
        }
        // What is there of a lazy node is to be there again.
        for (context, _, wanted) in found {
            for node in wanted {
                self.demand.want(context, node);
            }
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
        let own = std::mem::take(&mut output.files);
        // What acts does not act again because a file changed.
        let acts = self.graph.node(active.node).is_some_and(|n| n.confirm);
        if !acts {
            output.files = self.with_taken(&active, own);
        }
        let reread = !active.stale && self.read_outdated(&active, &output.files);
        let mut unused = vec![run];
        // Also that of a stale run, for the values it ran with.
        let (dropped, warning) = self.store(&active, &output, value);
        unused.extend(dropped);
        // Figures drawn before the colors changed are drawn again.
        let drawn = output.figures || self.demand.has_figures_of(run);
        let outdated = reread || (drawn && active.dark != self.dark);
        if !active.stale {
            if let Some(warning) = warning.or_else(|| self.uncompared(active.node, &output)) {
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
            // In every context which has it.
            for context in self.instances.resolving(&active.instance) {
                self.apply(context, active.node);
            }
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
            self.save(active.run, node, &key, output, value)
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
        output: &Output,
        value: Option<Written>,
    ) -> Option<String> {
        let (warning, saved) = self.stored.save(run, node, key, output, value);
        if saved {
            self.refresh(node);
        }
        warning
    }

    /// What the database has for the current values of `node`, as the worker takes
    /// it, with the files it was computed from; each key is only asked for once.
    fn load(&mut self, node: NodeId, key: &Key) -> Option<(Written, Files)> {
        let (value, warning) = self.stored.load(node, key, &self.stamps);
        if let Some(warning) = warning {
            self.warnings.insert(node, warning);
        }
        value
    }

    /// A run raised an exception.
    pub fn failed(&mut self, run: RunId, mut failure: Failure) {
        if let Some(active) = self.runs.remove(run) {
            let own = std::mem::take(&mut failure.files);
            // What acts does not act again because a file changed.
            if self.graph.node(active.node).is_some_and(|n| !n.confirm) {
                failure.files = self.with_taken(&active, own);
            }
            let reread = !active.stale && self.read_outdated(&active, &failure.files);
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
                None if reread => {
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
        for context in self.instances.contexts() {
            for i in 0..self.instances.len() {
                let node = NodeId(i);
                if self.owns_in(context, node)
                    && matches!(
                        self.instances.state_in(context, node),
                        NodeState::Running { .. }
                    )
                {
                    let failure = failure.clone();
                    self.instances
                        .set_in(context, node, NodeState::Failed { failure });
                }
            }
        }
        self.broken = Some(failure);
        self.schedule();
    }

    /// The worker `name` (see [`crate::graph::Node::worker`]) is gone, with all
    /// it kept: the nodes it computed or was computing fail. Unlike after
    /// [`Self::worker_lost`] the others go on, and these run again for other
    /// values, or once recomputed, in a new worker.
    pub fn named_worker_lost(&mut self, name: &str, failure: Failure) {
        let of: BTreeSet<NodeId> = (self.graph.nodes().iter())
            .filter(|n| n.worker.as_deref() == Some(name))
            .map(|n| n.id)
            .collect();
        let lost: Vec<RunId> = (self.runs.underway())
            .filter(|a| of.contains(&a.node))
            .map(|a| a.run)
            .collect();
        self.requests.retain(|request| {
            !matches!(request, Request::Run { run, .. } | Request::Load { run, .. }
                if lost.contains(run))
        });
        for &run in &lost {
            if let Some(active) = self.runs.remove(run) {
                let outcome = Outcome::Failed {
                    message: failure.message.clone(),
                    details: failure.details.clone(),
                };
                self.end(active, outcome);
            }
        }
        self.memory.drop_nodes(&of);
        for context in self.instances.contexts() {
            for &node in &of {
                if self.owns_in(context, node)
                    && matches!(
                        self.instances.state_in(context, node),
                        NodeState::Running { .. } | NodeState::Done { .. }
                    )
                {
                    let failure = failure.clone();
                    self.instances
                        .set_in(context, node, NodeState::Failed { failure });
                    self.drop_display(context, node);
                }
            }
        }
        self.schedule();
    }

    /// Whether the state of a node stays in `context` until something changes
    /// it.
    fn is_settled(&self, context: ContextId, id: NodeId) -> bool {
        stays(id, self.instances.state_in(context, id))
    }

    /// Brings every node that is not running or finished up to date in every
    /// context, finding those which are ready: first for the foreground
    /// contexts, then, while none of them has work, for the background ones.
    /// [`Self::dispatch`] starts them, as far as there are places.
    fn schedule(&mut self) {
        // The worker is going: what it would be given is for the next one.
        if self.winding {
            return;
        }
        let contexts = self.contexts.ids();
        for &context in &contexts {
            self.use_branches(context);
        }
        // Hidden ones are scheduled with the context they compute for.
        let (background, foreground): (Vec<ContextId>, Vec<ContextId>) = contexts
            .into_iter()
            .filter(|&c| !self.contexts.is_hidden(c) && !self.dormant(c))
            .partition(|&c| self.contexts.is_background(c));
        // The instances given a state in this pass.
        let mut given = HashSet::new();
        for &context in &foreground {
            self.schedule_in(context, &mut given);
        }
        for &context in &background {
            self.schedule_in(context, &mut given);
        }
        let started = self.dispatch();
        // What a background context started may be what a foreground one
        // waits for, or asks to confirm.
        if started && !background.is_empty() {
            for &context in &foreground {
                self.schedule_in(context, &mut given);
            }
            self.dispatch();
        }
        self.adopt_displays();
    }

    /// A context which keeps the display of a node, and resolves it to a result
    /// of a run which another context asked to display, has that display too:
    /// it joined the instance when it was done (a tab opened below a scope
    /// which debugs, or one whose values another already computed), so no run
    /// will make it again.
    fn adopt_displays(&mut self) {
        let contexts = self.contexts.ids();
        for context in contexts {
            if !self.demand.is_debugging(context) {
                continue;
            }
            let mut old = Vec::new();
            for node in (0..self.graph.nodes().len()).map(NodeId) {
                if !self.is_debugged_in(context, node) {
                    continue;
                }
                let Some(NodeState::Done { run, .. }) = self.instances.get_in(context, node) else {
                    continue;
                };
                let run = *run;
                if self
                    .demand
                    .display(context, node)
                    .is_some_and(|d| d.of == run)
                {
                    continue;
                }
                if let Some(display) = self.demand.display_of(node, run).cloned() {
                    old.extend(self.demand.show(context, node, display));
                }
            }
            let runs = self.unused_displays(old);
            if !runs.is_empty() {
                self.requests.push(Request::Forget { runs });
            }
        }
    }

    /// Starts the runs which are ready, as far as there are places for them
    /// (see [`Self::set_max_runs`]), the most urgent first when there are not
    /// enough; the others stay pending, and are looked at again whenever
    /// something changes, such as a run ending. What only a background
    /// context wants does not start while a foreground context has a run
    /// underway. Whether any was started.
    fn dispatch(&mut self) -> bool {
        let ready = self.queue.take();
        let mut waiting = Vec::new();
        let mut started = false;
        let free = self.queue.free(self.runs.active().count());
        // Only a lack of places makes the order matter.
        let ready = match ready.len() > free {
            true => self.ranked(ready),
            false => ready,
        };
        let mut seen = HashSet::new();
        for ready in ready {
            // Contexts sharing an instance share its run.
            if !seen.insert(ready.instance.clone()) {
                continue;
            }
            let background = self.contexts.is_background(ready.context);
            let pending = self.instances.state_of(&ready.instance) == Some(&NodeState::Pending);
            if self.queue.free(self.runs.active().count()) == 0
                || (background && self.foreground_busy())
                || !pending
            {
                waiting.push((ready.context, ready.instance));
                continue;
            }
            let id = ready.node();
            let store = self.store_to(id, ready.key.as_ref());
            let files = self.taken_files(ready.context, ready.instance.node);
            let run = self.start(ready.context, ready.instance.clone(), ready.key, false);
            self.runs.takes_files(run, files);
            let debug = self.runs.get(run).and_then(|a| a.debug);
            self.requests.push(Request::Run {
                run,
                node: id.0,
                args: ready.args,
                dark: self.dark,
                store,
                debug,
            });
            self.instances
                .set_of(&ready.instance, NodeState::Running { run });
            started = true;
        }
        self.queue.settle(waiting);
        started
    }

    /// Puts what is ready in the order in which places are given: the runs
    /// which what is in front needs, then those of what is in view, then the
    /// others, then those of background contexts; in each, upstream before
    /// downstream, and those which have waited longest first.
    fn ranked(&self, ready: Vec<queue::Ready>) -> Vec<queue::Ready> {
        let mut known: HashMap<ContextId, (Vec<Level>, Vec<usize>)> = HashMap::new();
        let mut ranked: Vec<(Rank, queue::Ready)> = ready
            .into_iter()
            .map(|ready| {
                let (levels, depths) = known
                    .entry(ready.context)
                    .or_insert_with(|| self.levels_in(ready.context));
                let node = ready.node().0;
                let rank = (levels[node], depths[node], ready.since, node, ready.context);
                (rank, ready)
            })
            .collect();
        ranked.sort_by_key(|(rank, _)| *rank);
        ranked.into_iter().map(|(_, ready)| ready).collect()
    }

    /// How urgent each node is in `context` (of the context a hidden one
    /// computes for), and how many nodes there are between it and a source of
    /// the graph at the most.
    fn levels_in(&self, context: ContextId) -> (Vec<Level>, Vec<usize>) {
        let owner = self.contexts.visible(context);
        let graph = self.chosen.graph(owner);
        let nodes = graph.nodes().len();
        let mut depths = vec![0; nodes];
        for &id in graph.topological_order() {
            let edges = graph.incoming(Vertex::Node(id));
            let from = edges.filter(|e| e.kind.orders()).filter_map(|e| e.nodes());
            depths[id.0] = from.map(|(from, _)| depths[from.0] + 1).max().unwrap_or(0);
        }
        if self.contexts.is_background(owner) {
            return (vec![Level::Background; nodes], depths);
        }
        let mut levels = vec![Level::Other; nodes];
        let mut mark = |found: Vec<NodeId>, level: Level| {
            for node in found {
                let upstream = graph.reach([Vertex::Node(node)], Direction::Upstream, |kind| {
                    kind.carries_result()
                });
                let upstream = upstream.into_iter().filter_map(Vertex::node);
                for id in std::iter::once(node).chain(upstream) {
                    levels[id.0] = levels[id.0].min(level);
                }
            }
        };
        let named = |names: &BTreeSet<&String>| -> Vec<NodeId> {
            let nodes = graph.nodes().iter();
            nodes
                .filter(|n| names.contains(&n.name))
                .map(|n| n.id)
                .collect()
        };
        let in_view: BTreeSet<&String> = self.demand.demanded(owner).collect();
        let wanted: Vec<NodeId> = self.demand.wanted(owner).collect();
        let in_view = named(&in_view).into_iter().chain(wanted).collect();
        mark(in_view, Level::Demanded);
        let in_front: BTreeSet<&String> = self.demand.visible(owner).collect();
        mark(named(&in_front), Level::Visible);
        (levels, depths)
    }

    /// Brings every node that is not running or finished up to date in
    /// `context`. Of an instance which another context gave a state in this
    /// pass (in `given`), the state which does more stays: a context which does
    /// not need it does not make it idle, nor one which asks to confirm it
    /// blocked.
    fn schedule_in(&mut self, context: ContextId, given: &mut HashSet<Instance>) {
        let graph = self.chosen.graph(context).clone();
        let order = graph.topological_order();
        let foreground = !self.contexts.is_background(context);
        let off = self.switched_off(context);
        self.drop_switched_off(context, &off);
        // What is stored needs nothing upstream, which decides what lazy nodes
        // are needed (in a context other than the main one, all are).
        let lookup = match self.computes_all(context) {
            // Once the values are there, so may be what is found by them.
            true => (graph.has_lazy() || graph.nodes().iter().any(|n| n.by_value))
                .then(|| vec![true; self.instances.len()]),
            false => Some(self.wanted_upstream(context, &graph)),
        };
        if let Some(lookup) = lookup {
            for &id in order {
                if !lookup[id.0]
                    || off[id.0].is_some()
                    || !self.owns_in(context, id)
                    || self.is_settled(context, id)
                {
                    continue;
                }
                if let Some(key) = self.resolve(context, id)
                    && !self.is_settled(context, id)
                    && let Some(state) = self.stored(context, id, &key)
                {
                    self.give(context, id, state, given);
                }
                self.apply(context, id);
            }
        }
        let needed = self.needed(context, order, &off);
        // What inputs overriding parameters take is computed first.
        for hidden in self.overriding(context, &graph, &needed, &off) {
            self.schedule_in(hidden, given);
        }
        for &id in order {
            if !self.owns_in(context, id) {
                if self.place == Place::Server {
                    self.resolve(context, id);
                    let state = match off[id.0] {
                        Some(node) => NodeState::Disabled { node },
                        None => NodeState::Browser,
                    };
                    self.instances.set_in(context, id, state);
                }
                continue;
            }
            if !self.is_settled(context, id) {
                let key = self.resolve(context, id);
                // Another context may have it already.
                if !self.is_settled(context, id) {
                    let state = match off[id.0] {
                        Some(node) => NodeState::Disabled { node },
                        None => self.next_state(context, id, needed[id.0], key),
                    };
                    self.give(context, id, state, given);
                }
                // A kept result of a node defining a parameter.
                self.apply(context, id);
            }
            // What a foreground context needs is no background work.
            if foreground
                && needed[id.0]
                && let NodeState::Running { run } = *self.instances.state_in(context, id)
            {
                self.runs.set_background(run, false);
            }
        }
    }

    /// The nodes whose kept results may spare computing others in a context
    /// other than the main one: those it wants, and what is upstream of them.
    fn wanted_upstream(&self, context: ContextId, graph: &Graph) -> Vec<bool> {
        let mut found = vec![false; graph.nodes().len()];
        let names: BTreeSet<&String> = self.demand.demanded(context).collect();
        let named = graph.nodes().iter().filter(|n| names.contains(&n.name));
        let wanted = named.map(|n| n.id).chain(self.demand.wanted(context));
        // Not what inputs overriding parameters take: that is computed in a
        // hidden context.
        let taken = |kind: EdgeKind| kind.carries_result() && kind != EdgeKind::Override;
        for node in wanted {
            found[node.0] = true;
            let upstream = graph.reach([Vertex::Node(node)], Direction::Upstream, taken);
            for upstream in upstream.into_iter().filter_map(Vertex::node) {
                found[upstream.0] = true;
            }
        }
        found
    }

    /// Gives `id` the state `state` in `context`, unless another context gave
    /// the instance it is a state which does more in this pass.
    fn give(
        &mut self,
        context: ContextId,
        id: NodeId,
        state: NodeState,
        given: &mut HashSet<Instance>,
    ) {
        if let Some(instance) = self.instances.instance_in(context, id)
            && !given.insert(instance.clone())
            && does(&state) < does(self.instances.state_in(context, id))
        {
            return;
        }
        self.instances.set_in(context, id, state);
    }

    /// Puts in use in `context` the branches which the values of the
    /// conditions of conditional bindings choose. What follows from the edges
    /// comes with them: which parameters affect a node, and what a node waits
    /// for.
    ///
    /// So are the optional parameters whose nodes returned `None`
    /// ([`crate::graph::Parameter::unused`]): the inputs bound to one coming
    /// into use or out of it are given something else, so they are computed
    /// again.
    fn use_branches(&mut self, context: ContextId) {
        let choice = self.choice(context);
        let before = self.chosen.graph(context).clone();
        if !self.chosen.choose(&self.graph, context, choice) {
            return;
        }
        let after = self.chosen.graph(context);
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
            self.let_go(context, nodes);
        }
    }

    /// What `context` chooses: the branches the values of the conditions
    /// choose, those which are parameters by its values and the others by the
    /// results which decide, once they are there; and which optional
    /// parameters are not used.
    fn choice(&self, context: ContextId) -> Choice {
        let branch = |(node, input, conditional): (NodeId, usize, &Conditional)| {
            let value = match (conditional.condition_key(node, input), conditional.by_node) {
                (Some(key), _) => self.resolved_in(context, key),
                (None, Some(decider)) => self.decision(context, decider),
                (None, None) => None,
            };
            value.and_then(|value| conditional.branch_for(&value))
        };
        Choice::new(&self.graph, branch, &self.unused_set(context))
    }

    /// The node whose result decides a conditional binding of `node` in
    /// `context`, if one is not there yet: what `node` is computed with is not
    /// known before.
    fn deciding(&self, context: ContextId, node: NodeId) -> Option<NodeId> {
        let inputs = &self.graph.node(node)?.inputs;
        inputs
            .iter()
            .enumerate()
            .find_map(|(i, input)| match &input.binding {
                Binding::Conditional(conditional)
                    if conditional.condition_key(node, i).is_none() =>
                {
                    let decider = conditional.by_node?;
                    let done = matches!(
                        self.instances.get_in(context, decider),
                        Some(NodeState::Done { .. })
                    );
                    (!done).then_some(decider)
                }
                _ => None,
            })
    }

    /// The label of the branch the result of `node` in `context` chooses,
    /// once it has one.
    fn decision(&self, context: ContextId, node: NodeId) -> Option<String> {
        match self.instances.get_in(context, node)? {
            NodeState::Done { output, .. } => output.decision.clone(),
            _ => None,
        }
    }

    /// What is stored for the values `context` has of `id`, which can be shown
    /// without waiting for the nodes upstream.
    fn stored(&mut self, context: ContextId, id: NodeId, key: &Key) -> Option<NodeState> {
        let held = self.held && !self.chosen.graph(context).parameter_set(id).is_empty();
        if held || self.broken.is_some() || self.memory.is_fresh(id, key) {
            return None;
        }
        // What waits for a decision may be what another context has already.
        if let Some(Resolved::Deciding(_)) = self.instances.resolved_in(context, id) {
            let instance = Instance {
                node: id,
                key: key.clone(),
                debug: Vec::new(),
                browser: false,
            };
            if self
                .instances
                .state_of(&instance)
                .is_some_and(|s| stays(id, s))
            {
                self.found(context, id, key);
                return Some(self.instances.state_in(context, id).clone());
            }
        }
        if let Some(entry) = self.memory.get(id, key, self.dark)
            && self.stamps.hold(&entry.output.files)
        {
            let warning = entry.warning;
            if let Some(warning) = warning.or_else(|| self.uncompared(id, &entry.output)) {
                self.warnings.insert(id, warning);
            }
            self.found(context, id, key);
            return Some(NodeState::Done {
                run: entry.run,
                output: entry.output,
                origin: Origin::Cache,
            });
        }
        // The worker is given it, which is not worth listing as running.
        let (value, files) = self.load(id, key)?;
        self.found(context, id, key);
        // Resolved just before, and found.
        let instance = self.instances.instance_in(context, id);
        let instance = instance.expect("an instance").clone();
        let data = self.data();
        let run = self.start(context, instance, Some(key.clone()), true);
        self.runs.takes_files(run, files);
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

    /// Notes a run which is about to be requested in `context`.
    fn start(
        &mut self,
        context: ContextId,
        instance: Instance,
        key: Option<Key>,
        loading: bool,
    ) -> RunId {
        let node = instance.node;
        let debugged = !loading && instance.debug.contains(&node);
        let (name, params) = if loading {
            Default::default()
        } else {
            let name = self.graph.nodes()[node.0].name.clone();
            (name, self.run_params_in(context, node))
        };
        let run = self.runs.start(
            instance,
            key,
            loading,
            self.dark,
            debugged,
            name,
            params,
            self.worker,
        );
        // Until a foreground context needs it.
        self.runs
            .set_background(run, self.contexts.is_background(context));
        // That of a hidden context is the work of the one it computes for.
        self.runs.started_in(
            run,
            self.contexts.visible(context),
            self.contexts.is_hidden(context),
        );
        run
    }

    /// What the parameters upstream of `node` are in the main context.
    pub fn run_params(&self, node: NodeId) -> Vec<RunParam> {
        self.run_params_in(self.here(), node)
    }

    /// What the parameters upstream of `node` are in `context`.
    pub fn run_params_in(&self, context: ContextId, node: NodeId) -> Vec<RunParam> {
        let Some(graph) = self.graph_in(context) else {
            return Vec::new();
        };
        if context == ROOT {
            return self.params.run_params(graph, node);
        }
        let keys = graph.parameter_set(node);
        let param = |&key: &ParamKey| RunParam {
            name: graph.parameter_label(key),
            value: self.param_state(context, key).and_then(|s| s.text),
        };
        keys.iter().map(param).collect()
    }

    /// Creates a context below `parent` (the root or another one), or
    /// replaces one: it has the values `values` (as text, as
    /// [`Self::set_parameter`] takes it, which says what sets none) and takes the
    /// others from its parent. `priority` says how urgent what it shows is, and
    /// the `confirm` nodes of `confirmed` run in it without asking. What it
    /// shows it is told by [`Self::set_demand_in`]. The root cannot be set,
    /// nor a context below itself. Replacing a context with another parent
    /// moves it with those below it, which take the values of their new
    /// parent from then on.
    pub fn set_context(
        &mut self,
        id: ContextId,
        parent: ContextId,
        values: BTreeMap<ParamKey, Option<String>>,
        priority: Priority,
        confirmed: BTreeSet<NodeId>,
    ) -> Result<(), String> {
        if id == ROOT {
            return Err("the root context cannot be set".into());
        }
        if id >= FIRST_HIDDEN_CONTEXT || self.contexts.is_hidden(parent) {
            return Err(format!("context {id} would be one of the engine's own"));
        }
        if !self.contexts.contains(parent) {
            return Err(format!("there is no context {parent}"));
        }
        if self.contexts.is_within(parent, id) {
            return Err(format!("context {id} cannot be below itself"));
        }
        let values = values
            .into_iter()
            .filter(|(key, text)| {
                self.graph.parameter_kind(*key).is_some() && !self.is_blank(parent, *key, text)
            })
            .collect();
        if self.contexts.get(id).is_none() {
            let context = Context::new(parent, values, priority, confirmed);
            self.contexts.insert(id, context);
            self.instances.add_context(id);
            self.chosen.add(id, parent);
        } else if self.contexts.get(id).is_some_and(|c| {
            c.parent == parent
                && c.values == values
                && c.priority == priority
                && c.confirmed == confirmed
        }) {
            return Ok(());
        } else {
            let affected = self.contexts.with_descendants(id);
            let keys = self.graph.parameter_keys();
            let before = self.values_in(&affected, &keys);
            let found = self.contexts.get_mut(id).expect("the context");
            found.parent = parent;
            found.values = values;
            found.priority = priority;
            found.confirmed = confirmed;
            self.release_changed(&affected, &keys, before);
            self.prune_selections_in(id);
        }
        self.schedule();
        Ok(())
    }

    /// Drops a context and those below it (not the root). What no other
    /// context has is dropped: runs of it are stale (and asked to stop), and
    /// the worker forgets its results unless they are kept.
    pub fn drop_context(&mut self, id: ContextId) {
        let removed = self.contexts.remove(id);
        if removed.is_empty() {
            return;
        }
        let mut forget = Vec::new();
        let mut displays = Vec::new();
        for context in removed {
            let states = self.instances.drop_context(context);
            self.discard_states(states, &mut forget);
            self.chosen.remove(context);
            displays.extend(self.demand.drop_context(context));
        }
        forget.extend(self.unused_displays(displays));
        self.forget_unused(forget);
        self.schedule();
    }

    /// Removes a context and those below it, as [`Self::drop_context`] does,
    /// but schedules nothing; returns the runs for the worker to forget.
    fn remove_context(&mut self, id: ContextId) -> Vec<RunId> {
        let mut forget = Vec::new();
        let mut displays = Vec::new();
        for context in self.contexts.remove(id) {
            let states = self.instances.drop_context(context);
            self.discard_states(states, &mut forget);
            self.chosen.remove(context);
            displays.extend(self.demand.drop_context(context));
        }
        forget.extend(self.unused_displays(displays));
        forget
    }

    /// Whether there is such a context (the root always is).
    pub fn has_context(&self, id: ContextId) -> bool {
        self.contexts.contains(id)
    }

    /// The contexts there are, but the hidden ones the engine made itself:
    /// the root, then by id.
    pub fn context_ids(&self) -> Vec<ContextId> {
        let ids = self.contexts.ids().into_iter();
        ids.filter(|&id| id < FIRST_HIDDEN_CONTEXT).collect()
    }

    /// The values a context below the root sets itself (`None` for the root
    /// and for no such context).
    pub fn context_values(&self, id: ContextId) -> Option<&BTreeMap<ParamKey, Option<String>>> {
        self.contexts.get(id).map(|c| &c.values)
    }

    /// The parent of a context below the root (`None` for the root and for no
    /// such context).
    pub fn context_parent(&self, id: ContextId) -> Option<ContextId> {
        self.contexts.get(id).map(|c| c.parent)
    }

    /// What makes a parameter of the graph "the same" across reloads: its label
    /// and type, as saved values have them.
    pub fn parameter_identity(&self, key: ParamKey) -> (String, String) {
        params::identity(&self.graph, key)
    }

    /// Whether `text`, which a parameter had before a reload, is still one it
    /// can have: not if it is no longer one of the choices the graph has.
    pub fn fits(&self, key: ParamKey, text: &Option<String>) -> bool {
        let state = ParamState {
            text: text.clone(),
            error: None,
            entered: true,
        };
        params::restored(&self.graph, key, self.params.limits(key), state).is_some()
    }

    /// Whether a foreground context has work: a run underway of what one of
    /// them wants. Background contexts start nothing meanwhile.
    pub fn foreground_busy(&self) -> bool {
        self.runs.foreground_busy()
    }

    /// The result of node `from` in `context`, or what keeps a node from using
    /// it.
    fn result_of(&self, context: ContextId, from: NodeId) -> Result<RunId, Wait> {
        match self.instances.state_in(context, from) {
            NodeState::Done { run, .. } => Ok(*run),
            NodeState::Waiting => Err(Wait::Waiting),
            // An idle one is needed by now, if the node using it is.
            NodeState::Pending | NodeState::Running { .. } | NodeState::Idle => Err(Wait::Pending),
            NodeState::Failed { .. } => Err(Wait::Failed(from)),
            NodeState::UpstreamFailed { node } => Err(Wait::Failed(*node)),
            NodeState::Cancelled { node } => Err(Wait::Cancelled(*node)),
            NodeState::Blocked { node, run } => Err(Wait::Blocked(*node, *run)),
            NodeState::Disabled { node } => Err(Wait::Disabled(*node)),
            // A server node cannot be bound to a browser node.
            NodeState::Browser => Err(Wait::Waiting),
        }
    }

    /// What a function gets for a parameter in `context`, or what keeps a node
    /// from having it.
    fn value_of(&self, context: ContextId, key: ParamKey) -> Result<String, Vec<Wait>> {
        if let Some(source) = self.chosen.graph(context).parameter_source(key)
            && self.pending_in(context, key)
        {
            let mut waits = Vec::new();
            // A value the user took away is missing whatever the node says.
            let unset = |s: &ParamState| s.entered && s.text.is_none();
            if self.param_state(context, key).as_ref().is_some_and(unset) {
                waits.push(Wait::Waiting);
            }
            waits.push(match self.instances.state_in(context, source) {
                NodeState::Pending | NodeState::Running { .. } => Wait::Pending,
                NodeState::Failed { .. } => Wait::Failed(source),
                NodeState::UpstreamFailed { node } => Wait::Failed(*node),
                NodeState::Cancelled { node } => Wait::Cancelled(*node),
                NodeState::Blocked { node, run } => Wait::Blocked(*node, *run),
                NodeState::Disabled { node } => Wait::Disabled(*node),
                _ => Wait::Waiting,
            });
            return Err(waits);
        }
        self.resolved_in(context, key)
            .ok_or_else(|| vec![Wait::Waiting])
    }

    /// The values of the parameters `id` depends on in `context`, with those its
    /// inputs override, for an input given `plexure.Parameters`: those not in
    /// use are left out.
    fn parameter_args(&self, context: ContextId, id: NodeId) -> Result<Vec<ParamArg>, Vec<Wait>> {
        let graph = self.chosen.graph(context);
        let mut keys: BTreeMap<ParamKey, Option<String>> = graph
            .parameter_set(id)
            .iter()
            .map(|&key| (key, None))
            .collect();
        // The parameters overridden are not in the set of the node, but its
        // result depends on them.
        for input in &graph.nodes()[id.0].inputs {
            for o in &input.overrides {
                keys.insert(o.key, Some(o.value.clone()));
            }
        }
        let mut waits = Vec::new();
        let mut values = Vec::new();
        for (key, fixed) in keys {
            let Some(kind) = graph.parameter_kind(key) else {
                continue;
            };
            if graph.unused_parameter(key).is_some() {
                continue;
            }
            let text = match fixed {
                Some(text) => text,
                None => match self.value_of(context, key) {
                    Ok(text) => text,
                    Err(more) => {
                        waits.extend(more);
                        continue;
                    }
                },
            };
            let label = graph.parameter_label(key);
            match kind {
                Kind::Value(_) => values.push(ParamArg::Value {
                    label,
                    ty: graph.parameter_type(key).to_owned(),
                    text,
                }),
                Kind::Choice(choices) => {
                    let Some(indices) = choices.indices(&text) else {
                        waits.push(Wait::Waiting);
                        continue;
                    };
                    // Python has the values with an input which has them.
                    let holder = graph.parameter_inputs(key).find_map(|(n, i)| {
                        let input = graph.nodes().get(n.0)?.inputs.get(i)?;
                        input.choices.as_ref()?;
                        Some((n.0, input.name.clone()))
                    });
                    let Some((node, input)) = holder else {
                        waits.push(Wait::Waiting);
                        continue;
                    };
                    values.push(ParamArg::Choice {
                        label,
                        node,
                        input,
                        indices,
                        multiple: choices.multiple,
                    });
                }
            }
        }
        if waits.is_empty() {
            Ok(values)
        } else {
            Err(waits)
        }
    }

    /// What input `input` of `id`, bound by `conditional`, is for now.
    fn branch(
        &self,
        context: ContextId,
        id: NodeId,
        input: usize,
        conditional: &Conditional,
    ) -> Feed {
        let key = conditional.condition_key(id, input);
        // What says it, for telling the user.
        let (value, by) = match (key, conditional.by_node) {
            (Some(key), _) => {
                if self.chosen.graph(context).parameter_kind(key).is_none() {
                    return Feed::Held(vec![Wait::Waiting]);
                }
                match self.value_of(context, key) {
                    Ok(value) => (value, self.chosen.graph(context).parameter_label(key)),
                    Err(waits) => return Feed::Held(waits),
                }
            }
            (None, Some(decider)) => {
                if let Err(wait) = self.result_of(context, decider) {
                    return Feed::Held(vec![wait]);
                }
                let name = self.chosen.graph(context).nodes()[decider.0].name.clone();
                match self.instances.state_in(context, decider) {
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
                    .unused(context, parameter)
                    .unwrap_or(Feed::Binding(Binding::Parameter { parameter })),
                BranchSource::Constant => Feed::Constant(b),
            },
            None if conditional.optional => Feed::Absent,
            None => {
                let node = &self.chosen.graph(context).nodes()[id.0];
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
    fn unused(&self, context: ContextId, parameter: ParamId) -> Option<Feed> {
        let key = ParamKey::Explicit { parameter };
        self.chosen.graph(context).unused_parameter(key)?;
        Some(match self.value_of(context, key) {
            Err(waits) if self.pending_in(context, key) => Feed::Held(waits),
            _ => Feed::Absent,
        })
    }

    /// Whether `id` runs in `context` without asking: it was just confirmed,
    /// or the context confirms it.
    fn confirms(&self, context: ContextId, id: NodeId) -> bool {
        self.contexts.confirms(context, id)
            || self
                .confirmed
                .as_ref()
                .is_some_and(|confirmed| self.instances.instance_in(context, id) == Some(confirmed))
            // Confirmed, and waiting for a place.
            || self
                .instances
                .instance_in(context, id)
                .is_some_and(|instance| self.queue.is_confirmed(instance))
    }

    /// The state `id` has now in `context`, with `key` what its result is
    /// kept by (see [`Self::resolve`]), starting its run if it is ready.
    fn next_state(
        &mut self,
        context: ContextId,
        id: NodeId,
        needed: bool,
        key: Option<Key>,
    ) -> NodeState {
        // Outside the main context, nothing is looked up (or loaded) for what
        // is not needed there.
        if let Some(key) = &key
            && (self.computes_all(context) || needed)
            && let Some(state) = self.stored(context, id, key)
        {
            return state;
        }
        let node = &self.chosen.graph(context).nodes()[id.0];
        let mut args = Vec::new();
        let mut waiting = false;
        let mut pending = false;
        let mut failed = None;
        let mut cancelled = None;
        let mut blocked = None;
        let mut disabled = None;
        let mut unavailable = None;
        macro_rules! hold {
            ($wait:expr) => {
                match $wait {
                    Wait::Waiting => waiting = true,
                    Wait::Pending => pending = true,
                    Wait::Failed(node) => failed = Some(node),
                    Wait::Cancelled(node) => cancelled = Some(node),
                    Wait::Blocked(node, run) => blocked = Some((node, run)),
                    Wait::Disabled(node) => disabled = Some(node),
                }
            };
        }
        for (i, input) in node.inputs.iter().enumerate() {
            // A conditional binding is what its branch in use is, once the value
            // of its condition is known.
            let chosen;
            let resolved = match &input.binding {
                Binding::Conditional(conditional) => Some(self.branch(context, id, i, conditional)),
                // As one whose conditional chose nothing.
                Binding::Parameter { parameter } => self.unused(context, *parameter),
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
                        let name = &self.chosen.graph(context).nodes()[from.0].name;
                        unavailable = Some(format!("cannot query `{name}`: {why}"));
                    }
                }
                continue;
            }
            if let Binding::Table { table, all } = *binding {
                let key = match all {
                    true => Default::default(),
                    false => self.chosen.graph(context).table_key(table),
                };
                for key in key {
                    if self.chosen.graph(context).parameter_kind(key).is_none()
                        || (self.resolved_in(context, key).is_some()
                            && !self.pending_in(context, key))
                    {
                        continue;
                    }
                    let source = self.chosen.graph(context).parameter_source(key);
                    match source.map(|s| self.instances.state_in(context, s)) {
                        Some(NodeState::Pending | NodeState::Running { .. }) => pending = true,
                        _ => waiting = true,
                    }
                }
                match self.annotation_data(context, table, all) {
                    Ok(Some((data, found))) => args.push(Arg::Annotations {
                        name: input.name.clone(),
                        form: match (is_dataframe(&input.ty), found.many, found.batch) {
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
                            .graph(context)
                            .table(table)
                            .map_or("", |t| t.name.as_str());
                        unavailable = Some(format!("cannot read the records of `{name}`: {why}"));
                    }
                }
                continue;
            }
            if let Binding::Setter { parameter } = *binding {
                if let Some(p) = self.chosen.graph(context).parameter(parameter) {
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
            if matches!(binding, Binding::Parameters) {
                match self.parameter_args(context, id) {
                    Ok(values) => args.push(Arg::Parameters {
                        name: input.name.clone(),
                        values,
                    }),
                    Err(waits) => {
                        for wait in waits {
                            hold!(wait);
                        }
                    }
                }
                continue;
            }
            if let Binding::Node { node: from } = *binding {
                // An input overriding parameters takes it from a hidden context.
                let source = match overrides_of(input) {
                    None => Some(context),
                    Some(overrides) => self.contexts.hidden(context, &overrides),
                };
                match source.map(|source| self.result_of(source, from)) {
                    Some(Ok(run)) => args.push(Arg::Result {
                        name: input.name.clone(),
                        run,
                    }),
                    Some(Err(wait)) => hold!(wait),
                    // Made once the node is needed.
                    None => pending = true,
                }
                continue;
            }
            let key = match *binding {
                Binding::Parameter { parameter } => ParamKey::Explicit { parameter },
                Binding::Implicit => ParamKey::Implicit { node: id, input: i },
                _ => continue,
            };
            let ty = self.chosen.graph(context).parameter_type(key);
            let Some(kind) = self.chosen.graph(context).parameter_kind(key) else {
                // It cannot be filled; Python's defaults may still do.
                let all_default = self.graph.parameter_inputs(key).all(|(n, i)| {
                    self.chosen.graph(context).nodes()[n.0].inputs[i]
                        .default
                        .is_some()
                });
                waiting |= !all_default;
                continue;
            };
            let text = match self.value_of(context, key) {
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
        if let Some(node) = disabled {
            NodeState::Disabled { node }
        } else if waiting {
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
                    ..Default::default()
                },
            }
        } else if self.held && !self.chosen.graph(context).parameter_set(id).is_empty() {
            NodeState::Pending
        } else if node.confirm && !self.confirms(context, id) {
            let run = match *self.instances.state_in(context, id) {
                NodeState::Blocked { node, run } if node == id => run,
                _ => self.runs.reserve(),
            };
            NodeState::Blocked { node: id, run }
        } else if self.contexts.is_background(context) && self.foreground_busy() {
            // Ready, but a foreground context has work.
            NodeState::Pending
        } else if let Some(instance) = self.instances.instance_in(context, id).cloned() {
            // Started by [`Self::dispatch`], when there is a place.
            if self.confirmed.as_ref() == Some(&instance) {
                self.queue.confirm(instance.clone());
            }
            self.queue.push(context, instance, key, args);
            NodeState::Pending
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

    /// Notes the value entered for a parameter in the root as used, if it is
    /// one which can be.
    fn remember(&mut self, key: ParamKey) {
        // What it is like may be about to change: not known to be usable.
        let pending = self.pending_in(ROOT, key);
        self.params.remember(self.chosen.graph(ROOT), key, pending);
    }

    /// Notes the value a parameter has in `context` as used, if it is one
    /// which can be.
    fn remember_in(&mut self, context: ContextId, key: ParamKey) {
        if context == ROOT {
            return self.remember(key);
        }
        let Some(state) = self.param_state(context, key) else {
            return;
        };
        let pending = self.pending_in(context, key);
        let limits = self.limits_in(context, key).cloned();
        let graph = self.chosen.graph(context);
        self.params
            .remember_state(graph, key, &state, limits.as_ref(), pending);
    }
}

/// The values `input` overrides, if it does any.
fn overrides_of(input: &Input) -> Option<Overrides> {
    let overrides = input.overrides.iter();
    let overrides: Overrides = overrides.map(|o| (o.key, o.value.clone())).collect();
    (!overrides.is_empty()).then_some(overrides)
}

/// Whether `state` of `id` stays until something changes it.
fn stays(id: NodeId, state: &NodeState) -> bool {
    matches!(
        state,
        NodeState::Running { .. } | NodeState::Done { .. } | NodeState::Failed { .. }
    ) || *state == (NodeState::Cancelled { node: id })
}

/// Digests of results by the nodes tracked by value which they are of, with the
/// tags of [`Graph::key_values`].
type Values = BTreeMap<(NodeId, u64), String>;

/// What tells the result of `run` apart from others.
fn digest_of(run: RunId, output: &Output) -> String {
    match output.digest.as_deref() {
        Some(Digest::Of(digest)) => digest.clone(),
        // One which cannot be compared is like no other.
        Some(Digest::None(_)) | None => format!("{}{run}", database::UNIQUE),
    }
}

/// The files what a node came to was computed from.
fn files_of(state: &NodeState) -> &Files {
    static NONE: Files = Files::new();
    match state {
        NodeState::Done { output, .. } => &output.files,
        NodeState::Failed { failure } => &failure.files,
        _ => &NONE,
    }
}

fn keeps_changing(path: &str) -> String {
    format!("`{path}` keeps changing while it is read: not computed again for that")
}

impl NodeState {
    /// The unwatched files the result was computed from which changed since, given
    /// what they are `now` ([`Engine::unwatched_files`]): it is outdated.
    pub fn outdated_by(&self, now: &FileStates) -> Vec<&str> {
        files_of(self).changed_unwatched(now)
    }

    /// Why the result is outdated, if it is.
    pub fn outdated(&self, now: &FileStates) -> Option<String> {
        let changed = self.outdated_by(now);
        (!changed.is_empty()).then(|| {
            let files: Vec<String> = changed.iter().map(|path| format!("`{path}`")).collect();
            format!(
                "The result is outdated: {} changed since. Recompute to use it as it is now.",
                files.join(", ")
            )
        })
    }
}

/// How much is done for an instance in a state which a context gives it: one
/// which needs it does more than one which does not (which makes it idle), and
/// one which runs it without asking more than one which asks.
fn does(state: &NodeState) -> u8 {
    match state {
        NodeState::Idle => 0,
        NodeState::Blocked { .. } => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests;
