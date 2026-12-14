//! Runs which are ready wait here for a place: the engine starts at most
//! [`Queue::max`] runs of functions at once, and chooses among the ready ones
//! by what the user looks at. This keeps the books (the cap, since when each
//! waits, which calls were confirmed); what comes first it is told by the
//! engine, which knows the graphs.

use super::instances::{ContextId, Instance};
use crate::cache::Key;
use crate::graph::NodeId;
use crate::protocol::Arg;
use std::collections::{HashMap, HashSet};

/// How many runs of functions are underway at once if nothing says otherwise.
pub const DEFAULT_MAX_RUNS: usize = 2;

/// How urgent a ready run is, the most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Level {
    /// It is, or is upstream of, a result in a tab in front.
    Visible,
    /// It is, or is upstream of, a result some other open view has.
    Demanded,
    /// What a foreground context computes without being asked to show it.
    Other,
    /// What only background contexts (jobs) want.
    Background,
}

/// What decides which of the ready runs starts first: the level, then how far
/// the node is from the sources of the graph (upstream first), then since when
/// it has been ready (the pass), then the node (in the order the graph has
/// them), then the context (the root first).
pub(super) type Rank = (Level, usize, u64, usize, ContextId);

/// A run which is ready to be started, but for a place.
#[derive(Clone, Debug)]
pub(super) struct Ready {
    pub(super) context: ContextId,
    pub(super) instance: Instance,
    pub(super) key: Option<Key>,
    pub(super) args: Vec<Arg>,
    /// The pass in which it became ready, which is how old it is.
    pub(super) since: u64,
}

impl Ready {
    pub(super) fn node(&self) -> NodeId {
        self.instance.node
    }
}

#[derive(Debug)]
pub(super) struct Queue {
    /// How many runs of functions may be underway at once.
    max: usize,
    /// Found ready in the pass which is underway.
    ready: Vec<Ready>,
    /// The pass in which each instance which waited became ready.
    since: HashMap<Instance, u64>,
    /// The number of the pass which is underway.
    pass: u64,
    /// The calls which were confirmed and wait for a place: they are not asked
    /// about again.
    confirmed: HashSet<Instance>,
    /// The instances left waiting by the last pass, in the order in which
    /// they would be given a place, each with the context which asked first.
    left: Vec<(ContextId, Instance)>,
}

impl Default for Queue {
    fn default() -> Self {
        Self::limited(usize::MAX)
    }
}

impl Queue {
    /// A queue letting `max` runs be underway at once.
    pub(super) fn limited(max: usize) -> Self {
        Self {
            max,
            ready: Vec::new(),
            since: HashMap::new(),
            pass: 0,
            confirmed: HashSet::new(),
            left: Vec::new(),
        }
    }

    pub(super) fn max(&self) -> usize {
        self.max
    }

    pub(super) fn set_max(&mut self, max: usize) {
        self.max = max.max(1);
    }

    /// How many instances were ready but not given a place by the last pass.
    pub(super) fn left(&self) -> usize {
        self.left.len()
    }

    /// Those instances, see [`Self::left`].
    pub(super) fn waiting(&self) -> &[(ContextId, Instance)] {
        &self.left
    }

    /// Notes that `instance` in `context` is ready to run.
    pub(super) fn push(
        &mut self,
        context: ContextId,
        instance: Instance,
        key: Option<Key>,
        args: Vec<Arg>,
    ) {
        let since = *self.since.entry(instance.clone()).or_insert(self.pass);
        self.ready.push(Ready {
            context,
            instance,
            key,
            args,
            since,
        });
    }

    /// Takes what is ready, in the order it was found.
    pub(super) fn take(&mut self) -> Vec<Ready> {
        std::mem::take(&mut self.ready)
    }

    /// How many more runs may start while `underway` are.
    pub(super) fn free(&self, underway: usize) -> usize {
        self.max.saturating_sub(underway)
    }

    /// The call of `instance` was confirmed.
    pub(super) fn confirm(&mut self, instance: Instance) {
        self.confirmed.insert(instance);
    }

    pub(super) fn is_confirmed(&self, instance: &Instance) -> bool {
        self.confirmed.contains(instance)
    }

    /// The pass is over, and the instances `waiting` found no place: only
    /// those are remembered.
    pub(super) fn settle(&mut self, waiting: Vec<(ContextId, Instance)>) {
        let waits: HashSet<&Instance> = waiting.iter().map(|(_, instance)| instance).collect();
        self.since.retain(|instance, _| waits.contains(instance));
        self.confirmed.retain(|instance| waits.contains(instance));
        self.left = waiting;
        self.pass += 1;
    }

    /// Forgets everything but the cap, as the graph is replaced.
    pub(super) fn reset(&mut self) {
        *self = Self::limited(self.max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(node: usize) -> Instance {
        Instance {
            node: NodeId(node),
            key: Key::default(),
            debug: Vec::new(),
            browser: false,
        }
    }

    #[test]
    fn levels_are_ordered_from_the_most_urgent() {
        assert!(Level::Visible < Level::Demanded);
        assert!(Level::Demanded < Level::Other);
        assert!(Level::Other < Level::Background);
    }

    #[test]
    fn ready_runs_keep_their_age_until_they_get_a_place() {
        let mut queue = Queue::limited(1);
        queue.push(0, instance(1), None, Vec::new());
        queue.push(0, instance(2), None, Vec::new());
        let ready = queue.take();
        assert_eq!(ready[0].since, ready[1].since);
        queue.settle(vec![(0, instance(2))]);
        assert_eq!(queue.left(), 1);
        // Younger ones come after, the one which waited does not start over.
        queue.push(0, instance(3), None, Vec::new());
        queue.push(0, instance(2), None, Vec::new());
        let ready = queue.take();
        assert!(ready[1].since < ready[0].since);
    }

    #[test]
    fn the_cap_is_at_least_one() {
        let mut queue = Queue::default();
        queue.set_max(0);
        assert_eq!(queue.max(), 1);
        assert_eq!(queue.free(1), 0);
        assert_eq!(queue.free(0), 1);
    }
}
