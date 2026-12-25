//! The command line's view of a session: what `plexure start`, `set`, `show` and so
//! on ask of the process which holds one, and what it answers. One JSON document
//! per line goes each way over a Unix socket.
//!
//! Parameters and nodes are named here, not numbered: [`resolve_parameter`] and
//! [`resolve_node`] say what a name stands for, and a [`Report`] is a snapshot
//! with the names put back.

use crate::annotations;
use crate::database::{self, Inventory, TableKind};
use crate::engine::{NodeState, Origin};
use crate::graph::{Binding, Direction, EdgeKind, Graph, NodeId, ParamKey, Query, Vertex};
use crate::clock::{TimeZone, time_of_day, time_of_day_millis};
use crate::history::{Outcome, RunParam, RunRecord};
use crate::image::{ImageContent, ImageInfo};
use crate::logs::LogRecord;
use crate::protocol::Output;
use crate::scopes::ScopeId;
use crate::state::{Run, Snapshot};
use crate::job::{JobId, JobStatus, Values};
use crate::table::{Column, Rows};
use crate::tree::{Item, ValuePage};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::net::IpAddr;

/// One parameter to give a value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub name: String,
    pub value: String,
}

/// What is asked of a session. `wait` is the most seconds to wait for what is
/// underway.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Command {
    /// Which session this is; answered right away.
    Hello,
    /// How things are now.
    Status,
    /// Give parameters values, all at once, in the scope `scope` (a path, made
    /// if missing), else in the main scope, `Default`.
    Set {
        changes: Vec<Assignment>,
        wait: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
    },
    /// The result of a node, once it and what is upstream of it have settled.
    /// With `with`, for other values than the session's, answered with
    /// [`Answer::Shown`].
    Show {
        node: String,
        wait: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        with: Option<ShowWith>,
    },
    /// Wait for a node, or without one for all.
    Wait { node: Option<String>, wait: f64 },
    /// Import the file again.
    Reload { wait: f64 },
    /// Do something with a node, then wait.
    Act {
        action: NodeCommand,
        node: String,
        wait: f64,
    },
    /// Serve the web UI of the session too.
    Serve { host: IpAddr, port: u16 },
    /// What the user drew on the images of a node.
    Annotations { node: String },
    /// The tables of metadata, or what is done to one.
    Metadata { action: MetadataAction },
    /// What the database of results has, or what is done to a table of it.
    Database {
        #[serde(default)]
        change: Option<database::TableChange>,
    },
    /// Part of the result of a node which has one: rows of a data frame, an
    /// image, or the children of a value.
    Content(ContentQuery),
    /// The latest records of what Python's `logging` recorded.
    Logs {
        node: Option<String>,
        /// The least level.
        level: u32,
        tail: usize,
    },
    /// The runs underway, and the latest which ended.
    Runs { tail: usize },
    /// What the session and its workers are doing, for when something does not
    /// finish; answered with [`Answer::Done`].
    Diagnose,
    /// The jobs of the file, or what is done with one.
    Job { action: JobAction },
    /// The scopes of the file, or what is done with one.
    Scope { action: ScopeAction },
    /// End the session.
    Stop,
}

/// What `plexure scope` does; scopes are named by their paths, `parent/child`
/// (a leading `/` is ignored).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum ScopeAction {
    /// Tells what there is.
    List,
    /// Makes a scope, with those above it which are missing; refused if it
    /// is there.
    Create { path: String },
    /// Gives a scope another name (not a path).
    Rename { path: String, name: String },
    /// Moves a scope below another (`/` is the top).
    Move { path: String, to: String },
    /// Deletes a scope; what was below it moves up.
    Delete { path: String },
}

/// A scope as `plexure scope` tells of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScopeReport {
    pub id: ScopeId,
    pub path: String,
    /// Whether it is the main scope, `Default` when the file was loaded: the
    /// one which computes everything not on demand.
    pub main: bool,
    /// The values it sets itself, by the label of the parameter; `None` is no
    /// value.
    pub values: Vec<(String, Option<String>)>,
}

/// What `plexure scope` prints of the scopes of a file, as a tree.
pub fn render_scopes(scopes: &[ScopeReport]) -> String {
    let mut out = String::new();
    for scope in scopes {
        let depth = scope.path.matches('/').count();
        let name = scope.path.rsplit('/').next().unwrap_or_default();
        let main = if scope.main { " (main)" } else { "" };
        let values: Vec<String> = scope
            .values
            .iter()
            .map(|(label, text)| format!("{label}={}", text.as_deref().unwrap_or("(no value)")))
            .collect();
        let _ = write!(out, "{}{name}{main}", "  ".repeat(depth));
        if !values.is_empty() {
            let _ = write!(out, "  {}", values.join(", "));
        }
        out.push('\n');
    }
    if out.is_empty() {
        out.push_str("no scopes\n");
    }
    out
}

/// What `plexure job` does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum JobAction {
    /// Tells what there is.
    List,
    /// Runs a job once (or saves it): the nodes `targets` for every combination of the
    /// values of `axes`, by name as `plexure set` names them.
    Start {
        targets: Vec<String>,
        axes: Vec<(String, Values)>,
        /// The nodes with `confirm=True` it may run without asking.
        #[serde(default)]
        confirmed: Vec<String>,
        parallel: u32,
        /// Also with more than [`crate::job::CONFIRM_ABOVE`] combinations.
        #[serde(default)]
        yes: bool,
        /// Saves it with the file as an automatic job instead of running it
        /// once.
        #[serde(default)]
        save: bool,
        /// The path of the scope the job is in, made if it is missing; the
        /// main scope without one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
    },
    /// Ends a job; one declared in the code only stops, to be run again.
    Cancel { id: JobId },
    /// Runs a job again from its first combination: the way to start one
    /// declared in the code.
    Run { id: JobId },
    /// Has a job start no more combinations.
    Pause { id: JobId },
    /// Has a paused job go on.
    Resume { id: JobId },
    /// Writes the files of a job which exist with other bytes: those of
    /// `paths` (as `plexure job` lists them), all if there are none.
    ConfirmFiles { id: JobId, paths: Vec<String> },
    /// Drops those files instead of writing them.
    DiscardFiles { id: JobId, paths: Vec<String> },
}

/// The values of an axis of `plexure job`: `*` is every choice, `A:B:S` the
/// numbers from `A` to `B` in steps of `S`, else values separated by commas.
pub fn job_values(text: &str) -> Values {
    if text.trim() == "*" {
        return Values::AllChoices;
    }
    let parts: Vec<&str> = text.split(':').collect();
    let number = |t: &str| t.trim().parse::<f64>().is_ok();
    if let [start, stop, step] = parts[..]
        && [start, stop, step].into_iter().all(number)
    {
        return Values::Range {
            start: start.trim().to_owned(),
            stop: stop.trim().to_owned(),
            step: step.trim().to_owned(),
        };
    }
    Values::List {
        values: text.split(',').map(str::to_owned).collect(),
    }
}

/// What `plexure job` prints of the jobs of a file.
pub fn render_jobs(jobs: &[JobStatus]) -> String {
    if jobs.is_empty() {
        return "no jobs\n".to_owned();
    }
    let mut out = String::new();
    for status in jobs {
        let job = &status.job;
        let kind = if job.automatic { "automatic" } else { "once" };
        let kind = if job.from_code {
            format!("{kind}, from the code")
        } else {
            kind.to_owned()
        };
        let state = if status.broken {
            "cannot run".to_owned()
        } else if status.idle {
            "not started".to_owned()
        } else if status.finished() {
            "finished".to_owned()
        } else if status.paused {
            "paused".to_owned()
        } else {
            format!("{} at a time", job.parallel)
        };
        let scope = status
            .scope
            .as_ref()
            .map_or_else(String::new, |scope| format!(", in {scope}"));
        let _ = writeln!(
            out,
            "job {} ({kind}, {state}{scope}): {}: {}/{} done, {} failed",
            job.id,
            job.title(),
            status.done,
            status.total,
            status.failed
        );
        for current in &status.current {
            let _ = writeln!(out, "  computing {current}");
        }
        for failure in &status.failures {
            let _ = writeln!(out, "  failed {}: {}", failure.values, failure.message);
        }
        for export in &status.exports {
            let _ = writeln!(
                out,
                "  export {} to {}: {} written, {} unchanged, {} pending, {} failed",
                export.node,
                export.path,
                export.written,
                export.unchanged,
                export.pending,
                export.failed
            );
        }
        for file in &status.pending {
            let _ = writeln!(
                out,
                "  pending {} ({}, {}): exists with other contents; `plexure job confirm {}`",
                file.path, file.node, file.combination, job.id
            );
        }
        for failure in &status.export_failures {
            let _ = writeln!(
                out,
                "  export failed {}: {}",
                failure.values, failure.message
            );
        }
        for problem in &status.problems {
            let _ = writeln!(out, "  ! {problem}");
        }
    }
    out
}

/// What `plexure show --with` and `--scope` add to [`Command::Show`]: the node
/// is computed in a context below a scope (`scope`, a path of a scope which is
/// there; else the main scope) which sets `values`, and goes with it once it is shown, so that the
/// values of the scopes do not change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShowWith {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub values: Vec<Assignment>,
    /// What to fetch of the result before it goes, if [`fetches`] says so.
    pub content: ContentQuery,
    /// Whether parts of a structured result are asked for.
    #[serde(default)]
    pub parts: bool,
}

/// Whether `plexure show` fetches some of a result shown as `view` (see
/// [`Status::Done`]): data frames, images and pipelines, which a report does not
/// have, and the parts of values when they are asked for.
pub fn fetches(view: Option<&str>, parts: bool) -> bool {
    matches!(view, Some("table" | "image" | "pipeline")) || parts
}

/// What [`Command::Act`] does with a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeCommand {
    /// Confirm the call it waits for, its own or that of a node upstream.
    Confirm,
    /// Ask its run to stop.
    Cancel,
    /// Compute it and what depends on it again.
    Recompute,
    /// Run it after all, once it was cancelled.
    Resume,
    /// Remove what is stored of it and what depends on it, in the database
    /// and in memory.
    Clear,
    /// Switch it off: it and what takes from it are not computed.
    Disable,
    /// Switch it on again.
    Enable,
}

/// What [`Command::Content`] asks for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ContentQuery {
    pub node: String,
    /// Which part of a structured result: the child to take, from the result
    /// down.
    pub at: Vec<u64>,
    /// The first row of a data frame, or child of a value.
    pub offset: u64,
    /// The most rows.
    pub rows: u32,
    /// The column to sort a data frame by.
    pub sort: Option<String>,
    pub descending: bool,
    /// Which image of a batch.
    pub index: u64,
    /// Not of the current result, but all stored results of a `persist` node.
    pub stored: bool,
    /// Of a result of a plugin: what the command line said (`--option key=value`).
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

/// What `plexure metadata` does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataAction {
    /// Tells what there is.
    List,
    /// Adds the new fields of a model to what the database has of it.
    Migrate { model: String },
    /// Puts what the database has of a model aside.
    Archive { model: String },
}

/// The records of one table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerReport {
    pub name: String,
    /// The names of what they have besides their shapes.
    pub fields: Vec<String>,
    pub items: Vec<annotations::Item>,
    /// How many changes of the table (for any parameter values) are not saved.
    #[serde(default)]
    pub unsaved: usize,
    /// Why the table cannot be used, if that is so.
    #[serde(default)]
    pub unusable: Option<String>,
}

/// What the user entered about what a node shows, for the current parameter
/// values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnnotationsReport {
    pub node: String,
    /// The parameter values they are for.
    pub at: Option<String>,
    /// Why there can be none now.
    pub problem: Option<String>,
    pub layers: Vec<LayerReport>,
}

/// The answer to a [`ContentQuery`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Content {
    Table(TableRows),
    Image {
        info: ImageInfo,
        index: u64,
        content: ImageContent,
    },
    Value(ValuePart),
    /// What a plugin shows of a result, as it says it.
    Plugin {
        plugin: String,
        content: serde_json::Value,
    },
}

/// Rows of a data frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRows {
    pub columns: Vec<Column>,
    /// Of the first one, from 0.
    pub offset: u64,
    /// How many there are.
    pub total: u64,
    pub rows: Rows,
}

/// A value in a structured result and some of its children.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValuePart {
    /// Of the first child, from 0.
    pub offset: u64,
    pub page: ValuePage,
}

/// What was seen of a result, as a report says it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shown {
    Table(TableRows),
    Value(ValuePart),
    Plugin {
        plugin: String,
        content: serde_json::Value,
    },
    Image {
        info: ImageInfo,
        index: u64,
        /// Where it was written to.
        file: String,
        /// How many shapes are drawn on it where it is shown, which the file
        /// does not have.
        shapes: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunningReport {
    pub node: String,
    pub elapsed_secs: f64,
    pub progress: Option<String>,
    /// Its inputs changed, so its result will be discarded.
    pub stale: bool,
    /// The job and combination it is of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    /// Where it runs and which worker it was sent to, as `worker 2, sent 12 s
    /// ago, for the inputs`: what to look at if it never ends.
    #[serde(default)]
    pub whereabouts: String,
}

/// A [`Command`] as sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// The [`crate::COMMIT`] of the sender.
    pub build: String,
    /// The file ([`Info::file`]) the command is about: a UI may meanwhile show
    /// another one, which it is then not done to.
    #[serde(default)]
    pub file: Option<String>,
    pub command: Command,
}

/// What holds a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionKind {
    /// A background process of its own, which `plexure start` made.
    Headless,
    /// The native UI.
    Ui,
    /// The web server.
    Web,
}

/// Which session answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
    /// The process id.
    pub id: u32,
    pub kind: SessionKind,
    /// The file it shows, with symbolic links resolved.
    pub file: Option<String>,
    pub build: String,
    /// The interpreter of its workers.
    pub python: String,
    /// `$VIRTUAL_ENV` of the process.
    pub venv: Option<String>,
    /// Where what it and its workers print goes.
    pub log: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "answer", content = "content", rename_all = "snake_case")]
pub enum Answer {
    Info(Info),
    Report(Report),
    /// The result of a node for the values `with` of [`Command::Show`] has, and
    /// what was fetched of it.
    Shown {
        report: Report,
        content: Option<Box<Content>>,
    },
    Content(Content),
    Annotations(AnnotationsReport),
    Metadata(annotations::MetadataStatus),
    Database(Inventory),
    /// What was done, for what is not a question.
    Done(String),
    /// Where the web UI of the session is.
    Serving {
        url: String,
    },
    Logs(Vec<LogRecord>),
    Runs {
        /// What is queued or waits for what is upstream of it.
        #[serde(default)]
        upcoming: Vec<UpcomingReport>,
        running: Vec<RunningReport>,
        ended: Vec<RunRecord>,
        /// As in [`Report`].
        #[serde(default)]
        max_runs: usize,
        #[serde(default)]
        queued: usize,
    },
    /// The jobs of the file.
    Jobs(Vec<JobStatus>),
    /// The scopes of the file, each after its parent.
    Scopes(Vec<ScopeReport>),
    Stopped,
    /// Why the command was not done.
    Error(String),
}

/// A call which is still to start, see [`crate::Upcoming`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UpcomingReport {
    pub node: String,
    /// The node upstream it waits for; `None` if it only waits for a place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<String>,
    /// Those upstream of the node, as far as they have a value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<RunParam>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
}

/// Where the computation of a node stands, see [`NodeState`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Done {
        /// The result as text.
        text: String,
        /// Name of its type.
        ty: String,
        /// It is not of the annotated type.
        mismatch: bool,
        /// What more there is to see of it: `table`, `image`, `value` (one with
        /// parts), or what a plugin calls its view (`pipeline`).
        view: Option<String>,
        /// Whether it was computed, or came from the memory or the database.
        #[serde(default)]
        origin: crate::engine::Origin,
    },
    Failed {
        message: String,
        /// The traceback.
        details: String,
    },
    UpstreamFailed {
        node: String,
    },
    /// Parameters are unset or invalid.
    Waiting {
        missing: Vec<String>,
    },
    Pending,
    Running {
        elapsed_secs: f64,
        progress: Option<String>,
        /// Where it runs, see [`RunningReport::whereabouts`].
        #[serde(default)]
        whereabouts: String,
    },
    Cancelled {
        node: String,
    },
    /// The call of `node` has to be confirmed.
    Blocked {
        node: String,
    },
    /// A node computed on demand (lazy, or only a branch) which nothing needs.
    Idle,
    /// Switched off: itself, or `node` upstream of it.
    Disabled {
        node: String,
        /// In the code, so that it cannot be switched on.
        code: bool,
        /// Not by a switch: an input of `node` is not connected.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unconnected: Option<String>,
    },
    /// Computed in browsers.
    Browser,
}

impl Status {
    /// Whether something is still to come without anyone doing anything.
    fn underway(&self) -> bool {
        matches!(self, Self::Pending | Self::Running { .. })
    }

    fn failed(&self) -> bool {
        matches!(
            self,
            Self::Failed { .. } | Self::UpstreamFailed { .. } | Self::Cancelled { .. }
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NodeReport {
    pub name: String,
    /// Its inputs and what they are bound to, such as `x=other, y`.
    pub inputs: String,
    pub returns: String,
    #[serde(flatten)]
    pub status: Status,
    /// What the database had to say about it.
    pub warning: Option<String>,
    /// Why a `persist` node keeps nothing in the database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistence_off: Option<String>,
    /// Of those, whether that is because its table no longer fits, with the rows
    /// it has: clearing makes a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_of_date: Option<u64>,
    /// What plugins have to say about the result, such as what is wrong with the
    /// description of a pipeline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamReport {
    pub name: String,
    pub ty: String,
    /// `None` is unset.
    pub value: Option<String>,
    /// Whether the value was entered and is not the current default.
    pub entered: bool,
    /// Why the value cannot be used.
    pub error: Option<String>,
    /// What can be chosen, if not anything of the type.
    pub choices: Vec<String>,
    /// The node defining it, if that returned `None`: the parameter is not used
    /// with the current settings (what is entered is kept for when it is).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unused_by: Option<String>,
}

/// How a session is, as far as a command asked about.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub file: Option<String>,
    /// Why the latest load failed. What else there is here is then of the graph
    /// loaded before.
    pub error: Option<String>,
    pub loading: bool,
    /// Whether a UI still has to say what to restore, which nodes with parameters
    /// wait for.
    #[serde(default)]
    pub awaiting_restore: bool,
    /// How many node functions are computed at once at the most, and how many
    /// runs are ready but wait for a place.
    #[serde(default)]
    pub max_runs: usize,
    #[serde(default)]
    pub queued: usize,
    /// Of the node asked about, or all of them.
    pub nodes: Vec<NodeReport>,
    pub params: Vec<ParamReport>,
    /// Of the one node `show` asked about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Shown>,
}

impl Report {
    /// Whether anything is still underway.
    pub fn underway(&self) -> bool {
        self.loading || self.nodes.iter().any(|n| n.status.underway())
    }

    /// Whether any node failed, did not run for that, or was cancelled.
    pub fn failed(&self) -> bool {
        self.nodes.iter().any(|n| n.status.failed())
    }
}

/// The parameter named `name`: by its label (see [`Graph::parameter_label`]), or
/// else as `node.input` for any input it feeds.
pub fn resolve_parameter(graph: &Graph, name: &str) -> Result<ParamKey, String> {
    let keys = graph.parameter_keys();
    let labelled: Vec<ParamKey> = keys
        .iter()
        .copied()
        .filter(|&k| graph.parameter_label(k) == name)
        .collect();
    if let [key] = labelled[..] {
        return Ok(key);
    }
    let by_input = name.rsplit_once('.').and_then(|(node, input)| {
        let node = graph.nodes().iter().find(|n| n.name == node)?;
        let index = node.inputs.iter().position(|i| i.name == input)?;
        graph.input_parameter(node.id, index)
    });
    if let Some(key) = by_input {
        return Ok(key);
    }
    if labelled.len() > 1 {
        return Err(format!(
            "several parameters are named `{name}`; name one as `node.input`"
        ));
    }
    let known: Vec<String> = keys.iter().map(|&k| graph.parameter_label(k)).collect();
    Err(match known.is_empty() {
        true => format!("no parameter `{name}`: there are none"),
        false => format!("no parameter `{name}`; there are: {}", known.join(", ")),
    })
}

/// The node named `name`.
pub fn resolve_node(graph: &Graph, name: &str) -> Result<NodeId, String> {
    if let Some(node) = graph.nodes().iter().find(|n| n.name == name) {
        return Ok(node.id);
    }
    let known: Vec<&str> = graph.nodes().iter().map(|n| n.name.as_str()).collect();
    Err(match known.is_empty() {
        true => format!("no node `{name}`: there are none"),
        false => format!("no node `{name}`; there are: {}", known.join(", ")),
    })
}

/// `node` and the nodes which have to settle for it to: those it gets results
/// of, and those saying what its parameters are like.
pub fn required(graph: &Graph, node: NodeId) -> BTreeSet<NodeId> {
    let start = Vertex::Node(node);
    let upstream = graph.reach([start], Direction::Upstream, |kind| {
        matches!(
            kind,
            EdgeKind::Data | EdgeKind::Override | EdgeKind::Argument | EdgeKind::Definition
        )
    });
    upstream
        .into_iter()
        .filter_map(Vertex::node)
        .chain([node])
        .collect()
}

fn inputs(graph: &Graph, node: NodeId) -> String {
    let Some(node) = graph.node(node) else {
        return String::new();
    };
    let name_of = |id: NodeId| graph.node(id).map_or("?", |n| n.name.as_str());
    let described: Vec<String> = node
        .inputs
        .iter()
        .enumerate()
        .filter_map(|(index, input)| {
            let name = &input.name;
            let described = match input.binding {
                Binding::Node { node } => format!("{name}={}", name_of(node)),
                Binding::Parameter { parameter } => {
                    let key = ParamKey::Explicit { parameter };
                    format!("{name}={}", graph.parameter_label(key))
                }
                Binding::Implicit => {
                    let ty = graph.parameter_type(ParamKey::Implicit {
                        node: node.id,
                        input: index,
                    });
                    format!("{name}: {ty}")
                }
                Binding::Query {
                    node,
                    what: Query::History,
                } => format!("{name}=history of {}", name_of(node)),
                Binding::Table { table, .. } => {
                    let table = graph.table(table).map_or("?", |t| t.name.as_str());
                    format!("{name}=records of {table}")
                }
                Binding::Conditional(ref conditional) => {
                    let by = match (
                        conditional.condition_key(node.id, index),
                        conditional.by_node,
                    ) {
                        (Some(key), _) => graph.parameter_label(key),
                        (None, Some(decider)) => format!("the result of {}", name_of(decider)),
                        (None, None) => String::new(),
                    };
                    let labels: Vec<&str> = conditional
                        .branches
                        .iter()
                        .map(|b| b.label.as_str())
                        .collect();
                    let in_use = match conditional.branch() {
                        Some(branch) => format!(" (in use: {})", branch.label),
                        None => " (none in use)".to_owned(),
                    };
                    format!("{name}=one of {} by {by}{in_use}", labels.join("|"))
                }
                Binding::Unconnected => format!("{name} not connected"),
                // Not something it is computed from.
                Binding::Setter { .. }
                | Binding::Progress
                | Binding::Cancel
                | Binding::Run
                | Binding::Parameters => {
                    return None;
                }
            };
            let described = match overrides(graph, input) {
                Some(overrides) => format!("{described} with {overrides}"),
                None => described,
            };
            Some(match &input.transform {
                Some(transform) => format!("{described} via {}", transform.text),
                None => described,
            })
        })
        .collect();
    described.join(", ")
}

/// What an input overrides ([`crate::graph::Input::overrides`]), as
/// `name=value` separated by commas, if anything.
pub fn overrides(graph: &Graph, input: &crate::graph::Input) -> Option<String> {
    let set = input.overrides.iter();
    let set: Vec<String> = set
        .map(|o| format!("{}={}", graph.parameter_label(o.key), o.value))
        .collect();
    (!set.is_empty()).then(|| set.join(", "))
}

/// What `snapshot` says about `only` (see [`required`]), or about everything.
/// Of one node asked about, the report has that node alone, and the parameters
/// it is computed from.
pub fn report(snapshot: &Snapshot, file: Option<String>, only: Option<NodeId>) -> Report {
    let graph = &snapshot.graph;
    let name_of = |id: NodeId| graph.node(id).map_or_else(String::new, |n| n.name.clone());
    let states = || snapshot.params.iter();
    let unusable = |key: ParamKey| {
        states().any(|p| p.key == key && (p.state.text.is_none() || p.state.error.is_some()))
    };
    let status = |id: NodeId| match snapshot.nodes.get(id.0) {
        Some(NodeState::Done { output, origin, .. }) => Status::Done {
            origin: *origin,
            text: output.text.clone(),
            ty: output.ty.clone(),
            mismatch: output.mismatch,
            view: if output.table.is_some() {
                Some("table".into())
            } else if output.image.is_some() {
                Some("image".into())
            } else if let Some(label) = plugin_view(output) {
                Some(label.into())
            } else {
                output.tree.then(|| "value".into())
            },
        },
        Some(NodeState::Failed { failure }) => Status::Failed {
            message: failure.message.clone(),
            details: failure.details.clone(),
        },
        Some(NodeState::UpstreamFailed { node }) => Status::UpstreamFailed {
            node: name_of(*node),
        },
        // Held back until a UI has restored its state: not coming by itself.
        Some(NodeState::Pending) if snapshot.awaiting_restore => Status::Waiting {
            missing: Vec::new(),
        },
        Some(NodeState::Pending) => Status::Pending,
        Some(NodeState::Running { run }) => {
            let run = snapshot.running.iter().find(|r| r.id == *run);
            Status::Running {
                elapsed_secs: run.map_or(0.0, |r| r.elapsed_secs),
                progress: run.and_then(|r| r.progress).map(|p| p.describe(0.0)),
                whereabouts: run.map(whereabouts).unwrap_or_default(),
            }
        }
        Some(NodeState::Cancelled { node }) => Status::Cancelled {
            node: name_of(*node),
        },
        Some(NodeState::Blocked { node, .. }) => Status::Blocked {
            node: name_of(*node),
        },
        Some(NodeState::Idle) => Status::Idle,
        Some(NodeState::Disabled { node }) => Status::Disabled {
            node: name_of(*node),
            code: graph.node(*node).is_some_and(|n| n.disabled),
            unconnected: (graph.node(*node))
                .and_then(|n| n.unconnected())
                .map(str::to_owned),
        },
        Some(NodeState::Browser) => Status::Browser,
        Some(NodeState::Waiting) | None => {
            let needed: BTreeSet<ParamKey> = required(graph, id)
                .into_iter()
                .flat_map(|n| graph.parameter_set(n).iter().copied())
                .collect();
            Status::Waiting {
                missing: needed
                    .into_iter()
                    .filter(|&k| unusable(k))
                    .map(|k| graph.parameter_label(k))
                    .collect(),
            }
        }
    };
    let nodes = graph
        .topological_order()
        .iter()
        .filter(|&&id| only.is_none_or(|node| node == id))
        .filter_map(|&id| graph.node(id))
        .map(|node| NodeReport {
            name: node.name.clone(),
            inputs: inputs(graph, node.id),
            returns: node.returns.clone(),
            status: status(node.id),
            warning: {
                let state = snapshot.nodes.get(node.id.0);
                let outdated = state.and_then(|s| s.outdated(&snapshot.unwatched));
                let said = snapshot.storing.warnings.get(&node.id).cloned();
                let said: Vec<String> = said.into_iter().chain(outdated).collect();
                (!said.is_empty()).then(|| said.join("\n"))
            },
            persistence_off: snapshot.storing.disabled.get(&node.id).cloned(),
            out_of_date: snapshot.storing.resettable.get(&node.id).copied(),
            notes: plugin_notes(snapshot, node.id),
        })
        .collect();
    let wanted: Option<BTreeSet<ParamKey>> = only.map(|node| {
        required(graph, node)
            .into_iter()
            .flat_map(|n| graph.parameter_set(n).iter().copied())
            .collect()
    });
    let params = states()
        .filter(|p| wanted.as_ref().is_none_or(|w| w.contains(&p.key)))
        .map(|p| {
            let choices = match p.limits.as_ref().and_then(|l| l.choices.as_ref()) {
                Some(choices) => choices.iter().map(|c| c.label.clone()).collect(),
                None => match graph.parameter_kind(p.key) {
                    Some(crate::value::Kind::Choice(choices)) => choices.options.clone(),
                    _ => Vec::new(),
                },
            };
            ParamReport {
                name: graph.parameter_label(p.key),
                ty: graph.parameter_type(p.key).to_owned(),
                value: p.state.text.clone(),
                entered: p.state.entered
                    && crate::engine::default_text(graph, p.key, p.limits.as_ref())
                        != p.state.text,
                error: p.state.error.clone(),
                choices,
                unused_by: graph.unused_parameter(p.key).map(name_of),
            }
        })
        .collect();
    Report {
        file,
        error: snapshot.error.clone(),
        loading: snapshot.loading,
        awaiting_restore: snapshot.awaiting_restore,
        max_runs: snapshot.max_runs,
        queued: snapshot.queued,
        nodes,
        params,
        content: None,
    }
}

/// What the plugin which shows the result calls the view.
fn plugin_view(output: &Output) -> Option<&'static str> {
    output
        .plugin
        .iter()
        .find_map(|(name, entry)| crate::plugin::get(name)?.view_label(entry))
}

/// What plugins have to say about the result of a node.
fn plugin_notes(snapshot: &Snapshot, id: NodeId) -> Vec<String> {
    let Some(NodeState::Done { output, .. }) = snapshot.nodes.get(id.0) else {
        return Vec::new();
    };
    output
        .plugin
        .iter()
        .filter_map(|(name, entry)| Some(crate::plugin::get(name)?.notes(entry)))
        .flatten()
        .collect()
}

/// The most characters of a value in a list of them.
const SHORT: usize = 100;
/// The most characters of one result, unless all of it is asked for.
const LONG: usize = 4000;

/// The first `limit` characters of `text`, saying how many there are if that
/// is not all.
fn shortened(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}… ({} characters)", &text[..end], text.chars().count()),
        None => text.to_owned(),
    }
}

fn one_line(text: &str) -> String {
    shortened(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
        SHORT,
    )
}

const RESTORING: &str = "nodes with parameters wait for the UI to restore what it stored: open \
                         the web page, or set a parameter\n";

/// A line about a status.
fn summary(status: &Status) -> String {
    match status {
        Status::Done {
            text,
            mismatch,
            origin,
            ..
        } => {
            let warning = if *mismatch {
                " (not of the annotated type)"
            } else {
                ""
            };
            let from = match origin {
                Origin::Computed => "",
                Origin::Cache => " (from memory)",
                Origin::Database => " (from the database)",
            };
            format!("done{warning}{from}: {}", one_line(text))
        }
        Status::Failed { message, .. } => format!("failed: {}", one_line(message)),
        Status::UpstreamFailed { node } => format!("not run: `{node}` failed"),
        Status::Waiting { missing } if missing.is_empty() => "waiting".into(),
        Status::Waiting { missing } => format!("waiting for {}", missing.join(", ")),
        Status::Pending => "pending".into(),
        Status::Running {
            elapsed_secs,
            progress,
            whereabouts,
        } => {
            let progress = progress
                .as_ref()
                .map_or_else(String::new, |p| format!(", {p}"));
            let whereabouts = match whereabouts.is_empty() {
                true => String::new(),
                false => format!(" ({whereabouts})"),
            };
            format!("running for {elapsed_secs:.0} s{progress}{whereabouts}")
        }
        Status::Cancelled { node } => format!("cancelled: `{node}` was stopped"),
        Status::Blocked { node } => {
            format!("`{node}` has to be confirmed (`plexure confirm {node}`)")
        }
        Status::Idle => "idle (on demand: `plexure show` computes it)".into(),
        Status::Disabled {
            node,
            unconnected: Some(input),
            ..
        } => format!("disabled: input `{input}` of `{node}` is not connected"),
        Status::Disabled {
            node, code: true, ..
        } => format!("disabled: the code disables `{node}`"),
        Status::Disabled {
            node, code: false, ..
        } => {
            format!("disabled: `plexure enable {node}` switches it on")
        }
        Status::Browser => "computed in the browser, so not available here".into(),
    }
}

fn parameter_line(param: &ParamReport) -> String {
    let mut line = format!("  {}: {}", param.name, param.ty);
    match &param.value {
        Some(value) => {
            // Quoted where blanks and the empty text would be lost.
            let _ = match param.ty.as_str() {
                "str" => write!(line, " = {value:?}"),
                _ => write!(line, " = {value}"),
            };
            if !param.entered {
                line += " (default)";
            }
        }
        None => line += " is unset",
    }
    if let Some(error) = &param.error {
        let _ = write!(line, " — invalid: {error}");
    }
    if !param.choices.is_empty() {
        let _ = write!(line, " [one of: {}]", param.choices.join(", "));
    }
    if let Some(node) = &param.unused_by {
        let _ = write!(line, " — not used: `{node}` returned None");
    }
    line
}

/// Everything: the parameters, and a line or two for each node.
pub fn render(report: &Report) -> String {
    let mut text = String::new();
    if let Some(file) = &report.file {
        let _ = writeln!(text, "{file}");
    }
    if report.loading {
        let _ = writeln!(text, "still loading");
    }
    if report.awaiting_restore {
        text += RESTORING;
    }
    if let Some(line) = queue_line(report.max_runs, report.queued) {
        let _ = writeln!(text, "{line}");
    }
    if !report.params.is_empty() {
        text += "parameters:\n";
        for param in &report.params {
            let _ = writeln!(text, "{}", parameter_line(param));
        }
    }
    if !report.nodes.is_empty() {
        text += "nodes:\n";
        for node in &report.nodes {
            let _ = writeln!(text, "  {}({}) -> {}", node.name, node.inputs, node.returns);
            let _ = writeln!(text, "      {}", summary(&node.status));
            if let Some(warning) = &node.warning {
                let _ = writeln!(text, "      warning: {warning}");
            }
            if let Some(why) = &node.persistence_off {
                let _ = writeln!(text, "      persistence is off: {why}");
            }
            if let Some(rows) = node.out_of_date {
                let _ = writeln!(
                    text,
                    "      table out of date ({rows} {}): clear or change the version",
                    if rows == 1 { "row" } else { "rows" }
                );
            }
        }
    }
    text
}

/// A cell or a value on one line, shortened unless `full`.
fn cell(text: &str, full: bool) -> String {
    let text = text.replace('\n', "\\n").replace('\t', "\\t");
    match full {
        true => text,
        false => shortened(&text, SHORT),
    }
}

/// The columns of a data frame lined up.
pub fn render_table(table: &TableRows, full: bool) -> String {
    let header = table
        .columns
        .iter()
        .map(|c| format!("{} ({})", c.name, c.dtype))
        .collect::<Vec<_>>();
    let rows: Vec<Vec<String>> = table
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|v| v.as_ref().map_or_else(|| "null".into(), |v| cell(v, full)))
                .collect()
        })
        .collect();
    let widths: Vec<usize> = (0..header.len())
        .map(|i| {
            let cells = rows.iter().filter_map(|r| r.get(i));
            cells
                .chain([&header[i]])
                .map(|c| c.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: &[String]| {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(c, &w)| format!("{c:<w$}"))
            .collect();
        padded.join("  ").trim_end().to_owned()
    };
    let mut text = match table.rows.len() as u64 {
        0 => format!("no rows from {} on, of {}", table.offset, table.total),
        n => format!(
            "rows {} to {} of {} (the first is 0)",
            table.offset,
            table.offset + n - 1,
            table.total
        ),
    };
    text.push('\n');
    for cells in std::iter::once(&header).chain(&rows) {
        let _ = writeln!(text, "{}", line(cells));
    }
    text
}

/// What more there is to say about an item of a value than its text.
fn item_note(item: &Item) -> String {
    if let Some(table) = &item.table {
        return format!(" [a data frame of {} rows]", table.rows);
    }
    if let Some(image) = &item.image {
        return format!(" [an image, {}x{}]", image.width, image.height);
    }
    match item.len {
        Some(len) => format!(" [{len} parts]"),
        None => String::new(),
    }
}

fn render_value(part: &ValuePart, full: bool) -> String {
    let item = &part.page.item;
    let mut text = format!(
        "{}: {}{}\n",
        item.ty,
        cell(&item.text, full),
        item_note(item)
    );
    for (index, child) in (part.offset..).zip(&part.page.children) {
        let _ = writeln!(
            text,
            "  {index}: {} ({}) = {}{}",
            child.key,
            child.ty,
            cell(&child.text, full),
            item_note(child)
        );
    }
    let shown = part.offset + part.page.children.len() as u64;
    if let Some(len) = item.len.filter(|&len| len > shown) {
        let _ = writeln!(text, "  … {} more, from `--offset {shown}`", len - shown);
    }
    text
}

/// What [`Shown`] is as text.
fn render_shown(shown: &Shown, full: bool) -> String {
    match shown {
        Shown::Table(table) => render_table(table, full),
        Shown::Value(part) => render_value(part, full),
        Shown::Plugin { plugin, content } => crate::plugin::get(plugin)
            .ok_or_else(|| format!("plugin `{plugin}` is not built in"))
            .and_then(|p| p.render(content, full))
            .unwrap_or_else(|error| format!("{error}\n")),
        Shown::Image {
            info,
            index,
            file,
            shapes,
        } => {
            let kind = if info.figure { "plot" } else { "image" };
            let mut text = format!("{kind} of {}x{}", info.width, info.height);
            if !info.figure {
                let _ = write!(text, ", {} channels of {}", info.channels, info.dtype);
            }
            if let Some(dims) = &info.dims {
                let _ = write!(text, ", dims {dims}");
            }
            if let Some(batch) = info.batch {
                let _ = write!(text, ", number {index} of {batch} (`--index`)");
            }
            let _ = write!(text, "\nwritten to {file}\n");
            if let Some(note) = &info.note {
                let _ = writeln!(text, "note: {note}");
            }
            if *shapes > 0 {
                let _ = writeln!(text, "note: its {shapes} shapes are not drawn in the file");
            }
            text
        }
    }
}

fn describe_values(params: &[crate::history::RunParam]) -> String {
    let described: Vec<String> = params
        .iter()
        .map(|p| match &p.value {
            Some(value) => format!("{}={}", p.name, one_line(value)),
            None => format!("{} unset", p.name),
        })
        .collect();
    described.join(", ")
}

/// The records of the tables of a node, those of `snapshot`.
pub fn annotations_report(snapshot: &Snapshot, node: &str) -> Result<AnnotationsReport, String> {
    let id = resolve_node(&snapshot.graph, node)?;
    let annotate = snapshot
        .graph
        .node(id)
        .and_then(|n| n.annotate.as_ref())
        .ok_or_else(|| format!("`{node}` cannot be annotated"))?;
    let current = snapshot.annotations.get(&id);
    let layers = annotate
        .tables
        .iter()
        .enumerate()
        .filter_map(|(index, &table)| {
            let table = snapshot.graph.table(table)?;
            let of = current.and_then(|c| c.layers.get(index));
            Some(LayerReport {
                name: table.name.clone(),
                fields: table.fields.iter().map(|f| f.name.clone()).collect(),
                items: of.cloned().unwrap_or_default(),
                unsaved: current
                    .and_then(|c| c.unsaved.get(index))
                    .copied()
                    .unwrap_or(0),
                unusable: current
                    .and_then(|c| c.unusable.get(index))
                    .cloned()
                    .flatten(),
            })
        })
        .collect();
    Ok(AnnotationsReport {
        node: node.to_owned(),
        at: current.and_then(|c| c.at.clone()),
        problem: current.and_then(|c| c.problem.clone()),
        layers,
    })
}

/// A line per record, below the name of its table.
pub fn render_annotations(report: &AnnotationsReport) -> String {
    let mut text = String::new();
    if let Some(problem) = &report.problem {
        let _ = writeln!(text, "{problem}");
    }
    for layer in &report.layers {
        let _ = write!(text, "{}: {}", layer.name, layer.items.len());
        if layer.unsaved > 0 {
            let _ = write!(text, " ({} changes not saved)", layer.unsaved);
        }
        text.push('\n');
        if let Some(why) = &layer.unusable {
            let _ = writeln!(text, "  cannot be used: {why}");
        }
        for item in &layer.items {
            let _ = write!(text, " ");
            match item.state {
                crate::annotations::ItemState::Saved => {}
                crate::annotations::ItemState::Deleted => {
                    let _ = write!(text, "-");
                }
                _ => {
                    let _ = write!(text, "*");
                }
            }
            if let Some(index) = item.index {
                let _ = write!(text, " image {index}:");
            }
            if let Some(shape) = &item.shape {
                let shape = serde_json::to_string(shape).expect("serializable");
                let _ = write!(text, " {shape}");
            }
            for (name, value) in layer.fields.iter().zip(&item.values) {
                let _ = write!(text, " {name}={value:?}");
            }
            text.push('\n');
        }
    }
    text
}

/// The tables of metadata, a line each, then what the database has in vain.
pub fn render_metadata(status: &annotations::MetadataStatus) -> String {
    let mut text = String::new();
    if let Some(problem) = &status.problem {
        let _ = writeln!(text, "cannot read the database: {problem}");
    }
    if status.tables.is_empty() && status.unused.is_empty() {
        text.push_str("no tables of metadata\n");
    }
    for table in &status.tables {
        let keys = if table.keys.is_empty() {
            "all values".to_owned()
        } else {
            table.keys.join(", ")
        };
        let many = if table.many { "many" } else { "one" };
        let shape = table
            .shape
            .as_deref()
            .map_or_else(String::new, |s| format!(", {s}"));
        let _ = write!(
            text,
            "{}: kept by {keys}; {many} per key{shape}; {} saved",
            table.model, table.saved
        );
        if table.unsaved > 0 {
            let _ = write!(text, ", {} changes not saved", table.unsaved);
        }
        if !table.editors.is_empty() {
            let _ = write!(text, "; edited in {}", table.editors.join(", "));
        }
        text.push('\n');
        if let Some(problem) = &table.problem {
            let _ = writeln!(text, "  cannot be used: {problem}");
        }
    }
    for name in &status.unused {
        let _ = writeln!(text, "{name}: in the database, but no table of the file");
    }
    text
}

/// What the database has: where it is, then its tables by kind, a line each.
pub fn render_database(inventory: &Inventory) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "{} ({})",
        inventory.path,
        database::size_text(inventory.bytes)
    );
    if let Some(data) = &inventory.data {
        let _ = writeln!(text, "data storage: {data}");
    }
    if inventory.tables.is_empty() {
        text.push_str("no tables\n");
    }
    let mut kind = None;
    for table in &inventory.tables {
        if kind != Some(table.kind) {
            kind = Some(table.kind);
            let _ = writeln!(text, "{}:", table.kind.title());
        }
        let _ = write!(text, "  {}: {} rows", table.name, table.rows);
        if let Some(bytes) = table.bytes {
            let _ = write!(text, ", {} of files", database::size_text(bytes));
        }
        if !matches!(table.kind, TableKind::Internal | TableKind::Recent) {
            let _ = write!(text, "; {}", table.usage.text());
        }
        text.push('\n');
    }
    text
}

/// What runs wait for a place, when any do: at most `max_runs` are computed at
/// once, the others (`queued`) wait, what is in front in a UI first.
pub fn queue_line(max_runs: usize, queued: usize) -> Option<String> {
    (queued > 0).then(|| format!("{queued} waiting for a place (at most {max_runs} run at once)"))
}

/// Where a run underway is, to find out why it does not end: the worker it was
/// sent to (counted up with every reload), how long ago, and the context.
pub fn whereabouts(run: &Run) -> String {
    let sent = match run.sent_secs {
        Some(secs) => format!("sent {secs:.0} s ago"),
        None => "not sent yet".to_owned(),
    };
    let context = run.context.describe(run.hidden);
    format!("worker {}, {sent}, for {context}", run.worker)
}

/// The runs, those underway last.
pub fn render_runs(
    upcoming: &[UpcomingReport],
    running: &[RunningReport],
    ended: &[RunRecord],
    zone: &TimeZone,
) -> String {
    let mut text = String::new();
    for run in ended {
        let outcome = match &run.outcome {
            Outcome::Done => "done".to_owned(),
            Outcome::Failed { message, .. } => format!("failed: {}", one_line(message)),
            Outcome::Cancelled => "cancelled".into(),
            Outcome::Discarded => "discarded".into(),
            Outcome::Interrupted => "interrupted".into(),
            Outcome::Lost => "lost: the worker did not know it, it was computed again".into(),
        };
        let job = run
            .job
            .as_ref()
            .map_or_else(String::new, |s| format!("  [job {s}]"));
        let _ = writeln!(
            text,
            "{}  {}({})  {:.2} s  {outcome}{job}",
            time_of_day(run.started_ms, zone),
            run.node,
            describe_values(&run.params),
            run.duration_secs
        );
    }
    for run in running {
        let progress = run
            .progress
            .as_ref()
            .map_or_else(String::new, |p| format!(", {p}"));
        let stale = if run.stale { ", stale" } else { "" };
        let job = run
            .job
            .as_ref()
            .map_or_else(String::new, |s| format!("  [job {s}]"));
        let whereabouts = match run.whereabouts.is_empty() {
            true => String::new(),
            false => format!("  ({})", run.whereabouts),
        };
        let _ = writeln!(
            text,
            "underway  {}  for {:.0} s{progress}{stale}{job}{whereabouts}",
            run.node, run.elapsed_secs
        );
    }
    for call in upcoming {
        let job = call
            .job
            .as_ref()
            .map_or_else(String::new, |s| format!("  [job {s}]"));
        let line = match &call.waits_for {
            None => format!("queued    {}({})", call.node, describe_values(&call.params)),
            Some(other) => format!(
                "waiting   {}({})  for {other}",
                call.node,
                describe_values(&call.params)
            ),
        };
        let _ = writeln!(text, "{line}{job}");
    }
    text
}

/// A line per record, and those of a traceback below it.
pub fn render_logs(records: &[LogRecord], zone: &TimeZone) -> String {
    let mut text = String::new();
    for record in records {
        let node = record
            .node
            .as_ref()
            .map_or_else(String::new, |n| format!(" [{n}]"));
        let _ = writeln!(
            text,
            "{} {} {}{node}: {}",
            time_of_day_millis(record.time_ms, zone),
            record.level_name,
            record.logger,
            record.message
        );
    }
    text
}

/// The result of the one node of `report`: all of it with `full`.
pub fn render_result(report: &Report, full: bool) -> String {
    let Some(node) = report.nodes.first() else {
        return render(report);
    };
    let limit = if full { usize::MAX } else { LONG };
    let mut text = match &node.status {
        Status::Done { .. } if report.content.is_some() => {
            let shown = report.content.as_ref();
            shown.map_or_else(String::new, |s| render_shown(s, full))
        }
        Status::Done {
            text, ty, mismatch, ..
        } => {
            let mut shown = shortened(text, limit);
            shown.push('\n');
            if *mismatch {
                let _ = writeln!(
                    shown,
                    "warning: a {ty}, but annotated to return {}",
                    node.returns
                );
            }
            shown
        }
        Status::Failed { details, .. } => format!("{} failed:\n{details}\n", node.name),
        Status::Waiting { .. } => {
            let mut shown = format!("{}: {}\n", node.name, summary(&node.status));
            for param in &report.params {
                let _ = writeln!(shown, "{}", parameter_line(param));
            }
            if report.awaiting_restore {
                shown += RESTORING;
            }
            shown
        }
        other => format!("{}: {}\n", node.name, summary(other)),
    };
    if let Some(warning) = &node.warning {
        let _ = writeln!(text, "warning: {warning}");
    }
    for note in &node.notes {
        let _ = writeln!(text, "{note}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use crate::graph::{GraphBuilder, Input};
    use crate::protocol::{Failure, Output, Request};

    #[test]
    fn the_database_is_told_by_kind_a_line_per_table() {
        use crate::database::{TableEntry, Usage};
        let entry = |name: &str, kind, rows, bytes, usage| TableEntry {
            prunable: false,
            name: name.into(),
            kind,
            script: None,
            node: None,
            version: None,
            rows,
            bytes,
            usage,
        };
        let inventory = Inventory {
            path: "/db/a.sqlite3".into(),
            data: Some("/data/a".into()),
            bytes: 3 << 20,
            tables: vec![
                entry(
                    "a.py@f@2",
                    TableKind::Results,
                    3,
                    Some(2048),
                    Usage::Current,
                ),
                entry("a.py@f@1", TableKind::Results, 1, None, Usage::OtherVersion),
                entry(
                    "plexure_tables",
                    TableKind::Internal,
                    2,
                    None,
                    Usage::Current,
                ),
            ],
            may_change: true,
        };
        assert_eq!(
            render_database(&inventory),
            "/db/a.sqlite3 (3.0 MB)\ndata storage: /data/a\nResults:\n  a.py@f@2: 3 rows, \
             2.0 kB of files; in use\n  a.py@f@1: 1 rows; other version\nBookkeeping:\n  \
             plexure_tables: 2 rows\n"
        );
        let empty = Inventory {
            path: "/db/b.sqlite3".into(),
            ..Inventory::default()
        };
        assert_eq!(render_database(&empty), "/db/b.sqlite3 (0 B)\nno tables\n");
    }

    #[test]
    fn metadata_is_told_in_a_line_per_table() {
        use crate::annotations::{MetadataStatus, TableStatus};
        let table = |model: &str| TableStatus {
            model: model.into(),
            keys: vec!["frame".into()],
            many: true,
            shape: Some("rectangle".into()),
            editors: vec!["picture".into(), "other".into()],
            saved: 3,
            unsaved: 0,
            problem: None,
        };
        let mut broken = table("Review");
        broken.keys.clear();
        broken.many = false;
        broken.shape = None;
        broken.editors.clear();
        broken.unsaved = 2;
        broken.problem = Some("made for another model".into());
        let status = MetadataStatus {
            tables: vec![table("Box"), broken],
            unused: vec!["a.py@metadata@%4fld".into()],
            problem: None,
        };
        assert_eq!(
            render_metadata(&status),
            "Box: kept by frame; many per key, rectangle; 3 saved; edited in picture, other\n\
             Review: kept by all values; one per key; 3 saved, 2 changes not saved\n\
             \x20 cannot be used: made for another model\n\
             a.py@metadata@%4fld: in the database, but no table of the file\n"
        );
        assert_eq!(
            render_metadata(&MetadataStatus::default()),
            "no tables of metadata\n"
        );
        let unreadable = MetadataStatus {
            problem: Some("locked".into()),
            ..MetadataStatus::default()
        };
        assert!(render_metadata(&unreadable).starts_with("cannot read the database: locked\n"));
    }

    #[test]
    fn records_are_told_with_what_is_not_saved_and_what_cannot_be_used() {
        use crate::annotations::{Item, NodeAnnotations};
        use crate::graph::{Annotate, Metadata, Region, ShapeKind};
        use crate::shapes::Shape;
        let mut g = GraphBuilder::new();
        let mut table = Metadata::new("Box", Vec::new(), true);
        table.region = Some(Region {
            field: "area".into(),
            shape: ShapeKind::Point,
        });
        let table = g.push_table(table);
        let img = g.add_node("img", None, Vec::new(), "ndarray").unwrap();
        g.nodes[img.0].annotate = Some(Annotate {
            tables: vec![table],
        });
        let snapshot = Snapshot {
            graph: g.build().unwrap(),
            annotations: [(
                img,
                NodeAnnotations {
                    at: Some("here".into()),
                    layers: vec![vec![
                        Item {
                            id: 3,
                            index: None,
                            shape: Some(Shape::Point {
                                x: 1.0,
                                y: 2.0,
                                label: None,
                                color: None,
                            }),
                            values: Vec::new(),
                            ..Default::default()
                        },
                        Item {
                            id: -1,
                            index: Some(2),
                            shape: None,
                            values: Vec::new(),
                            state: crate::annotations::ItemState::New,
                            ..Default::default()
                        },
                    ]],
                    unsaved: vec![1],
                    unusable: vec![None],
                    ..NodeAnnotations::default()
                },
            )]
            .into(),
            ..Snapshot::default()
        };
        let report = annotations_report(&snapshot, "img").unwrap();
        assert_eq!(
            render_annotations(&report),
            "Box: 2 (1 changes not saved)\n  \
             {\"type\":\"point\",\"x\":1.0,\"y\":2.0,\"label\":null,\"color\":null}\n \
             * image 2:\n"
        );
        assert!(annotations_report(&snapshot, "nothing").is_err());
    }

    fn input(name: &str, ty: &str, binding: Binding) -> Input {
        Input {
            name: name.into(),
            ty: ty.into(),
            binding,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        }
    }

    /// `double(x)` and `scaled(v=double, by=scale)`.
    fn graph() -> Graph {
        builder().build().unwrap()
    }

    fn builder() -> GraphBuilder {
        let mut graph = GraphBuilder::new();
        let scale = graph.add_parameter("float", Some("scale".into()));
        let double = graph
            .add_node(
                "double",
                None,
                vec![input("x", "float", Binding::Implicit)],
                "float",
            )
            .unwrap();
        graph
            .add_node(
                "scaled",
                None,
                vec![
                    input("v", "float", Binding::Node { node: double }),
                    input("by", "float", Binding::Parameter { parameter: scale }),
                ],
                "float",
            )
            .unwrap();
        graph
    }

    fn snapshot(engine: &Engine) -> Snapshot {
        Snapshot {
            graph: engine.graph().clone(),
            params: engine.params(),
            nodes: engine.node_states().to_vec(),
            ..Snapshot::default()
        }
    }

    #[test]
    fn names_stand_for_parameters_and_nodes() {
        let graph = graph();
        let scale = resolve_parameter(&graph, "scale").unwrap();
        assert!(matches!(scale, ParamKey::Explicit { .. }));
        assert_eq!(resolve_parameter(&graph, "scaled.by"), Ok(scale));
        assert!(matches!(
            resolve_parameter(&graph, "double.x"),
            Ok(ParamKey::Implicit { .. })
        ));
        // Bound to a node, so no parameter.
        assert!(resolve_parameter(&graph, "scaled.v").is_err());
        let error = resolve_parameter(&graph, "nope").unwrap_err();
        assert!(error.contains("scale, double.x"), "{error}");
        assert_eq!(resolve_node(&graph, "scaled"), Ok(NodeId(1)));
        assert!(resolve_node(&graph, "x").unwrap_err().contains("double"));
        assert_eq!(required(&graph, NodeId(1)), [NodeId(0), NodeId(1)].into());
        assert_eq!(required(&graph, NodeId(0)), [NodeId(0)].into());
    }

    #[test]
    fn the_inputs_say_what_transforms_them() {
        let mut graph = builder();
        graph.nodes[1].inputs[0].transform = Some(crate::graph::Transform {
            text: "lambda v: v * 2".into(),
        });
        let graph = graph.build().unwrap();
        assert_eq!(
            inputs(&graph, NodeId(1)),
            "v=double via lambda v: v * 2, by=scale"
        );
    }

    #[test]
    fn the_inputs_say_what_they_override() {
        let mut graph = builder();
        let x = ParamKey::Implicit {
            node: NodeId(0),
            input: 0,
        };
        graph.nodes[1].inputs[0].overrides = vec![crate::graph::Override {
            key: x,
            value: "3".into(),
        }];
        graph.nodes[1].inputs[0].transform = Some(crate::graph::Transform { text: "abs".into() });
        let graph = graph.build().unwrap();
        assert_eq!(
            inputs(&graph, NodeId(1)),
            "v=double with double.x=3 via abs, by=scale"
        );
    }

    #[test]
    fn reports_what_is_missing_underway_and_done() {
        let mut engine = Engine::default();
        let graph = graph();
        engine.set_graph(graph.clone());

        let waiting = report(&snapshot(&engine), None, Some(NodeId(1)));
        assert_eq!(
            waiting.nodes[0].status,
            Status::Waiting {
                missing: vec!["scale".into(), "double.x".into()]
            }
        );
        assert_eq!(waiting.nodes[0].inputs, "v=double, by=scale");
        assert!(!waiting.underway() && !waiting.failed());
        let text = render_result(&waiting, false);
        assert!(text.contains("scale: float is unset"), "{text}");

        let set = |engine: &mut Engine, name: &str, value: &str| {
            let key = resolve_parameter(&graph, name).unwrap();
            engine.set_parameter(key, Some(value.into()));
        };
        set(&mut engine, "double.x", "2");
        set(&mut engine, "scale", "3");
        let underway = report(&snapshot(&engine), None, None);
        assert!(underway.underway());

        let run = engine
            .take_requests()
            .into_iter()
            .find_map(|r| match r {
                Request::Run { run, .. } => Some(run),
                _ => None,
            })
            .unwrap();
        engine.failed(
            run,
            Failure {
                message: "ValueError: boom".into(),
                details: "Traceback\nValueError: boom".into(),
                ..Default::default()
            },
        );
        let failed = report(&snapshot(&engine), None, None);
        assert!(failed.failed() && !failed.underway());
        let text = render(&failed);
        assert!(text.contains("failed: ValueError: boom"), "{text}");
        assert!(text.contains("not run: `double` failed"), "{text}");
    }

    #[test]
    fn tables_and_values_say_where_they_are() {
        let table = TableRows {
            columns: vec![Column {
                name: "a".into(),
                dtype: "String".into(),
            }],
            offset: 2,
            total: 10,
            rows: vec![vec![Some("x\ny".into())], vec![None]],
        };
        let text = render_table(&table, false);
        assert_eq!(
            text,
            "rows 2 to 3 of 10 (the first is 0)\na (String)\nx\\ny\nnull\n"
        );

        let item = |key: &str, len| Item {
            key: key.into(),
            ty: "list".into(),
            text: "[…]".into(),
            len,
            ..Item::default()
        };
        let part = ValuePart {
            offset: 1,
            page: ValuePage {
                item: item("", Some(5)),
                children: vec![item("'b'", Some(2))],
            },
        };
        let text = render_value(&part, false);
        assert!(text.contains("1: 'b' (list) = […] [2 parts]"), "{text}");
        assert!(text.contains("3 more, from `--offset 2`"), "{text}");
    }

    #[test]
    fn where_a_result_came_from_and_why_it_is_not_stored_are_told() {
        let node = |origin| NodeReport {
            name: "a".into(),
            inputs: String::new(),
            returns: "int".into(),
            status: Status::Done {
                text: "1".into(),
                ty: "int".into(),
                mismatch: false,
                view: None,
                origin,
            },
            warning: None,
            persistence_off: Some("the table has other columns".into()),
            out_of_date: Some(2),
            notes: Vec::new(),
        };
        let text = |origin| {
            render(&Report {
                nodes: vec![node(origin)],
                ..Report::default()
            })
        };
        assert!(text(Origin::Computed).contains("      done: 1\n"));
        assert!(text(Origin::Cache).contains("done (from memory): 1"));
        let stored = text(Origin::Database);
        assert!(stored.contains("done (from the database): 1"), "{stored}");
        assert!(
            stored.contains("persistence is off: the table has other columns"),
            "{stored}"
        );
        assert!(
            stored.contains("table out of date (2 rows): clear or change the version"),
            "{stored}"
        );
        // Reports of older sessions have no origin.
        let json = r#"{"state":"done","text":"1","ty":"int","mismatch":false,"view":null}"#;
        assert!(matches!(
            serde_json::from_str(json),
            Ok(Status::Done {
                origin: Origin::Computed,
                ..
            })
        ));
    }

    #[test]
    fn long_results_are_shortened_unless_asked_for() {
        let done = Report {
            nodes: vec![NodeReport {
                name: "a".into(),
                inputs: String::new(),
                returns: "str".into(),
                status: Status::Done {
                    text: "é".repeat(LONG + 1),
                    ty: Output::default().ty,
                    mismatch: false,
                    view: None,
                    origin: Origin::Computed,
                },
                warning: None,
                persistence_off: None,
                out_of_date: None,
                notes: Vec::new(),
            }],
            ..Report::default()
        };
        assert!(render_result(&done, false).contains("(4001 characters)"));
        assert_eq!(render_result(&done, true).chars().count(), LONG + 2);
        assert!(render(&done).chars().count() < 200);
        let json = serde_json::to_string(&Answer::Report(done.clone())).unwrap();
        assert_eq!(
            serde_json::from_str::<Answer>(&json).unwrap(),
            Answer::Report(done)
        );
    }
}
