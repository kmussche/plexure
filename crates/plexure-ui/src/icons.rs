//! The icons of tabs and buttons: symbols which egui's fonts have (a test checks
//! that).

pub(crate) const FILES: &str = "📁";
pub(crate) const GRAPH: &str = "🔀";
pub(crate) const LIVE: &str = "☰";
pub(crate) const RUNS: &str = "⏳";
/// What the runs took.
pub(crate) const STATISTICS: &str = "📊";
/// Parameter jobs.
pub(crate) const JOB: &str = "🔁";
/// Declared in the code of the file.
pub(crate) const CODE: &str = "📄";
pub(crate) const LOGGING: &str = "📜";

pub(crate) const HIGHLIGHT: &str = "💡";
pub(crate) const SETTINGS: &str = "⚙";
pub(crate) const RESET_VIEW: &str = "↺";
/// Lays the graph out again.
pub(crate) const RESET_LAYOUT: &str = "⊞";
/// The graph's boxes cannot be moved.
pub(crate) const LOCKED: &str = "🔒";
pub(crate) const UNLOCKED: &str = "🔓";

pub(crate) const TABLE: &str = "📋";
pub(crate) const PLOT: &str = "📈";
pub(crate) const IMAGE: &str = "🖼";
pub(crate) const VALUE: &str = "🔍";
/// For text which does not fit where it is.
pub(crate) const OPEN: &str = "🗗";

/// Gives a document the whole window, and ends that.
pub(crate) const FULLSCREEN: &str = "⛶";
pub(crate) const EXIT_FULLSCREEN: &str = "🗕";

pub(crate) const RECOMPUTE: &str = "🔄";
/// Disables or enables a node.
pub(crate) const DISABLE: &str = "🚫";
/// Runs what was stopped, or not run yet.
pub(crate) const RUN: &str = "▶";
pub(crate) const CONFIRM: &str = "✔";
pub(crate) const CANCEL: &str = "⏹";
pub(crate) const PAUSE: &str = "⏸";
pub(crate) const CLEAR: &str = "🗑";
pub(crate) const MORE: &str = "…";
pub(crate) const STORED: &str = "💾";
/// Results are cached in memory.
pub(crate) const CACHE: &str = "⚡";
/// A node computed by a named worker process.
pub(crate) const WORKER: &str = "⚙";
/// Results are kept in the database.
pub(crate) const DATABASE: &str = "🗄";
/// Shows a preview of a node's result in the graph.
pub(crate) const RESULT: &str = "👁";
/// What a node displays while debugging.
pub(crate) const DEBUG: &str = "🐞";
/// Asks for a report of diagnostics.
pub(crate) const DIAGNOSE: &str = "⚕";

/// Picks a file or folder.
pub(crate) const BROWSE: &str = "📂";
pub(crate) const RECENT: &str = "🕘";

// What a scope or tab says of a parameter: a value, no value, or nothing.
pub(crate) const SET: &str = "✏";
pub(crate) const INHERITED: &str = "⬆";

/// Parameter values a tab fixes.
pub(crate) const PIN: &str = "📌";
pub(crate) const DUPLICATE: &str = "🗐";
/// A note of the journal.
pub(crate) const NOTE: &str = "📝";
/// A title of its own.
pub(crate) const RENAME: &str = "✏";

// The navigation of interactive plots.
pub(crate) const HOME: &str = "🏠";
pub(crate) const BACK: &str = "⬅";
pub(crate) const FORWARD: &str = "➡";
pub(crate) const PAN: &str = "✋";
pub(crate) const ZOOM: &str = "🔍";

// Annotating.
pub(crate) const RECTANGLE: &str = "⬜";
pub(crate) const POINT: &str = "⏺";
pub(crate) const POLYGON: &str = "⬟";
pub(crate) const UNDO: &str = "↩";
pub(crate) const REDO: &str = "↪";

#[cfg(test)]
pub(crate) const ALL: &[&str] = &[
    FILES,
    GRAPH,
    LIVE,
    RUNS,
    STATISTICS,
    JOB,
    LOGGING,
    HIGHLIGHT,
    SETTINGS,
    RESET_VIEW,
    RESET_LAYOUT,
    LOCKED,
    UNLOCKED,
    TABLE,
    PLOT,
    IMAGE,
    VALUE,
    OPEN,
    FULLSCREEN,
    EXIT_FULLSCREEN,
    RECOMPUTE,
            DISABLE,
    RUN,
    CONFIRM,
    CANCEL,
    PAUSE,
    CLEAR,
    MORE,
    STORED,
    CACHE,
    DATABASE,
    DEBUG,
    DIAGNOSE,
    RESULT,
    HOME,
    BACK,
    FORWARD,
    PAN,
    ZOOM,
    RECTANGLE,
    POINT,
    POLYGON,
    UNDO,
    REDO,
    BROWSE,
    RECENT,
    PIN,
    DUPLICATE,
    SET,
    INHERITED,
    NOTE,
];
