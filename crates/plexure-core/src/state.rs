//! What a UI shows, as sent from the Plexure server to the web UI.

use crate::annotations::NodeAnnotations;
use crate::engine::{ContextId, Display, Flushes, NodeState, Param};
use crate::graph::{Graph, GraphError, NodeId, ParamKey};
use crate::history::{RunContext, RunParam};
use crate::progress::Progress;
use crate::select::Selected;
use crate::table::TableInfo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A call of a `confirm` node which waits for the user.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Confirmation {
    /// The node whose call it is.
    pub node: NodeId,
    /// The ticket, see [`crate::UiAction::Confirm`].
    pub run: u64,
    /// The context to confirm it in, `0` for the main scope.
    #[serde(default)]
    pub context: ContextId,
    /// The node whose input overriding parameters asks for the call, if one
    /// does: no context which shows has the node waiting then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumer: Option<NodeId>,
    /// What that input overrides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overridden: Vec<RunParam>,
    /// Those the call would run with.
    #[serde(default)]
    pub params: Vec<RunParam>,
}

/// A call which is going to be run without the user doing anything, but has
/// not started.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Upcoming {
    pub node: NodeId,
    /// A node upstream it waits for; `None` if it only waits for a place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<NodeId>,
    /// Those upstream of the node, as far as they have a value.
    #[serde(default)]
    pub params: Vec<RunParam>,
    /// As in [`Run`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    #[serde(default)]
    pub context: RunContext,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// A computation that is underway.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: u64,
    pub node: NodeId,
    /// How long it had been running when the snapshot was taken.
    pub elapsed_secs: f64,
    /// Its inputs changed, so its result will be discarded.
    pub stale: bool,
    /// It can be asked to stop.
    #[serde(default)]
    pub cancellable: bool,
    /// It has been, and has not stopped yet.
    #[serde(default)]
    pub cancelling: bool,
    /// How far it said it is, if it did.
    #[serde(default)]
    pub progress: Option<Progress>,
    /// Those upstream of the node, as they were when it started.
    #[serde(default)]
    pub params: Vec<RunParam>,
    /// When it started, in milliseconds since the Unix epoch; `0` if not
    /// known.
    #[serde(default)]
    pub started_ms: i64,
    /// The job and combination it is of, as `job: label=value, …`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    /// The context it is for.
    #[serde(default)]
    pub context: RunContext,
    /// It is computed for an input overriding parameters, in a context of the
    /// engine's which nobody sees.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The worker it was sent to, counted up with every reload.
    #[serde(default)]
    pub worker: u64,
    /// How long ago it was sent to the worker; `None` while that is still to
    /// happen.
    #[serde(default)]
    pub sent_secs: Option<f64>,
}

/// Something to do with a node of the graph shown: what
/// [`crate::UiAction::Recompute`], `ClearResults` and `Resume` come to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeAction {
    /// That of the graph the node is of, see [`Snapshot::graph_version`].
    pub graph_version: u64,
    pub node: NodeId,
}

/// Which results a UI has in view, for lazy nodes: what
/// [`crate::UiAction::Demand`] comes to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Demand {
    /// Tells the UIs of a server apart.
    pub client: u64,
    /// That of the graph the nodes are of, see [`Snapshot::graph_version`].
    pub graph_version: u64,
    /// By name.
    pub nodes: std::collections::BTreeSet<String>,
    /// Of `nodes`, those in a tab in front, by name.
    #[serde(default)]
    pub visible: std::collections::BTreeSet<String>,
}

/// Whether the web UI computes browser nodes in the browser, and with how many web
/// workers. Chosen for the session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PyodideMode {
    /// Not at all: the server computes them like any other node.
    Off,
    /// With one worker in each browser tab.
    #[default]
    One,
    /// With a second one, kept ready to take over on the next reload.
    Two,
}

/// A file whose Python session is kept, so that showing it again is quick.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenSession {
    /// Relative to the root if it is below it.
    pub file: String,
    /// That of the graph it has, see [`Snapshot::graph_version`].
    pub graph_version: u64,
}

/// About the database of the graph shown (see [`crate::database`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Storing {
    /// Its file, if there are `persist` nodes.
    #[serde(default)]
    pub database: Option<String>,
    /// The directory of the files of results, if `persist` nodes have any.
    #[serde(default)]
    pub data_storage: Option<String>,
    /// Why `persist` nodes keep nothing there.
    #[serde(default)]
    pub disabled: BTreeMap<NodeId, String>,
    /// Of those, the ones whose table no longer fits the graph, with how many
    /// rows it has: clearing their results makes a new one.
    #[serde(default)]
    pub resettable: BTreeMap<NodeId, u64>,
    /// Why the result of a node was not stored, or what went wrong with it.
    #[serde(default)]
    pub warnings: BTreeMap<NodeId, String>,
    /// The stored results of the `persist` nodes which can be seen as a data frame.
    #[serde(default)]
    pub tables: BTreeMap<NodeId, StoredTable>,
    /// Digests of the stored results of queried nodes, which what is computed
    /// from them is stored by.
    #[serde(default)]
    pub digests: BTreeMap<NodeId, String>,
}

/// What the database has of a node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredTable {
    /// Different whenever the rows may be.
    pub revision: u64,
    /// The shape of the data frame, or why it cannot be read.
    pub info: Result<TableInfo, String>,
}

/// Everything about a session at one moment.
///
/// When loading fails, `graph` is the last graph that did load (empty if there
/// never was one) and `error` says what went wrong.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Identifies the session: another one, as after a restart of the server,
    /// numbers revisions, graphs and runs from the start.
    #[serde(default)]
    pub session: u64,
    /// Increases with every change.
    pub revision: u64,
    /// Increases whenever another graph was loaded.
    pub graph_version: u64,
    pub graph: Graph,
    /// The directory files can be chosen from; `None` if there is no choosing.
    #[serde(default)]
    pub root: Option<String>,
    /// The names of the nodes the user switched off (see
    /// [`crate::UiAction::SetDisabled`]).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub disabled_nodes: std::collections::BTreeSet<String>,
    /// Whether the UI may make another directory the root.
    #[serde(default)]
    pub can_change_root: bool,
    /// The chosen file (relative to the root if it is below it), which reloading
    /// loads.
    #[serde(default)]
    pub file: Option<String>,
    /// The file `graph` came from. Differs from `file` while that is loading, or
    /// if it failed to.
    #[serde(default)]
    pub graph_file: Option<String>,
    /// Why the latest load failed, e.g. a complete Python traceback.
    pub error: Option<String>,
    /// Whether the file is being loaded right now.
    pub loading: bool,
    /// Whether the file changed on disk since it was last loaded, as far as a UI
    /// asked to check.
    #[serde(default)]
    pub changed: bool,
    /// The files whose graphs have a Python session, that of `graph` among them,
    /// ordered by name.
    #[serde(default)]
    pub sessions: Vec<OpenSession>,
    /// Whether a UI still has to say what to restore from an earlier session (see
    /// [`crate::Restore`]). Until then, nodes with parameters are not run.
    #[serde(default)]
    pub awaiting_restore: bool,
    /// Whether the dark theme was chosen, which figures are drawn for; `None` if
    /// no UI has said yet.
    #[serde(default)]
    pub dark: Option<bool>,
    /// What was chosen for browser nodes; `None` if no UI has said yet, which is
    /// [`PyodideMode::default`].
    #[serde(default)]
    pub pyodide: Option<PyodideMode>,
    /// How many runs of node functions are underway at once at the most: the
    /// choice of a UI, else what `--max-runs` says, else
    /// [`crate::DEFAULT_MAX_RUNS`].
    #[serde(default)]
    pub max_runs: usize,
    /// Whether the command line fixed [`Self::max_runs`], which no UI changes.
    #[serde(default)]
    pub max_runs_fixed: bool,
    /// How many runs are ready but wait for a place, see [`Self::max_runs`].
    #[serde(default)]
    pub queued: usize,
    /// The session computes browser nodes itself, whatever [`Self::pyodide`]
    /// says: a web UI attached to a session which is not of a web server.
    #[serde(default)]
    pub computes_browser_nodes: bool,
    /// All parameters of the graph.
    pub params: Vec<Param>,
    /// The state of every node, indexed like the graph.
    pub nodes: Vec<NodeState>,
    /// Idle nodes whose result for the current values is kept in memory.
    #[serde(default)]
    pub cached: std::collections::BTreeSet<NodeId>,
    /// How the files are now which results were computed from and which are not
    /// watched: see [`NodeState::outdated`], of the states of any context.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unwatched: crate::protocol::FileStates,
    pub running: Vec<Run>,
    /// The calls waiting to be confirmed, those for inputs overriding
    /// parameters among them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confirmations: Vec<Confirmation>,
    /// What is queued or waits for what is upstream of it, in that order.
    #[serde(default)]
    pub upcoming: Vec<Upcoming>,
    #[serde(default)]
    pub flushes: Flushes,
    #[serde(default)]
    pub storing: Storing,
    /// The selected rows of data frames.
    #[serde(default)]
    pub selected: Vec<Selected>,
    /// Of the nodes which can be annotated.
    #[serde(default)]
    pub annotations: BTreeMap<NodeId, NodeAnnotations>,
    /// What the nodes with debug display have displayed in the main scope.
    #[serde(default)]
    pub displays: BTreeMap<NodeId, Display>,
    /// The contexts the UI it is for made (see [`crate::UiAction::SetContext`]),
    /// parents first; everything above is of the root context. Those of other
    /// UIs and those the session makes itself are not there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contexts: Vec<ContextSnapshot>,
    /// The jobs of the file shown (see [`crate::job`]): those run once and
    /// the automatic ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<crate::job::JobStatus>,
    /// The scopes of the file shown (see [`crate::scopes`]), the same for
    /// every UI: each parent before its children, siblings by name. A UI
    /// names one by the id of its context ([`ScopeSnapshot::context`]) wherever
    /// it names a context.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<ScopeSnapshot>,
}

/// A scope, with what its context has (see [`ContextSnapshot`], whose fields
/// they are likewise).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScopeSnapshot {
    /// Of a scope Plexure made to pin a tab (see
    /// [`crate::UiAction::MakeScope`]), and which was not renamed: what the UI
    /// which asked for it called the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<String>,
    pub id: crate::scopes::ScopeId,
    /// What a UI calls its context.
    pub context: ContextId,
    pub name: String,
    /// `None` at the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<crate::scopes::ScopeId>,
    /// `/parent/child`.
    pub path: String,
    /// Whether it is the main scope: the one which computes every node not
    /// on demand, and which what is called the root is.
    #[serde(default)]
    pub main: bool,
    /// What it sets itself, as text; `None` is no value.
    pub values: Vec<(ParamKey, Option<String>)>,
    /// All parameters as they are there: set there or taken from above.
    pub params: Vec<Param>,
    /// The state of every node there, indexed like the graph.
    pub nodes: Vec<NodeState>,
    /// Idle nodes whose result there is kept in memory.
    #[serde(default)]
    pub cached: std::collections::BTreeSet<NodeId>,
    /// The rows selected in data frames there.
    #[serde(default)]
    pub selected: Vec<Selected>,
    /// The nodes debug display is turned on for in this scope, by name: it
    /// holds there and in everything below (the scopes above may turn on
    /// more).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub debug: std::collections::BTreeSet<String>,
    /// The nodes debug display is on for there: those of `debug` and those the
    /// scopes above it have on.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub debugged: std::collections::BTreeSet<String>,
    /// What the nodes with debug display have displayed there (the state of
    /// the instance the node is there, which contexts may share).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub displays: BTreeMap<NodeId, Display>,
}

/// A context below the root, as the UI which made it sees it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ContextSnapshot {
    /// As the UI calls it.
    pub id: ContextId,
    /// Likewise; [`crate::engine::ROOT`] for the root.
    pub parent: ContextId,
    /// What it sets itself, as text; `None` is no value.
    pub values: Vec<(ParamKey, Option<String>)>,
    /// All parameters as they are there: set there or taken from above, with
    /// the limits there.
    pub params: Vec<Param>,
    /// The state of every node there, indexed like the graph: that of the
    /// instance it resolves the node to, which other contexts may share.
    pub nodes: Vec<NodeState>,
    /// Likewise: idle nodes whose result there is kept in memory.
    #[serde(default)]
    pub cached: std::collections::BTreeSet<NodeId>,
    /// The rows selected in data frames there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<Selected>,
    /// The records of the nodes which have some, for the key values there.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub annotations: BTreeMap<NodeId, NodeAnnotations>,
    /// What the nodes with debug display (on in the scope it is below) have
    /// displayed there.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub displays: BTreeMap<NodeId, Display>,
}

impl Snapshot {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a snapshot is always serializable")
    }

    /// Parses a snapshot. The graph in it is validated as it is parsed.
    pub fn from_json(json: &str) -> Result<Self, GraphError> {
        let snapshot: Self =
            serde_json::from_str(json).map_err(|e| GraphError::Json(e.to_string()))?;
        let nodes = snapshot.graph.nodes().len();
        let states = std::iter::once(&snapshot.nodes)
            .chain(snapshot.contexts.iter().map(|c| &c.nodes))
            .chain(snapshot.scopes.iter().map(|s| &s.nodes));
        if states
            .into_iter()
            .any(|s| !s.is_empty() && s.len() != nodes)
        {
            return Err(GraphError::Json(
                "node states do not match the graph".into(),
            ));
        }
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;

    #[test]
    fn roundtrips_and_validates() {
        let mut graph = crate::GraphBuilder::new();
        graph.add_node("a", None, vec![], "int").unwrap();
        graph.add_parameter("int", None);
        let mut engine = Engine::default();
        let graph = graph.build().unwrap();
        engine.set_graph(graph.clone());
        let snapshot = Snapshot {
            session: 7,
            revision: 3,
            graph_version: 1,
            graph,
            error: Some("boom".into()),
            awaiting_restore: true,
            dark: Some(true),
            params: engine.params(),
            nodes: engine.node_states().to_vec(),
            running: vec![Run {
                id: 0,
                node: NodeId(0),
                elapsed_secs: 1.5,
                stale: false,
                cancellable: false,
                cancelling: false,
                progress: None,
                params: Vec::new(),
                started_ms: 0,
                job: None,
                context: RunContext::Root,
                hidden: false,
                worker: 0,
                sent_secs: Some(1.5),
            }],
            flushes: Flushes {
                recomputed: [(NodeId(0), 1)].into(),
                cleared: [(NodeId(0), 2)].into(),
            },
            ..Snapshot::default()
        };
        assert_eq!(Snapshot::from_json(&snapshot.to_json()).unwrap(), snapshot);
        assert!(Snapshot::from_json("{").is_err());
    }
}
