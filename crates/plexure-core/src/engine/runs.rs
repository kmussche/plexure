//! The runs underway, and those which ended and were not told of yet. The
//! engine decides when to start and end them; this keeps the books.

use super::Place;
use super::instances::{ContextId, Instance};
use crate::cache::Key;
use crate::graph::{Graph, NodeId};
use crate::history::{Outcome, RunParam};
use crate::progress::Tracker;
use crate::protocol::{Files, Request, RunId};
use std::collections::BTreeMap;

/// A run that has not finished yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Active {
    pub run: RunId,
    pub node: NodeId,
    /// What it computes, an instance of `node`.
    pub(super) instance: Instance,
    /// Its result will be discarded.
    pub stale: bool,
    /// It draws figures in dark colors.
    pub dark: bool,
    /// What its result is stored by, if the node keeps results.
    pub(super) key: Option<Key>,
    /// Its result is not to be stored, as one computed later replaces it.
    pub(super) discard: bool,
    /// The files of the results it takes, or of the stored one it loads (see
    /// [`crate::protocol::Output::files`]).
    pub(super) files: Files,
    /// It only takes the result from the database.
    pub(super) loading: bool,
    /// What the worker keeps what it displays as, if that is kept.
    pub(super) debug: Option<RunId>,
    /// It was asked to stop.
    pub cancelling: bool,
    /// What it said about how far it is.
    pub progress: Option<Tracker>,
    /// The name of the node and the parameters upstream of it when it started;
    /// empty for what is only loaded.
    pub(super) name: String,
    pub params: Vec<RunParam>,
    /// The worker it runs in is being given up.
    pub(super) ending: bool,
    /// Only background contexts want it (see [`super::Priority`]).
    pub background: bool,
    /// The context which started it: a context of a client, or the root; for
    /// what an input overriding parameters takes, the one it is computed for.
    pub context: ContextId,
    /// It is computed in a hidden context, for an input overriding parameters.
    pub hidden: bool,
    /// The worker it is for: which one the engine had when it was started (see
    /// [`super::Engine::worker_replaced`]).
    pub worker: u64,
}

/// A run which has ended, as [`super::Engine::take_ended`] tells.
#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    pub run: RunId,
    /// The context which started it.
    pub context: ContextId,
    /// It was computed in a hidden context, for an input overriding parameters.
    pub hidden: bool,
    /// The worker it was for.
    pub worker: u64,
    pub node: String,
    pub params: Vec<RunParam>,
    pub outcome: Outcome,
}

#[derive(Debug, Default)]
pub(super) struct Runs {
    /// Unfinished runs, by id.
    active: BTreeMap<RunId, Active>,
    next_run: RunId,
    ended: Vec<Ended>,
}

impl Runs {
    /// Numbers runs from `first_run` on, to keep them apart from those of other
    /// engines.
    pub(super) fn number_from(&mut self, first_run: RunId) {
        self.next_run = self.next_run.max(first_run);
    }

    /// Starts numbering at `first_run`, whatever it was.
    pub(super) fn numbered_from(first_run: RunId) -> Self {
        Self {
            next_run: first_run,
            ..Self::default()
        }
    }

    /// The next run id that has not been used.
    pub(super) fn next_run(&self) -> RunId {
        self.next_run
    }

    /// An id for something which is no run yet, such as a call to confirm.
    pub(super) fn reserve(&mut self) -> RunId {
        self.next_run += 1;
        self.next_run - 1
    }

    /// Notes a run which is about to be requested. A run which keeps its
    /// displays gets a second id, which is what the worker keeps them as.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn start(
        &mut self,
        instance: Instance,
        key: Option<Key>,
        loading: bool,
        dark: bool,
        debugged: bool,
        name: String,
        params: Vec<RunParam>,
        worker: u64,
    ) -> RunId {
        let run = self.reserve();
        let debug = debugged.then(|| self.reserve());
        self.active.insert(
            run,
            Active {
                run,
                node: instance.node,
                instance,
                stale: false,
                dark,
                key,
                discard: false,
                files: Files::new(),
                loading,
                debug,
                cancelling: false,
                progress: None,
                name,
                params,
                ending: false,
                background: false,
                context: super::ROOT,
                hidden: false,
                worker,
            },
        );
        run
    }

    pub(super) fn get(&self, run: RunId) -> Option<&Active> {
        self.active.get(&run)
    }

    /// Takes a run which is over from the unfinished ones.
    pub(super) fn remove(&mut self, run: RunId) -> Option<Active> {
        self.active.remove(&run)
    }

    /// Takes all unfinished runs.
    pub(super) fn take_all(&mut self) -> Vec<Active> {
        std::mem::take(&mut self.active).into_values().collect()
    }

    pub(super) fn clear(&mut self) {
        self.active.clear();
    }

    /// Unfinished runs of functions, oldest first.
    pub(super) fn active(&self) -> impl Iterator<Item = &Active> {
        self.active.values().filter(|a| !a.loading)
    }

    pub(super) fn active_mut(&mut self) -> impl Iterator<Item = &mut Active> {
        self.active.values_mut()
    }

    /// Every unfinished run, also those which only take a result from the
    /// database: what a worker is to know of.
    pub(super) fn underway(&self) -> impl Iterator<Item = &Active> {
        self.active.values()
    }

    /// Its result will be discarded, as its inputs changed.
    pub(super) fn make_stale(&mut self, run: RunId) {
        if let Some(active) = self.active.get_mut(&run) {
            active.stale = true;
        }
    }

    /// The results of the runs of `node` for `key` are not to be stored, as
    /// another run replaces them.
    pub(super) fn discard_of(&mut self, node: NodeId, key: &Key) {
        let of = |a: &&mut Active| a.node == node && a.key.as_ref() == Some(key);
        for active in self.active.values_mut().filter(of) {
            active.discard = true;
        }
    }

    /// Notes which context started a run, and whether that is a hidden one,
    /// which computes for `context`.
    pub(super) fn started_in(&mut self, run: RunId, context: ContextId, hidden: bool) {
        if let Some(active) = self.active.get_mut(&run) {
            active.context = context;
            active.hidden = hidden;
        }
    }

    /// Notes the files what a run is given was computed from.
    pub(super) fn takes_files(&mut self, run: RunId, files: Files) {
        if let Some(active) = self.active.get_mut(&run) {
            active.files = files;
        }
    }

    /// Notes whether only background contexts want what a run computes.
    pub(super) fn set_background(&mut self, run: RunId, background: bool) {
        if let Some(active) = self.active.get_mut(&run) {
            active.background = background;
        }
    }

    /// Whether a run is underway of what a foreground context wants.
    pub(super) fn foreground_busy(&self) -> bool {
        self.active.values().any(|a| !a.stale && !a.background)
    }

    /// A run says how far it is, `at` seconds after it started.
    pub(super) fn progress(&mut self, run: RunId, n: f64, total: Option<f64>, at: f64) {
        if let Some(active) = self.active.get_mut(&run) {
            match &mut active.progress {
                Some(tracker) => tracker.update(n, total, at),
                None => active.progress = Some(Tracker::new(n, total, at)),
            }
        }
    }

    /// Whether the result of an unfinished run will be discarded.
    pub(super) fn is_stale(&self, run: RunId) -> bool {
        self.active.get(&run).is_none_or(|a| a.stale)
    }

    /// Forgets a stale run which was requested but never started.
    pub(super) fn abandon(&mut self, run: RunId) {
        if self.is_stale(run) {
            self.active.remove(&run);
        }
    }

    /// Whether any run which was asked to stop has not finished yet.
    pub(super) fn stopping(&self) -> bool {
        self.active.values().any(|a| a.cancelling)
    }

    /// Whether an unfinished run can be asked to stop.
    pub(super) fn is_cancellable(&self, graph: &Graph, place: Place, run: RunId) -> bool {
        // Browsers have no way to tell a run, and loading calls no function.
        place != Place::Browser
            && self.active.get(&run).is_some_and(|active| {
                let node = graph.node(active.node);
                !active.loading && node.is_some_and(|n| n.cancellable())
            })
    }

    /// Asks an unfinished run to stop, if it can be: the request to send.
    pub(super) fn ask_to_stop(
        &mut self,
        graph: &Graph,
        place: Place,
        run: RunId,
    ) -> Option<Request> {
        if !self.is_cancellable(graph, place, run) {
            return None;
        }
        let active = self.active.get_mut(&run)?;
        (!std::mem::replace(&mut active.cancelling, true))
            .then(|| Request::Cancel { runs: vec![run] })
    }

    /// Asks every run which can be to stop, as before the worker is given up,
    /// and marks all as ending: the requests to send.
    pub(super) fn cancel_all(&mut self, graph: &Graph, place: Place) -> Vec<Request> {
        let runs: Vec<RunId> = self.active.keys().copied().collect();
        let mut requests = Vec::new();
        for run in runs {
            requests.extend(self.ask_to_stop(graph, place, run));
            if let Some(active) = self.active.get_mut(&run) {
                active.ending = true;
            }
        }
        requests
    }

    /// Notes how a run ended. That of a stale one does not matter: its result
    /// is discarded. Loading a stored result is no run.
    pub(super) fn note_ended(&mut self, active: Active, outcome: Outcome) {
        if !active.loading {
            self.ended.push(Ended {
                run: active.run,
                context: active.context,
                hidden: active.hidden,
                worker: active.worker,
                node: active.name,
                params: active.params,
                // A lost run says more than that its result is not wanted.
                outcome: if active.stale && outcome != Outcome::Lost {
                    Outcome::Discarded
                } else {
                    outcome
                },
            });
        }
    }

    /// The runs which ended since the last call.
    pub(super) fn take_ended(&mut self) -> Vec<Ended> {
        std::mem::take(&mut self.ended)
    }
}
