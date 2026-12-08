//! Data frames, which can only be outputs. Their data stays in the Python worker:
//! a [`TableInfo`] describes one, and a UI fetches just the rows it shows with a
//! [`PageQuery`], so the number of rows does not matter to it.

use crate::graph::NodeId;
use crate::image::{FIGURE, PIL_IMAGE, PLEXURE_IMAGE, PLOTNINE, PLOTNINE_COMPOSE};
use crate::protocol::RunId;
use crate::select::Mark;
use crate::tree::Path;
use crate::value::ValueType;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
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
        || annotation == PLOTNINE_COMPOSE
        || crate::plugin::claimed(annotation).is_some()
        || ValueType::from_annotation(annotation).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    /// Name of the Polars data type.
    pub dtype: String,
}

impl Column {
    /// Whether the cells are floating point numbers: Polars `Float32`/`Float64`
    /// (also what stored results of floats are), numpy's floats. Complex numbers
    /// are not.
    pub fn is_float(&self) -> bool {
        matches!(
            self.dtype.as_str(),
            "Float32" | "Float64" | "float16" | "float32" | "float64" | "longdouble" | "float128"
        )
    }
}

/// How the floats of a table tab are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FloatFormat {
    /// As the worker wrote them.
    #[default]
    Auto,
    /// This many decimals.
    Fixed(u8),
    /// Scientific notation with this many decimals of the mantissa.
    Scientific(u8),
}

impl FloatFormat {
    /// The most decimals or digits.
    pub const MAX_DIGITS: u8 = 15;

    /// `cell` written in this format. What is no finite number (`nan`, `inf`,
    /// empty or other text) stays as it is.
    pub fn apply<'a>(&self, cell: &'a str) -> Cow<'a, str> {
        let digits = match *self {
            Self::Auto => return Cow::Borrowed(cell),
            Self::Fixed(n) | Self::Scientific(n) => usize::from(n.min(Self::MAX_DIGITS)),
        };
        match cell.trim().parse::<f64>() {
            Ok(x) if x.is_finite() => Cow::Owned(match self {
                Self::Scientific(_) => format!("{x:.digits$e}"),
                _ => format!("{x:.digits$}"),
            }),
            _ => Cow::Borrowed(cell),
        }
    }
}

/// The shape of a data frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableInfo {
    pub rows: u64,
    /// Shared, as a UI clones this while drawing and there can be very many.
    pub columns: Arc<[Column]>,
    /// It is a numpy, torch or jax array: its order is its own, so it is not sorted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub array: bool,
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
    use super::*;

    #[test]
    fn floats_are_written_in_the_chosen_format() {
        let fixed = FloatFormat::Fixed(2);
        assert_eq!(fixed.apply("0.1"), "0.10");
        assert_eq!(fixed.apply("1e-10"), "0.00");
        assert_eq!(FloatFormat::Scientific(3).apply("12345.678"), "1.235e4");
        for same in ["nan", "inf", "-inf", "", "abc"] {
            assert_eq!(fixed.apply(same), same);
            assert_eq!(FloatFormat::Scientific(3).apply(same), same);
        }
        assert_eq!(FloatFormat::Auto.apply("0.1"), "0.1");
        assert_eq!(FloatFormat::Fixed(0).apply("2.5"), "2");
    }

    #[test]
    fn float_columns_are_found_by_their_dtype() {
        let is = |dtype: &str| {
            Column {
                name: "x".into(),
                dtype: dtype.into(),
            }
            .is_float()
        };
        for float in [
            "Float32",
            "Float64",
            "float16",
            "float32",
            "float64",
            "longdouble",
        ] {
            assert!(is(float), "{float}");
        }
        for other in [
            "Int64",
            "String",
            "Boolean",
            "complex128",
            "uint8",
            "Points",
        ] {
            assert!(!is(other), "{other}");
        }
    }
}
