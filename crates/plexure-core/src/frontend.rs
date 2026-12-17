//! What passes between the UI and the frontend which holds its session (the native
//! app, the web server and its browser page): [`UiAction`]s, which the user does,
//! and [`UiQuery`]s, which the UI asks, with their [`UiReply`]s. One vocabulary
//! instead of a method of the frontend for each: adding one is a variant here and
//! an arm where the session deals with it.

use crate::annotations::Edit;
use crate::database::{DatabaseQuery, DatabaseReply};
use crate::doc::{DocQuery, FileDoc};
use crate::engine::{ContextId, ROOT};
use crate::files::{DirQuery, Listing, PathListing, PathQuery};
use crate::graph::{NodeId, ParamKey};
use crate::image::{ImageData, ImageQuery};
use crate::interact::{FrameData, InteractQuery};
use crate::plugin::{PluginAllData, PluginAllQuery, PluginData, PluginQuery, PluginReply};
use crate::saved::Restore;
use crate::journal::{JournalQuery, JournalReply};
use crate::scopes::ScopeId;
use crate::search::{Search, SearchQuery};
use crate::select::{RowQuery, TableRef};
use crate::state::PyodideMode;
use crate::stats::Stats;
use crate::job::{Job, JobId};
use crate::table::{Page, PageQuery};
use crate::tree::{ValueData, ValueQuery};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// What the user did, for the session shown. The outcome arrives as a new snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum UiAction {
    /// Loads the file again, unconditionally.
    Reload,
    /// Loads the file again if it changed on disk. Sent by the watcher of a
    /// frontend, not by the UI.
    ReloadIfChanged,
    /// Finds out whether the file changed on disk, for [`crate::Snapshot::changed`].
    /// Sent by the watcher of a frontend, not by the UI.
    CheckChanges,
    /// Tells a session that awaits it (see [`crate::Snapshot::awaiting_restore`])
    /// what to restore from an earlier one.
    Restore(Restore),
    /// Gives a parameter a value, `None` to unset it, in a context: the root
    /// (the main scope), a scope or one the UI made, where `None` is no value.
    SetParameter {
        key: ParamKey,
        text: Option<String>,
        #[serde(default, skip_serializing_if = "is_root")]
        context: ContextId,
    },
    /// Has a context the UI made, or a scope, take the value of a parameter
    /// from its parent again.
    UnsetParameter {
        key: ParamKey,
        context: ContextId,
    },
    /// Removes a value from the recent ones of a parameter.
    ForgetRecent {
        key: ParamKey,
        value: String,
    },
    /// Gives all parameters their defaults again, or unsets them.
    ResetParameters,
    /// Sets what `@select` maps the columns of a data frame to, from a row, in a
    /// context.
    SelectRow {
        #[serde(flatten)]
        row: RowQuery,
        #[serde(default, skip_serializing_if = "is_root")]
        context: ContextId,
    },
    /// Unsets what selecting in a data frame set, in a context.
    Unselect {
        table: TableRef,
        #[serde(default, skip_serializing_if = "is_root")]
        context: ContextId,
    },
    /// Changes the records of the tables of metadata of a node, or saves them.
    /// The records edited are those of the key values of `context`, that of
    /// the tab edited in.
    Annotate {
        edit: Edit,
        #[serde(default, skip_serializing_if = "is_root")]
        context: ContextId,
    },
    /// Computes a node, and what depends on it, again: the instance a context
    /// resolves it to, so also in every context sharing that.
    Recompute {
        node: NodeId,
        #[serde(default, skip_serializing_if = "is_root")]
        context: ContextId,
    },
    /// Switches the node called `node` off or on again, for the whole file:
    /// while it is off, it and what takes from it are not computed
    /// ([`crate::NodeState::Disabled`]). The session keeps it. A node switched
    /// off in the code cannot be switched on.
    SetDisabled {
        node: String,
        disabled: bool,
    },
    /// Removes everything stored of a node and what depends on it.
    ClearResults {
        node: NodeId,
    },
    /// Runs a node which was stopped after all, in a context.
    Resume {
        node: NodeId,
        #[serde(default, skip_serializing_if = "is_root")]
        context: ContextId,
    },
    /// Asks a run to stop.
    Cancel {
        run: u64,
    },
    /// Confirms a call, see [`crate::NodeState::Blocked`], as a context has it.
    Confirm {
        run: u64,
        #[serde(default, skip_serializing_if = "is_root")]
        context: ContextId,
    },
    /// Says which results of the graph shown are in view, by node name: lazy
    /// nodes are only computed for those. It has a graph version of its own: that
    /// of what the UI has in view, which can differ for a frame from that of the
    /// latest snapshot after a reload. Of a context the UI made, what it has in
    /// view is what is computed there.
    Demand {
        graph_version: u64,
        nodes: BTreeSet<String>,
        /// Of `nodes`, those in a tab in front (the active tab of its dock
        /// node): what they need is computed first when more runs are ready
        /// than may be underway.
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        visible: BTreeSet<String>,
        #[serde(default, skip_serializing_if = "is_root")]
        context: ContextId,
    },
    /// Turns debug display on or off for the node called `node` in a scope
    /// (see [`crate::scopes`]): it then holds there and in every scope and
    /// tab below, where the node is computed again to keep what it displays
    /// (`plexure.display`). The session keeps it with the scope.
    SetDebug {
        scope: ScopeId,
        node: String,
        on: bool,
    },
    /// Makes a context of this UI, or replaces it: below `parent` (the root,
    /// a scope, or another of its contexts), setting `values` (as text, `None` is no value)
    /// and taking the others from there. Ids are the UI's own, other than the
    /// root's ([`crate::ROOT_CONTEXT`]); its contexts are in its snapshots
    /// ([`crate::Snapshot::contexts`]) until it drops them or goes.
    SetContext {
        id: ContextId,
        #[serde(default)]
        parent: ContextId,
        #[serde(default)]
        values: Vec<(ParamKey, Option<String>)>,
    },
    /// Drops a context of this UI, and those below it.
    DropContext {
        id: ContextId,
    },
    /// Makes a scope (see [`crate::scopes`]) named `name` below the scope
    /// `parent` (`None`: at the top) which sets nothing; the session keeps
    /// the scopes, the same for every UI. A scope is named, in the contexts
    /// of actions and in [`UiAction::SetContext`], by the id of its context
    /// ([`crate::ScopeSnapshot::context`]).
    CreateScope {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<ScopeId>,
        name: String,
    },
    /// Makes a scope below the scope `parent` with a name of the session's
    /// choice which sets `values`, for a tab of the UI `ui` to be pinned to:
    /// snapshots have it with `request` in [`crate::ScopeSnapshot::made`]. It
    /// goes once no UI uses it (see [`UiAction::UseScopes`]).
    MakeScope {
        parent: ScopeId,
        values: Vec<(ParamKey, Option<String>)>,
        /// What the UI calls itself, the same across restarts.
        ui: String,
        request: String,
    },
    /// Says which scopes the tabs of the UI `ui` are pinned to: those `used`,
    /// and those `released` since it last said, because a tab was closed or
    /// moved (not because the UI quit). A scope the session made which no UI
    /// holds any more is deleted, unless it was renamed, has scopes below it,
    /// is used by a job or a UI still shows something of it.
    UseScopes {
        ui: String,
        used: BTreeSet<ScopeId>,
        released: BTreeSet<ScopeId>,
    },
    /// Gives a scope another name, unless a sibling has it.
    RenameScope {
        id: ScopeId,
        name: String,
    },
    /// Moves a scope with what is below it below the scope `parent` (`None`:
    /// to the top): refused below itself and next to a sibling of its name.
    MoveScope {
        id: ScopeId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<ScopeId>,
    },
    /// Deletes a scope: what was below it, scopes and the contexts UIs made,
    /// moves up to its parent. Refused while a job uses it.
    DeleteScope {
        id: ScopeId,
    },
    /// Saves an automatic job with the file shown (see [`crate::job`]), in its
    /// database of results, and runs it whenever the session is idle. With the
    /// id of a saved job it replaces that one, else it is a new job. Refused
    /// for clients who may not change the root.
    SaveJob {
        job: Job,
        /// Fix every parameter its targets depend on to the value it has in
        /// this context (the client's id of it, 0 for the root): the job's axes
        /// are replaced by one value for each (see [`crate::job::freeze`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        freeze: Option<ContextId>,
    },
    /// Forgets a saved job. Refused likewise, and for a job of the code
    /// (change the file).
    DeleteJob {
        id: JobId,
    },
    /// Runs a job of the file shown once, with an id the session gives it.
    StartJob {
        job: Job,
        /// As for [`Self::SaveJob`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        freeze: Option<ContextId>,
    },
    /// Runs a job the session lists from its first combination again (or
    /// for the first time, for one of the code that waits): the only way to
    /// start a job `plexure.job` declares. Refused if it has problems.
    RunJob {
        id: JobId,
    },
    /// Has a job start no more combinations until it is resumed.
    PauseJob {
        id: JobId,
    },
    ResumeJob {
        id: JobId,
    },
    /// Ends a job and forgets it, also an automatic one. A job of the code
    /// is only stopped: the file has it, and it can be run again.
    CancelJob {
        id: JobId,
    },
    /// Writes the files of a job which exist with other bytes and wait for
    /// the user (`paths`, relative to the base directory of the job; `None`:
    /// all of them). Refused for clients who may not change the root.
    ConfirmExports {
        job: JobId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paths: Option<Vec<String>>,
    },
    /// Drops waiting files of a job without writing them. Refused likewise.
    DiscardExports {
        job: JobId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paths: Option<Vec<String>>,
    },
    /// Chooses the dark or light theme, which figures are drawn for.
    SetTheme {
        dark: bool,
    },
    /// Chooses how browsers compute browser nodes, see [`PyodideMode`].
    SetPyodide {
        mode: PyodideMode,
    },
    /// Chooses how many runs of node functions are underway at once, at least
    /// one (see [`crate::Snapshot::max_runs`]).
    SetMaxRuns {
        n: usize,
    },
    /// Shows the file at this path below the root.
    OpenFile {
        file: String,
    },
    /// Makes another directory the root, see [`crate::Snapshot::can_change_root`].
    ChangeRoot {
        root: String,
    },
    /// Ends the Python session of a file, named as in
    /// [`crate::Snapshot::sessions`].
    Shutdown {
        file: String,
    },
    /// Forgets what was logged so far.
    ClearLogs,
    /// Forgets the runs which ended so far.
    ClearRuns,
}

/// Whether a context is the root, which actions leave out.
fn is_root(context: &ContextId) -> bool {
    *context == ROOT
}

impl UiAction {
    /// Whether the session ignores it unless it is for the graph shown (the
    /// `graph_version` of its [`ActionRequest`] is the latest one's): a reload may
    /// have put another node where the UI means one.
    pub fn is_for_graph(&self) -> bool {
        matches!(
            self,
            Self::SelectRow { .. }
                | Self::Unselect { .. }
                | Self::Annotate { .. }
                | Self::Recompute { .. }
                | Self::ClearResults { .. }
                | Self::Resume { .. }
                | Self::MakeScope { .. }
                | Self::UseScopes { .. }
        )
    }

    /// Whether it makes, drops or acts in a context other than the root: such
    /// actions have to reach the session in the order they are sent, as one may
    /// need the context another made.
    pub fn in_context(&self) -> bool {
        match self {
            Self::SetContext { .. }
            | Self::DropContext { .. }
            | Self::UnsetParameter { .. }
            | Self::CreateScope { .. }
            | Self::MakeScope { .. }
            | Self::UseScopes { .. }
            | Self::RenameScope { .. }
            | Self::MoveScope { .. }
            | Self::DeleteScope { .. }
            | Self::SetDebug { .. } => true,
            Self::SetParameter { context, .. }
            | Self::SelectRow { context, .. }
            | Self::Unselect { context, .. }
            | Self::Annotate { context, .. }
            | Self::Recompute { context, .. }
            | Self::Resume { context, .. }
            | Self::Confirm { context, .. }
            | Self::Demand { context, .. } => !is_root(context),
            _ => false,
        }
    }

    /// Whether the web server answers it with a snapshot; else with nothing.
    pub fn answers_with_snapshot(&self) -> bool {
        !matches!(
            self,
            Self::ReloadIfChanged | Self::CheckChanges | Self::ClearLogs | Self::ClearRuns
        )
    }
}

/// An action as a frontend sends it to the session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionRequest {
    /// Of the latest snapshot the backend handed to the app.
    pub graph_version: u64,
    /// Which UI it is, as [`crate::Demand::client`] tells them apart; 0 for the
    /// native app, the only one of its session.
    #[serde(default)]
    pub client: u64,
    pub action: UiAction,
}

/// What the UI asks for. Every query is answered exactly once, with the
/// [`UiReply`] of its own kind.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "query", rename_all = "snake_case")]
pub enum UiQuery {
    /// Rows of a data frame. Every request must be answered.
    Page(PageQuery),
    /// An image of a result. Binary reply.
    Image(ImageQuery),
    /// What was done with an interactive plot, answered with how it looks. Binary
    /// reply, gzipped when the client accepts it.
    Frame(InteractQuery),
    /// Part of a structured result.
    Value(ValueQuery),
    /// A plugin of the worker of the file shown. Binary reply.
    Plugin(PluginQuery),
    /// A plugin of the workers of all files the session keeps, shown or not.
    PluginAll(PluginAllQuery),
    /// How much memory is used. Like the others it is answered, but the app
    /// asks every second and nothing is to be drawn more often for the answer.
    Stats,
    /// What a directory below the root contains.
    Dir(DirQuery),
    /// Which Python files there are below the root. Slow.
    Search(SearchQuery),
    /// The docstring of a file below the root. Slow.
    Doc(DocQuery),
    /// What there is to pick paths from in a directory; outside the root only
    /// where that may be changed. Slow.
    Paths(PathQuery),
    /// What the database of results of the file shown has, after deleting,
    /// archiving or migrating a table if asked to; that only where the root may
    /// be changed. Slow.
    Database(DatabaseQuery),
    /// The notes of the file shown (see [`crate::journal`]), after a change
    /// of them if it has one.
    Journal(JournalQuery),
    /// What the engine, the messages to the workers and the threads of the
    /// workers are doing, as text: for when something does not finish. It
    /// waits a while for workers which do not answer.
    Diagnose,
}

/// The answer to a [`UiQuery`].
#[derive(Clone, Debug, PartialEq)]
pub enum UiReply {
    Page(Page),
    Image(ImageData),
    Frame(FrameData),
    Value(ValueData),
    Plugin(PluginData),
    PluginAll(PluginAllData),
    Stats(Stats),
    Dir(Listing),
    Search(Search),
    Doc(FileDoc),
    Paths(PathListing),
    Database(DatabaseReply),
    Journal(JournalReply),
    Diagnose(String),
}

fn from_json<A: serde::de::DeserializeOwned>(text: &str) -> Result<A, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

impl UiQuery {
    /// The reply saying that it failed, and why.
    pub fn fail(self, error: String) -> UiReply {
        match self {
            Self::Page(query) => UiReply::Page(Page {
                query,
                rows: Err(error),
                marked: None,
                outdated: Vec::new(),
            }),
            Self::Image(query) => UiReply::Image(ImageData {
                query,
                content: Err(error),
            }),
            Self::Frame(query) => UiReply::Frame(FrameData::new(&query, Err(error))),
            Self::Value(query) => UiReply::Value(ValueData {
                query,
                page: Err(error),
            }),
            Self::Plugin(query) => UiReply::Plugin(PluginData {
                query,
                reply: PluginReply::failed(error),
            }),
            Self::PluginAll(query) => UiReply::PluginAll(PluginAllData {
                query,
                content: Err(error),
            }),
            // The part the server would have told is unknown.
            Self::Stats => UiReply::Stats(Stats::default()),
            Self::Dir(query) => UiReply::Dir(Listing {
                query,
                entries: Err(error),
            }),
            Self::Search(query) => UiReply::Search(Search {
                query,
                found: Err(error),
            }),
            // Having none is what it says, with or without an error.
            Self::Doc(query) => UiReply::Doc(FileDoc { query, doc: None }),
            Self::Paths(query) => UiReply::Paths(PathListing {
                path: query.dir.clone(),
                parent: None,
                top: None,
                prefix: String::new(),
                entries: Err(error),
                incomplete: false,
                query,
            }),
            Self::Diagnose => UiReply::Diagnose(error),
            Self::Journal(query) => UiReply::Journal(JournalReply {
                changed: query.change.map(|_| Err(error.clone())),
                notes: Err(error),
            }),
            Self::Database(query) => UiReply::Database(DatabaseReply {
                outcome: query.change.is_some().then(|| Err(error.clone())),
                inventory: Err(error),
                query,
            }),
        }
    }

    /// Whether answering may take long, as it reads many files: it is not to be
    /// done on the thread asking.
    pub fn slow(&self) -> bool {
        matches!(
            self,
            Self::Search(_) | Self::Doc(_) | Self::Paths(_)
                | Self::Database(_)
                | Self::Journal(_)
                | Self::Diagnose
        )
    }

    /// Whether the answer travels as bytes (the length of a header, the header and
    /// the data) rather than as JSON.
    pub fn binary(&self) -> bool {
        matches!(self, Self::Image(_) | Self::Frame(_) | Self::Plugin(_))
    }

    /// The run it is about, which a browser's own runs
    /// ([`crate::is_browser_run`]) are answered by the browser.
    pub fn run(&self) -> Option<u64> {
        match self {
            Self::Page(q) => Some(q.run),
            Self::Image(q) => Some(q.run),
            Self::Frame(q) => Some(q.run),
            Self::Value(q) => Some(q.run),
            _ => None,
        }
    }

    /// Reads the JSON a server answers with, unless the query is [`Self::binary`].
    pub fn decode_json(self, text: &str) -> Result<UiReply, String> {
        Ok(match self {
            Self::Page(_) => UiReply::Page(from_json(text)?),
            Self::Value(_) => UiReply::Value(from_json(text)?),
            Self::PluginAll(_) => UiReply::PluginAll(from_json(text)?),
            Self::Stats => UiReply::Stats(from_json(text)?),
            Self::Dir(_) => UiReply::Dir(from_json(text)?),
            Self::Search(_) => UiReply::Search(from_json(text)?),
            Self::Doc(_) => UiReply::Doc(from_json(text)?),
            Self::Paths(_) => UiReply::Paths(from_json(text)?),
            Self::Database(_) => UiReply::Database(from_json(text)?),
            Self::Journal(_) => UiReply::Journal(from_json(text)?),
            Self::Diagnose => UiReply::Diagnose(from_json(text)?),
            Self::Image(_) | Self::Frame(_) | Self::Plugin(_) => {
                return Err("the answer should be binary".into());
            }
        })
    }

    /// Reads the answer of a [`Self::binary`] query, given the header and the data
    /// after it.
    pub fn decode_parts(self, header: &[u8], data: Vec<u8>) -> Result<UiReply, String> {
        match self {
            Self::Image(_) => ImageData::from_parts(header, data).map(UiReply::Image),
            Self::Frame(_) => FrameData::from_parts(header, data).map(UiReply::Frame),
            Self::Plugin(query) => PluginReply::from_parts(header, data)
                .map(|reply| UiReply::Plugin(PluginData { query, reply })),
            _ => Err("the answer should be JSON".into()),
        }
    }
}

impl UiReply {
    /// The body of the answer to `POST /query`, and whether it is binary (see
    /// [`UiQuery::binary`]).
    pub fn into_body(self) -> (bool, Vec<u8>) {
        fn json<A: Serialize>(value: &A) -> (bool, Vec<u8>) {
            (
                false,
                serde_json::to_vec(value).expect("answers are always serializable"),
            )
        }
        match self {
            Self::Page(page) => json(&page),
            Self::Image(image) => (true, image.into_bytes()),
            Self::Frame(frame) => (true, frame.into_bytes()),
            Self::Value(value) => json(&value),
            Self::Plugin(data) => (true, data.reply.into_bytes()),
            Self::PluginAll(data) => json(&data),
            Self::Stats(stats) => json(&stats),
            Self::Dir(listing) => json(&listing),
            Self::Search(search) => json(&search),
            Self::Doc(doc) => json(&doc),
            Self::Paths(paths) => json(&paths),
            Self::Database(database) => json(&database),
            Self::Journal(journal) => json(&journal),
            Self::Diagnose(report) => json(&report),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page_query() -> PageQuery {
        PageQuery {
            run: 3,
            path: vec![1],
            stored: None,
            sort: None,
            offset: 0,
            limit: 10,
            mark: None,
        }
    }

    fn image_query() -> ImageQuery {
        ImageQuery {
            run: 4,
            path: Vec::new(),
            index: 0,
            plot: None,
            overlay: false,
            file: None,
        }
    }

    fn frame_query() -> InteractQuery {
        InteractQuery {
            run: 5,
            path: Vec::new(),
            serial: 9,
            width: 4,
            height: 2,
            dpi_percent: 100,
            full: false,
            layout: Default::default(),
            aspect: Default::default(),
            events: Vec::new(),
            held: serde_json::Value::Null,
            context: ROOT,
        }
    }

    fn plugin_query() -> PluginQuery {
        PluginQuery {
            plugin: "example".into(),
            op: "query".into(),
            payload: json!({"a": 1}),
        }
    }

    fn all_queries() -> Vec<UiQuery> {
        vec![
            UiQuery::Page(page_query()),
            UiQuery::Image(image_query()),
            UiQuery::Frame(frame_query()),
            UiQuery::Value(ValueQuery {
                run: 6,
                path: vec![0, 1],
                offset: 2,
            }),
            UiQuery::Plugin(plugin_query()),
            UiQuery::PluginAll(PluginAllQuery {
                plugin: "example".into(),
                op: "query-all".into(),
                payload: json!(null),
                target: Some(("a.py".into(), json!([1]))),
            }),
            UiQuery::Stats,
            UiQuery::Dir(DirQuery { dir: "a/b".into() }),
            UiQuery::Search(SearchQuery {
                request: 1,
                nodes_only: true,
            }),
            UiQuery::Doc(DocQuery {
                file: "a.py".into(),
            }),
            UiQuery::Paths(PathQuery {
                dir: String::new(),
                hidden: false,
            }),
            UiQuery::Database(DatabaseQuery::default()),
            UiQuery::Journal(JournalQuery::default()),
            UiQuery::Journal(JournalQuery {
                change: Some(crate::journal::JournalChange::Delete { id: 1 }),
            }),
            UiQuery::Database(DatabaseQuery {
                change: Some(crate::database::TableChange {
                    action: crate::database::TableAction::Drop,
                    table: "a.py@f@1".into(),
                }),
            }),
        ]
    }

    #[test]
    fn queries_have_tags_and_survive_json() {
        let json = serde_json::to_value(UiQuery::Page(page_query())).unwrap();
        assert_eq!(json["query"], "page");
        assert_eq!(json["run"], 3);
        assert_eq!(
            serde_json::to_value(UiQuery::Stats).unwrap(),
            json!({"query": "stats"})
        );
        for query in all_queries() {
            let text = serde_json::to_string(&query).unwrap();
            assert_eq!(
                serde_json::from_str::<UiQuery>(&text).unwrap(),
                query,
                "{text}"
            );
        }
    }

    #[test]
    fn actions_have_tags_and_survive_json() {
        let request = ActionRequest {
            graph_version: 2,
            client: 7,
            action: UiAction::SetParameter {
                key: ParamKey::Implicit {
                    node: NodeId(1),
                    input: 0,
                },
                text: Some("5".into()),
                context: ROOT,
            },
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["action"]["action"], "set_parameter");
        assert_eq!(json["action"]["text"], "5");
        // The root is left out.
        assert!(json["action"].get("context").is_none());
        assert_eq!(json["graph_version"], 2);
        for action in [
            UiAction::Reload,
            UiAction::ReloadIfChanged,
            UiAction::CheckChanges,
            UiAction::Restore(Restore::default()),
            UiAction::ResetParameters,
            UiAction::Recompute {
                node: NodeId(3),
                context: ROOT,
            },
            UiAction::Recompute {
                node: NodeId(3),
                context: 2,
            },
            UiAction::ClearResults { node: NodeId(3) },
            UiAction::Resume {
                node: NodeId(3),
                context: 2,
            },
            UiAction::Cancel { run: 4 },
            UiAction::Confirm { run: 5, context: 2 },
            UiAction::Demand {
                graph_version: 1,
                nodes: ["a".to_owned()].into(),
                visible: ["a".to_owned()].into(),
                context: ROOT,
            },
            UiAction::Demand {
                graph_version: 1,
                nodes: ["a".to_owned()].into(),
                visible: BTreeSet::new(),
                context: 3,
            },
            UiAction::SetParameter {
                key: ParamKey::Implicit {
                    node: NodeId(1),
                    input: 0,
                },
                text: None,
                context: 4,
            },
            UiAction::UnsetParameter {
                key: ParamKey::Implicit {
                    node: NodeId(1),
                    input: 0,
                },
                context: 4,
            },
            UiAction::SelectRow {
                row: RowQuery {
                    table: TableRef {
                        node: NodeId(2),
                        path: vec![1],
                        stored: false,
                    },
                    run: 7,
                    sort: None,
                    position: 3,
                },
                context: 5,
            },
            UiAction::SetContext {
                id: 2,
                parent: 1,
                values: vec![(
                    ParamKey::Implicit {
                        node: NodeId(1),
                        input: 0,
                    },
                    Some("2".into()),
                )],
            },
            UiAction::DropContext { id: 2 },
            UiAction::CreateScope {
                parent: Some(0),
                name: "tuning".into(),
            },
            UiAction::CreateScope {
                parent: None,
                name: "Sweep".into(),
            },
            UiAction::RenameScope {
                id: 1,
                name: "fine".into(),
            },
            UiAction::MoveScope {
                id: 1,
                parent: None,
            },
            UiAction::DeleteScope { id: 1 },
            UiAction::SetDebug {
                scope: 1,
                node: "solve".into(),
                on: true,
            },
            UiAction::SaveJob {
                job: crate::job::Job {
                    id: 3,
                    targets: vec!["f".into()],
                    axes: vec![crate::job::Axis {
                        label: "p".into(),
                        ty: "int".into(),
                        values: crate::job::Values::Range {
                            start: "0".into(),
                            stop: "4".into(),
                            step: "2".into(),
                        },
                    }],
                    automatic: true,
                    exports: vec![crate::job::Export {
                        node: "f".into(),
                        path: "out/{node}.png".into(),
                        plot: None,
                    }],
                    base: Some("results".into()),
                    ..Default::default()
                },
                freeze: Some(2),
            },
            UiAction::DeleteJob { id: 3 },
            UiAction::StartJob {
                job: crate::job::Job {
                    confirmed: vec!["g".into()],
                    parallel: 2,
                    ..Default::default()
                },
                freeze: None,
            },
            UiAction::RunJob { id: 1 },
            UiAction::PauseJob { id: 1 },
            UiAction::ResumeJob { id: 1 },
            UiAction::CancelJob { id: 1 },
            UiAction::ConfirmExports { job: 1, paths: None },
            UiAction::DiscardExports {
                job: 1,
                paths: Some(vec!["a/b.png".into()]),
            },
            UiAction::SetTheme { dark: true },
            UiAction::SetMaxRuns { n: 4 },
            UiAction::SetPyodide {
                mode: PyodideMode::Two,
            },
            UiAction::OpenFile {
                file: "a.py".into(),
            },
            UiAction::ChangeRoot {
                root: "/tmp".into(),
            },
            UiAction::Shutdown {
                file: "a.py".into(),
            },
            UiAction::ClearLogs,
            UiAction::ClearRuns,
        ] {
            let request = ActionRequest {
                graph_version: 1,
                client: 0,
                action,
            };
            let text = serde_json::to_string(&request).unwrap();
            assert_eq!(
                serde_json::from_str::<ActionRequest>(&text).unwrap(),
                request,
                "{text}"
            );
        }
    }

    #[test]
    fn actions_about_contexts_other_than_the_root_are_told_apart() {
        let in_context = [
            UiAction::SetContext {
                id: 1,
                parent: ROOT,
                values: Vec::new(),
            },
            UiAction::DropContext { id: 1 },
            UiAction::DeleteScope { id: 1 },
            UiAction::SetDebug {
                scope: 1,
                node: "solve".into(),
                on: false,
            },
            UiAction::Recompute {
                node: NodeId(0),
                context: 1,
            },
            UiAction::Demand {
                graph_version: 0,
                nodes: BTreeSet::new(),
                visible: BTreeSet::new(),
                context: 2,
            },
        ];
        assert!(in_context.iter().all(UiAction::in_context));
        let of_the_root = [
            UiAction::Recompute {
                node: NodeId(0),
                context: ROOT,
            },
            UiAction::Reload,
            UiAction::ClearResults { node: NodeId(0) },
        ];
        assert!(!of_the_root.iter().any(UiAction::in_context));
        // A frame of a plot in the root says nothing about contexts.
        let json = serde_json::to_value(frame_query()).unwrap();
        assert!(json.get("context").is_none());
    }

    #[test]
    fn actions_of_clients_which_know_no_contexts_are_for_the_root() {
        let key = json!({"kind": "implicit", "node": 1, "input": 0});
        let old = json!({"action": "set_parameter", "key": key, "text": "5"});
        assert_eq!(
            serde_json::from_value::<UiAction>(old).unwrap(),
            UiAction::SetParameter {
                key: ParamKey::Implicit {
                    node: NodeId(1),
                    input: 0,
                },
                text: Some("5".into()),
                context: ROOT,
            }
        );
        let table = json!({"node": 2, "path": [], "stored": false});
        let old = json!({"action": "select_row", "table": table, "run": 7, "position": 3});
        match serde_json::from_value::<UiAction>(old).unwrap() {
            UiAction::SelectRow { row, context } => {
                assert_eq!(
                    (row.run, row.position, row.sort, context),
                    (7, 3, None, ROOT)
                );
            }
            other => panic!("{other:?}"),
        }
        let old = json!({"action": "demand", "graph_version": 1, "nodes": ["a"], "debug": []});
        assert!(matches!(
            serde_json::from_value::<UiAction>(old).unwrap(),
            UiAction::Demand { context: ROOT, .. }
        ));
        let old = json!({"action": "confirm", "run": 5});
        assert_eq!(
            serde_json::from_value::<UiAction>(old).unwrap(),
            UiAction::Confirm {
                run: 5,
                context: ROOT
            }
        );
    }

    #[test]
    fn actions_say_what_they_need() {
        assert!(
            UiAction::Recompute {
                node: NodeId(0),
                context: ROOT
            }
            .is_for_graph()
        );
        assert!(!UiAction::Cancel { run: 0 }.is_for_graph());
        assert!(
            !UiAction::SetParameter {
                key: ParamKey::Implicit {
                    node: NodeId(1),
                    input: 0,
                },
                text: None,
                context: ROOT,
            }
            .is_for_graph()
        );
        assert!(UiAction::Reload.answers_with_snapshot());
        assert!(!UiAction::CheckChanges.answers_with_snapshot());
        assert!(!UiAction::ClearLogs.answers_with_snapshot());
    }

    /// A reply of the kind a query asks for, with its content.
    fn reply_to(query: &UiQuery) -> UiReply {
        match query.clone() {
            UiQuery::Page(query) => UiReply::Page(Page {
                query,
                rows: Ok(vec![vec![Some("1".into()), None]]),
                marked: Some(0),
                outdated: Vec::new(),
            }),
            UiQuery::Image(query) => UiReply::Image(ImageData {
                query,
                content: Err("no".into()),
            }),
            UiQuery::Frame(query) => UiReply::Frame(FrameData::new(&query, Err("no".into()))),
            UiQuery::Value(query) => UiReply::Value(ValueData {
                query,
                page: Err("no".into()),
            }),
            UiQuery::Plugin(query) => UiReply::Plugin(PluginData {
                query,
                reply: PluginReply {
                    content: Ok(json!({"a": 1})),
                    data: vec![1, 2, 3],
                },
            }),
            UiQuery::Stats => UiReply::Stats(Stats {
                app: Some(5),
                ..Stats::default()
            }),
            UiQuery::Journal(_) => UiReply::Journal(JournalReply {
                notes: Ok(Vec::new()),
                changed: None,
            }),
            UiQuery::Database(query) => UiReply::Database(DatabaseReply {
                query,
                inventory: Ok(crate::database::Inventory {
                    path: "/db.sqlite3".into(),
                    bytes: 4096,
                    may_change: true,
                    ..Default::default()
                }),
                outcome: Some(Ok("deleted".into())),
            }),
            other => other.fail("no".into()),
        }
    }

    /// What a client does with a body: its header and data if it is binary.
    fn parts(bytes: &[u8]) -> (&[u8], Vec<u8>) {
        let length = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        (&bytes[4..4 + length], bytes[4 + length..].to_vec())
    }

    #[test]
    fn replies_survive_the_body() {
        for query in all_queries() {
            let reply = reply_to(&query);
            let (binary, body) = reply.clone().into_body();
            assert_eq!(binary, query.binary(), "{query:?}");
            let decoded = if binary {
                let (header, data) = parts(&body);
                query.decode_parts(header, data)
            } else {
                query.decode_json(std::str::from_utf8(&body).unwrap())
            };
            assert_eq!(decoded, Ok(reply));
        }
    }

    #[test]
    fn decoding_the_wrong_way_fails() {
        assert!(UiQuery::Image(image_query()).decode_json("{}").is_err());
        assert!(UiQuery::Stats.decode_parts(&[], Vec::new()).is_err());
    }

    #[test]
    fn failing_gives_the_reply_of_the_query() {
        match UiQuery::Page(page_query()).fail("boom".into()) {
            UiReply::Page(page) => assert_eq!(page.rows, Err("boom".into())),
            other => panic!("{other:?}"),
        }
        match UiQuery::Doc(DocQuery {
            file: "a.py".into(),
        })
        .fail("boom".into())
        {
            UiReply::Doc(doc) => assert_eq!(doc.doc, None),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            UiQuery::Stats.fail("boom".into()),
            UiReply::Stats(Stats::default())
        );
    }

    #[test]
    fn runs_are_those_of_data_queries() {
        assert_eq!(UiQuery::Page(page_query()).run(), Some(3));
        assert_eq!(UiQuery::Frame(frame_query()).run(), Some(5));
        assert_eq!(UiQuery::Plugin(plugin_query()).run(), None);
        assert!(
            UiQuery::Doc(DocQuery {
                file: String::new()
            })
            .slow()
        );
        assert!(!UiQuery::Stats.slow());
    }
}
