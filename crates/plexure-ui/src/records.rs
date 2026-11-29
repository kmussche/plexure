//! Records which arrive bit by bit: what was logged, and the runs which ended.

use plexure_core::Batch;
use std::collections::VecDeque;

/// What is new.
#[derive(Debug)]
pub enum Update<T> {
    /// Of the session.
    Server(Batch<T>),
    /// Of the browser's own Python worker, computing pyodide nodes. With
    /// `replaces`, instead of what the browser told before.
    Browser { records: Vec<T>, replaces: bool },
}

/// The latest `MAX` records, in the order they arrived.
#[derive(Debug)]
pub(crate) struct Records<T, const MAX: usize> {
    /// With the number of those of the session.
    records: VecDeque<(Option<u64>, T)>,
    /// The session they are of, and the latest of its numbers seen.
    source: u64,
    latest: u64,
}

impl<T, const MAX: usize> Default for Records<T, MAX> {
    fn default() -> Self {
        Self {
            records: VecDeque::new(),
            source: 0,
            latest: 0,
        }
    }
}

impl<T, const MAX: usize> Records<T, MAX> {
    pub fn receive(&mut self, update: Update<T>) {
        match update {
            Update::Server(batch) => {
                if batch.source != self.source {
                    // Those of the browser are replaced by themselves.
                    self.records.retain(|(seq, _)| seq.is_none());
                    self.source = batch.source;
                    self.latest = 0;
                }
                self.records
                    .retain(|(seq, _)| seq.is_none_or(|seq| seq >= batch.first));
                for entry in batch.entries {
                    // Told again after reconnecting.
                    if entry.seq > self.latest {
                        self.latest = entry.seq;
                        self.records.push_back((Some(entry.seq), entry.record));
                    }
                }
            }
            Update::Browser { records, replaces } => {
                if replaces {
                    self.records.retain(|(seq, _)| seq.is_some());
                }
                self.records
                    .extend(records.into_iter().map(|record| (None, record)));
            }
        }
        let excess = self.records.len().saturating_sub(MAX);
        self.records.drain(..excess);
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    /// The oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &T> {
        self.records.iter().map(|(_, record)| record)
    }
}
