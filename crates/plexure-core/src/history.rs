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
    /// The file was reloaded before it was over.
    Interrupted,
}

/// A run which has ended.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    /// The name of the node: the graph may have changed since.
    pub node: String,
    /// Those upstream of the node.
    pub params: Vec<RunParam>,
    /// The time of day it started, e.g. `13:05:09`.
    pub started: String,
    pub duration_secs: f64,
    #[serde(flatten)]
    pub outcome: Outcome,
    /// The sweep and combination it was of, as `sweep: label=value, …`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sweep: Option<String>,
}

pub type RunBatch = Batch<RunRecord>;
pub type RunBuffer = Buffer<RunRecord, MAX_RUN_ENTRIES>;
