//! What a row of the output table has to the right of the value: buttons, and
//! icons for how the node keeps its results. The user picks them in the menu of
//! the "Outputs" title; buttons which are not there are in the "…" menu.

use crate::icons;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) enum RowItem {
    /// Whether results are cached in memory (state).
    Cache,
    /// Whether results are kept in the database (state).
    Database,
    /// Shows the result in a tab, or stops, confirms or runs the node.
    Show,
    Recompute,
    Stored,
    Clear,
    Debug,
}

impl RowItem {
    /// In the order of the row, left to right.
    pub(crate) const ALL: [Self; 7] = [
        Self::Cache,
        Self::Database,
        Self::Show,
        Self::Recompute,
        Self::Stored,
        Self::Clear,
        Self::Debug,
    ];

    /// What the user picks, in the menu.
    pub(crate) fn label(self) -> String {
        match self {
            Self::Cache => format!("{} Cache state", icons::CACHE),
            Self::Database => format!("{} Database state", icons::DATABASE),
            Self::Show => format!("{} Show result", icons::TABLE),
            Self::Recompute => format!("{} Recompute", icons::RECOMPUTE),
            Self::Stored => format!("{} Show stored results", icons::STORED),
            Self::Clear => format!("{} Clear stored results", icons::CLEAR),
            Self::Debug => format!("{} Debug display", icons::DEBUG),
        }
    }

    /// What is shown until the user chooses.
    pub(crate) fn defaults() -> BTreeSet<Self> {
        BTreeSet::from([Self::Show])
    }
}
