//! Structured outputs (dicts, lists, tuples and the like), seen as a tree. Like
//! data frames they stay in the Python worker: a UI fetches the children of one
//! value in the tree at a time with a [`ValueQuery`], so the size of the whole
//! does not matter to it. Values can be data frames and images, which are then
//! fetched like those that are outputs themselves, by their path.

use crate::image::ImageInfo;
use crate::protocol::RunId;
use crate::table::TableInfo;
use serde::{Deserialize, Serialize};

/// How many children one query returns.
pub const VALUE_PAGE: u64 = 100;

/// Where a value is in the result of a run: which child to take, from the result
/// down. Empty for the result itself.
pub type Path = Vec<u64>;

/// Asks for a value in a result, and its children from `offset` on.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ValueQuery {
    pub run: RunId,
    pub path: Path,
    /// The first child; at most [`VALUE_PAGE`] are returned.
    pub offset: u64,
}

/// One value in the tree.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// The dict key, index or field name; empty for the result itself.
    pub key: String,
    /// Whether `key` is the name of a field rather than a key or index.
    #[serde(default)]
    pub field: bool,
    /// Name of the type.
    pub ty: String,
    /// The value as text; for one with children, a summary.
    pub text: String,
    /// The number of children; `None` if it cannot have any.
    #[serde(default)]
    pub len: Option<u64>,
    /// Set if it is a Polars data frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableInfo>,
    /// Set if it can be seen as an image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Box<ImageInfo>>,
    /// Why a value that should be an image cannot be shown as one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_error: Option<String>,
}

impl Item {
    /// How to refer to this child of the value called `parent`, e.g.
    /// `node['a'][0].name`.
    pub fn label(&self, parent: &str) -> String {
        if self.field {
            format!("{parent}.{}", self.key)
        } else {
            format!("{parent}[{}]", self.key)
        }
    }
}

/// A value and some of its children.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValuePage {
    pub item: Item,
    pub children: Vec<Item>,
}

/// The answer to a [`ValueQuery`]: the values, or why there are none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValueData {
    pub query: ValueQuery,
    pub page: Result<ValuePage, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_follow_python() {
        let item = |key: &str, field| Item {
            key: key.into(),
            field,
            ..Item::default()
        };
        let label = item("'a'", false).label("node");
        assert_eq!(item("name", true).label(&label), "node['a'].name");
    }
}
