//! The command line's view of a session: what `plexure start`, `set`, `show` and so
//! on ask of the process which holds one, and what it answers. One JSON document
//! per line goes each way over a Unix socket.
//!
//! Parameters and nodes are named here, not numbered: [`resolve_parameter`] and
//! [`resolve_node`] say what a name stands for, and a [`Report`] is a snapshot
//! with the names put back.

use crate::annotations;
use crate::engine::NodeState;
use crate::graph::{Binding, Direction, EdgeKind, Graph, NodeId, ParamKey, Query, Vertex};
use crate::history::{Outcome, RunRecord};
use crate::image::{ImageContent, ImageInfo};
use crate::logs::LogRecord;
use crate::pipeline::{
    Finding, Link, LinkStatus, Pipeline, PipelineState, Severity, caps_lines, caps_summary,
};
use crate::table::{Column, Rows};
use crate::tree::{Item, ValuePage};
use crate::state::Snapshot;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt::Write;
use std::net::IpAddr;

/// One parameter to give a value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub name: String,
    /// `None` unsets it.
    pub value: Option<String>,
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
    /// Give parameters values, all at once.
    Set { changes: Vec<Assignment>, wait: f64 },
    /// The result of a node, once it and what is upstream of it have settled.
    Show { node: String, wait: f64 },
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
    /// End the session.
    Stop,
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
    /// Of a pipeline: the element whose pads and properties are wanted.
    #[serde(default)]
    pub element: Option<String>,
    /// Of a pipeline: play it for up to this many seconds first, to see what
    /// negotiation comes to. It is stopped again afterwards.
    #[serde(default)]
    pub play: Option<f64>,
}

/// The annotations of one kind.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerReport {
    pub name: String,
    /// The names of what they have besides their shapes.
    pub fields: Vec<String>,
    pub items: Vec<annotations::Item>,
}

/// What the user drew on the images of a node, for the current parameter values.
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
    Pipeline(Box<Pipeline>),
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
    Pipeline(Box<Pipeline>),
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
    Content(Content),
    Annotations(AnnotationsReport),
    /// Where the web UI of the session is.
    Serving { url: String },
    Logs(Vec<LogRecord>),
    Runs {
        running: Vec<RunningReport>,
        ended: Vec<RunRecord>,
    },
    Stopped,
    /// Why the command was not done.
    Error(String),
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
        /// What more there is to see of it: `table`, `image`, `pipeline`, or
        /// `value` (one with parts).
        view: Option<String>,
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
    },
    Cancelled {
        node: String,
    },
    /// The call of `node` has to be confirmed.
    Blocked {
        node: String,
    },
    /// A lazy node which nothing needs.
    Idle,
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
    /// What is wrong with the pipeline it returned, or the description of one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamReport {
    pub name: String,
    pub ty: String,
    /// `None` is unset.
    pub value: Option<String>,
    /// Whether the value was entered, rather than being the default.
    pub entered: bool,
    /// Why the value cannot be used.
    pub error: Option<String>,
    /// What can be chosen, if not anything of the type.
    pub choices: Vec<String>,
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
    let by_input = name.split_once('.').and_then(|(node, input)| {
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
        false => format!(
            "no parameter `{name}`; there are: {}",
            known.join(", ")
        ),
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
            EdgeKind::Data | EdgeKind::Argument | EdgeKind::Definition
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
            Some(match input.binding {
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
                Binding::Query {
                    node,
                    what: Query::Annotations { .. },
                } => format!("{name}=annotations of {}", name_of(node)),
                // Not something it is computed from.
                Binding::Setter { .. } | Binding::Progress | Binding::Cancel => return None,
            })
        })
        .collect();
    described.join(", ")
}

/// What `snapshot` says about `only` (see [`required`]), or about everything.
/// Of one node asked about, the report has that node alone, and the parameters
/// it is computed from.
pub fn report(snapshot: &Snapshot, file: Option<String>, only: Option<NodeId>) -> Report {
    let graph = &snapshot.graph;
    let name_of = |id: NodeId| {
        graph
            .node(id)
            .map_or_else(String::new, |n| n.name.clone())
    };
    let states = || snapshot.params.iter();
    let unusable = |key: ParamKey| {
        states().any(|p| p.key == key && (p.state.text.is_none() || p.state.error.is_some()))
    };
    let status = |id: NodeId| match snapshot.nodes.get(id.0) {
        Some(NodeState::Done { output, .. }) => Status::Done {
            text: output.text.clone(),
            ty: output.ty.clone(),
            mismatch: output.mismatch,
            view: if output.table.is_some() {
                Some("table".into())
            } else if output.image.is_some() {
                Some("image".into())
            } else if output.pipeline.is_some() {
                Some("pipeline".into())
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
            }
        }
        Some(NodeState::Cancelled { node }) => Status::Cancelled {
            node: name_of(*node),
        },
        Some(NodeState::Blocked { node, .. }) => Status::Blocked {
            node: name_of(*node),
        },
        Some(NodeState::Idle) => Status::Idle,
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
            warning: snapshot.storing.warnings.get(&node.id).cloned(),
            findings: pipeline_findings(snapshot, node.id),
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
                entered: p.state.entered,
                error: p.state.error.clone(),
                choices,
            }
        })
        .collect();
    Report {
        file,
        error: snapshot.error.clone(),
        loading: snapshot.loading,
        awaiting_restore: snapshot.awaiting_restore,
        nodes,
        params,
        content: None,
    }
}

/// What is wrong with the description of a pipeline which is none: what was
/// found out about it, else the error alone.
fn pipeline_findings(snapshot: &Snapshot, id: NodeId) -> Vec<Finding> {
    let Some(NodeState::Done { output, .. }) = snapshot.nodes.get(id.0) else {
        return Vec::new();
    };
    match &output.pipeline_error {
        Some(error) if output.pipeline_findings.is_empty() => vec![Finding {
            severity: Severity::Error,
            message: error.clone(),
            ..Finding::default()
        }],
        Some(_) => output.pipeline_findings.clone(),
        None => Vec::new(),
    }
}

/// The most characters of a value in a list of them.
const SHORT: usize = 100;
/// The most characters of one result, unless all of it is asked for.
const LONG: usize = 4000;

/// The first `limit` characters of `text`, saying how many there are if that
/// is not all.
fn shortened(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!(
            "{}… ({} characters)",
            &text[..end],
            text.chars().count()
        ),
        None => text.to_owned(),
    }
}

fn one_line(text: &str) -> String {
    shortened(&text.split_whitespace().collect::<Vec<_>>().join(" "), SHORT)
}

const RESTORING: &str = "nodes with parameters wait for the UI to restore what it stored: open \
                         the web page, or set a parameter\n";

/// A line about a status.
fn summary(status: &Status) -> String {
    match status {
        Status::Done {
            text, mismatch, ..
        } => {
            let warning = if *mismatch { " (not of the annotated type)" } else { "" };
            format!("done{warning}: {}", one_line(text))
        }
        Status::Failed { message, .. } => format!("failed: {}", one_line(message)),
        Status::UpstreamFailed { node } => format!("not run: `{node}` failed"),
        Status::Waiting { missing } if missing.is_empty() => "waiting".into(),
        Status::Waiting { missing } => format!("waiting for {}", missing.join(", ")),
        Status::Pending => "pending".into(),
        Status::Running {
            elapsed_secs,
            progress,
        } => {
            let progress = progress.as_ref().map_or_else(String::new, |p| format!(", {p}"));
            format!("running for {elapsed_secs:.0} s{progress}")
        }
        Status::Cancelled { node } => format!("cancelled: `{node}` was stopped"),
        Status::Blocked { node } => {
            format!("`{node}` has to be confirmed (`plexure confirm {node}`)")
        }
        Status::Idle => "idle (lazy: `plexure show` computes it)".into(),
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
    if !report.params.is_empty() {
        text += "parameters:\n";
        for param in &report.params {
            let _ = writeln!(text, "{}", parameter_line(param));
        }
    }
    if !report.nodes.is_empty() {
        text += "nodes:\n";
        for node in &report.nodes {
            let _ = writeln!(
                text,
                "  {}({}) -> {}",
                node.name, node.inputs, node.returns
            );
            let _ = writeln!(text, "      {}", summary(&node.status));
            if let Some(warning) = &node.warning {
                let _ = writeln!(text, "      warning: {warning}");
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
            cells.chain([&header[i]]).map(|c| c.chars().count()).max().unwrap_or(0)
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
        Shown::Pipeline(pipeline) => render_pipeline(pipeline, full),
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

/// The annotations of a node, those of `snapshot`.
pub fn annotations_report(snapshot: &Snapshot, node: &str) -> Result<AnnotationsReport, String> {
    let id = resolve_node(&snapshot.graph, node)?;
    let layers = snapshot
        .graph
        .node(id)
        .and_then(|n| n.annotate.as_ref())
        .ok_or_else(|| format!("`{node}` cannot be annotated"))?;
    let current = snapshot.annotations.get(&id);
    let layers = layers
        .layers
        .iter()
        .enumerate()
        .map(|(index, layer)| LayerReport {
            name: layer.name.clone(),
            fields: layer.fields.iter().map(|f| f.name.clone()).collect(),
            items: current
                .and_then(|c| c.layers.get(index))
                .cloned()
                .unwrap_or_default(),
        })
        .collect();
    Ok(AnnotationsReport {
        node: node.to_owned(),
        at: current.and_then(|c| c.at.clone()),
        problem: current.and_then(|c| c.problem.clone()),
        layers,
    })
}

/// A line per annotation, below the name of its kind.
pub fn render_annotations(report: &AnnotationsReport) -> String {
    let mut text = String::new();
    if let Some(problem) = &report.problem {
        let _ = writeln!(text, "{problem}");
    }
    for layer in &report.layers {
        let _ = writeln!(text, "{}: {}", layer.name, layer.items.len());
        for item in &layer.items {
            let shape = serde_json::to_string(&item.shape).expect("serializable");
            let _ = write!(text, " ");
            if let Some(index) = item.index {
                let _ = write!(text, " image {index}:");
            }
            let _ = write!(text, " {shape}");
            for (name, value) in layer.fields.iter().zip(&item.values) {
                let _ = write!(text, " {name}={value:?}");
            }
            text.push('\n');
        }
    }
    text
}

/// The runs, those underway last.
pub fn render_runs(running: &[RunningReport], ended: &[RunRecord]) -> String {
    let mut text = String::new();
    for run in ended {
        let outcome = match &run.outcome {
            Outcome::Done => "done".to_owned(),
            Outcome::Failed { message, .. } => format!("failed: {}", one_line(message)),
            Outcome::Cancelled => "cancelled".into(),
            Outcome::Discarded => "discarded".into(),
            Outcome::Interrupted => "interrupted".into(),
        };
        let _ = writeln!(
            text,
            "{}  {}({})  {:.2} s  {outcome}",
            run.started,
            run.node,
            describe_values(&run.params),
            run.duration_secs
        );
    }
    for run in running {
        let progress = run.progress.as_ref().map_or_else(String::new, |p| format!(", {p}"));
        let stale = if run.stale { ", stale" } else { "" };
        let _ = writeln!(
            text,
            "underway  {}  for {:.0} s{progress}{stale}",
            run.node, run.elapsed_secs
        );
    }
    text
}

/// A line per record, and those of a traceback below it.
pub fn render_logs(records: &[LogRecord]) -> String {
    let mut text = String::new();
    for record in records {
        let node = record.node.as_ref().map_or_else(String::new, |n| format!(" [{n}]"));
        let _ = writeln!(
            text,
            "{} {} {}{node}: {}",
            record.time, record.level_name, record.logger, record.message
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
            text,
            ty,
            mismatch,
            ..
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
    for finding in &node.findings {
        let _ = writeln!(text, "{}", finding.display());
    }
    text
}

/// Caps as lines under `indent`, shortened unless `full`: those of video go on
/// for pages.
fn caps_block(caps: &str, indent: &str, full: bool) -> String {
    let limit = if full { usize::MAX } else { 240 };
    let mut text = String::new();
    for line in caps_lines(caps) {
        let _ = writeln!(text, "{indent}{}", shortened(line, limit));
    }
    text
}

fn link_name(pipeline: &Pipeline, link: &Link) -> String {
    let path = |i: usize| pipeline.elements.get(i).map_or("?", |e| e.path.as_str());
    format!("{}.{} -> {}.{}", path(link.from), link.from_pad, path(link.to), link.to_pad)
}

/// A pipeline as text, for what `plexure show` prints: its state, what is wrong
/// with it (above all where negotiation fails, with the caps of both sides and
/// what may help), its links with what was negotiated, and what its bus said.
pub fn render_pipeline(pipeline: &Pipeline, full: bool) -> String {
    let state = |s: PipelineState| format!("{s:?}").to_lowercase();
    let mut text = format!(
        "pipeline of {} elements, {}",
        pipeline.elements.len(),
        state(pipeline.state)
    );
    if let Some(pending) = pipeline.pending {
        let _ = write!(text, " (changing to {}", state(pending));
        if let Some(waiting) = pipeline.waiting {
            let _ = write!(text, " for {waiting:.0} s");
        }
        text.push(')');
    }
    if let Some(latency) = pipeline.latency {
        let max = latency.max.map_or("unlimited".to_owned(), |m| format!("{:.0} ms", m * 1000.0));
        let live = if latency.live { "live, " } else { "" };
        let _ = write!(text, ", {live}latency {:.0} ms to {max}", latency.min * 1000.0);
    }
    text.push('\n');
    for finding in &pipeline.findings {
        let _ = writeln!(text, "{}", finding.display());
    }
    if pipeline.stuck() {
        text.push_str("the change of state is stuck, waiting for:\n");
        for lagging in &pipeline.lagging {
            let _ = write!(
                text,
                "  {} ({}, {})",
                lagging.element,
                state(lagging.state),
                lagging.result
            );
            if let Some(why) = pipeline.why_lagging(lagging) {
                let _ = write!(text, ": {why}");
            }
            text.push('\n');
        }
    }
    let failure = pipeline.first_failure();
    if let Some(link) = failure.and_then(|i| pipeline.links.get(i)) {
        let _ = writeln!(text, "negotiation fails at {}", link_name(pipeline, link));
        for (title, caps) in [
            ("the source pad can produce", &link.upstream),
            ("the sink pad accepts", &link.downstream),
        ] {
            if let Some(caps) = caps {
                let _ = writeln!(text, "  {title}:");
                text.push_str(&caps_block(caps, "    ", full));
            }
        }
        if link.conflicts.is_empty() {
            text.push_str("  one side has nothing left: look at the links around it\n");
        }
        for conflict in &link.conflicts {
            let _ = writeln!(
                text,
                "  differ in {}: {} against {}\n    try: {}",
                conflict.field,
                conflict.upstream,
                conflict.downstream,
                conflict.suggestion()
            );
        }
    }
    text.push_str("links:\n");
    for (i, link) in pipeline.links.iter().enumerate() {
        let name = link_name(pipeline, link);
        let line = match (&link.caps, link.status) {
            (Some(caps), _) => format!("negotiated {}", caps_summary(caps).join(" ")),
            (None, LinkStatus::Incompatible) if failure == Some(i) => "NO COMMON CAPS (first failure)".into(),
            (None, LinkStatus::Incompatible) => "no common caps".into(),
            (None, _) if pipeline.state == PipelineState::Null => "not negotiated, not started".into(),
            (None, _) => "not negotiated yet, the pads can work together".into(),
        };
        let _ = writeln!(text, "  {name}: {line}");
    }
    if !pipeline.messages.is_empty() {
        text.push_str("messages:\n");
        for message in &pipeline.messages {
            for (n, line) in message.display().lines().enumerate() {
                let _ = writeln!(text, "{}{line}", if n == 0 { "  " } else { "    " });
            }
        }
    }
    if let Some(pads) = &pipeline.pads {
        text.push_str("pads:\n");
        for pad in pads {
            let kind = if pad.source { "source" } else { "sink" };
            let linked = pad.peer.as_deref().map_or("not linked".to_owned(), |p| format!("linked to {p}"));
            let _ = writeln!(text, "  {} ({kind}, {linked})", pad.name);
            if let Some(caps) = &pad.current {
                let _ = writeln!(text, "    negotiated:");
                text.push_str(&caps_block(caps, "      ", full));
            }
            let _ = writeln!(text, "    answers now{}:", if pad.narrowed() { " (narrower than its template)" } else { "" });
            text.push_str(&caps_block(&pad.answers, "      ", full));
            if let Some(template) = pad.template_caps.as_ref().filter(|_| pad.narrowed()) {
                let _ = writeln!(text, "    template:");
                text.push_str(&caps_block(template, "      ", full));
            }
        }
    }
    if let Some(templates) = &pipeline.templates {
        text.push_str("pad templates:\n");
        for template in templates {
            let _ = writeln!(
                text,
                "  {} ({}, {:?}, {} pads{})",
                template.name,
                if template.source { "source" } else { "sink" },
                template.presence,
                template.pads,
                if template.pending() { ", not there yet" } else { "" }
            );
        }
    }
    if let Some(properties) = &pipeline.properties {
        text.push_str("properties:\n");
        for property in properties {
            let value = property.value.as_deref().unwrap_or("");
            let _ = writeln!(text, "  {} = {}", property.name, shortened(value, 80));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use crate::graph::{GraphBuilder, Input};
    use crate::protocol::{Failure, Output, Request};

    fn input(name: &str, ty: &str, binding: Binding) -> Input {
        Input {
            name: name.into(),
            ty: ty.into(),
            binding,
            default: None,
            choices: None,
        }
    }

    /// `double(x)` and `scaled(v=double, by=scale)`.
    fn graph() -> Graph {
        let mut graph = GraphBuilder::new();
        let scale = graph.add_parameter("float", Some("scale".into()));
        let double = graph
            .add_node("double", None, vec![input("x", "float", Binding::Implicit)], "float")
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
        graph.build().unwrap()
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
    fn a_pipeline_is_told_in_words_with_where_it_fails() {
        use crate::pipeline::{Conflict, Element, Message, PadInfo};
        let element = |path: &str| Element {
            path: path.into(),
            sinks: vec!["sink".into()],
            sources: vec!["src".into()],
            ..Element::default()
        };
        let link = |from, to, status, caps: Option<&str>, conflicts| Link {
            from,
            from_pad: "src".into(),
            to,
            to_pad: "sink".into(),
            caps: caps.map(str::to_owned),
            status,
            upstream: (status == LinkStatus::Incompatible).then(|| "video/x-raw, format=(string)I420".into()),
            downstream: (status == LinkStatus::Incompatible).then(|| "video/x-raw, format=(string)RGBA".into()),
            conflicts,
            ..Link::default()
        };
        let pipeline = Pipeline {
            state: PipelineState::Paused,
            elements: vec![element("source"), element("first"), element("second")],
            links: vec![
                link(0, 1, LinkStatus::Negotiated, Some("video/x-raw, width=(int)64, height=(int)48"), vec![]),
                link(
                    1,
                    2,
                    LinkStatus::Incompatible,
                    None,
                    vec![Conflict {
                        field: "format".into(),
                        upstream: "(string)I420".into(),
                        downstream: "(string)RGBA".into(),
                    }],
                ),
            ],
            messages: vec![Message {
                severity: Severity::Error,
                source: Some("first".into()),
                text: "not negotiated".into(),
                debug: Some("reason not-negotiated (-4)".into()),
                ..Message::default()
            }],
            pads: Some(vec![PadInfo {
                name: "src".into(),
                source: true,
                answers: "video/x-raw".into(),
                template_caps: Some("ANY".into()),
                linked: true,
                peer: Some("second.sink".into()),
                ..PadInfo::default()
            }]),
            ..Pipeline::default()
        };
        let text = render_pipeline(&pipeline, false);
        assert!(text.starts_with("pipeline of 3 elements, paused\n"), "{text}");
        assert!(text.contains("negotiation fails at first.src -> second.sink"), "{text}");
        assert!(text.contains("    video/x-raw, format=(string)I420\n"), "{text}");
        assert!(text.contains("differ in format: (string)I420 against (string)RGBA"), "{text}");
        assert!(text.contains("try: convert between them: videoconvert"), "{text}");
        assert!(text.contains("source.src -> first.sink: negotiated video/x-raw 64×48"), "{text}");
        assert!(text.contains("first.src -> second.sink: NO COMMON CAPS (first failure)"), "{text}");
        assert!(text.contains("  error from first: not negotiated\n    reason not-negotiated (-4)"), "{text}");
        assert!(text.contains("answers now (narrower than its template)"), "{text}");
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
                },
                warning: None,
                findings: Vec::new(),
            }],
            ..Report::default()
        };
        assert!(render_result(&done, false).contains("(4001 characters)"));
        assert_eq!(render_result(&done, true).chars().count(), LONG + 2);
        assert!(render(&done).chars().count() < 200);
        let json = serde_json::to_string(&Answer::Report(done.clone())).unwrap();
        assert_eq!(serde_json::from_str::<Answer>(&json).unwrap(), Answer::Report(done));
    }
}
