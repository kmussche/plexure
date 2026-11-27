//! The icons of tabs and buttons: symbols which egui's fonts have (a test checks
//! that).

pub(crate) const FILES: &str = "📁";
pub(crate) const GRAPH: &str = "🔀";
pub(crate) const LIVE: &str = "☰";
pub(crate) const RUNNING: &str = "⏳";

pub(crate) const TABLE: &str = "📋";
pub(crate) const PLOT: &str = "📈";
pub(crate) const IMAGE: &str = "🖼";
pub(crate) const VALUE: &str = "🔍";

#[cfg(test)]
pub(crate) const ALL: &[&str] = &[FILES, GRAPH, LIVE, RUNNING, TABLE, PLOT, IMAGE, VALUE];
