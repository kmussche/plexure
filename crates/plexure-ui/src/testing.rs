//! Support for tests of the app: a session without a worker (the test plays that
//! part), and a harness. Used by the tests of this crate and by those of plugins
//! (feature `testing`).

use crate::*;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use plexure_core::GraphBuilder;
use plexure_core::ScopeTree;
use plexure_core::RunRecord;
use plexure_core::protocol::Request;
use plexure_core::{AxesArea, Frame, FrameData, InteractQuery, PlotEvent, ToolMode};
use plexure_core::{
    Binding, Column, Engine, Input, ParamId, PickedRow, Restore, RowQuery, TableInfo,
};
use plexure_core::{DirQuery, DocQuery, Entry, FileDoc, Found, Listing, Search, SearchQuery};
use plexure_core::{Dtype, ImageContent, ImageData, ImageInfo, ImageQuery, Pixels, Shape};
use plexure_core::{Item, ValueData, ValuePage, ValueQuery};
use plexure_core::{Page, PageQuery};
use plexure_core::{PathListing, PathQuery};
use plexure_core::{PlotBackend, PlotRender, PyodideMode};
use plexure_core::{UiAction, UiQuery, UiReply};
use std::cell::RefCell;
use std::rc::Rc;

pub fn input(name: &str, ty: &str, binding: Binding) -> Input {
    Input {
        name: name.into(),
        ty: ty.into(),
        binding,
        default: None,
        choices: None,
        transform: None,
        overrides: Vec::new(),
    }
}

/// compute; answer(compute); bar(scale, y); odd(items: list) -> dict
pub fn sample() -> Graph {
    let mut g = GraphBuilder::new();
    let compute = g
        .add_node(
            "compute",
            Some("Some very complex computation".into()),
            vec![],
            "int",
        )
        .unwrap();
    g.add_node(
        "answer",
        None,
        vec![input("value", "int", Binding::Node { node: compute })],
        "str",
    )
    .unwrap();
    let p = g.add_parameter("float", Some("scale".into()));
    g.add_node(
        "bar",
        None,
        vec![
            input("x", "float", Binding::Parameter { parameter: p }),
            input("y", "str", Binding::Implicit),
        ],
        "float",
    )
    .unwrap();
    g.add_node(
        "odd",
        None,
        vec![input("items", "list", Binding::Implicit)],
        "dict",
    )
    .unwrap();
    g.build().unwrap()
}

pub const SCALE: ParamKey = ParamKey::Explicit {
    parameter: ParamId(0),
};

/// A session without a worker: the test plays that part.
#[derive(Clone, Default)]
pub struct Mock(pub Rc<RefCell<MockState>>);

impl MockState {
    /// Gives the engine another graph, as the session does: the scopes (those
    /// there were, else `Default`) and the contexts of the app are made again
    /// for it.
    pub fn set_graph(&mut self, graph: Graph) {
        self.scopes.ensure_default();
        self.engine.set_main(self.scopes.main_context());
        let kept = self.contexts.keep(&self.engine);
        self.scopes.pull(&self.engine);
        self.engine.set_graph(graph);
        self.scopes.replace_disallowed(&self.engine);
        self.apply_scopes();
        self.contexts.set_again(&mut self.engine, kept);
    }

    /// Makes the contexts of the engine what the tree of scopes says.
    pub fn apply_scopes(&mut self) {
        // What was entered since the last time is in the engine.
        self.scopes.pull(&self.engine);
        self.scopes.apply(&mut self.engine);
        self.copy_defaults();
        self.contexts.set_main(self.engine.main());
        let contexts = self.scopes.scopes().into_iter().map(|s| ScopeTree::context(s.id));
        self.contexts.set_scope_contexts(contexts.collect::<Vec<_>>());
        self.scopes.apply_debug(&mut self.engine);
    }

    /// What a session does before it tells of the scopes.
    fn copy_defaults(&mut self) {
        if self.scopes.copy_defaults(&mut self.engine) {
            self.scopes.pull(&self.engine);
        }
    }

    /// `job` with the values of context `freeze` fixed, as a session does.
    fn frozen(&self, mut job: plexure_core::Job, freeze: Option<plexure_core::ContextId>) -> plexure_core::Job {
        if let Some(context) = freeze.and_then(|c| self.contexts.engine_id(0, c))
            && let Ok(axes) = plexure_core::job::freeze(&self.engine, context, &job.targets)
        {
            job.axes = axes;
        }
        job
    }
}

#[derive(Default)]
pub struct MockState {
    /// How many reports of diagnostics were asked for, and those not yet
    /// delivered.
    pub diagnoses_asked: usize,
    /// The tables put on the clipboard, as HTML and text, and how many of them
    /// were answered.
    pub copied_tables: Vec<(String, String)>,
    pub copies_answered: usize,
    /// How many rows the data frames have, instead of [`ROWS`].
    pub table_rows: Option<u64>,
    /// Why the next one is refused.
    pub clipboard_refuses: Option<String>,
    pub diagnoses: Vec<String>,
    pub paths: Vec<PathListing>,
    pub engine: Engine,
    /// The contexts the app made, as a session keeps those of a client.
    pub contexts: plexure_core::ClientContexts,
    /// The scopes, as a session keeps them: `Default` and what the app made.
    pub scopes: ScopeTree,
    /// The jobs, as a session keeps them.
    pub jobs: plexure_core::Jobs,
    /// The runs which ended, not yet told.
    pub runs: Vec<RunRecord>,
    pub awaiting_restore: bool,
    /// As [`Snapshot::changed`].
    pub file_changed: bool,
    /// What the backend was last told a changed file is to do.
    pub watching: OnChange,
    pub restores: Vec<Restore>,
    /// As in snapshots.
    pub dark: Option<bool>,
    /// The themes chosen.
    pub themes: Vec<bool>,
    /// The answer to asking about memory, and how often that was done.
    pub stats: plexure_core::Stats,
    pub stats_asked: usize,
    pub stats_due: bool,
    pub calls: Vec<String>,
    /// As in snapshots.
    pub database: Option<String>,
    pub data_storage: Option<String>,
    pub changed: bool,
    pub error: Option<String>,
    pub queries: Vec<PageQuery>,
    pub pages: Vec<Page>,
    /// The text of a cell by column and row, instead of `c<column> r<row>`.
    pub cells: Option<fn(usize, u64) -> String>,
    /// Requests of interactive plots, and the answers not taken yet.
    pub frame_queries: Vec<InteractQuery>,
    /// Frames say the plot lays itself out (plotnine).
    pub own_layout: bool,
    pub frames: Vec<FrameData>,
    pub hold_frames: bool,
    pub tool: ToolMode,
    pub frame_error: Option<String>,
    pub timer_ms: Option<u32>,
    /// Answer frames with what a plugin draws, instead of a picture: its JSON and
    /// the bytes which come along.
    pub drawn_frame: Option<(serde_json::Value, Vec<u8>)>,
    pub history: (bool, bool),
    pub image_queries: Vec<ImageQuery>,
    pub annotations:
        std::collections::BTreeMap<plexure_core::NodeId, plexure_core::NodeAnnotations>,
    pub edits: Vec<plexure_core::Edit>,
    pub images: Vec<ImageData>,
    /// The size of the images, if not 4 × 2.
    pub image_size: Option<(u32, u32)>,
    /// As in snapshots.
    pub root: Option<String>,
    pub file: Option<String>,
    pub graph_file: Option<String>,
    /// Browsing is confined to this folder, as for who may not change the root.
    pub confined: Option<String>,
    /// As in snapshots.
    pub can_change_root: bool,
    pub sessions: Vec<plexure_core::OpenSession>,
    /// As in snapshots.
    pub pyodide: Option<PyodideMode>,
    /// As in snapshots; 0 until a UI chooses.
    pub max_runs: usize,
    pub max_runs_fixed: bool,
    /// What the app said is in view and in front, by context, the latest last.
    pub demands: Vec<(plexure_core::ContextId, Vec<String>, Vec<String>)>,
    /// Whether it is a web UI.
    pub in_browser: bool,
    /// As [`Backend::offline`].
    pub offline: bool,
    /// Not yet handed to the app.
    pub logs: Vec<LogUpdate>,
    /// The directories there are.
    pub dirs: std::collections::HashMap<String, Vec<Entry>>,
    pub listings: Vec<Listing>,
    /// The docstrings of files, and the answers not yet handed to the app.
    pub file_docs: std::collections::BTreeMap<String, String>,
    pub doc_answers: Vec<FileDoc>,
    pub docs_asked: Vec<String>,
    /// The files with nodes there are.
    pub node_files: Vec<String>,
    /// All Python files there are.
    pub all_files: Vec<String>,
    pub modules: Vec<Search>,
    pub value_queries: Vec<ValueQuery>,
    pub values: Vec<ValueData>,
    /// What plugins were asked, with the answers not yet taken; `plugin_handler`
    /// makes them.
    pub plugin_queries: Vec<plexure_core::PluginQuery>,
    pub plugin_answers: Vec<plexure_core::PluginData>,
    pub plugin_handler: Option<PluginHandler>,
    pub plugin_all_queries: Vec<plexure_core::PluginAllQuery>,
    pub plugin_all_answers: Vec<plexure_core::PluginAllData>,
    pub plugin_all_handler: Option<PluginAllHandler>,
    /// What the database has, what it was asked and the answers not yet taken.
    /// Deleting a table removes it.
    pub inventory: plexure_core::database::Inventory,
    pub database_queries: Vec<plexure_core::database::DatabaseQuery>,
    pub database_answers: Vec<plexure_core::database::DatabaseReply>,
    /// The notes of the journal, the newest first, and the answers not yet
    /// taken. A new note gets the next id and, as the time, `id` hours.
    pub notes: Vec<plexure_core::journal::Note>,
    pub last_note: u64,
    pub journal_answers: Vec<plexure_core::journal::JournalReply>,
}

/// Answers what a plugin is asked, with what the state is.
pub type PluginHandler =
    Rc<dyn Fn(&plexure_core::PluginQuery, &MockState) -> plexure_core::PluginReply>;
pub type PluginAllHandler = Rc<
    dyn Fn(
        &plexure_core::PluginAllQuery,
        &MockState,
    ) -> Result<Vec<plexure_core::FileReply>, String>,
>;

impl Mock {
    pub fn new(graph: Graph) -> Self {
        let mock = Self::default();
        mock.0.borrow_mut().set_graph(graph);
        mock
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.0.borrow();
        Snapshot {
            graph: state.engine.graph().clone(),
            params: state.engine.params(),
            nodes: state.engine.node_states().to_vec(),
            cached: state.engine.cached(),
            unwatched: state.engine.unwatched_files(),
            flushes: state.engine.flushes().clone(),
            disabled_nodes: state.engine.disabled_nodes().clone(),
            displays: state.engine.displays(),
            selected: state.engine.selected().to_vec(),
            annotations: state.annotations.clone(),
            storing: plexure_core::Storing {
                database: state.database.clone(),
                data_storage: state.data_storage.clone(),
                disabled: state.engine.disabled(),
                resettable: state.engine.resettable(),
                warnings: state.engine.warnings().clone(),
                tables: state.engine.stored_tables().clone(),
                digests: state.engine.digests().clone(),
            },
            error: state.error.clone(),
            changed: state.file_changed,
            root: state.root.clone(),
            can_change_root: state.can_change_root,
            sessions: state.sessions.clone(),
            pyodide: state.pyodide,
            max_runs: state.max_runs,
            max_runs_fixed: state.max_runs_fixed,
            queued: state.engine.queued(),
            upcoming: {
                let calls = state.engine.upcoming().into_iter();
                calls.map(|(_, call)| call).collect()
            },
            confirmations: {
                let main = state.engine.main();
                let calls = state.engine.confirmations().into_iter();
                calls
                    .filter_map(|mut call| {
                        call.context = match call.context {
                            context if context == main => 0,
                            context => state.contexts.client_id(0, context)?,
                        };
                        Some(call)
                    })
                    .collect()
            },
            file: state.file.clone(),
            graph_file: state.graph_file.clone(),
            awaiting_restore: state.awaiting_restore,
            dark: state.dark,
            running: state
                .engine
                .active()
                .map(|a| plexure_core::Run {
                    id: a.run,
                    node: a.node,
                    elapsed_secs: 2.0,
                    stale: a.stale,
                    cancellable: state.engine.is_cancellable(a.run),
                    cancelling: a.cancelling,
                    progress: a.progress.map(|p| p.progress(2.0)),
                    params: a.params.clone(),
                    started_ms: 1_709_298_309_000,
                    job: None,
                    context: match state.contexts.client_id(0, a.context) {
                        Some(0) => plexure_core::RunContext::Root,
                        Some(id) => plexure_core::RunContext::Own(id),
                        None => plexure_core::RunContext::Other,
                    },
                    hidden: a.hidden,
                    worker: a.worker,
                    sent_secs: Some(2.0),
                })
                .collect(),
            contexts: {
                let mut contexts = state.contexts.snapshots(&state.engine, 0);
                for context in &mut contexts {
                    context.annotations = state.annotations.clone();
                }
                contexts
            },
            scopes: state.scopes.snapshots(&state.engine),
            jobs: state.jobs.statuses(),
            ..Snapshot::default()
        }
    }

    /// The engine's id of a context of the app, as the session has it.
    fn context(state: &MockState, context: plexure_core::ContextId) -> plexure_core::ContextId {
        state
            .contexts
            .engine_id(0, context)
            .expect("a context the app made")
    }

    pub fn update(&self, change: impl FnOnce(&mut MockState)) {
        let mut state = self.0.borrow_mut();
        change(&mut state);
        state.copy_defaults();
        let ended = state.engine.take_ended().into_iter();
        let records: Vec<RunRecord> = ended
            .map(|ended| RunRecord {
                node: ended.node,
                params: ended.params,
                started_ms: 1_709_301_600_000,
                duration_secs: 1.5,
                outcome: ended.outcome,
                job: None,
                context: match ended.context {
                    0 => plexure_core::RunContext::Root,
                    _ => plexure_core::RunContext::Other,
                },
                hidden: ended.hidden,
                worker: ended.worker,
            })
            .collect();
        state.runs.extend(records);
        state.changed = true;
    }

    /// The run of node `node` that was last requested.
    pub fn run_of(&self, node: usize) -> u64 {
        self.0
            .borrow_mut()
            .engine
            .take_requests()
            .iter()
            .find_map(|r| match r {
                Request::Run { run, node: n, .. } if *n == node => Some(*run),
                _ => None,
            })
            .expect("a run was requested")
    }

    pub fn calls(&self) -> Vec<String> {
        self.0.borrow().calls.clone()
    }
}

impl Mock {
    /// Row `i` of a data frame has `i` in every column.
    fn select_row(&mut self, row: RowQuery, context: plexure_core::ContextId) {
        self.update(|s| {
            s.calls.push(format!("select {}", row.position));
            let context = Self::context(s, context);
            if row.table.stored {
                s.engine.select_stored_in(context, &row);
                return;
            }
            let columns = plexure_core::select::targets(s.engine.graph(), row.table.node);
            let index = match row.sort {
                Some(sort) if sort.descending => ROWS - 1 - row.position,
                _ => row.position,
            };
            let picked = PickedRow {
                row: index,
                values: columns.iter().map(|_| index.into()).collect(),
            };
            s.engine.select_row_in(context, row.table, row.run, picked);
        });
    }

    /// A small file system: the working directory `/work` has `data/` (with
    /// `a.csv` and `notes.txt`) and `b.csv`; `/project` has the folders `a` and
    /// `b` and `main.py`; `~` is `/home/user`. With [`MockState::confined`] only
    /// what is below it is listed, as the server does for who may not change the
    /// root.
    fn browse_paths(&mut self, query: PathQuery) {
        let entry = |name: &str, is_dir| plexure_core::files::Entry {
            name: name.into(),
            is_dir,
        };
        let confined = self.0.borrow().confined.clone();
        let asked = query.dir.trim_end_matches('/').to_owned();
        let dir = match asked.as_str() {
            "" if query.dir.starts_with('/') => "/".to_owned(),
            "" => "/work".to_owned(),
            "~" => "/home/user".to_owned(),
            a if a.starts_with('/') => a.to_owned(),
            a => format!("/work/{a}"),
        };
        // Without `..`.
        let mut parts: Vec<&str> = Vec::new();
        for part in dir.split('/').filter(|p| !p.is_empty() && *p != ".") {
            match part {
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
        let dir = format!("/{}", parts.join("/"));
        let within = |p: &str| {
            confined
                .as_deref()
                .is_none_or(|top| p == top || p.starts_with(&format!("{top}/")))
        };
        let entries = if !within(&dir) {
            Err("it is outside the root folder, where browsing is not allowed".to_owned())
        } else {
            match dir.as_str() {
                "/" => Ok(vec![
                    entry("home", true),
                    entry("project", true),
                    entry("work", true),
                ]),
                "/work" => Ok(vec![entry("data", true), entry("b.csv", false)]),
                "/work/data" => Ok(vec![entry("a.csv", false), entry("notes.txt", false)]),
                "/project" => Ok(vec![
                    entry("a", true),
                    entry("b", true),
                    entry("main.py", false),
                ]),
                "/home" => Ok(vec![entry("user", true)]),
                "/home/user" => Ok(vec![entry("docs", true)]),
                d if d.starts_with("/project/") || d.starts_with("/home/user/") => Ok(vec![]),
                other => Err(format!("cannot list {other}: No such file or directory")),
            }
        };
        let parent = dir
            .rsplit_once('/')
            .map(|(parent, _)| if parent.is_empty() { "/" } else { parent })
            .filter(|p| dir != "/" && within(p))
            .map(str::to_owned);
        let prefix = match dir.strip_prefix("/work") {
            Some("") => String::new(),
            Some(below) if below.starts_with('/') => format!("{}/", &below[1..]),
            _ => format!("{}/", dir.trim_end_matches('/')),
        };
        let listing = PathListing {
            path: dir,
            parent,
            top: confined,
            prefix,
            entries,
            incomplete: false,
            query,
        };
        self.0.borrow_mut().paths.push(listing);
    }

    /// Answers right away: cell `c<column> r<row>`, the row counted from the end
    /// when sorted descending.
    fn answer_page(&mut self, query: PageQuery) {
        let mut state = self.0.borrow_mut();
        state.queries.push(query.clone());
        if query.stored.is_some() {
            let page = state.engine.stored_page(query);
            state.pages.push(page);
            return;
        }
        let rows = state.table_rows.unwrap_or(ROWS);
        let end = (query.offset + u64::from(query.limit)).min(rows);
        let rows = (query.offset..end)
            .map(|i| {
                let i = match query.sort {
                    Some(s) if s.descending => rows - 1 - i,
                    _ => i,
                };
                (0..2)
                    .map(|c| {
                        Some(
                            state
                                .cells
                                .map_or_else(|| format!("c{c} r{i}"), |f| f(c, i)),
                        )
                    })
                    .collect()
            })
            .collect();
        let marked = query.mark.as_ref().and_then(|mark| {
            let row = mark.row?;
            Some(match query.sort {
                Some(s) if s.descending => ROWS - 1 - row,
                _ => row,
            })
        });
        state.pages.push(Page {
            query,
            rows: Ok(rows),
            marked,
            outdated: Vec::new(),
        });
    }

    /// Answers right away, unless told to hold frames back: a picture of the size
    /// asked for, with one navigable area in its middle. The tool mode follows
    /// the toolbar buttons, and the message says how many requests there were.
    fn answer_frame(&mut self, query: InteractQuery) {
        let mut state = self.0.borrow_mut();
        for event in &query.events {
            let toggled = |mode, wanted| {
                if mode == wanted {
                    ToolMode::None
                } else {
                    wanted
                }
            };
            match event {
                PlotEvent::Pan => state.tool = toggled(state.tool, ToolMode::Pan),
                PlotEvent::Zoom => state.tool = toggled(state.tool, ToolMode::Zoom),
                _ => {}
            }
        }
        state.frame_queries.push(query.clone());
        let (width, height) = (query.width, query.height);
        if let Some((content, data)) = state.drawn_frame.clone() {
            let frame = Frame {
                width,
                height,
                drawn: Some(plexure_core::Drawn {
                    bytes: data.len() as u64,
                    content,
                }),
                data,
                ..Frame::default()
            };
            state.frames.push(FrameData::new(&query, Ok(frame)));
            return;
        }
        let frame = Frame {
            set: Vec::new(),
            width,
            height,
            data: vec![255; width as usize * height as usize * 4],
            axes: vec![AxesArea {
                rect: [
                    width as f32 * 0.1,
                    height as f32 * 0.1,
                    width as f32 * 0.9,
                    height as f32 * 0.9,
                ],
                color: [255; 4],
            }],
            mode: state.tool,
            message: format!("request {}", state.frame_queries.len()),
            error: state.frame_error.clone(),
            timer_ms: state.timer_ms,
            back: state.history.0,
            forward: state.history.1,
            drawn: None,
            own_layout: state.own_layout,
        };
        state.frames.push(FrameData::new(&query, Ok(frame)));
    }

    /// Answers right away with a 4 × 2 RGB image; its red values count the pixels,
    /// green is the index in the batch.
    fn answer_image(&mut self, query: ImageQuery) {
        let mut state = self.0.borrow_mut();
        state.image_queries.push(query.clone());
        let index = query.index as u8;
        let data = (0..8).flat_map(|i| [i * 10, index, 255]).collect();
        let (width, height) = match query.plot.and_then(|p| p.size) {
            Some(size) => (size.width, size.height),
            None => state.image_size.unwrap_or((4, 2)),
        };
        // One rectangle for each overlay node, at the left of the image.
        if query.overlay {
            let overlay = vec![Shape::Rectangle {
                x: 0.0,
                y: 0.0,
                w: 2.0,
                h: 1.0,
                label: Some("box".into()),
                color: None,
            }];
            state.images.push(ImageData {
                query,
                content: Ok(ImageContent::Shapes {
                    overlay,
                    texts: Vec::new(),
                }),
            });
            return;
        }
        let content = match query.plot {
            Some(PlotRender {
                backend: PlotBackend::Svg,
                ..
            }) => ImageContent::Svg { svg: SVG.into() },
            plot => ImageContent::Raster(Pixels {
                shapes: Vec::new(),
                texts: Vec::new(),
                dtype: Dtype::Uint8,
                width,
                height,
                channels: 3,
                data: match (plot.and_then(|p| p.size), state.image_size) {
                    (None, None) => data,
                    _ => vec![0; width as usize * height as usize * 3],
                },
            }),
        };
        state.images.push(ImageData {
            query,
            content: Ok(content),
        });
    }

    fn list_dir(&mut self, query: DirQuery) {
        let mut state = self.0.borrow_mut();
        state.calls.push(format!("list {:?}", query.dir));
        let entries = state.dirs.get(&query.dir).cloned();
        state.listings.push(Listing {
            query,
            entries: entries.ok_or_else(|| "no such directory".into()),
        });
    }

    fn answer_file_doc(&mut self, query: DocQuery) {
        let mut state = self.0.borrow_mut();
        state.docs_asked.push(query.file.clone());
        let doc = state.file_docs.get(&query.file).cloned();
        state.doc_answers.push(FileDoc { query, doc });
    }

    fn search_files(&mut self, query: SearchQuery) {
        let mut state = self.0.borrow_mut();
        let (call, files) = if query.nodes_only {
            ("search", &state.node_files)
        } else {
            ("search all", &state.all_files)
        };
        let files = files.clone();
        state.calls.push(call.into());
        let found = Ok(Found {
            files,
            incomplete: false,
        });
        state.modules.push(Search { query, found });
    }

    /// Answers with [`MockState::inventory`], after deleting a table if asked to.
    fn answer_database(&mut self, query: plexure_core::database::DatabaseQuery) {
        use plexure_core::database::{DatabaseReply, TableAction};
        let mut state = self.0.borrow_mut();
        state.database_queries.push(query.clone());
        let outcome = query.change.as_ref().map(|change| match change.action {
            TableAction::Drop => {
                state.inventory.tables.retain(|t| t.name != change.table);
                Ok(format!("deleted `{}`", change.table))
            }
            _ => Err("not here".to_owned()),
        });
        let inventory = Ok(state.inventory.clone());
        state.database_answers.push(DatabaseReply {
            query,
            inventory,
            outcome,
        });
    }

    /// Keeps the notes of the journal as a session does.
    fn answer_journal(&mut self, query: plexure_core::journal::JournalQuery) {
        use plexure_core::journal::{JournalChange, JournalReply, Note};
        let mut state = self.0.borrow_mut();
        let changed = query.change.map(|change| {
            match change {
                JournalChange::Add(note) => {
                    state.last_note += 1;
                    let id = state.last_note;
                    let note = Note {
                        id,
                        created_ms: id as i64 * 3_600_000,
                        ..note
                    };
                    state.notes.insert(0, note);
                }
                JournalChange::Edit { id, text } => {
                    let note = state.notes.iter_mut().find(|n| n.id == id);
                    note.ok_or("the note is not there any more")?.text = text;
                }
                JournalChange::Delete { id } => state.notes.retain(|n| n.id != id),
            }
            Ok(())
        });
        let notes = Ok(state.notes.clone());
        state.journal_answers.push(JournalReply { notes, changed });
    }

    /// Answers right away from the handler of the state.
    fn answer_plugin(&mut self, query: plexure_core::PluginQuery) {
        let mut state = self.0.borrow_mut();
        state.plugin_queries.push(query.clone());
        let reply = match state.plugin_handler.clone() {
            Some(handler) => handler(&query, &state),
            None => plexure_core::PluginReply::failed("no handler"),
        };
        state
            .plugin_answers
            .push(plexure_core::PluginData { query, reply });
    }

    fn answer_plugin_all(&mut self, query: plexure_core::PluginAllQuery) {
        let mut state = self.0.borrow_mut();
        state.plugin_all_queries.push(query.clone());
        let content = match state.plugin_all_handler.clone() {
            Some(handler) => handler(&query, &state),
            None => Err("no handler".into()),
        };
        state
            .plugin_all_answers
            .push(plexure_core::PluginAllData { query, content });
    }

    fn answer_value(&mut self, query: ValueQuery) {
        let mut state = self.0.borrow_mut();
        state.value_queries.push(query.clone());
        let page = structure(&query.path, query.offset);
        state.values.push(ValueData { query, page });
    }
}

impl Backend for Mock {
    fn offline(&self) -> bool {
        self.0.borrow().offline
    }
    fn computes_in_browser(&self) -> bool {
        self.0.borrow().in_browser
    }
    fn copy_table(&mut self, ctx: &Context, html: String, text: String) {
        let mut state = self.0.borrow_mut();
        state.copied_tables.push((html, text));
        ctx.request_repaint();
    }
    fn poll_copied(&mut self, _: &Context) -> Option<Result<(), String>> {
        let mut state = self.0.borrow_mut();
        if state.copied_tables.len() == state.copies_answered {
            return None;
        }
        state.copies_answered += 1;
        Some(match state.clipboard_refuses.take() {
            Some(why) => Err(why),
            None => Ok(()),
        })
    }
    fn watch(&mut self, _: &Context, on_change: OnChange) {
        let mut state = self.0.borrow_mut();
        if state.watching != on_change {
            state.watching = on_change;
            state.calls.push(format!("watch {on_change:?}"));
        }
    }
    fn send(&mut self, _: &Context, action: UiAction) {
        match action {
            UiAction::Reload => self.0.borrow_mut().calls.push("reload".into()),
            // The watcher of a frontend sends these.
            UiAction::ReloadIfChanged | UiAction::CheckChanges => {}
            UiAction::Restore(restore) => self.0.borrow_mut().restores.push(restore),
            UiAction::SetParameter { key, text, context } => self.update(|s| {
                let label = s.engine.graph().parameter_label(key);
                s.calls.push(format!("set {label} {text:?}"));
                let context = Self::context(s, context);
                s.engine.set_parameter_in(context, key, text);
            }),
            UiAction::UnsetParameter { key, context } => self.update(|s| {
                let label = s.engine.graph().parameter_label(key);
                s.calls.push(format!("unset {label} in {context}"));
                let context = Self::context(s, context);
                // A top-level scope has no parent to take it from.
                let scope = s.scopes.scope_of(context).and_then(|id| s.scopes.get(id));
                if scope.is_none_or(|scope| scope.parent.is_some()) {
                    s.engine.unset_parameter(context, key);
                }
            }),
            UiAction::ForgetRecent { key, value } => self.update(|s| {
                s.calls.push(format!("forget {value}"));
                s.engine.forget_recent(key, &value);
            }),
            UiAction::ResetParameters => self.update(|s| {
                s.calls.push("reset".into());
                s.engine.reset_parameters();
            }),
            UiAction::SelectRow { row, context } => self.select_row(row, context),
            UiAction::Unselect { table, context } => self.update(|s| {
                s.calls.push("unselect".into());
                let context = Self::context(s, context);
                s.engine.unselect_in(context, &table);
            }),
            UiAction::Annotate { edit, context } => self.update(|s| {
                s.calls.push(format!("annotate in {context}"));
                s.edits.push(edit);
            }),
            UiAction::Recompute { node, context } => self.update(|s| {
                s.calls.push(format!("recompute {}", node.0));
                let context = Self::context(s, context);
                s.engine.recompute_in(context, node);
            }),
            UiAction::SetDisabled { node, disabled } => self.update(|s| {
                let word = if disabled { "disable" } else { "enable" };
                s.calls.push(format!("{word} {node}"));
                let mut names = s.engine.disabled_nodes().clone();
                match disabled {
                    true => names.insert(node),
                    false => names.remove(&node),
                };
                s.engine.set_disabled_nodes(names);
            }),
            UiAction::ClearResults { node } => self.update(|s| {
                s.calls.push(format!("clear {}", node.0));
                s.engine.clear_results(node);
            }),
            UiAction::Resume { node, context } => self.update(|s| {
                let context = Self::context(s, context);
                s.engine.resume_in(context, node);
            }),
            UiAction::Cancel { run } => self.update(|s| s.engine.cancel(run)),
            UiAction::Confirm { run, context } => self.update(|s| {
                let context = Self::context(s, context);
                s.engine.confirm_in(context, run);
            }),
            UiAction::Demand {
                nodes,
                visible,
                context: plexure_core::ROOT_CONTEXT,
                ..
            } => self.update(|s| {
                s.demands.push((
                    plexure_core::ROOT_CONTEXT,
                    nodes.iter().cloned().collect(),
                    visible.iter().cloned().collect(),
                ));
                s.engine.set_demand(&nodes);
                s.engine.set_visible(&visible);
            }),
            UiAction::Demand {
                nodes,
                visible,
                context,
                ..
            } => self.update(|s| {
                let names: Vec<&str> = nodes.iter().map(String::as_str).collect();
                s.calls
                    .push(format!("demand {} in {context}", names.join(",")));
                s.demands.push((
                    context,
                    nodes.iter().cloned().collect(),
                    visible.iter().cloned().collect(),
                ));
                let MockState {
                    engine, contexts, ..
                } = s;
                match contexts.engine_id(0, context) {
                    // A scope, which no client made.
                    Some(scope) if contexts.is_scope(scope) => {
                        engine.set_demand_in(scope, &nodes);
                        engine.set_visible_in(scope, &visible);
                    }
                    _ => contexts.demand(engine, 0, context, nodes, visible),
                }
            }),
            UiAction::SetContext { id, parent, values } => self.update(|s| {
                s.calls.push(format!("set context {id} below {parent}"));
                let MockState {
                    engine, contexts, ..
                } = s;
                contexts
                    .set(engine, 0, id, parent, values)
                    .expect("a context which can be made");
                s.scopes.apply_debug(&mut s.engine);
            }),
            UiAction::SetDebug { scope, node, on } => self.update(|s| {
                s.calls.push(format!("debug {node} {on} in {scope}"));
                if s.scopes.set_debug(scope, &node, on).is_ok() {
                    s.scopes.apply_debug(&mut s.engine);
                }
            }),
            UiAction::DropContext { id } => self.update(|s| {
                s.calls.push(format!("drop context {id}"));
                let MockState {
                    engine, contexts, ..
                } = s;
                contexts.drop(engine, 0, id);
            }),
            UiAction::CreateScope { parent, name } => self.update(|s| {
                s.calls.push(format!("create scope {name} below {parent:?}"));
                if s.scopes.create(parent, &name).is_ok() {
                    s.apply_scopes();
                }
            }),
            UiAction::MakeScope {
                parent,
                values,
                ui,
                request,
            } => self.update(|s| {
                s.calls.push(format!("make scope below {parent}"));
                s.scopes.pull(&s.engine);
                if s.scopes.make(&s.engine, parent, &values, &ui, &request).is_ok() {
                    s.apply_scopes();
                }
            }),
            UiAction::UseScopes { ui, used, released } => self.update(|s| {
                s.scopes.pull(&s.engine);
                let main = s.scopes.main_scope();
                let MockState {
                    scopes,
                    contexts,
                    jobs,
                    ..
                } = s;
                scopes.use_scopes(&ui, &used, &released, |id| {
                    !jobs.using(id, main).is_empty()
                        || contexts.has_below(ScopeTree::context(id))
                });
                s.apply_scopes();
            }),
            UiAction::RenameScope { id, name } => self.update(|s| {
                s.calls.push(format!("rename scope {id} to {name}"));
                if s.scopes.rename(id, &name).is_ok() {
                    s.apply_scopes();
                }
            }),
            UiAction::MoveScope { id, parent } => self.update(|s| {
                s.calls.push(format!("move scope {id} below {parent:?}"));
                if s.scopes.move_to(id, parent).is_ok() {
                    s.apply_scopes();
                }
            }),
            UiAction::DeleteScope { id } => self.update(|s| {
                s.calls.push(format!("delete scope {id}"));
                s.scopes.pull(&s.engine);
                let parent = s.scopes.get(id).and_then(|scope| scope.parent);
                let main = s.scopes.main_scope().filter(|&main| main != id);
                let jobs = s.jobs.using(id, s.scopes.main_scope());
                if s.scopes.delete(id, &jobs).is_ok() {
                    let to = parent.or(main).map_or(plexure_core::ROOT_CONTEXT, ScopeTree::context);
                    s.contexts.reparent(&mut s.engine, ScopeTree::context(id), to);
                    s.apply_scopes();
                }
            }),
            UiAction::SaveJob { job, freeze } => self.update(|s| {
                s.calls
                    .push(format!("save job of {} freeze {freeze:?}", job.targets.join(",")));
                // As the session has it: the file is where one of the code changes.
                if job.from_code || s.jobs.is_code(job.id) {
                    s.calls.push("refused: defined in the code".into());
                    return;
                }
                let job = s.frozen(job, freeze);
                let MockState { engine, jobs, .. } = s;
                jobs.save(engine, job);
            }),
            UiAction::DeleteJob { id } => self.update(|s| {
                s.calls.push(format!("delete job {id}"));
                if s.jobs.is_code(id) {
                    s.calls.push("refused: defined in the code".into());
                    return;
                }
                let MockState { engine, jobs, .. } = s;
                jobs.cancel(engine, id);
            }),
            UiAction::StartJob { job, freeze } => self.update(|s| {
                s.calls.push(format!(
                    "start job of {} freeze {freeze:?}",
                    job.targets.join(",")
                ));
                let job = s.frozen(job, freeze);
                let MockState { engine, jobs, .. } = s;
                if let Err(problems) = jobs.start(engine, job) {
                    s.calls.push(format!("refused: {}", problems.join("; ")));
                }
            }),
            UiAction::RunJob { id } => self.update(|s| {
                s.calls.push(format!("run job {id}"));
                let MockState { engine, jobs, .. } = s;
                if let Err(problems) = jobs.run(engine, id, false) {
                    s.calls.push(format!("refused: {}", problems.join("; ")));
                }
            }),
            UiAction::PauseJob { id } => self.update(|s| {
                s.jobs.pause(id, true);
            }),
            UiAction::ResumeJob { id } => self.update(|s| {
                s.jobs.pause(id, false);
            }),
            UiAction::CancelJob { id } => self.update(|s| {
                s.calls.push(format!("cancel job {id}"));
                let MockState { engine, jobs, .. } = s;
                jobs.cancel(engine, id);
            }),
            UiAction::ConfirmExports { job, paths } => self.update(|s| {
                s.calls.push(format!("confirm exports of {job}: {paths:?}"));
                s.jobs.take_held(job, paths.as_deref());
            }),
            UiAction::DiscardExports { job, paths } => self.update(|s| {
                s.calls.push(format!("discard exports of {job}: {paths:?}"));
                s.jobs.discard_held(job, paths.as_deref());
            }),
            UiAction::SetTheme { dark } => self.update(|s| {
                s.themes.push(dark);
                s.dark = Some(dark);
                s.engine.set_dark(dark);
            }),
            UiAction::SetMaxRuns { n } => self.update(|s| {
                s.calls.push(format!("max runs {n}"));
                s.max_runs = n;
                s.engine.set_max_runs(n);
            }),
            UiAction::SetPyodide { mode } => {
                self.0.borrow_mut().calls.push(format!("pyodide {mode:?}"));
                self.update(|s| s.pyodide = Some(mode));
            }
            UiAction::OpenFile { file } => self.update(|s| {
                s.calls.push(format!("open {file}"));
                s.file = Some(file);
            }),
            UiAction::ChangeRoot { root } => self.update(|s| {
                s.calls.push(format!("root {root}"));
                s.root = Some(root);
            }),
            UiAction::Shutdown { file } => self.update(|s| {
                s.calls.push(format!("shutdown {file}"));
                s.sessions.retain(|session| session.file != file);
            }),
            UiAction::ClearLogs => self.0.borrow_mut().calls.push("clear logs".into()),
            UiAction::ClearRuns => self.0.borrow_mut().calls.push("clear runs".into()),
        }
    }
    fn ask(&mut self, _: &Context, query: UiQuery) {
        match query {
            UiQuery::Page(query) => self.answer_page(query),
            UiQuery::Image(query) => self.answer_image(query),
            UiQuery::Frame(query) => self.answer_frame(query),
            UiQuery::Value(query) => self.answer_value(query),
            UiQuery::Plugin(query) => self.answer_plugin(query),
            UiQuery::PluginAll(query) => self.answer_plugin_all(query),
            UiQuery::Stats => {
                let mut state = self.0.borrow_mut();
                state.stats_asked += 1;
                state.stats_due = true;
            }
            UiQuery::Dir(query) => self.list_dir(query),
            UiQuery::Search(query) => self.search_files(query),
            UiQuery::Doc(query) => self.answer_file_doc(query),
            UiQuery::Paths(query) => self.browse_paths(query),
            UiQuery::Database(query) => self.answer_database(query),
            UiQuery::Journal(query) => self.answer_journal(query),
            UiQuery::Diagnose => self.0.borrow_mut().diagnoses_asked += 1,
        }
    }
    fn poll_replies(&mut self, _: &Context) -> Vec<UiReply> {
        let mut state = self.0.borrow_mut();
        let mut replies = Vec::new();
        replies.extend(
            std::mem::take(&mut state.diagnoses)
                .into_iter()
                .map(UiReply::Diagnose),
        );
        replies.extend(
            std::mem::take(&mut state.values)
                .into_iter()
                .map(UiReply::Value),
        );
        replies.extend(
            std::mem::take(&mut state.listings)
                .into_iter()
                .map(UiReply::Dir),
        );
        replies.extend(
            std::mem::take(&mut state.paths)
                .into_iter()
                .map(UiReply::Paths),
        );
        replies.extend(
            std::mem::take(&mut state.doc_answers)
                .into_iter()
                .map(UiReply::Doc),
        );
        replies.extend(
            std::mem::take(&mut state.modules)
                .into_iter()
                .map(UiReply::Search),
        );
        replies.extend(
            std::mem::take(&mut state.database_answers)
                .into_iter()
                .map(UiReply::Database),
        );
        replies.extend(
            std::mem::take(&mut state.journal_answers)
                .into_iter()
                .map(UiReply::Journal),
        );
        if std::mem::take(&mut state.stats_due) {
            replies.push(UiReply::Stats(state.stats.clone()));
        }
        replies.extend(
            std::mem::take(&mut state.plugin_answers)
                .into_iter()
                .map(UiReply::Plugin),
        );
        replies.extend(
            std::mem::take(&mut state.plugin_all_answers)
                .into_iter()
                .map(UiReply::PluginAll),
        );
        replies.extend(
            std::mem::take(&mut state.pages)
                .into_iter()
                .map(UiReply::Page),
        );
        replies.extend(
            std::mem::take(&mut state.images)
                .into_iter()
                .map(UiReply::Image),
        );
        if !state.hold_frames {
            replies.extend(
                std::mem::take(&mut state.frames)
                    .into_iter()
                    .map(UiReply::Frame),
            );
        }
        replies
    }
    fn poll_logs(&mut self, _: &Context) -> Vec<LogUpdate> {
        std::mem::take(&mut self.0.borrow_mut().logs)
    }
    fn poll_runs(&mut self, _: &Context) -> Vec<RunUpdate> {
        let records = std::mem::take(&mut self.0.borrow_mut().runs);
        let update = RunUpdate::Browser {
            records,
            replaces: false,
        };
        vec![update]
    }
    fn poll(&mut self, _: &Context) -> Option<Snapshot> {
        let changed = std::mem::take(&mut self.0.borrow_mut().changed);
        changed.then(|| self.snapshot())
    }
}

pub fn harness(mut app: PlexureApp) -> Harness<'static, PlexureApp> {
    // Not of the machine the tests run on.
    app.zone = plexure_core::TimeZone::UTC;
    Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        // The splitters of `egui_dock` have no accessible names.
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut PlexureApp| app.show(ui), app)
}

pub fn connected(graph: Graph) -> (Mock, Harness<'static, PlexureApp>) {
    let mock = Mock::new(graph);
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    (mock, harness(app))
}

/// Spinners keep repainting, so step instead of running until idle.
pub fn steps(harness: &mut Harness<'static, PlexureApp>) {
    harness.run_steps(4);
}

/// Has the scope set a parameter which takes its value from its parent, as choosing
/// "Set a value" does; its field cannot be used without. Does nothing where
/// there is no such control.
pub fn tick(harness: &mut Harness<'static, PlexureApp>, label: &str) {
    use egui_kittest::kittest::NodeT as _;
    let name = format!("state of {label}");
    let inherited = (harness.query_by_label(&name))
        .and_then(|b| b.accesskit_node().value())
        .is_some_and(|state| state == "use parent");
    if inherited {
        choose_state(harness, label, "set a value");
    }
}

/// Chooses "set a value" or "use parent" in the menu of a parameter's field.
pub fn choose_state(harness: &mut Harness<'static, PlexureApp>, label: &str, state: &str) {
    harness.get_by_label(&format!("state of {label}")).click();
    steps(harness);
    harness.get_by_label(&format!("{label}: {state}")).click();
    steps(harness);
}

pub fn type_into(harness: &mut Harness<'static, PlexureApp>, label: &str, text: &str) {
    tick(harness, label);
    harness.get_by_label(&format!("value of {label}")).focus();
    steps(harness);
    harness
        .get_by_label(&format!("value of {label}"))
        .type_text(text);
    steps(harness);
    harness.key_press(egui::Key::Enter);
    steps(harness);
}

/// Clicks the clickable name in the live view (the graph shows names too).
pub fn click_name(harness: &mut Harness<'static, PlexureApp>, name: &str) {
    harness.get_by_role_and_label(Role::Button, name).click();
    steps(harness);
}

pub fn has<S>(harness: &Harness<'static, S>, label: &str) -> bool {
    harness.query_all_by_label_contains(label).next().is_some()
}

/// What [`Mock`] draws with the SVG backend.
pub const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
<rect width="40" height="20" fill="#ff0000"/></svg>"##;

pub const ROWS: u64 = 10_000_000;

/// The tree `{'count': 3, 'frame': <data frame>, 'picture': <image>,
/// 'inner': {'deeper': {'deepest': [True]}}, 'many': [0, 1, ..., 249]}`.
pub fn structure(path: &[u64], offset: u64) -> Result<ValuePage, String> {
    let item = |key: &str, ty: &str, text: &str, len: Option<u64>| Item {
        key: key.into(),
        ty: ty.into(),
        text: text.into(),
        len,
        ..Item::default()
    };
    let frame = Item {
        table: Some(TableInfo {
            rows: ROWS,
            array: false,
            columns: [
                Column {
                    name: "a".into(),
                    dtype: "String".into(),
                },
                Column {
                    name: "b".into(),
                    dtype: "String".into(),
                },
            ]
            .into(),
        }),
        ..item("'frame'", "DataFrame", "1000 rows × 2 columns", None)
    };
    let picture = Item {
        image: Some(Box::new(ImageInfo {
            source: None,
            dims: None,
            batch: None,
            width: 4,
            height: 2,
            channels: 3,
            dtype: "uint8".into(),
            note: None,
            vmin: None,
            vmax: None,
            figure: false,
        })),
        ..item("'picture'", "Image", "image · 4 × 2 pixels", None)
    };
    let (value, children) = match path {
        [] => (
            item("", "dict", "5 items", Some(5)),
            vec![
                item("'count'", "int", "3", None),
                frame,
                picture,
                item("'inner'", "dict", "1 item", Some(1)),
                item("'many'", "list", "250 items", Some(250)),
            ],
        ),
        [1] => (frame, Vec::new()),
        [2] => (picture, Vec::new()),
        [3] => (
            item("'inner'", "dict", "1 item", Some(1)),
            vec![item("'deeper'", "dict", "1 item", Some(1))],
        ),
        [3, 0] => (
            item("'deeper'", "dict", "1 item", Some(1)),
            vec![item("'deepest'", "list", "1 item", Some(1))],
        ),
        [3, 0, 0] => (
            item("'deepest'", "list", "1 item", Some(1)),
            vec![item("0", "bool", "True", None)],
        ),
        [4] => (
            item("'many'", "list", "250 items", Some(250)),
            (offset..250.min(offset + 100))
                .map(|i| item(&i.to_string(), "int", &i.to_string(), None))
                .collect(),
        ),
        _ => return Err("there is no such value".into()),
    };
    Ok(ValuePage {
        item: value,
        children,
    })
}
