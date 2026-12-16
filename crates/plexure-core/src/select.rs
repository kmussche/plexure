//! Setting parameters by selecting a row of a data frame (`@select`): which
//! columns fit which parameters, what a cell stands for when entered, and which
//! row is selected.

use crate::graph::{Graph, NodeId, ParamKey};
use crate::table::{Column, Sort};
use crate::tree::Path;
use crate::value::{Kind, Limits, ValueType, compare};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::cmp::Ordering;

/// A cell as the worker and the database give it: `null`, a bool, a number or
/// text. Floats which are not finite are text, as are integers beyond 64 bits.
pub type CellValue = Json;

/// Which data frame: the result of a node, or something inside it, or what the
/// database has of it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TableRef {
    pub node: NodeId,
    #[serde(default)]
    pub path: Path,
    #[serde(default)]
    pub stored: bool,
}

/// A click on a row: [`crate::UiAction::SelectRow`], but for the graph version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowQuery {
    pub table: TableRef,
    /// As [`crate::PageQuery::run`].
    pub run: u64,
    pub sort: Option<Sort>,
    /// Counted after sorting.
    pub position: u64,
}

/// What [`crate::UiAction::SelectRow`] comes to for the session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectRow {
    /// That of the graph the node is of, see [`crate::Snapshot::graph_version`].
    pub graph_version: u64,
    pub row: RowQuery,
}

/// What [`crate::UiAction::Unselect`] comes to for the session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unselect {
    pub graph_version: u64,
    pub table: TableRef,
}

/// A row of a data frame, as the worker answers a [`RowQuery`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickedRow {
    /// Counted in the order of the data frame.
    pub row: u64,
    /// Of the columns asked for, in that order.
    pub values: Vec<CellValue>,
}

/// Which row to find along with a page of rows.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Mark {
    /// The run `row` is of.
    pub run: u64,
    /// Where it was selected, in the order of the data frame.
    pub row: Option<u64>,
    /// What it has, by column: of another run the first row with these.
    pub values: Vec<(String, CellValue)>,
}

/// The selected row of a data frame, which all parameters it set still have.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selected {
    pub table: TableRef,
    pub mark: Mark,
    /// What the parameters were given, as their texts.
    pub set: Vec<(ParamKey, Option<String>)>,
}

/// A [`Selected`] as kept across restarts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSelection {
    /// The name of the node.
    pub node: String,
    #[serde(default)]
    pub path: Path,
    #[serde(default)]
    pub stored: bool,
    pub values: Vec<(String, CellValue)>,
}

/// The columns of `node` which are mapped, with the parameter each sets.
pub fn targets(graph: &Graph, node: NodeId) -> Vec<(String, ParamKey)> {
    let selectors = graph.node(node).map(|n| n.select.as_slice());
    selectors
        .unwrap_or_default()
        .iter()
        .map(|s| {
            let key = ParamKey::Explicit {
                parameter: s.parameter,
            };
            (s.column.clone(), key)
        })
        .collect()
}

/// The columns `select` maps which stored results with `columns` lack, or have
/// of a type which does not fit, as for [`problem`]. Rows are restored all the
/// same.
pub fn stored_problem(graph: &Graph, node: NodeId, columns: &[Column]) -> Option<String> {
    let why = problem(graph, node, columns)?;
    Some(why.replace(
        "cannot select:",
        "selecting a stored result only restores it:",
    ))
}

/// Whether a column of the Polars data type `dtype` can set a parameter of
/// `kind`.
pub fn fits(dtype: &str, kind: Kind<'_>) -> bool {
    // As in `Enum(categories=[...])`.
    let base = dtype.split('(').next().unwrap_or(dtype);
    let int = base.starts_with("Int") || base.starts_with("UInt");
    let float = base.starts_with("Float") || base == "Decimal";
    let text = matches!(base, "String" | "Utf8" | "Categorical" | "Enum");
    // Only nulls, which set nothing.
    if base == "Null" {
        return true;
    }
    match kind {
        Kind::Value(ValueType::Float) => float || int,
        Kind::Value(ValueType::Int) => int,
        Kind::Value(ValueType::Bool) => base == "Boolean",
        Kind::Value(ValueType::Str | ValueType::Path) => text,
        // Names of enum members, or the values of a `Literal`.
        Kind::Choice(_) => text || int || float || base == "Boolean",
    }
}

/// Why rows of a data frame with `columns` cannot be selected for `node`, if
/// they cannot.
pub fn problem(graph: &Graph, node: NodeId, columns: &[Column]) -> Option<String> {
    for (name, key) in targets(graph, node) {
        let label = graph.parameter_label(key);
        let Some(column) = columns.iter().find(|c| c.name == name) else {
            return Some(format!(
                "cannot select: there is no column `{name}` for `{label}`"
            ));
        };
        let fits = graph
            .parameter_kind(key)
            .is_some_and(|kind| fits(&column.dtype, kind));
        if !fits {
            return Some(format!(
                "cannot select: column `{name}` is {}, which does not fit `{label}`",
                column.dtype
            ));
        }
    }
    None
}

/// What is to be entered for a cell; `None` enters nothing. What the parameter does not
/// allow is entered all the same, to be marked invalid.
pub fn entry(kind: Kind<'_>, limits: Option<&Limits>, value: &CellValue) -> Option<String> {
    let float = matches!(kind, Kind::Value(ValueType::Float));
    let text = match value {
        Json::Null => return None,
        Json::String(text) => text.clone(),
        Json::Bool(flag) => match kind {
            // As a `Literal` names it.
            Kind::Choice(_) => if *flag { "True" } else { "False" }.to_owned(),
            Kind::Value(_) => flag.to_string(),
        },
        Json::Number(number) => match number.as_f64() {
            Some(f) if float || number.is_f64() => format!("{f:?}"),
            _ => number.to_string(),
        },
        other => other.to_string(),
    };
    let (Some(limits), Kind::Value(ty)) = (limits, kind) else {
        return Some(text);
    };
    // The label of the choice with this value.
    Some(limits.entry(ty, &text).unwrap_or(text))
}

/// Whether two cells say the same, such as the numbers `1` and `1.0`.
pub fn same(a: &CellValue, b: &CellValue) -> bool {
    match (a, b) {
        (Json::Number(a), Json::Number(b)) => {
            let text = |n: &serde_json::Number| n.to_string();
            compare(ValueType::Float, &text(a), &text(b)) == Some(Ordering::Equal)
        }
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::{Choices, ValueChoice};
    use serde_json::json;

    #[test]
    fn columns_fit_by_data_type() {
        let float = Kind::Value(ValueType::Float);
        let int = Kind::Value(ValueType::Int);
        let text = Kind::Value(ValueType::Str);
        let choices = Choices {
            options: vec!["A".into()],
            multiple: false,
        };
        assert!(fits("Float64", float) && fits("UInt8", float) && fits("Null", float));
        assert!(fits("Int64", int) && !fits("Float64", int) && !fits("String", int));
        assert!(fits("Enum(categories=['a'])", text) && fits("Categorical", text));
        assert!(fits("Boolean", Kind::Value(ValueType::Bool)));
        assert!(fits("String", Kind::Choice(&choices)) && !fits("Date", Kind::Choice(&choices)));
    }

    #[test]
    fn cells_are_entered_as_they_would_be_typed() {
        let float = Kind::Value(ValueType::Float);
        let int = Kind::Value(ValueType::Int);
        assert_eq!(entry(float, None, &json!(1)), Some("1.0".into()));
        assert_eq!(entry(float, None, &json!(0.1)), Some("0.1".into()));
        assert_eq!(entry(float, None, &json!("inf")), Some("inf".into()));
        assert_eq!(
            entry(int, None, &json!(u64::MAX)),
            Some(u64::MAX.to_string())
        );
        assert_eq!(entry(int, None, &Json::Null), None);
        let literal = Choices {
            options: vec!["True".into(), "1".into()],
            multiple: false,
        };
        let kind = Kind::Choice(&literal);
        assert_eq!(entry(kind, None, &json!(true)), Some("True".into()));
        assert_eq!(entry(kind, None, &json!(1)), Some("1".into()));
        // The label of a value choice.
        let limits = Limits {
            choices: Some(vec![ValueChoice {
                label: "Fast".into(),
                value: "0.1".into(),
            }]),
            ..Limits::default()
        };
        assert_eq!(
            entry(float, Some(&limits), &json!(0.1)),
            Some("Fast".into())
        );
        assert_eq!(entry(float, Some(&limits), &json!(0.5)), Some("0.5".into()));
        assert!(same(&json!(1), &json!(1.0)) && !same(&json!(1), &json!("1")));
    }
}
