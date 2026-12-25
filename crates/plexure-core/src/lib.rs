//! Core logic of Plexure. Everything that does not depend on a frontend
//! (Python, CLI, native or web UI) lives here.

pub mod agent;
pub mod annotations;
pub mod browser;
pub mod cache;
pub mod command;
pub mod clock;
pub mod commit;
pub mod connection;
pub mod contexts;
pub mod database;
pub mod doc;
pub mod driver;
pub mod engine;
pub mod files;
pub mod frontend;
pub mod fuzzy;
pub mod graph;
pub mod history;
pub mod image;
pub mod interact;
pub mod job;
pub mod journal;
pub mod lanes;
pub mod logs;
pub mod mirror;
pub mod plugin;
pub mod progress;
pub mod protocol;
pub mod recent;
pub mod saved;
pub mod scopes;
pub mod search;
pub mod select;
pub mod shapes;
pub mod state;
pub mod stats;
pub mod table;
pub mod tree;
pub mod value;

pub use annotations::{AnnotateRequest, Change, Edit, ItemState, NodeAnnotations};
pub use browser::{
    Action, Bundle, DataReply, ExportQuery, FIRST_BROWSER_RUN, Follower, is_browser_run,
};
pub use commit::{COMMIT, COMMIT_EVENT, COMMIT_HEADER, PageAction, page_action};
pub use clock::{TimeZone, time_of_day, time_of_day_millis, zone_names};
pub use connection::Connection;
pub use contexts::{ClientContexts, FIRST_SESSION_CONTEXT};
pub use database::{Database, Results};
pub use doc::{DocQuery, FileDoc};
pub use engine::{
    Active, Carried, ContextId, DEFAULT_MAX_RUNS, DIRECTORY, Display, Ended, Engine, FileStamps,
    Flushes, NodeState, Origin, Param, ParamState, Place, Priority, ROOT as ROOT_CONTEXT,
    default_text,
};
pub use files::{DirQuery, Entry, Listing, PathListing, PathQuery};
pub use frontend::{ActionRequest, UiAction, UiQuery, UiReply};
pub use graph::{
    Binding, DefaultValue, Direction, Edge, EdgeGroup, EdgeKind, Followed, Graph, GraphBuilder,
    GraphError, Input, Metadata, MetadataId, Node, NodeId, Override, ParamId, ParamKey, ParamOrNode,
    Parameter, Passes, PersistMode, Query, Region, ResultKind, Selector, Storage, Vertex, ViewKind,
};
pub use history::{
    MAX_RUN_ENTRIES, NodeStatistics, Outcome, RUNS_EVENT, RunBatch, RunBuffer, RunContext,
    RunParam, RunRecord, RunStatistics,
};
pub use image::{
    Dtype, FIGURE, ImageContent, ImageData, ImageInfo, ImageQuery, ImageSpec, PIL_IMAGE,
    PLEXURE_IMAGE, PLOT_SIZES, PLOTNINE, PLOTNINE_COMPOSE, Pixels, PlotAspect, PlotBackend,
    PlotLayout, PlotRender, PlotResolution, PlotSettings, RenderSize,
};
pub use interact::{
    AxesArea, Drawn, Events, Frame, FrameData, InteractQuery, LEFT_BUTTON, PlotEvent, SCROLL_ZOOM,
    ToolMode, Transform,
};
pub use job::{
    Axis, CodeJob, Confirmed, Export, ExportStatus, ExportTask, Held, Job, JobFailure, JobId,
    JobStatus, Jobs, PendingFile, Values as JobValues, Written,
};
pub use lanes::{Lane, Lanes, lane_name};
pub use logs::{
    Batch, LOG_EVENT, LogBatch, LogBuffer, LogCursor, LogEntry, LogRecord, MAX_LOG_ENTRIES,
    Numbered,
};
pub use mirror::wants_mirror;
pub use plugin::{
    Claim, FileReply, Plugin, PluginAllData, PluginAllQuery, PluginData, PluginName, PluginQuery,
    PluginReply, ShowHost,
};
pub use progress::{Progress, Tracker};
pub use protocol::{BrowserSources, Displayed, Event, Request};
pub use recent::RecentValues;
pub use saved::{Restore, SCHEMA_VERSION, SETTINGS_KEY, SavedValue, file_key};
pub use scopes::{
    DEFAULT_SCOPE, FIRST_SCOPE_CONTEXT, NO_MAIN, SavedScopes, Scope, ScopeId, ScopeTree,
};
pub use search::{Found, Search, SearchQuery};
pub use select::{
    CellValue, Mark, PickedRow, RowQuery, SavedSelection, SelectRow, Selected, TableRef, Unselect,
};
pub use shapes::{Shape, parse_color};
pub use state::{
    Confirmation, ContextSnapshot, Demand, NodeAction, OpenSession, PyodideMode, Run, ScopeSnapshot, Snapshot, Upcoming,
    StoredTable, Storing,
};
pub use stats::{BrowserMemory, SessionMemory, Stats, format_bytes};
pub use table::{Column, Page, PageQuery, Sort, TableInfo, is_supported_output};
pub use tree::{Item, ValueData, ValuePage, ValueQuery};
pub use value::{Choices, DEFAULT_RECENT, Kind, Limits, PATH, PathType, ValueChoice, ValueType};

/// Returns the Plexure version.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Adds two integers (placeholder until real functionality lands).
pub fn add(a: i64, b: i64) -> i64 {
    a + b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        assert_eq!(add(2, 3), 5);
    }

    #[test]
    fn has_version() {
        assert!(!version().is_empty());
    }
}
