//! What Python's `logging` recorded, as the "Logging" panel shows it.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// The server-sent event with which the server tells what was logged: a
/// [`LogBatch`] as JSON.
pub const LOG_EVENT: &str = "log";

/// The most records kept; older ones are dropped.
pub const MAX_LOG_ENTRIES: usize = 5000;

/// One record, as the worker says it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogRecord {
    /// When it was logged, in milliseconds since the Unix epoch.
    pub time_ms: i64,
    /// Python's number of the level, such as 30 for warnings.
    pub level: u32,
    pub level_name: String,
    /// The name of the logger.
    pub logger: String,
    /// With the traceback, if one was logged.
    pub message: String,
    /// The node being computed, if one was.
    #[serde(default)]
    pub node: Option<String>,
    /// The run of that node, if one was.
    #[serde(default)]
    pub run: Option<crate::protocol::RunId>,
}

/// A record of a session, numbered from 1 on. Also used for the runs, see
/// [`crate::history`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Numbered<T> {
    pub seq: u64,
    #[serde(flatten)]
    pub record: T,
}

/// What is new in the records of a session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Batch<T> {
    /// Tells the records of different files and sessions apart.
    pub source: u64,
    /// Entries numbered below this are gone: cleared, or too old.
    pub first: u64,
    pub entries: Vec<Numbered<T>>,
}

/// The latest `MAX` records of a session.
#[derive(Debug)]
pub struct Buffer<T, const MAX: usize> {
    entries: VecDeque<Numbered<T>>,
    /// The number of the latest record.
    last: u64,
    /// See [`Batch::first`].
    first: u64,
}

impl<T, const MAX: usize> Default for Buffer<T, MAX> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            last: 0,
            first: 0,
        }
    }
}

pub type LogEntry = Numbered<LogRecord>;
pub type LogBatch = Batch<LogRecord>;
pub type LogBuffer = Buffer<LogRecord, MAX_LOG_ENTRIES>;

impl<T: Clone, const MAX: usize> Buffer<T, MAX> {
    pub fn push(&mut self, record: T) {
        self.last += 1;
        self.entries.push_back(Numbered {
            seq: self.last,
            record,
        });
        while self.entries.len() > MAX {
            self.entries.pop_front();
            self.first = self.entries.front().map_or(self.last + 1, |e| e.seq);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.first = self.last + 1;
    }

    /// The entries after the one numbered `after`, 0 for all.
    pub fn since(&self, source: u64, after: u64) -> Batch<T> {
        let start = self.entries.partition_point(|e| e.seq <= after);
        Batch {
            source,
            first: self.first,
            entries: self.entries.range(start..).cloned().collect(),
        }
    }
}

/// How much of a session's records somebody has seen, to ask only for what is new.
#[derive(Clone, Copy, Debug, Default)]
pub struct LogCursor {
    source: u64,
    /// The number of the latest entry seen.
    pub after: u64,
    first: u64,
}

impl LogCursor {
    /// The number of the latest entry seen of the log of `source`.
    pub fn after(&self, source: u64) -> u64 {
        if self.source == source { self.after } else { 0 }
    }

    /// Whether `batch`, asked for after [`Self::after`], says something new; notes
    /// it as seen.
    pub fn take<T>(&mut self, batch: &Batch<T>) -> bool {
        let same = batch.source == self.source;
        let news = !batch.entries.is_empty()
            || (same && batch.first > self.first)
            // Another log, even an empty one, replaces what was shown.
            || (!same && self.source != 0);
        if news {
            let after = batch
                .entries
                .last()
                .map_or(self.after(batch.source), |e| e.seq);
            *self = Self {
                source: batch.source,
                after,
                first: batch.first,
            };
        }
        news
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(message: &str) -> LogRecord {
        LogRecord {
            message: message.into(),
            ..LogRecord::default()
        }
    }

    #[test]
    fn only_what_is_new_is_told() {
        let mut log = LogBuffer::default();
        let mut cursor = LogCursor::default();
        assert!(!cursor.take(&log.since(7, cursor.after(7))));
        log.push(record("a"));
        log.push(record("b"));
        let batch = log.since(7, cursor.after(7));
        assert_eq!(batch.entries.len(), 2);
        assert!(cursor.take(&batch));
        assert!(!cursor.take(&log.since(7, cursor.after(7))));
        // Clearing is news, once.
        log.clear();
        let cleared = log.since(7, cursor.after(7));
        assert_eq!((cleared.first, cleared.entries.len()), (3, 0));
        assert!(cursor.take(&cleared));
        assert!(!cursor.take(&log.since(7, cursor.after(7))));
        // So is another log.
        assert!(cursor.take(&LogBuffer::default().since(8, cursor.after(8))));
    }

    #[test]
    fn old_records_are_dropped() {
        let mut log = LogBuffer::default();
        for i in 0..MAX_LOG_ENTRIES + 3 {
            log.push(record(&i.to_string()));
        }
        let all = log.since(1, 0);
        assert_eq!(all.entries.len(), MAX_LOG_ENTRIES);
        assert_eq!((all.first, all.entries[0].seq), (4, 4));
    }
}
