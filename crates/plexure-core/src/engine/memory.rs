//! The results kept in memory of nodes with `cache=True`, and which keys are not
//! to be found again as they are being computed anew.

use crate::cache::{Cache, Entry, Key};
use crate::graph::NodeId;
use crate::protocol::RunId;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default)]
pub(super) struct Memory {
    /// The results kept, by node.
    caches: BTreeMap<NodeId, Cache>,
    /// Keys of nodes whose stored results are not to be used, as they are being
    /// computed again.
    fresh: BTreeMap<NodeId, Key>,
}

impl Memory {
    /// Forgets everything kept, with what is a worker's: it is gone.
    pub(super) fn drop_all(&mut self) {
        self.caches.clear();
    }

    /// Forgets everything, as there is another graph or worker.
    pub(super) fn clear(&mut self) {
        self.caches.clear();
        self.fresh.clear();
    }

    /// All that is kept, with its node, the least recently used first.
    pub(super) fn entries(&self) -> Vec<(NodeId, &Key, Option<bool>, &Entry)> {
        let mut entries: Vec<_> = self
            .caches
            .iter()
            .flat_map(|(&node, cache)| {
                (cache.entries()).map(move |(key, theme, used, entry)| {
                    (used, node, key, theme, entry)
                })
            })
            .collect();
        entries.sort_by_key(|&(used, ..)| used);
        entries
            .into_iter()
            .map(|(_, node, key, theme, entry)| (node, key, theme, entry))
            .collect()
    }

    /// Keeps what was kept for another graph or by another worker.
    pub(super) fn put_back(&mut self, node: NodeId, key: Key, theme: Option<bool>, entry: Entry) {
        let cache = self.caches.entry(node).or_default();
        cache.put_back(key, theme, entry);
    }

    /// Drops the result of a run from wherever it is kept.
    pub(super) fn drop_run(&mut self, run: RunId) {
        for cache in self.caches.values_mut() {
            cache.drop_run(run);
        }
    }

    /// Whether the result of a run is kept.
    pub(super) fn holds(&self, run: RunId) -> bool {
        self.caches.values().any(|cache| cache.contains(run))
    }

    /// Drops all that is kept of `nodes`; returns the runs of it.
    pub(super) fn drop_nodes(&mut self, nodes: &BTreeSet<NodeId>) -> Vec<RunId> {
        let caches = nodes.iter().filter_map(|node| self.caches.remove(node));
        let caches: Vec<Cache> = caches.collect();
        caches.iter().flat_map(Cache::runs).collect()
    }

    /// `node` is to compute `key` anew, without looking at what is stored, and
    /// replace that. Returns the runs no longer kept.
    pub(super) fn redo(&mut self, node: NodeId, key: Key) -> Vec<RunId> {
        let dropped = match self.caches.get_mut(&node) {
            Some(cache) => cache.remove(&key),
            None => Vec::new(),
        };
        self.fresh.insert(node, key);
        dropped
    }

    /// Whether `node` is computing `key` anew.
    pub(super) fn is_fresh(&self, node: NodeId, key: &Key) -> bool {
        self.fresh.get(&node) == Some(key)
    }

    /// The result for `key` is there: it is no longer to be computed anew.
    pub(super) fn is_done(&mut self, node: NodeId, key: &Key) {
        if self.is_fresh(node, key) {
            self.fresh.remove(&node);
        }
    }

    /// Keeps a result; returns the runs no longer kept.
    pub(super) fn insert(
        &mut self,
        node: NodeId,
        key: Key,
        dark: bool,
        entry: Entry,
        size: Option<usize>,
    ) -> Vec<RunId> {
        let cache = self.caches.entry(node).or_default();
        cache.insert(key, dark, entry, size)
    }

    /// Whether something is kept for `key`, leaving the order of eviction.
    pub(super) fn peek(&self, node: NodeId, key: &Key, dark: bool) -> bool {
        self.caches
            .get(&node)
            .is_some_and(|cache| cache.peek(key, dark))
    }

    /// What is kept for `key`, if anything.
    pub(super) fn get(&mut self, node: NodeId, key: &Key, dark: bool) -> Option<Entry> {
        self.caches.get_mut(&node)?.get(key, dark)
    }
}
