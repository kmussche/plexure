//! Data frames, which can only be outputs. Their data stays in the Python worker:
//! a [`TableInfo`] describes one, and a UI fetches just the rows it shows with a
//! [`PageQuery`], so the number of rows does not matter to it.

use crate::graph::NodeId;
#[cfg(feature = "imgui")]
use crate::imgui::IMGUI;
use crate::image::{FIGURE, PIL_IMAGE, PLEXURE_IMAGE, PLOTNINE};
use crate::pipeline::GST_PIPELINE;
use crate::protocol::RunId;
use crate::select::Mark;
use crate::tree::Path;
use crate::value::ValueType;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// How a return annotation of a Polars data frame appears in the graph.
pub const DATAFRAME: &str = "polars.DataFrame";

/// Whether the live view can show results of nodes annotated to return this.
pub fn is_supported_output(annotation: &str) -> bool {
    annotation == DATAFRAME
        || annotation == PIL_IMAGE
        || annotation == PLEXURE_IMAGE
        || annotation == FIGURE
        || annotation == PLOTNINE
        || annotation == GST_PIPELINE
        || ValueType::from_annotation(annotation).is_some()
        || is_imgui(annotation)
}

/// Whether it is a view drawn with Dear ImGui, which only this build can show.
fn is_imgui(annotation: &str) -> bool {
    #[cfg(feature = "imgui")]
    return annotation == IMGUI;
    #[cfg(not(feature = "imgui"))]
    {
        let _ = annotation;
        false
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    /// Name of the Polars data type.
    pub dtype: String,
}

/// The shape of a data frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableInfo {
    pub rows: u64,
    /// Shared, as a UI clones this while drawing and there can be very many.
    pub columns: Arc<[Column]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Sort {
    /// Index of the column.
    pub column: usize,
    pub descending: bool,
}

/// Asks for rows of the data frame that a run returned.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PageQuery {
    pub run: RunId,
    /// Where in the result the data frame is; empty if it is the result.
    #[serde(default)]
    pub path: Path,
    /// Set to ask for the stored results of a `persist` node instead, with the
    /// revision of those as `run` (see [`crate::state::StoredTable`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored: Option<NodeId>,
    /// `None` keeps the order of the data frame. Nulls always sort last.
    pub sort: Option<Sort>,
    /// First row, counted after sorting.
    pub offset: u64,
    /// At most [`MAX_PAGE`] rows are returned.
    pub limit: u32,
    /// The selected row, to be told where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<Mark>,
}

/// The most rows one query returns.
pub const MAX_PAGE: u32 = 1000;

/// The rows as text, one entry per column; `None` is null.
pub type Rows = Vec<Vec<Option<String>>>;

/// The answer to a [`PageQuery`]: the rows, or why there are none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub query: PageQuery,
    pub rows: Result<Rows, String>,
    /// Where the row of [`PageQuery::mark`] is, counted after sorting.
    #[serde(default)]
    pub marked: Option<u64>,
    /// Of stored results, the rows which the node would not compute now, counted
    /// like [`Self::marked`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outdated: Vec<u64>,
}

#[cfg(test)]
mod tests {
    use super::is_supported_output;

    #[test]
    fn imgui_views_are_shown_only_by_builds_with_the_feature() {
        assert_eq!(
            is_supported_output("plexure.ImGui"),
            cfg!(feature = "imgui")
        );
    }
}
