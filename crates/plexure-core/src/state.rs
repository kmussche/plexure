//! What a UI shows, as sent from the plexure server to the web UI.

use crate::annotations::NodeAnnotations;
use crate::engine::{Display, Flushes, NodeState, Param};
use crate::graph::{Graph, GraphError, NodeId, ParamKey};
use crate::history::RunParam;
use crate::progress::Progress;
use crate::select::Selected;
use crate::table::TableInfo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
    /// The time of day it started; empty if not known.
    #[serde(default)]
    pub started: String,
}

/// Gives a parameter a value (`None` unsets it): the body of `POST /parameter`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetParameter {
    pub key: ParamKey,
    pub text: Option<String>,
}

/// Removes a value from the recent ones of a parameter: the body of
/// `POST /forget`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetRecent {
    pub key: ParamKey,
    pub value: String,
}

/// Chooses the dark or light theme: the body of `POST /theme`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetTheme {
    pub dark: bool,
}

/// Something to do with a node of the graph shown: the body of `POST /recompute`
/// and `POST /clear`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeAction {
    /// That of the graph the node is of, see [`Snapshot::graph_version`].
    pub graph_version: u64,
    pub node: NodeId,
}

/// Says something about a run: the body of `POST /cancel` and `POST /confirm`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunAction {
    pub run: u64,
}

/// Which results a UI has in view, for lazy nodes, and which nodes it wants the
/// displays of: the body of `POST /demand`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Demand {
    /// Tells the UIs of a server apart.
    pub client: u64,
    /// That of the graph the nodes are of, see [`Snapshot::graph_version`].
    pub graph_version: u64,
    /// By name.
    pub nodes: std::collections::BTreeSet<String>,
    /// The nodes debug display is on for, by name.
    #[serde(default)]
    pub debug: std::collections::BTreeSet<String>,
}

/// Shows another file, given relative to the root: the body of `POST /open`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFile {
    pub file: String,
}

/// Makes another directory the root: the body of `POST /root`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRoot {
    pub root: String,
}

/// Chooses a [`PyodideMode`]: the body of `POST /pyodide-mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPyodide {
    pub mode: PyodideMode,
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

/// Shuts down the session of a file: the body of `POST /shutdown`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shutdown {
    /// As [`OpenSession::file`] names it.
    pub file: String,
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
    /// The session computes browser nodes itself, whatever [`Self::pyodide`]
    /// says: a web UI attached to a session which is not of a web server.
    #[serde(default)]
    pub computes_browser_nodes: bool,
    /// All parameters of the graph.
    pub params: Vec<Param>,
    /// The state of every node, indexed like the graph.
    pub nodes: Vec<NodeState>,
    pub running: Vec<Run>,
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
    /// What the nodes with debug display have displayed.
    #[serde(default)]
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
        if !snapshot.nodes.is_empty() && snapshot.nodes.len() != snapshot.graph.nodes().len() {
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
                started: String::new(),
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
