//! The runs which have ended, as the "Runs" panel lists them below those which
//! are underway. They are sent like what was logged, see [`crate::logs`].

use crate::logs::{Batch, Buffer};
use serde::{Deserialize, Serialize};

/// The server-sent event with which the server tells what has ended: a
/// [`RunBatch`] as JSON.
pub const RUNS_EVENT: &str = "runs";

/// The most runs kept; older ones are dropped.
pub const MAX_RUN_ENTRIES: usize = 300;

/// What a parameter was when a run started.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunParam {
    pub name: String,
    /// As entered; `None` is unset.
    pub value: Option<String>,
}

/// How a run ended.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    #[default]
    Done,
    Failed {
        message: String,
        details: String,
    },
    /// Stopped as the user asked.
    Cancelled,
    /// An input changed, or it was computed again: the result is not shown.
    Discarded,
    /// The file was reloaded, or its worker replaced, before it was over.
    Interrupted,
    /// The worker did not know the run any more, though it had been sent to it:
    /// a request or an answer was lost. It is computed again.
    Lost,
}

/// The context a run was for, as the client which is told sees it (see
/// [`crate::engine::ContextId`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunContext {
    /// The inputs of the user.
    #[default]
    Root,
    /// A context the client made, by the id it gave it.
    Own(crate::engine::ContextId),
    /// One of the session itself, such as a combination of a job, or of
    /// another client.
    Other,
}

impl RunContext {
    /// In words, for a list of runs: where it ran, and with `hidden` that it
    /// computed what an input overriding parameters takes.
    pub fn describe(self, hidden: bool) -> String {
        let place = match self {
            Self::Root => "the inputs".to_owned(),
            Self::Own(id) => format!("context {id}"),
            Self::Other => "another context".to_owned(),
        };
        match hidden {
            true => format!("an override of {place}"),
            false => place,
        }
    }
}

/// A run which has ended.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    /// The name of the node: the graph may have changed since.
    pub node: String,
    /// Those upstream of the node.
    pub params: Vec<RunParam>,
    /// When it started, in milliseconds since the Unix epoch; `0` if not
    /// known. It is written in the zone of whoever looks.
    pub started_ms: i64,
    pub duration_secs: f64,
    #[serde(flatten)]
    pub outcome: Outcome,
    /// The job and combination it was of, as `job: label=value, …`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    /// The context it was for.
    #[serde(default)]
    pub context: RunContext,
    /// It was computed for an input overriding parameters, in a context of the
    /// engine's which nobody sees.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The worker it was sent to, counted up with every reload.
    #[serde(default)]
    pub worker: u64,
}

pub type RunBatch = Batch<RunRecord>;
pub type RunBuffer = Buffer<RunRecord, MAX_RUN_ENTRIES>;

/// What the runs of one node took, as the "Statistics" tab lists it. Times are
/// of the runs which were `Done` or `Discarded` (a discarded run took the time
/// of a result); failed, cancelled, interrupted and lost runs are only counted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeStatistics {
    pub node: String,
    pub done: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub discarded: usize,
    pub interrupted: usize,
    pub lost: usize,
    /// The time of the latest run which has one.
    pub last: Option<f64>,
    pub mean: Option<f64>,
    pub median: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub total: f64,
}

/// The times of one node, in the order the runs ended.
#[derive(Clone, Debug, Default)]
struct Counts {
    done: usize,
    failed: usize,
    cancelled: usize,
    discarded: usize,
    interrupted: usize,
    lost: usize,
    times: Vec<f64>,
}

/// Statistics of the runs which ended, by node name.
#[derive(Clone, Debug, Default)]
pub struct RunStatistics {
    nodes: std::collections::BTreeMap<String, Counts>,
}

impl RunStatistics {
    pub fn add(&mut self, record: &RunRecord) {
        let counts = self.nodes.entry(record.node.clone()).or_default();
        match record.outcome {
            Outcome::Done => counts.done += 1,
            Outcome::Failed { .. } => counts.failed += 1,
            Outcome::Cancelled => counts.cancelled += 1,
            Outcome::Discarded => counts.discarded += 1,
            Outcome::Interrupted => counts.interrupted += 1,
            Outcome::Lost => counts.lost += 1,
        }
        if matches!(record.outcome, Outcome::Done | Outcome::Discarded) {
            counts.times.push(record.duration_secs);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
    }

    /// One entry per node, by name.
    pub fn nodes(&self) -> impl Iterator<Item = NodeStatistics> + '_ {
        self.nodes.iter().map(|(node, counts)| {
            let mut sorted = counts.times.clone();
            sorted.sort_by(f64::total_cmp);
            let total: f64 = sorted.iter().sum();
            let n = sorted.len();
            let median = match n {
                0 => None,
                _ if n % 2 == 1 => Some(sorted[n / 2]),
                _ => Some((sorted[n / 2 - 1] + sorted[n / 2]) / 2.0),
            };
            NodeStatistics {
                node: node.clone(),
                done: counts.done,
                failed: counts.failed,
                cancelled: counts.cancelled,
                discarded: counts.discarded,
                interrupted: counts.interrupted,
                lost: counts.lost,
                last: counts.times.last().copied(),
                mean: (n > 0).then_some(total / n as f64),
                median,
                min: sorted.first().copied(),
                max: sorted.last().copied(),
                total,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(node: &str, secs: f64, outcome: Outcome) -> RunRecord {
        RunRecord {
            node: node.into(),
            duration_secs: secs,
            outcome,
            ..RunRecord::default()
        }
    }

    #[test]
    fn statistics_count_outcomes_and_time_only_what_has_a_result() {
        let mut stats = RunStatistics::default();
        assert!(stats.is_empty());
        let failed = Outcome::Failed {
            message: "m".into(),
            details: String::new(),
        };
        for (secs, outcome) in [
            (3.0, Outcome::Done),
            (1.0, Outcome::Done),
            (9.0, failed),
            (8.0, Outcome::Cancelled),
            (2.0, Outcome::Discarded),
            (7.0, Outcome::Interrupted),
        ] {
            stats.add(&record("a", secs, outcome));
        }
        stats.add(&record("b", 4.0, Outcome::Done));
        let all: Vec<_> = stats.nodes().collect();
        assert_eq!(all.len(), 2);
        let a = &all[0];
        assert_eq!(a.node, "a");
        assert_eq!(
            (a.done, a.failed, a.cancelled, a.discarded, a.interrupted),
            (2, 1, 1, 1, 1)
        );
        // 3, 1 and 2: the discarded one counts as time.
        assert_eq!(a.last, Some(2.0));
        assert_eq!(a.mean, Some(2.0));
        assert_eq!(a.median, Some(2.0));
        assert_eq!((a.min, a.max, a.total), (Some(1.0), Some(3.0), 6.0));
        // Even counts: the middle two.
        stats.add(&record("a", 10.0, Outcome::Done));
        let a = stats.nodes().next().unwrap();
        assert_eq!(a.median, Some(2.5));
        assert_eq!(a.last, Some(10.0));
        stats.clear();
        assert!(stats.nodes().next().is_none());
    }

    #[test]
    fn a_node_without_times_has_none() {
        let mut stats = RunStatistics::default();
        stats.add(&record("a", 5.0, Outcome::Cancelled));
        let a = stats.nodes().next().unwrap();
        assert_eq!(
            (a.last, a.mean, a.median, a.min, a.max, a.total),
            (None, None, None, None, None, 0.0)
        );
        assert_eq!(a.cancelled, 1);
    }
}
