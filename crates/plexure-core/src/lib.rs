//! Core logic of plexure. Everything that does not depend on a frontend
//! (Python, CLI, native or web UI) lives here.

pub mod agent;
pub mod annotations;
pub mod browser;
pub mod cache;
pub mod command;
pub mod commit;
pub mod connection;
pub mod database;
pub mod doc;
pub mod engine;
pub mod files;
pub mod fuzzy;
pub mod graph;
pub mod history;
pub mod image;
#[cfg(feature = "imgui")]
pub mod imgui;
pub mod interact;
pub mod pipeline;
pub mod logs;
pub mod mirror;
pub mod progress;
pub mod protocol;
pub mod recent;
pub mod saved;
pub mod search;
pub mod select;
pub mod shapes;
pub mod state;
pub mod stats;
pub mod table;
pub mod tree;
pub mod value;

pub use annotations::{AnnotateRequest, Change, Edit, NodeAnnotations};
pub use browser::{
    Action, Bundle, DataReply, ExportQuery, FIRST_BROWSER_RUN, Follower, is_browser_run,
};
pub use commit::{COMMIT, COMMIT_EVENT, COMMIT_HEADER, PageAction, page_action};
pub use connection::Connection;
pub use database::{Database, Results};
pub use mirror::wants_mirror;
pub use progress::{Progress, Tracker};
pub use engine::{Active, Ended, Engine, Flushes, NodeState, Origin, Param, ParamState, Place};
pub use doc::{DocQuery, FileDoc};
pub use files::{DirQuery, Entry, FolderQuery, Folders, Listing, PathListing, PathQuery};
pub use recent::RecentValues;
pub use search::{Found, Search, SearchQuery};
pub use graph::{Query, 
    Binding, PersistMode, DefaultValue, Edge, EdgeGroup, EdgeKind, Followed, Passes, Vertex, Direction, ParamOrNode, Graph, GraphBuilder, GraphError, Input, Node, NodeId, ParamId, ParamKey,
    Parameter, ResultKind, Selector, Storage, ViewKind,
};
pub use saved::{Restore, SCHEMA_VERSION, SavedValue, file_key};
pub use select::{
    CellValue, Mark, PickedRow, RowQuery, SavedSelection, SelectRow, Selected, TableRef, Unselect,
};
pub use pipeline::{
    Conflict, Element, PipelineControl, PipelineList, PipelineListQuery, PipelineSummary, RunningPipeline, Finding, Lagging, Latency, STUCK_AFTER, PadInfo, PadTemplate, Presence, GST_PIPELINE, Link, LinkStatus, Message, Pipeline, PipelineAction, PipelineData, PipelineInfo,
    PipelineQuery, PipelineState, Property, PropertyKind, Severity, caps_lines, caps_summary, MetaSection, Tap,
    TapData, TapPicture, TapQuery,
};
#[cfg(feature = "imgui")]
pub use imgui::{DrawCommand, DrawList, IMGUI, ImGuiFrame, Texture, TextureVersion};
pub use interact::{
    AxesArea, Events, Frame, FrameData, InteractQuery, LEFT_BUTTON, PlotEvent, SCROLL_ZOOM,
    ToolMode, Transform,
};
pub use image::{
    PLEXURE_IMAGE, Dtype, FIGURE, ImageContent, ImageData, ImageInfo, ImageQuery, ImageSpec, PIL_IMAGE, PLOT_SIZES,
    PLOTNINE, Pixels, PlotBackend, PlotRender, PlotResolution, PlotSettings, RenderSize,
};
pub use protocol::{BrowserSources, Event, Request};
pub use history::{
    MAX_RUN_ENTRIES, Outcome, RUNS_EVENT, RunBatch, RunBuffer, RunParam, RunRecord,
};
pub use logs::{
    Batch, Numbered,
    LOG_EVENT, LogBatch, LogBuffer, LogCursor, LogEntry, LogRecord, MAX_LOG_ENTRIES,
};
pub use state::{ForgetRecent, ChangeRoot, Demand, RunAction, NodeAction, StoredTable, Storing, OpenFile, OpenSession, PyodideMode, Shutdown, Run, SetPyodide, SetParameter, SetTheme, Snapshot};
pub use shapes::{Shape, parse_color};
pub use stats::{BrowserMemory, SessionMemory, Stats, format_bytes};
pub use table::{Column, Page, PageQuery, Sort, TableInfo, is_supported_output};
pub use tree::{Item, ValueData, ValuePage, ValueQuery};
pub use value::{Choices, DEFAULT_RECENT, Kind, Limits, PATH, PathType, ValueChoice, ValueType};

/// Returns the plexure version.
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
