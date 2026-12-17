//! The journal: notes the user writes on results, in Markdown. A note keeps
//! the node and the values of the parameters upstream of it, by name, so that
//! it outlives changes of the code; [`Note::restore`] says what of it still
//! fits a graph. The session keeps the notes of a file in its database of
//! results and answers a [`JournalQuery`], which also changes them.

use crate::graph::{Graph, NodeId, ParamKey};
use crate::scopes::Identity;
use serde::{Deserialize, Serialize};

/// A note on a result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// Given when it is kept; never that of another note of the file which
    /// is there.
    #[serde(default)]
    pub id: u64,
    /// The name of the node the result is of.
    pub node: String,
    /// When it was made, in milliseconds since the Unix epoch.
    #[serde(default)]
    pub created_ms: i64,
    /// Markdown.
    pub text: String,
    /// The values of the parameters upstream of the node, as text; `None` for
    /// one which had no value.
    #[serde(default)]
    pub values: Vec<(Identity, Option<String>)>,
}

/// What of a note can be had again with a graph.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// Its node, if the graph still has it.
    pub node: Option<NodeId>,
    /// The values of the note which the parameters can still have.
    pub values: Vec<(ParamKey, Option<String>)>,
    /// What cannot be restored, in words.
    pub problems: Vec<String>,
}

/// The parameters upstream of `node`, whichever branches are chosen.
pub fn upstream_parameters(graph: &Graph, node: NodeId) -> Vec<ParamKey> {
    let wide = graph.all_branches();
    wide.parameter_set(node).iter().copied().collect()
}

impl Note {
    pub fn restore(&self, graph: &Graph) -> Restored {
        let node = graph.nodes().iter().find(|n| n.name == self.node);
        let Some(node) = node.map(|n| n.id) else {
            return Restored {
                problems: vec![format!("the node `{}` is not there any more", self.node)],
                ..Restored::default()
            };
        };
        let mut left: Vec<(Identity, ParamKey)> = upstream_parameters(graph, node)
            .into_iter()
            .map(|key| (graph.parameter_identity(key), key))
            .collect();
        let mut restored = Restored {
            node: Some(node),
            ..Restored::default()
        };
        for (identity, text) in &self.values {
            let label = &identity.0;
            let found = left.iter().position(|(i, _)| i == identity);
            let Some((_, key)) = found.map(|at| left.remove(at)) else {
                let problem = format!("`{label}` is not a parameter of `{}` any more", self.node);
                restored.problems.push(problem);
                continue;
            };
            match text {
                Some(value) if !crate::engine::value_fits(graph, key, value) => restored
                    .problems
                    .push(format!("`{label}` cannot be `{value}` any more")),
                _ => restored.values.push((key, text.clone())),
            }
        }
        for ((label, _), _) in left {
            restored
                .problems
                .push(format!("`{label}` is new: the note has no value of it"));
        }
        restored
    }
}

/// A change of the journal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JournalChange {
    /// Keeps a new note: the session gives it its id and the time.
    Add(Note),
    /// Gives a note another text.
    Edit {
        id: u64,
        text: String,
    },
    Delete {
        id: u64,
    },
}

/// Asks for the notes of the file shown, after `change` if there is one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<JournalChange>,
}

/// The answer to a [`JournalQuery`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalReply {
    /// The newest first; why they cannot be read.
    pub notes: Result<Vec<Note>, String>,
    /// Of a query with a change: whether it was done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<Result<(), String>>,
}
