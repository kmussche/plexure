//! The state of loading a graph, as shared between the plexure server and the web UI.

use crate::graph::{Graph, GraphError};
use serde::{Deserialize, Serialize};

/// The outcome of the latest (re)load of the graph source.
///
/// When loading fails, `graph` is the last graph that did load (empty if there
/// never was one) and `error` says what went wrong.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadState {
    /// Increases with every (re)load, so clients can tell whether anything changed.
    pub version: u64,
    pub graph: Graph,
    /// Why the latest load failed, e.g. a complete Python traceback.
    pub error: Option<String>,
    /// Whether the UI should start out watching the source for changes.
    pub watch: bool,
}

impl LoadState {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a load state is always serializable")
    }

    /// Parses a state, validating the graph in it.
    pub fn from_json(json: &str) -> Result<Self, GraphError> {
        let state: Self =
            serde_json::from_str(json).map_err(|e| GraphError::Json(e.to_string()))?;
        state.graph.validate()?;
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_and_validates() {
        let mut graph = Graph::new();
        graph.add_node("a", None, vec![], "int").unwrap();
        let state = LoadState {
            version: 3,
            graph,
            error: Some("boom".into()),
            watch: true,
        };
        assert_eq!(LoadState::from_json(&state.to_json()).unwrap(), state);
        assert!(LoadState::from_json("{").is_err());
    }
}
