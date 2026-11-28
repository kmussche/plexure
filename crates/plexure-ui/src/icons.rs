//! The icons of tabs and buttons: symbols which egui's fonts have (a test checks
//! that).

pub(crate) const FILES: &str = "📁";
pub(crate) const GRAPH: &str = "🔀";
pub(crate) const LIVE: &str = "☰";
pub(crate) const RUNNING: &str = "⏳";
pub(crate) const LOGGING: &str = "📜";

pub(crate) const UPSTREAM: &str = "⬅";
pub(crate) const DOWNSTREAM: &str = "➡";
pub(crate) const RESET_VIEW: &str = "↺";

pub(crate) const TABLE: &str = "📋";
pub(crate) const PLOT: &str = "📈";
pub(crate) const IMAGE: &str = "🖼";
pub(crate) const VALUE: &str = "🔍";

pub(crate) const RECOMPUTE: &str = "🔄";
pub(crate) const CLEAR: &str = "🗑";
pub(crate) const INFO: &str = "ℹ";

#[cfg(test)]
pub(crate) const ALL: &[&str] = &[
    FILES, GRAPH, LIVE, RUNNING, LOGGING, UPSTREAM, DOWNSTREAM, RESET_VIEW, TABLE, PLOT, IMAGE,
    VALUE, RECOMPUTE, CLEAR, INFO,
];
