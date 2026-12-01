use super::*;
use plexure_core::{EdgeGroup, GraphBuilder};
use crate::icons;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use plexure_core::RunRecord;
use plexure_core::protocol::{Failure, Output, Request};
use plexure_core::{
    PickedRow, RowQuery, TableRef,Binding, Column, Engine, Input, NodeId, ParamId, Restore, TableInfo};
use plexure_core::{Limits, PathListing, PathQuery, ValueChoice};
use plexure_core::{DirQuery, DocQuery, FileDoc, Entry, Found, Listing, Search, SearchQuery};
use plexure_core::{Item, ValueData, ValuePage, ValueQuery};
use plexure_core::{Dtype, Shape, ImageContent, ImageData, ImageInfo, ImageQuery, ImageSpec, Pixels};
use plexure_core::{PlotBackend, PlotRender, PlotSettings, PyodideMode, RenderSize};
use plexure_core::{AxesArea, Frame, FrameData, InteractQuery, PlotEvent, ToolMode};
use plexure_core::{Page, PageQuery, Sort};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

fn input(name: &str, ty: &str, binding: Binding) -> Input {
    Input {
        name: name.into(),
        ty: ty.into(),
        binding,
        default: None,
        choices: None,
    }
}

/// compute; answer(compute); bar(scale, y); odd(items: list) -> dict
fn sample() -> Graph {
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

const SCALE: ParamKey = ParamKey::Explicit {
    parameter: ParamId(0),
};

/// A session without a worker: the test plays that part.
#[derive(Clone, Default)]
struct Mock(Rc<RefCell<MockState>>);

#[derive(Default)]
struct MockState {
    /// The questions about pipelines, and their answers not yet taken.
    pipeline_queries: Vec<plexure_core::PipelineQuery>,
    /// What the list of all pipelines was asked, and the answers not yet taken.
    list_queries: Vec<plexure_core::PipelineListQuery>,
    lists: Vec<plexure_core::PipelineList>,
    pipelines: Vec<plexure_core::PipelineData>,
    /// Its link is one the pads of which have nothing in common.
    incompatible_pipeline: bool,
    /// Its change of state has hung for 3 s, waiting for the sink.
    stuck_pipeline: bool,
    tap_queries: Vec<plexure_core::TapQuery>,
    taps: Vec<plexure_core::TapData>,
    paths: Vec<PathListing>,
    engine: Engine,
    /// The runs which ended, not yet told.
    runs: Vec<RunRecord>,
    awaiting_restore: bool,
    /// As [`Snapshot::changed`].
    file_changed: bool,
    /// What the backend was last told a changed file is to do.
    watching: OnChange,
    restores: Vec<Restore>,
    /// As in snapshots.
    dark: Option<bool>,
    /// The themes chosen.
    themes: Vec<bool>,
    /// The answer to asking about memory, and how often that was done.
    stats: plexure_core::Stats,
    stats_asked: usize,
    stats_due: bool,
    calls: Vec<String>,
    /// As in snapshots.
    database: Option<String>,
    data_storage: Option<String>,
    changed: bool,
    error: Option<String>,
    queries: Vec<PageQuery>,
    pages: Vec<Page>,
    /// Requests of interactive plots, and the answers not taken yet.
    frame_queries: Vec<InteractQuery>,
    frames: Vec<FrameData>,
    hold_frames: bool,
    tool: ToolMode,
    frame_error: Option<String>,
    timer_ms: Option<u32>,
    /// Answer frames with this instead of a picture.
    #[cfg(feature = "imgui")]
    imgui_frame: Option<(plexure_core::ImGuiFrame, Vec<u8>)>,
    history: (bool, bool),
    image_queries: Vec<ImageQuery>,
    annotations: std::collections::BTreeMap<plexure_core::NodeId, plexure_core::NodeAnnotations>,
    edits: Vec<plexure_core::Edit>,
    images: Vec<ImageData>,
    /// The size of the images, if not 4 × 2.
    image_size: Option<(u32, u32)>,
    /// As in snapshots.
    root: Option<String>,
    file: Option<String>,
    graph_file: Option<String>,
    folders: Vec<plexure_core::Folders>,
    /// As in snapshots.
    can_change_root: bool,
    sessions: Vec<plexure_core::OpenSession>,
    /// As in snapshots.
    pyodide: Option<PyodideMode>,
    /// Whether it is a web UI.
    in_browser: bool,
    /// As [`Backend::offline`].
    offline: bool,
    /// Not yet handed to the app.
    logs: Vec<LogUpdate>,
    /// The directories there are.
    dirs: std::collections::HashMap<String, Vec<Entry>>,
    listings: Vec<Listing>,
    /// The docstrings of files, and the answers not yet handed to the app.
    file_docs: std::collections::BTreeMap<String, String>,
    doc_answers: Vec<FileDoc>,
    docs_asked: Vec<String>,
    /// The files with nodes there are.
    node_files: Vec<String>,
    /// All Python files there are.
    all_files: Vec<String>,
    modules: Vec<Search>,
    value_queries: Vec<ValueQuery>,
    values: Vec<ValueData>,
}

impl Mock {
    fn new(graph: Graph) -> Self {
        let mock = Self::default();
        mock.0.borrow_mut().engine.set_graph(graph);
        mock
    }

    fn snapshot(&self) -> Snapshot {
        let state = self.0.borrow();
        Snapshot {
            graph: state.engine.graph().clone(),
            params: state.engine.params(),
            nodes: state.engine.node_states().to_vec(),
            flushes: state.engine.flushes().clone(),
            selected: state.engine.selected().to_vec(),
            annotations: state.annotations.clone(),
            storing: plexure_core::Storing {
                database: state.database.clone(),
                data_storage: state.data_storage.clone(),
                disabled: state.engine.disabled(),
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
                    started: "13:05:09".into(),
                })
                .collect(),
            ..Snapshot::default()
        }
    }

    fn update(&self, change: impl FnOnce(&mut MockState)) {
        let mut state = self.0.borrow_mut();
        change(&mut state);
        let ended = state.engine.take_ended().into_iter();
        let records: Vec<RunRecord> = ended
            .map(|ended| RunRecord {
                node: ended.node,
                params: ended.params,
                started: "14:00:00".into(),
                duration_secs: 1.5,
                outcome: ended.outcome,
            })
            .collect();
        state.runs.extend(records);
        state.changed = true;
    }

    /// The run of node `node` that was last requested.
    fn run_of(&self, node: usize) -> u64 {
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

    fn calls(&self) -> Vec<String> {
        self.0.borrow().calls.clone()
    }
}

impl Backend for Mock {
    fn offline(&self) -> bool {
        self.0.borrow().offline
    }
    fn computes_in_browser(&self) -> bool {
        self.0.borrow().in_browser
    }
    fn recompute(&mut self, _: &Context, node: NodeId) {
        self.update(|s| {
            s.calls.push(format!("recompute {}", node.0));
            s.engine.recompute(node);
        });
    }
    /// Row `i` of a data frame has `i` in every column.
    fn select_row(&mut self, _: &Context, row: RowQuery) {
        self.update(|s| {
            s.calls.push(format!("select {}", row.position));
            if row.table.stored {
                s.engine.select_stored(&row);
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
            s.engine.select_row(row.table, row.run, picked);
        });
    }
    fn forget_recent(&mut self, _: &Context, key: ParamKey, value: String) {
        self.update(|s| {
            s.calls.push(format!("forget {value}"));
            s.engine.forget_recent(key, &value);
        });
    }
    /// `data/` with `a.csv` and `notes.txt` in the working directory `/work`.
    fn browse_paths(&mut self, _: &Context, query: PathQuery) {
        let below = matches!(query.dir.as_str(), "data" | "/work/data");
        let entry = |name: &str, is_dir| plexure_core::files::Entry {
            name: name.into(),
            is_dir,
        };
        let entries = match below {
            true => vec![entry("a.csv", false), entry("notes.txt", false)],
            false => vec![entry("data", true), entry("b.csv", false)],
        };
        let listing = PathListing {
            path: if below { "/work/data" } else { "/work" }.into(),
            parent: Some(if below { "/work" } else { "/" }.into()),
            prefix: if below { "data/" } else { "" }.into(),
            entries: Ok(entries),
            incomplete: false,
            query,
        };
        self.0.borrow_mut().paths.push(listing);
    }
    fn poll_paths(&mut self, _: &Context) -> Vec<PathListing> {
        std::mem::take(&mut self.0.borrow_mut().paths)
    }
    fn reset_parameters(&mut self, _: &Context) {
        self.update(|s| {
            s.calls.push("reset".into());
            s.engine.reset_parameters();
        });
    }
    fn unselect(&mut self, _: &Context, table: TableRef) {
        self.update(|s| {
            s.calls.push("unselect".into());
            s.engine.unselect(&table);
        });
    }
    fn clear_results(&mut self, _: &Context, node: NodeId) {
        self.update(|s| {
            s.calls.push(format!("clear {}", node.0));
            s.engine.clear_results(node);
        });
    }
    fn set_pyodide(&mut self, _: &Context, mode: PyodideMode) {
        self.0.borrow_mut().calls.push(format!("pyodide {mode:?}"));
        self.update(|s| s.pyodide = Some(mode));
    }
    fn restore(&mut self, _: &Context, restore: Restore) {
        self.0.borrow_mut().restores.push(restore);
    }
    /// Answers right away: cell `c<column> r<row>`, the row counted from the end
    /// when sorted descending.
    fn request_page(&mut self, _: &Context, query: PageQuery) {
        let mut state = self.0.borrow_mut();
        state.queries.push(query.clone());
        if query.stored.is_some() {
            let page = state.engine.stored_page(query);
            state.pages.push(page);
            return;
        }
        let end = (query.offset + u64::from(query.limit)).min(ROWS);
        let rows = (query.offset..end)
            .map(|i| {
                let i = match query.sort {
                    Some(s) if s.descending => ROWS - 1 - i,
                    _ => i,
                };
                (0..2).map(|c| Some(format!("c{c} r{i}"))).collect()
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
    fn poll_pages(&mut self, _: &Context) -> Vec<Page> {
        std::mem::take(&mut self.0.borrow_mut().pages)
    }
    /// Answers right away, unless told to hold frames back: a picture of the size
    /// asked for, with one navigable area in its middle. The tool mode follows
    /// the toolbar buttons, and the message says how many requests there were.
    fn request_frame(&mut self, _: &Context, query: InteractQuery) {
        let mut state = self.0.borrow_mut();
        for event in &query.events {
            let toggled = |mode, wanted| if mode == wanted { ToolMode::None } else { wanted };
            match event {
                PlotEvent::Pan => state.tool = toggled(state.tool, ToolMode::Pan),
                PlotEvent::Zoom => state.tool = toggled(state.tool, ToolMode::Zoom),
                _ => {}
            }
        }
        state.frame_queries.push(query.clone());
        let (width, height) = (query.width, query.height);
        #[cfg(feature = "imgui")]
        if let Some((imgui, data)) = state.imgui_frame.clone() {
            let frame = Frame {
                width,
                height,
                data,
                imgui: Some(imgui),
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
            #[cfg(feature = "imgui")]
            imgui: None,
        };
        state.frames.push(FrameData::new(&query, Ok(frame)));
    }
    fn poll_frames(&mut self, _: &Context) -> Vec<FrameData> {
        let mut state = self.0.borrow_mut();
        if state.hold_frames {
            return Vec::new();
        }
        std::mem::take(&mut state.frames)
    }
    /// Answers right away with a 4 × 2 RGB image; its red values count the pixels,
    /// green is the index in the batch.
    fn request_image(&mut self, _: &Context, query: ImageQuery) {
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
                content: Ok(ImageContent::Shapes { overlay }),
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
    fn annotate(&mut self, _: &Context, edit: plexure_core::Edit) {
        self.0.borrow_mut().edits.push(edit);
    }
    fn poll_images(&mut self, _: &Context) -> Vec<ImageData> {
        std::mem::take(&mut self.0.borrow_mut().images)
    }
    fn request_stats(&mut self, _: &Context) {
        let mut state = self.0.borrow_mut();
        state.stats_asked += 1;
        state.stats_due = true;
    }
    fn poll_stats(&mut self, _: &Context) -> Option<plexure_core::Stats> {
        let mut state = self.0.borrow_mut();
        std::mem::take(&mut state.stats_due).then(|| state.stats.clone())
    }
    fn shutdown(&mut self, _: &Context, file: String) {
        self.update(|s| {
            s.calls.push(format!("shutdown {file}"));
            s.sessions.retain(|session| session.file != file);
        });
    }
    fn set_theme(&mut self, _: &Context, dark: bool) {
        self.update(|s| {
            s.themes.push(dark);
            s.dark = Some(dark);
            s.engine.set_dark(dark);
        });
    }
    fn open_file(&mut self, _: &Context, file: String) {
        self.update(|s| {
            s.calls.push(format!("open {file}"));
            s.file = Some(file);
        });
    }
    fn list_dir(&mut self, _: &Context, query: DirQuery) {
        let mut state = self.0.borrow_mut();
        state.calls.push(format!("list {:?}", query.dir));
        let entries = state.dirs.get(&query.dir).cloned();
        state.listings.push(Listing {
            query,
            entries: entries.ok_or_else(|| "no such directory".into()),
        });
    }
    fn request_file_doc(&mut self, _: &Context, query: DocQuery) {
        let mut state = self.0.borrow_mut();
        state.docs_asked.push(query.file.clone());
        let doc = state.file_docs.get(&query.file).cloned();
        state.doc_answers.push(FileDoc { query, doc });
    }
    fn poll_file_docs(&mut self, _: &Context) -> Vec<FileDoc> {
        std::mem::take(&mut self.0.borrow_mut().doc_answers)
    }
    fn search_files(&mut self, _: &Context, query: SearchQuery) {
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
    fn poll_searches(&mut self, _: &Context) -> Vec<Search> {
        std::mem::take(&mut self.0.borrow_mut().modules)
    }
    /// Every folder has the folders `a` and `b`.
    fn list_folders(&mut self, _: &Context, query: plexure_core::FolderQuery) {
        let path = query.path.clone();
        let inside = |name: &str| (name.to_owned(), format!("{path}/{name}"));
        self.0.borrow_mut().folders.push(plexure_core::Folders {
            parent: path.rsplit_once('/').map(|(parent, _)| parent.to_owned()),
            entries: Ok(vec![inside("a"), inside("b")]),
            path,
            query,
        });
    }
    fn poll_folders(&mut self, _: &Context) -> Vec<plexure_core::Folders> {
        std::mem::take(&mut self.0.borrow_mut().folders)
    }
    fn change_root(&mut self, _: &Context, root: String) {
        self.update(|s| {
            s.calls.push(format!("root {root}"));
            s.root = Some(root);
        });
    }
    fn poll_listings(&mut self, _: &Context) -> Vec<Listing> {
        std::mem::take(&mut self.0.borrow_mut().listings)
    }
    /// Answers right away from [`structure`].
    /// A source linked to a sink, playing once told to.
    fn request_pipeline(&mut self, _: &Context, query: plexure_core::PipelineQuery) {
        use plexure_core::{
            Element, Link, Message, Pipeline, PipelineAction, PipelineState, Property, Severity,
        };
        let mut state = self.0.borrow_mut();
        state.pipeline_queries.push(query.clone());
        let played = state.pipeline_queries.iter().any(|q| q.action == Some(PipelineAction::Play));
        let element = |path: &str, sinks: &[&str], sources: &[&str]| Element {
            path: path.into(),
            factory: format!("{path}factory"),
            sinks: sinks.iter().map(|&s| s.to_owned()).collect(),
            sources: sources.iter().map(|&s| s.to_owned()).collect(),
        };
        let pipeline = Pipeline {
            state: if played { PipelineState::Playing } else { PipelineState::Null },
            elements: vec![element("source", &[], &["src"]), element("sink", &["sink"], &[])],
            links: vec![Link {
                from: 0,
                from_pad: "src".into(),
                to: 1,
                to_pad: "sink".into(),
                caps: played.then(|| "video/x-raw, width=(int)64, height=(int)48".into()),
                status: if played {
                    plexure_core::LinkStatus::Negotiated
                } else if state.incompatible_pipeline {
                    plexure_core::LinkStatus::Incompatible
                } else {
                    plexure_core::LinkStatus::Pending
                },
                upstream: state.incompatible_pipeline.then(|| "video/x-raw, format=(string)I420".into()),
                downstream: state.incompatible_pipeline.then(|| "video/x-raw, format=(string)RGBA".into()),
                conflicts: if state.incompatible_pipeline {
                    vec![plexure_core::Conflict {
                        field: "format".into(),
                        upstream: "(string)I420".into(),
                        downstream: "(string)RGBA".into(),
                    }]
                } else {
                    Vec::new()
                },
                ..Link::default()
            }],
            properties: query.element.is_some().then(|| {
                vec![Property {
                    name: "pattern".into(),
                    value: Some("smpte".into()),
                    writable: true,
                    ..Property::default()
                }]
            }),
            pending: state.stuck_pipeline.then_some(PipelineState::Paused),
            waiting: state.stuck_pipeline.then_some(3.0),
            lagging: if state.stuck_pipeline {
                vec![plexure_core::Lagging {
                    element: "sink".into(),
                    state: PipelineState::Ready,
                    pending: Some(PipelineState::Paused),
                    result: "async".into(),
                }]
            } else {
                Vec::new()
            },
            latency: played.then_some(plexure_core::Latency { live: true, min: 0.02, max: None }),
            pads: query.element.as_deref().map(|path| {
                let source = path == "source";
                vec![plexure_core::PadInfo {
                    name: if source { "src" } else { "sink" }.into(),
                    source,
                    template: Some("pad".into()),
                    presence: Some(plexure_core::Presence::Always),
                    template_caps: Some("ANY".into()),
                    answers: "video/x-raw, format=(string)I420".into(),
                    current: played.then(|| "video/x-raw, width=(int)64".into()),
                    linked: true,
                    peer: Some(if source { "sink.sink" } else { "source.src" }.into()),
                }]
            }),
            templates: query.element.is_some().then(|| {
                vec![plexure_core::PadTemplate {
                    name: "src_%u".into(),
                    source: true,
                    presence: plexure_core::Presence::Request,
                    caps: "ANY".into(),
                    pads: 0,
                }]
            }),
            messages: if played {
                vec![Message {
                    severity: Severity::Error,
                    source: Some("sink".into()),
                    pad: Some("sink".into()),
                    text: "stream refused".into(),
                    debug: Some("gstbasesink.c: reason not-negotiated".into()),
                    negotiation: true,
                    ..Message::default()
                }]
            } else {
                Vec::new()
            },
            ..Pipeline::default()
        };
        state.pipelines.push(plexure_core::PipelineData {
            query,
            content: Ok(pipeline),
        });
    }
    /// Two files: the one shown, and one which is not, whose pipeline plays once
    /// it was told to.
    fn request_pipeline_list(&mut self, _: &Context, query: plexure_core::PipelineListQuery) {
        use plexure_core::{PipelineAction, PipelineState, PipelineSummary, RunningPipeline};
        let mut state = self.0.borrow_mut();
        state.list_queries.push(query.clone());
        let played = state.list_queries.iter().any(|q| {
            q.control.as_ref().is_some_and(|(file, c)| file == "b.py" && c.action == PipelineAction::Play)
        });
        let row = |file: &str, shown, node: &str, run, state| RunningPipeline {
            file: file.into(),
            shown,
            node: node.into(),
            summary: PipelineSummary {
                run,
                node_index: 0,
                state,
                pending: None,
                elements: 3,
                errors: 0,
                warnings: 1,
                refused: None,
            },
        };
        let content = Ok(vec![
            row("a.py", true, "video", 1, PipelineState::Null),
            row(
                "b.py",
                false,
                "audio",
                2,
                if played { PipelineState::Playing } else { PipelineState::Null },
            ),
        ]);
        state.lists.push(plexure_core::PipelineList { query, content });
    }
    fn poll_pipeline_lists(&mut self, _: &Context) -> Vec<plexure_core::PipelineList> {
        std::mem::take(&mut self.0.borrow_mut().lists)
    }
    fn poll_pipelines(&mut self, _: &Context) -> Vec<plexure_core::PipelineData> {
        std::mem::take(&mut self.0.borrow_mut().pipelines)
    }
    /// A new buffer of 128 by 64 gray pixels each time, unless held.
    fn request_tap(&mut self, _: &Context, query: plexure_core::TapQuery) {
        use plexure_core::{MetaSection, Tap, TapPicture};
        let mut state = self.0.borrow_mut();
        state.tap_queries.push(query.clone());
        let [width, height] = if query.limit.is_some() { [64, 32] } else { [128, 64] };
        let tap = Tap {
            serial: state.tap_queries.len() as u64,
            flowing: !query.hold,
            picture: Some(TapPicture {
                width,
                height,
                channels: 1,
                dtype: Dtype::Uint8,
            }),
            source: Some([128, 64]),
            format: Some("GRAY8".into()),
            metadata: vec![MetaSection {
                title: "Buffer".into(),
                fields: vec![("PTS".into(), "1.000000 s".into())],
            }],
            data: vec![7; (width * height) as usize],
            ..Tap::default()
        };
        state.taps.push(plexure_core::TapData {
            query,
            content: Ok(tap),
        });
    }
    fn poll_taps(&mut self, _: &Context) -> Vec<plexure_core::TapData> {
        std::mem::take(&mut self.0.borrow_mut().taps)
    }
    fn request_value(&mut self, _: &Context, query: ValueQuery) {
        let mut state = self.0.borrow_mut();
        state.value_queries.push(query.clone());
        let page = structure(&query.path, query.offset);
        state.values.push(ValueData { query, page });
    }
    fn poll_values(&mut self, _: &Context) -> Vec<ValueData> {
        std::mem::take(&mut self.0.borrow_mut().values)
    }
    fn cancel(&mut self, _: &Context, run: u64) {
        self.update(|s| s.engine.cancel(run));
    }
    fn demand(&mut self, _: &Context, _: u64, nodes: &std::collections::BTreeSet<String>) {
        self.update(|s| s.engine.set_demand(nodes));
    }
    fn confirm(&mut self, _: &Context, run: u64) {
        self.update(|s| s.engine.confirm(run));
    }
    fn resume(&mut self, _: &Context, node: NodeId) {
        self.update(|s| s.engine.resume(node));
    }
    fn reload(&mut self, _: &Context) {
        self.0.borrow_mut().calls.push("reload".into());
    }
    fn watch(&mut self, _: &Context, on_change: OnChange) {
        let mut state = self.0.borrow_mut();
        if state.watching != on_change {
            state.watching = on_change;
            state.calls.push(format!("watch {on_change:?}"));
        }
    }
    fn set_parameter(&mut self, _: &Context, key: ParamKey, text: Option<String>) {
        self.update(|s| {
            let label = s.engine.graph().parameter_label(key);
            s.calls.push(format!("set {label} {text:?}"));
            s.engine.set_parameter(key, text);
        });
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
    fn clear_runs(&mut self, _: &Context) {
        self.0.borrow_mut().calls.push("clear runs".into());
    }
    fn clear_logs(&mut self, _: &Context) {
        self.0.borrow_mut().calls.push("clear logs".into());
    }
    fn poll(&mut self, _: &Context) -> Option<Snapshot> {
        let changed = std::mem::take(&mut self.0.borrow_mut().changed);
        changed.then(|| self.snapshot())
    }
}

fn harness(app: PlexureApp) -> Harness<'static, PlexureApp> {
    Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        // The splitters of `egui_dock` have no accessible names.
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut PlexureApp| app.show(ui), app)
}

fn connected(graph: Graph) -> (Mock, Harness<'static, PlexureApp>) {
    let mock = Mock::new(graph);
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    (mock, harness(app))
}

/// Spinners keep repainting, so step instead of running until idle.
fn steps(harness: &mut Harness<'static, PlexureApp>) {
    harness.run_steps(4);
}

fn type_into(harness: &mut Harness<'static, PlexureApp>, label: &str, text: &str) {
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
fn click_name(harness: &mut Harness<'static, PlexureApp>, name: &str) {
    harness.get_by_role_and_label(Role::Button, name).click();
    steps(harness);
}

fn has(harness: &Harness<'static, PlexureApp>, label: &str) -> bool {
    harness.query_all_by_label_contains(label).next().is_some()
}

#[test]
fn hovering_the_version_shows_the_commit() {
    let mut harness = harness(PlexureApp::default());
    let commit = format!("commit {}", plexure_core::COMMIT);
    assert!(!has(&harness, &commit));
    harness
        .get_by_label(&format!("v{}", plexure_core::version()))
        .hover();
    steps(&mut harness);
    assert!(has(&harness, &commit));
}

#[test]
fn hovering_the_name_shows_what_the_word_means() {
    let mut harness = harness(PlexureApp::default());
    assert!(!has(&harness, "weaving together"));
    harness.get_by_label("plexure").hover();
    steps(&mut harness);
    assert!(has(&harness, "weaving together"));
}

#[test]
fn the_title_names_the_file() {
    let mut snapshot = Snapshot::default();
    assert_eq!(window_title(&snapshot), "plexure");
    for file in ["model.py", "examples/model.py", "/elsewhere/model.py"] {
        snapshot.file = Some(file.into());
        assert_eq!(window_title(&snapshot), "plexure - model.py");
    }
}

#[test]
fn the_window_is_given_the_title() {
    let mut harness = harness(PlexureApp::default());
    let commands = |harness: &Harness<'_, PlexureApp>| {
        harness.output().viewport_output[&egui::ViewportId::ROOT]
            .commands
            .clone()
    };
    let title = egui::ViewportCommand::Title("plexure - model.py".into());
    harness.state_mut().snapshot.file = Some("examples/model.py".into());
    harness.step();
    assert!(commands(&harness).contains(&title));
    // Only when it changes.
    harness.step();
    assert!(!commands(&harness).contains(&title));
}

#[test]
fn the_help_menu_shows_the_licenses() {
    let mut harness = harness(PlexureApp::default());
    harness.get_by_label("Help").click();
    steps(&mut harness);
    harness.get_by_label("About plexure").click();
    steps(&mut harness);
    harness.get_by_label(&format!("plexure {}", plexure_core::version()));
    harness.get_by_label("MIT License");
    harness.get_by_label("Third-party licenses").click();
    steps(&mut harness);
    harness.get_by_label("Third-party software in plexure");
    harness.get_by_label("Close").click();
    steps(&mut harness);
    assert!(harness.query_by_label("Third-party licenses").is_none());
}

#[test]
fn the_help_menu_opens_the_documentation_as_a_tab() {
    let (_, mut harness) = connected(sample());
    for _ in 0..2 {
        harness.get_by_label("Help").click();
        steps(&mut harness);
        // The menu entry: the tab has the same name.
        harness
            .get_by_role_and_label(Role::Button, "Documentation")
            .click();
        steps(&mut harness);
    }
    // Once, in front of the graph.
    assert_eq!(
        harness
            .query_all_by_role_and_label(Role::Tab, "Documentation")
            .count(),
        1
    );
    harness.get_by_label("plexure reference");
    // A heading, and mentioned in the text.
    assert!(harness.query_all_by_label("@node()").next().is_some());
    click_tab(&mut harness, "Graph");
    assert!(harness.query_by_label("plexure reference").is_none());
}

#[test]
fn the_toolbar_shows_frame_rate_and_memory() {
    let mock = Mock::new(sample());
    mock.0.borrow_mut().stats = plexure_core::Stats {
        app: Some(100 << 20),
        python: Some(2 << 30),
        vram: Some(512 << 20),
        browser: None,
        pyodide: None,
        pyodide_spare: None,
        sessions: Vec::new(),
    };
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    steps(&mut harness);
    assert!(has(&harness, " fps"));
    // Right of everything else.
    let fps = harness.get_by_label_contains(" fps").rect();
    let total = harness.get_by_label("2.1 GB");
    assert!(total.rect().right() <= fps.left());
    assert!(fps.right() > 1180.0, "{fps:?}");

    total.hover();
    harness.run_steps(40);
    for line in [
        "plexure (Rust): 100 MB",
        "Python session: 2.0 GB",
        "Python VRAM: 512 MB",
    ] {
        harness.get_by_label(line);
    }
    // Asked about once a second, not every frame.
    let before = mock.0.borrow().stats_asked;
    harness.run_steps(120);
    let asked = mock.0.borrow().stats_asked - before;
    assert!((1..=40).contains(&asked), "{asked}");
}

#[test]
fn spinners_do_not_ask_for_every_frame() {
    let (_, mut harness) = connected(sample());
    harness.run_steps(20);
    // `compute` is running.
    assert!(has(&harness, "computing…"));
    let delay = harness.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let wanted = std::time::Duration::from_millis(1)..=std::time::Duration::from_millis(50);
    assert!(wanted.contains(&delay), "{delay:?}");
}

#[test]
fn empty_graph_shows_hint() {
    let harness = harness(PlexureApp::default());
    harness.get_by_label_contains("No compute graph");
    harness.get_by_label("0 nodes · 0 edges · 0 explicit and 0 implicit parameters");
}

#[test]
fn shows_graph_structure_and_tables() {
    let (_, harness) = connected(sample());
    harness.get_by_label("4 nodes · 1 edges · 1 explicit and 2 implicit parameters");
    harness.get_by_label("Some very complex computation");
    harness.get_by_label("value: int");
    harness.get_by_label("y: str  · parameter");
    for name in ["compute", "answer", "bar", "odd", "scale", "bar.y"] {
        harness.get_by_role_and_label(Role::Button, name);
    }
    harness.get_by_label("value of scale");
    harness.get_by_label("value of bar.y");
    harness.get_by_label("unsupported data type: list");
    harness.get_by_label("unsupported data type: dict");
}

#[test]
fn values_are_committed_on_enter_and_computations_are_shown() {
    let (mock, mut harness) = connected(sample());
    let compute = mock.run_of(0);
    assert!(has(&harness, "computing…"));
    harness.get_by_label("compute: running");

    type_into(&mut harness, "scale", "2.5");
    assert_eq!(mock.calls(), ["set scale Some(\"2.5\")"]);

    mock.update(|s| {
        s.engine.done(
            compute,
            Output {
                text: "42".into(),
                ty: "int".into(),
                mismatch: false,
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    assert!(
        harness
            .state()
            .output_texts()
            .contains(&("compute".into(), "42".into()))
    );
    harness.get_by_label("42");
}

#[test]
fn leaving_a_field_untouched_sets_nothing_but_enter_gives_the_empty_string() {
    let (mock, mut harness) = connected(sample());
    harness.get_by_label("value of bar.y").focus();
    steps(&mut harness);
    harness.get_by_label("value of scale").focus();
    steps(&mut harness);
    assert!(mock.calls().is_empty());

    harness.get_by_label("value of bar.y").focus();
    steps(&mut harness);
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert_eq!(mock.calls(), ["set bar.y Some(\"\")"]);

    harness.get_by_label("unset bar.y").click();
    steps(&mut harness);
    assert_eq!(mock.calls()[1], "set bar.y None");
}

#[test]
fn invalid_input_is_marked() {
    let (_, mut harness) = connected(sample());
    type_into(&mut harness, "scale", "abc");
    harness.get_by_label("invalid");
    assert!(harness.state().snapshot().params[0].state.error.is_some());
}

#[test]
fn reset_gives_all_parameters_their_defaults_again() {
    let (mock, mut harness) = connected(limited());
    let disabled = |harness: &Harness<'static, PlexureApp>| {
        let button = harness.get_by_label("Reset parameters");
        button.accesskit_node().is_disabled()
    };
    assert!(disabled(&harness));
    harness.get_by_label("increase k").click();
    steps(&mut harness);
    assert!(!disabled(&harness));
    harness.get_by_label("Reset parameters").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "k").as_deref(), Some("3"));
    assert_eq!(mock.calls().last().map(String::as_str), Some("reset"));
    assert!(disabled(&harness));
}

#[test]
fn nodes_defining_parameters_can_be_left_out_of_the_outputs() {
    let (mock, mut harness) = connected(limited());
    // The row of a node has the button of its menu.
    let rows = |harness: &Harness<'static, PlexureApp>| {
        ["n", "bounds", "select"].map(|n| has(harness, &format!("details of {n}")))
    };
    assert_eq!(rows(&harness), [true, true, true]);
    harness.get_by_label("Show parameter nodes").click();
    steps(&mut harness);
    assert_eq!(rows(&harness), [true, false, true]);

    // But not what there is to see to.
    mock.update(|s| s.engine.set_parameter(s.engine.graph().parameter_keys()[1], Some("Fast".into())));
    steps(&mut harness);
    let n = mock.run_of(0);
    mock.update(|s| s.engine.done(n, Output::default()));
    let bounds = mock.run_of(1);
    mock.update(|s| {
        let failure = Failure {
            message: "no bounds".into(),
            details: String::new(),
        };
        s.engine.failed(bounds, failure);
    });
    steps(&mut harness);
    assert_eq!(rows(&harness), [true, true, true]);

    harness.get_by_label("Show parameter nodes").click();
    steps(&mut harness);
    assert!(!harness.state().hide_parameter_nodes);
}

#[test]
fn bool_parameters_have_an_unset_state() {
    let mut g = GraphBuilder::new();
    g.add_node(
        "n",
        None,
        vec![input("flag", "bool", Binding::Implicit)],
        "bool",
    )
    .unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    harness.get_by_label("true").click();
    steps(&mut harness);
    harness.get_by_label("unset").click();
    steps(&mut harness);
    assert_eq!(mock.calls(), ["set n.flag Some(\"true\")", "set n.flag None"]);
}

#[test]
fn failures_and_unexpected_types_are_shown() {
    let (mock, mut harness) = connected(sample());
    let compute = mock.run_of(0);
    mock.update(|s| {
        s.engine.failed(
            compute,
            Failure {
                message: "ValueError: boom".into(),
                details: "Traceback ...".into(),
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("ValueError: boom");
    harness.get_by_label("upstream failed: compute");

    let (mock, mut harness) = connected(sample());
    let compute = mock.run_of(0);
    mock.update(|s| {
        s.engine.done(
            compute,
            Output {
                text: "four".into(),
                ty: "str".into(),
                mismatch: true,
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("four");
    assert!(harness.query_by_label("warning").is_none());
    open_details(&mut harness, "compute, with warnings");
    harness.get_by_label("warning");
    harness.get_by_label_contains("The type is not as expected");
}

#[test]
fn runs_which_ended_stay_listed_until_cleared() {
    let (mock, mut harness) = connected(sample());
    let compute = mock.run_of(0);
    assert!(!has(&harness, "Clear the runs"));
    mock.update(|s| s.engine.done(compute, Output::default()));
    steps(&mut harness);
    harness.get_by_label("compute: done");
    assert!(!has(&harness, "compute: running"));
    harness.get_by_label("14:00:00");
    harness.get_by_label("1.5 s");

    harness.get_by_label("Clear the runs").click();
    steps(&mut harness);
    assert!(!has(&harness, "compute: done"));
    assert_eq!(mock.calls(), ["clear runs"]);
}

#[test]
fn replaced_runs_are_listed_as_stale() {
    let mut g = GraphBuilder::new();
    g.add_node(
        "slow",
        None,
        vec![input("x", "int", Binding::Implicit)],
        "int",
    )
    .unwrap();
    let (_, mut harness) = connected(g.build().unwrap());
    type_into(&mut harness, "slow.x", "1");
    harness.get_by_label("unset slow.x").click();
    steps(&mut harness);
    harness.get_by_label("slow: stale");
    assert!(has(&harness, "waiting for input"));
}

fn toggle(harness: &mut Harness<'static, PlexureApp>, label: &str) {
    // The first of the toggles, of which every bar has its own.
    harness.query_all_by_label(label).next().unwrap().click();
    steps(harness);
}

fn highlighted(params: &[(ParamKey, Relation)], nodes: &[(usize, Relation)]) -> Highlight {
    Highlight {
        params: params.iter().copied().collect(),
        nodes: nodes.iter().map(|&(n, r)| (NodeId(n), r)).collect(),
    }
}

#[test]
fn clicking_names_selects_only_that_and_clicking_again_clears() {
    let (_, mut harness) = connected(sample());
    click_name(&mut harness, "scale");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Relation::Selected)], &[])
    );

    click_name(&mut harness, "bar");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(2, Relation::Selected)])
    );

    click_name(&mut harness, "bar");
    assert_eq!(harness.state().highlight(), Highlight::default());
}

/// Opens the highlight settings, clicks `label` in them and closes them.
fn choose_highlight(harness: &mut Harness<'static, PlexureApp>, label: &str) {
    toggle(harness, "Highlight settings");
    // The tables have headings of the same names.
    harness
        .query_all_by_label(label)
        .find(|n| matches!(n.accesskit_node().role(), Role::CheckBox | Role::RadioButton))
        .unwrap()
        .click();
    steps(harness);
    toggle(harness, "Highlight settings");
}

#[test]
fn what_is_related_is_highlighted_when_toggled_on() {
    use Relation::{Downstream, Selected, Upstream};
    let (_, mut harness) = connected(sample());
    let y = ParamKey::Implicit {
        node: NodeId(2),
        input: 1,
    };
    click_name(&mut harness, "answer");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(1, Selected)])
    );
    toggle(&mut harness, "Highlight related");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Upstream), (1, Selected)])
    );

    click_name(&mut harness, "compute");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Selected), (1, Downstream)])
    );

    click_name(&mut harness, "bar");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Upstream), (y, Upstream)], &[(2, Selected)])
    );

    click_name(&mut harness, "scale");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Selected)], &[(2, Downstream)])
    );

    // Only one way.
    choose_highlight(&mut harness, "Upstream");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Selected)], &[])
    );
    click_name(&mut harness, "compute");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Selected)])
    );
    choose_highlight(&mut harness, "Downstream");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Selected), (1, Downstream)])
    );

    // Only the chosen types of edges.
    choose_highlight(&mut harness, "Data");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Selected)])
    );
    click_name(&mut harness, "scale");
    choose_highlight(&mut harness, "Parameters");
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Selected)], &[])
    );
}

#[test]
fn what_is_drawn_as_highlighted_follows_the_selection_toggles_and_graph() {
    let (mock, mut harness) = connected(sample());
    let drawn = |harness: &Harness<'static, PlexureApp>| {
        let (_, drawn) = harness.state().highlighted.clone().expect("drawn");
        assert_eq!(*drawn, harness.state().highlight());
        drawn
    };
    click_name(&mut harness, "compute");
    let selected = drawn(&harness);
    // Kept from frame to frame.
    steps(&mut harness);
    assert!(std::rc::Rc::ptr_eq(&selected, &drawn(&harness)));
    toggle(&mut harness, "Highlight related");
    assert_eq!(drawn(&harness).nodes.len(), 2);

    // Nodes of a new graph may depend on each other differently.
    let mut graph = GraphBuilder::new();
    graph.add_node("compute", None, vec![], "int").unwrap();
    mock.update(|state| state.engine.set_graph(graph.build().unwrap()));
    steps(&mut harness);
    assert_eq!(*drawn(&harness), Highlight::default());
}

#[test]
fn the_view_of_the_graph_is_reset_below_it() {
    let (_, mut harness) = connected(sample());
    steps(&mut harness);
    let initial = harness.state().graph_to_screen();
    harness.state_mut().scene_rect =
        Rect::from_min_max(egui::pos2(300.0, 300.0), egui::pos2(900.0, 700.0));
    steps(&mut harness);
    assert_ne!(harness.state().graph_to_screen(), initial);

    // Next to the highlight buttons of the graph, and only there.
    let button = harness.get_by_label("Reset view");
    let rects: BTreeMap<String, Rect> =
        harness.state().highlight_button_rects().iter().cloned().collect();
    assert!(button.rect().left() > rects["graph settings"].right());
    assert_eq!(button.rect().center().y, rects["graph settings"].center().y);
    button.click();
    steps(&mut harness);
    assert_eq!(harness.state().graph_to_screen(), initial);
}

#[test]
fn the_graph_and_the_tables_have_linked_highlight_toggles() {
    let (_, mut harness) = connected(sample());
    steps(&mut harness);
    let rects: BTreeMap<String, Rect> =
        harness.state().highlight_button_rects().iter().cloned().collect();
    let live = tab_rect(&harness, "Inputs & Outputs");
    // One bar in each of the two panels, at their bottom.
    for button in ["highlight", "settings"] {
        assert!(rects[&format!("graph {button}")].right() < live.left());
        let outputs = rects[&format!("outputs {button}")];
        assert!(outputs.left() >= live.left() && outputs.bottom() > 650.0, "{outputs:?}");
    }
    for (index, expected) in [(0, true), (1, false)] {
        harness
            .query_all_by_label("Highlight related")
            .nth(index)
            .unwrap()
            .click();
        steps(&mut harness);
        assert_eq!(harness.state().highlighting(), expected);
        let pressed = harness
            .query_all_by_label("Highlight related")
            .map(|t| t.accesskit_node().toggled())
            .collect::<Vec<_>>();
        assert_eq!(pressed.len(), 2);
        assert_eq!(pressed[0], pressed[1]);
    }
}

#[test]
fn the_log_is_shown_filtered_and_cleared() {
    let (mock, mut harness) = connected(sample());
    // Behind the running computations by default.
    assert_eq!(
        tab_rect(&harness, "Logging").top(),
        tab_rect(&harness, "Runs").top()
    );
    click_tab(&mut harness, "Logging");
    harness.get_by_label("nothing logged");
    let entry = |seq, level: u32, name: &str, message: &str| plexure_core::LogEntry {
        seq,
        record: plexure_core::LogRecord {
            time: "12:00:00.000".into(),
            level,
            level_name: if level < 30 { "INFO" } else { "WARNING" }.into(),
            logger: name.into(),
            message: message.into(),
            node: Some("compute".into()),
        },
    };
    mock.update(|s| {
        s.logs.push(LogUpdate::Server(plexure_core::LogBatch {
            source: 1,
            first: 0,
            entries: vec![
                entry(1, 20, "model", "loading"),
                entry(2, 30, "other", "careful"),
            ],
        }));
    });
    steps(&mut harness);
    let first = "12:00:00.000 INFO     model [compute]: loading";
    let second = "12:00:00.000 WARNING  other [compute]: careful";
    harness.get_by_label(first);
    harness.get_by_label(second);

    harness.get_by_label("Info").click();
    steps(&mut harness);
    assert!(harness.query_by_label(first).is_none());
    harness.get_by_label(second);
    harness.get_by_label("Info").click();
    steps(&mut harness);

    harness.get_by_label("filter by logger").focus();
    steps(&mut harness);
    harness.get_by_label("filter by logger").type_text("mod");
    steps(&mut harness);
    harness.get_by_label(first);
    assert!(harness.query_by_label(second).is_none());

    harness.get_by_label("Clear the log").click();
    steps(&mut harness);
    harness.get_by_label("nothing logged");
    assert_eq!(mock.calls(), ["clear logs"]);
}

#[test]
fn clicking_in_the_graph_selects_like_clicking_the_name() {
    let (_, mut harness) = connected(sample());
    let click = |harness: &mut Harness<'static, PlexureApp>, pos: egui::Pos2| {
        let pos = harness.state().graph_to_screen() * pos;
        harness.hover_at(pos);
        harness.drag_at(pos);
        harness.drop_at(pos);
        steps(harness);
    };
    let selected = |harness: &Harness<'static, PlexureApp>, name: &str| {
        let node = harness.get_by_role_and_label(Role::Button, name);
        node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };

    let compute = harness.state().layout().nodes[0].center();
    click(&mut harness, compute);
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[], &[(0, Relation::Selected)])
    );
    assert!(selected(&harness, "compute"));

    let scale = harness.state().layout().parameters[0].center();
    click(&mut harness, scale);
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(SCALE, Relation::Selected)], &[])
    );
    assert!(selected(&harness, "scale") && !selected(&harness, "compute"));

    // The last row of `bar` is its implicit parameter `y`.
    let bar = harness.state().layout().nodes[2];
    let row = egui::pos2(bar.center().x, bar.bottom() - layout::ROW_HEIGHT / 2.0);
    click(&mut harness, row);
    assert!(selected(&harness, "bar.y"));
    click(&mut harness, row);
    assert_eq!(harness.state().highlight(), Highlight::default());
}

#[test]
fn boxes_can_be_dragged_and_stay_there_after_a_reload() {
    let (mock, mut harness) = connected(sample());
    let before = harness.state().layout().nodes[0].min;
    let start = harness.state().graph_to_screen() * harness.state().layout().nodes[0].center();
    harness.drag_at(start);
    harness.step();
    harness.hover_at(start + egui::vec2(30.0, 40.0));
    harness.step();
    harness.drop_at(start + egui::vec2(30.0, 40.0));
    steps(&mut harness);
    let after = harness.state().layout().nodes[0].min;
    assert!(after.y > before.y && after.x > before.x, "{before:?} {after:?}");

    // A changed graph that still has the node keeps its position.
    let mut bigger = sample().to_builder();
    bigger.add_node("new", None, vec![], "int").unwrap();
    mock.update(|s| s.engine.set_graph(bigger.build().unwrap()));
    steps(&mut harness);
    assert_eq!(harness.state().layout().nodes[0].min, after);
}

#[test]
fn reload_button_reloads() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    harness.get_by_label("Reload").click();
    harness.run();
    assert_eq!(mock.calls(), ["reload"]);

    mock.update(|s| s.engine.set_graph(sample()));
    steps(&mut harness);
    assert!(has(&harness, "answer"));
}

fn open_reload_settings(harness: &mut Harness<'static, PlexureApp>) {
    harness
        .get_by_role_and_label(Role::Button, "Reload settings")
        .click();
    harness.run_steps(4);
}

#[test]
fn the_reload_settings_open_and_close_with_their_button() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    harness.run_steps(4);
    assert!(harness.query_by_label("Do nothing").is_none());
    open_reload_settings(&mut harness);
    harness.get_by_label("Do nothing");
    // The native UI has no browser to compute in.
    assert!(!has(&harness, "Browser nodes"));
    assert!(mock.calls().is_empty());
    open_reload_settings(&mut harness);
    assert!(harness.query_by_label("Do nothing").is_none());
}

#[test]
fn how_browsers_compute_browser_nodes_is_chosen_for_the_session() {
    let mock = Mock::new(GraphBuilder::new().build().unwrap());
    mock.0.borrow_mut().in_browser = true;
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    open_reload_settings(&mut harness);
    // One worker unless chosen otherwise, which needs no telling.
    assert_eq!(harness.state().pyodide_mode(), PyodideMode::One);
    assert!(mock.calls().is_empty());
    for (label, mode) in [
        ("Off: compute on the server", PyodideMode::Off),
        ("Two workers: one spare", PyodideMode::Two),
        ("One worker in the browser", PyodideMode::One),
    ] {
        harness.get_by_label(label).click();
        harness.run_steps(4);
        assert_eq!(harness.state().pyodide_mode(), mode);
        assert_eq!(mock.calls().last(), Some(&format!("pyodide {mode:?}")));
    }
    assert_eq!(mock.calls().len(), 3);
    // Another tab chose.
    mock.update(|s| s.pyodide = Some(PyodideMode::Off));
    steps(&mut harness);
    assert_eq!(harness.state().pyodide_mode(), PyodideMode::Off);
    assert_eq!(mock.calls().len(), 3);
}

#[test]
fn nothing_is_reloaded_by_default() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    harness.run_steps(20);
    assert!(mock.calls().is_empty());
    assert_eq!(harness.state().on_change(), OnChange::Ignore);
}

#[test]
fn watching_checks_for_changes_and_disables_reload() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    open_reload_settings(&mut harness);
    harness.get_by_label("Reload automatically").click();
    harness.run_steps(20);
    assert_eq!(harness.state().on_change(), OnChange::Reload);
    assert_eq!(mock.calls(), ["watch Reload"]);
    assert!(harness.get_by_label("Reload").accesskit_node().is_disabled());
}

#[test]
fn a_change_can_highlight_the_reload_button_instead() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    open_reload_settings(&mut harness);
    harness.get_by_label("Highlight the Reload button").click();
    harness.run_steps(20);
    assert_eq!(mock.calls(), ["watch Highlight"]);
    assert!(!harness.state().reload_needed());

    mock.update(|s| s.file_changed = true);
    steps(&mut harness);
    assert!(harness.state().reload_needed());
    let reload = harness.get_by_label("Reload");
    assert!(!reload.accesskit_node().is_disabled());
    reload.click();
    harness.run_steps(4);
    assert!(mock.calls().iter().any(|c| c == "reload"));

    // Only highlighted where that was chosen.
    harness.get_by_label("Do nothing").click();
    harness.run_steps(4);
    assert!(!harness.state().reload_needed());
}

#[test]
fn watching_does_not_keep_the_ui_from_idling() {
    let (mock, mut harness) = connected(GraphBuilder::new().build().unwrap());
    open_reload_settings(&mut harness);
    harness.get_by_label("Highlight the Reload button").click();
    harness.run_steps(40);
    assert_eq!(mock.calls(), ["watch Highlight"]);
    let output = &harness.output().viewport_output[&egui::ViewportId::ROOT];
    let delay = output.repaint_delay;
    assert!(delay > std::time::Duration::from_millis(500), "{delay:?}");
}

#[test]
fn without_a_backend_reloading_is_disabled() {
    let mut harness = harness(PlexureApp::default());
    open_reload_settings(&mut harness);
    // Nor is there a browser to compute in.
    assert!(harness.query_by_label("Browser nodes").is_none());
    for label in ["Reload", "Highlight the Reload button", "Reload automatically"] {
        assert!(harness.get_by_label(label).accesskit_node().is_disabled());
    }
}

#[test]
fn failed_load_shows_the_complete_error_and_keeps_the_graph() {
    let (mock, mut harness) = connected(sample());
    let traceback = "Traceback (most recent call last):\n  File \"nodebook.py\", line 3\nRuntimeError: boom";
    mock.update(|s| s.error = Some(traceback.into()));
    steps(&mut harness);
    harness.get_by_label("Failed to load the graph");
    harness.get_by_label_contains("RuntimeError: boom");
    harness.get_by_label_contains("nodebook.py");
    assert!(has(&harness, "answer")); // still the previous graph

    mock.update(|s| s.error = None);
    steps(&mut harness);
    assert!(harness.query_by_label("Failed to load the graph").is_none());
}

#[test]
fn starts_from_a_snapshot_with_an_error() {
    let app = PlexureApp::from_snapshot(Snapshot {
        error: Some("SyntaxError: nope".into()),
        ..Snapshot::default()
    });
    let harness = harness(app);
    harness.get_by_label_contains("SyntaxError: nope");
}

#[test]
fn the_initial_view_shows_every_box() {
    let (_, mut harness) = connected(sample());
    steps(&mut harness);
    let app = harness.state();
    let screen = harness.ctx.content_rect();
    for &rect in &app.layout().nodes {
        let shown = app.graph_to_screen() * rect;
        assert!(screen.contains_rect(shown), "{shown:?} not in {screen:?}");
    }
}

/// What [`Mock`] draws with the SVG backend.
const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
<rect width="40" height="20" fill="#ff0000"/></svg>"##;

const ROWS: u64 = 10_000_000;

/// A session with a computed data frame of [`ROWS`] rows, its table open.
fn with_table() -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = GraphBuilder::new();
    g.add_node("frame", None, vec![], "polars.DataFrame")
        .unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    let column = |name: &str| Column {
        name: name.into(),
        dtype: "Int64".into(),
    };
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: format!("{ROWS} rows × 2 columns"),
                ty: "DataFrame".into(),
                mismatch: false,
                table: Some(TableInfo {
                    rows: ROWS,
                    columns: [column("a"), column("b")].into(),
                }),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    (mock, harness)
}

#[test]
fn data_frames_are_shown_as_tables_fetching_only_what_is_in_view() {
    let (mock, harness) = with_table();
    // In the window; the output table has only the button.
    harness.get_by_label("10000000 rows × 2 columns");
    harness.get_by_label("c0 r0");
    harness.get_by_label("c1 r5");
    assert!(harness.query_by_label("c0 r500").is_none());
    let queries = mock.0.borrow().queries.clone();
    assert_eq!(queries.len(), 1, "{queries:?}");
    assert_eq!((queries[0].offset, queries[0].limit), (0, 100));
}

#[test]
fn the_scroll_bar_reaches_the_last_row() {
    let (mock, mut harness) = with_table();
    let bar = harness.get_by_label("scroll table of frame").rect();
    harness.drag_at(bar.center_top() + egui::vec2(0.0, 2.0));
    harness.step();
    harness.hover_at(bar.center_bottom() + egui::vec2(0.0, 50.0));
    harness.step();
    harness.drop_at(bar.center_bottom() + egui::vec2(0.0, 50.0));
    steps(&mut harness);
    harness.get_by_label("c0 r9999999");
    let last = mock.0.borrow().queries.last().unwrap().clone();
    assert!(last.offset >= ROWS - 200, "{last:?}");
}

#[test]
fn clicking_a_column_header_cycles_the_sort_order() {
    let (mock, mut harness) = with_table();
    let sort = |mock: &Mock| mock.0.borrow().queries.last().unwrap().sort;
    harness.get_by_label("sort by b").click();
    steps(&mut harness);
    assert_eq!(
        sort(&mock),
        Some(Sort {
            column: 1,
            descending: false
        })
    );
    harness.get_by_label("sort by b (ascending)").click();
    steps(&mut harness);
    assert!(sort(&mock).unwrap().descending);
    harness.get_by_label("c0 r9999999");
    harness.get_by_label("sort by b (descending)").click();
    steps(&mut harness);
    assert_eq!(sort(&mock), None);
    harness.get_by_label("c0 r0");
}

#[test]
fn columns_can_be_hidden_and_unhidden() {
    let (_, mut harness) = with_table();
    harness.get_by_label("Columns").click();
    steps(&mut harness);
    harness.get_by_label("column a").click();
    steps(&mut harness);
    assert!(harness.query_by_label("c0 r0").is_none());
    harness.get_by_label("c1 r0");
    harness.get_by_label_contains("Columns (1 hidden)");

    harness.get_by_label("column a").click();
    steps(&mut harness);
    harness.get_by_label("c0 r0");

    harness.get_by_label("Hide all").click();
    steps(&mut harness);
    harness.get_by_label("all columns are hidden");
    harness.get_by_label("Show all").click();
    steps(&mut harness);
    harness.get_by_label("c1 r0");
}

#[test]
fn data_frame_parameters_are_unsupported() {
    let mut g = GraphBuilder::new();
    g.add_node(
        "n",
        None,
        vec![input("frame", "polars.DataFrame", Binding::Implicit)],
        "int",
    )
    .unwrap();
    let (_, harness) = connected(g.build().unwrap());
    harness.get_by_label("unsupported data type: polars.DataFrame");
}

fn batch_info() -> ImageInfo {
    ImageInfo {
        #[cfg(feature = "imgui")]
        imgui: false,
        dims: Some("BxHxWx3".into()),
        batch: Some(5),
        width: 4,
        height: 2,
        channels: 3,
        dtype: "uint8".into(),
        note: None,
        vmin: None,
        vmax: None,
        figure: false,
    }
}

/// A node `img` with `@image`, computed with the given result.
fn with_image(output: Output) -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = GraphBuilder::new();
    let node = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[node.0].image = Some(ImageSpec::new("BxHxWx3", None, None).unwrap());
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| s.engine.done(run, output));
    steps(&mut harness);
    (mock, harness)
}

fn with_open_image() -> (Mock, Harness<'static, PlexureApp>) {
    let (mock, mut harness) = with_image(Output {
        text: "batch of 5 images".into(),
        ty: "ndarray".into(),
        image: Some(Box::new(batch_info())),
        ..Output::default()
    });
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    (mock, harness)
}

#[test]
fn large_images_are_converted_over_several_frames() {
    let (mock, mut harness) = with_image(Output {
        text: "batch of 5 images".into(),
        ty: "ndarray".into(),
        image: Some(Box::new(ImageInfo {
            #[cfg(feature = "imgui")]
            imgui: false,
            width: 2500,
            height: 1100,
            ..batch_info()
        })),
        ..Output::default()
    });
    mock.0.borrow_mut().image_size = Some((2500, 1100));
    harness.get_by_label("show image of img").click();
    // Frames until an image with `index` is shown.
    let frames_until = |harness: &mut Harness<'static, PlexureApp>, index| {
        for frames in 1..30 {
            harness.step();
            let shown = harness.state().shown_images();
            if shown.first().is_some_and(|s| s.index == index) {
                assert_eq!(shown[0].size, [2500, 1100]);
                return frames;
            }
            // What was there before stays meanwhile.
            if index > 0 {
                assert_eq!(shown[0].index, index - 1);
            }
        }
        panic!("image {index} is not shown");
    };
    // At least a frame per megapixel.
    assert!(frames_until(&mut harness, 0) >= 3);
    harness.get_by_label("next image of img").click();
    assert!(frames_until(&mut harness, 1) >= 3);
    let queries = mock.0.borrow().image_queries.len();
    assert_eq!(queries, 2);
}

#[test]
fn overlays_of_nodes_are_drawn_on_images_and_can_be_hidden() {
    let mut g = GraphBuilder::new();
    let boxes = g.add_node("boxes", None, vec![], "list").unwrap();
    let img = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("BxHxWx3", None, None).unwrap());
    g.nodes[img.0].overlays = vec![boxes];
    let (mock, mut harness) = connected(g.build().unwrap());
    let requests = mock.0.borrow_mut().engine.take_requests();
    let run_of = |node| {
        let found = requests.iter().find_map(|r| match r {
            Request::Run { run, node: n, .. } if *n == node => Some(*run),
            _ => None,
        });
        found.expect("a run was requested")
    };
    let (boxes, img) = (run_of(0), run_of(1));
    mock.update(|s| {
        s.engine.done(
            img,
            Output {
                image: Some(Box::new(batch_info())),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);
    // The image does not wait for its overlays.
    assert!(shown_image(&harness).shapes.is_empty());

    mock.update(|s| s.engine.done(boxes, Output::default()));
    steps(&mut harness);
    let shown = shown_image(&harness);
    let [(rect, label)] = &shown.shapes[..] else {
        panic!("{:?}", shown.shapes);
    };
    assert_eq!(label.as_deref(), Some("box"));
    let scale = shown.image_rect.width() / 4.0;
    assert!((rect.min - shown.image_rect.min).length() < 0.1);
    assert!((rect.size() - egui::vec2(2.0, 1.0) * scale).length() < 0.1);
    harness.hover_at(rect.center());
    steps(&mut harness);
    assert!(shown_image(&harness).hover.unwrap().ends_with("⬜ box"));

    // Also for the next image of the batch.
    harness.get_by_label("next image of img").click();
    steps(&mut harness);
    assert_eq!(shown_image(&harness).shapes.len(), 1);
    let queries = mock.0.borrow().image_queries.clone();
    let overlays: Vec<u64> = queries.iter().filter(|q| q.overlay).map(|q| q.index).collect();
    assert_eq!(overlays, [0, 1]);

    harness.get_by_label("overlays of img").click();
    steps(&mut harness);
    assert!(shown_image(&harness).shapes.is_empty());
}

#[test]
fn rectangles_are_drawn_moved_removed_and_listed_on_annotated_images() {
    use plexure_core::annotations::{Item, NodeAnnotations};
    use plexure_core::graph::{Annotate, Layer, ShapeKind};
    use plexure_core::{Change, Edit};

    let mut g = GraphBuilder::new();
    let img = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("HxWx3", None, None).unwrap());
    let layers = vec![Layer {
        name: "Rectangle".into(),
        shape: ShapeKind::Rectangle,
        fields: Vec::new(),
    }];
    g.nodes[img.0].annotate = Some(Annotate { layers, key: None });
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let image = Some(Box::new(ImageInfo {
            #[cfg(feature = "imgui")]
            imgui: false,
            batch: None,
            dims: Some("HxWx3".into()),
            width: 100,
            height: 50,
            ..batch_info()
        }));
        s.engine.done(
            run,
            Output {
                image,
                ..Output::default()
            },
        )
    });
    mock.0.borrow_mut().image_size = Some((100, 50));
    let show = |mock: &Mock, items: Vec<Item>| {
        let annotations = NodeAnnotations {
            at: Some("here".into()),
            layers: vec![items],
            undo: true,
            ..NodeAnnotations::default()
        };
        mock.update(|s| s.annotations = [(img, annotations)].into());
    };
    show(&mock, Vec::new());
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);

    let edits = |mock: &Mock| -> Vec<Change> {
        let edits: Vec<Edit> = std::mem::take(&mut mock.0.borrow_mut().edits);
        assert!(edits.iter().all(|e| e.at == "here" && e.node == img));
        edits.into_iter().map(|e| e.change).collect()
    };
    // The middle of image pixel coordinates on the screen.
    let at = |harness: &Harness<'static, PlexureApp>, x: f32, y: f32| {
        let shown = shown_image(harness);
        shown.image_rect.min + egui::vec2(x, y) * shown.image_rect.width() / 100.0
    };
    let drag = |harness: &mut Harness<'static, PlexureApp>, from, to| {
        harness.drag_at(from);
        harness.step();
        harness.hover_at(to);
        harness.step();
        harness.drop_at(to);
        steps(harness);
    };
    let rectangle = |x: f64, y: f64, w: f64, h: f64| Shape::Rectangle {
        x,
        y,
        w,
        h,
        label: None,
        color: None,
    };

    let (from, to) = (at(&harness, 10.0, 10.0), at(&harness, 40.0, 30.0));
    drag(&mut harness, from, to);
    let added = rectangle(10.0, 10.0, 30.0, 20.0);
    let expected = Change::Add {
        layer: 0,
        index: Some(0),
        values: Vec::new(),
        shape: added.clone(),
    };
    assert_eq!(edits(&mock), [expected]);
    // Shown before it is there.
    assert_eq!(shown_image(&harness).annotations.len(), 1);

    show(
        &mock,
        vec![Item {
            id: 7,
            index: None,
            values: Vec::new(),
            shape: added,
        }],
    );
    steps(&mut harness);
    // The new one is selected: the arrows move it.
    harness.hover_at(at(&harness, 80.0, 40.0));
    harness.key_press(egui::Key::ArrowRight);
    steps(&mut harness);
    let moved = Change::Update {
        layer: 0,
        id: 7,
        shape: rectangle(11.0, 10.0, 30.0, 20.0),
        values: Vec::new(),
    };
    assert_eq!(edits(&mock), [moved]);

    // Dragging its inside moves it, its corner resizes it.
    let original = |harness: &mut Harness<'static, PlexureApp>| {
        // Another one first, as after the change was made and taken back.
        for x in [11.0, 10.0] {
            let shape = rectangle(x, 10.0, 30.0, 20.0);
            show(
                &mock,
                vec![Item {
                    id: 7,
                    index: None,
                    values: Vec::new(),
                    shape,
                }],
            );
            steps(harness);
        }
    };
    original(&mut harness);
    let (from, to) = (at(&harness, 25.0, 20.0), at(&harness, 35.0, 25.0));
    drag(&mut harness, from, to);
    original(&mut harness);
    let (from, to) = (at(&harness, 40.0, 30.0), at(&harness, 50.0, 45.0));
    drag(&mut harness, from, to);
    let update = |shape| Change::Update {
        layer: 0,
        id: 7,
        shape,
        values: Vec::new(),
    };
    assert_eq!(
        edits(&mock),
        [
            update(rectangle(20.0, 15.0, 30.0, 20.0)),
            update(rectangle(10.0, 10.0, 40.0, 35.0)),
        ]
    );

    harness.hover_at(at(&harness, 80.0, 40.0));
    harness.key_press(egui::Key::Delete);
    steps(&mut harness);
    assert_eq!(edits(&mock), [Change::Remove { layer: 0, id: 7 }]);
    harness.get_by_label("removal of annotation 1 of img").click();
    steps(&mut harness);
    harness.get_by_label("undo of img").click();
    steps(&mut harness);
    assert_eq!(
        edits(&mock),
        [Change::Remove { layer: 0, id: 7 }, Change::Undo]
    );

    // Panning draws nothing.
    harness.get_by_label("pan tool of img").click();
    steps(&mut harness);
    let (from, to) = (at(&harness, 60.0, 10.0), at(&harness, 70.0, 20.0));
    drag(&mut harness, from, to);
    assert_eq!(edits(&mock), []);
}

#[test]
fn points_are_clicked_and_polygons_drawn_corner_by_corner() {
    use plexure_core::annotations::NodeAnnotations;
    use plexure_core::graph::{Annotate, Layer, ShapeKind};
    use plexure_core::Change;

    let mut g = GraphBuilder::new();
    let img = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("HxWx3", None, None).unwrap());
    let layer = |name: &str, shape| Layer {
        name: name.into(),
        shape,
        fields: Vec::new(),
    };
    let layers = vec![
        layer("Point", ShapeKind::Point),
        layer("Polygon", ShapeKind::Polygon),
    ];
    g.nodes[img.0].annotate = Some(Annotate { layers, key: None });
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let image = Some(Box::new(ImageInfo {
            #[cfg(feature = "imgui")]
            imgui: false,
            batch: None,
            dims: Some("HxWx3".into()),
            width: 100,
            height: 50,
            ..batch_info()
        }));
        s.engine.done(
            run,
            Output {
                image,
                ..Output::default()
            },
        )
    });
    mock.0.borrow_mut().image_size = Some((100, 50));
    mock.update(|s| {
        let annotations = NodeAnnotations {
            at: Some("here".into()),
            layers: vec![Vec::new(), Vec::new()],
            ..NodeAnnotations::default()
        };
        s.annotations = [(img, annotations)].into();
    });
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);

    let click = |harness: &mut Harness<'static, PlexureApp>, x: f32, y: f32| {
        let shown = shown_image(harness);
        let at = shown.image_rect.min + egui::vec2(x, y) * shown.image_rect.width() / 100.0;
        harness.hover_at(at);
        harness.step();
        harness.drag_at(at);
        harness.step();
        harness.drop_at(at);
        // Long enough for the next click not to be a double one.
        for _ in 0..30 {
            harness.step();
        }
    };
    let changes = |mock: &Mock| -> Vec<Change> {
        let edits = std::mem::take(&mut mock.0.borrow_mut().edits);
        edits.into_iter().map(|e| e.change).collect()
    };

    click(&mut harness, 20.0, 10.0);
    let point = Shape::Point {
        x: 20.0,
        y: 10.0,
        label: None,
        color: None,
    };
    assert_eq!(
        changes(&mock),
        [Change::Add {
            layer: 0,
            index: Some(0),
            values: Vec::new(),
            shape: point
        }]
    );

    harness.get_by_label("polygon tool of img").click();
    steps(&mut harness);
    click(&mut harness, 40.0, 10.0);
    click(&mut harness, 80.0, 10.0);
    click(&mut harness, 90.0, 20.0);
    // The last one is taken back again.
    harness.key_press(egui::Key::Backspace);
    steps(&mut harness);
    click(&mut harness, 60.0, 40.0);
    assert_eq!(changes(&mock), []);
    // The first corner closes it.
    click(&mut harness, 40.0, 10.0);
    let polygon = Shape::Polygon {
        points: vec![[40.0, 10.0], [80.0, 10.0], [60.0, 40.0]],
        label: None,
        color: None,
    };
    assert_eq!(
        changes(&mock),
        [Change::Add {
            layer: 1,
            index: Some(0),
            values: Vec::new(),
            shape: polygon
        }]
    );
    harness.get_by_label("point list of img");
}

#[test]
fn annotations_of_models_have_widgets_for_their_fields() {
    use plexure_core::annotations::{Item, NodeAnnotations};
    use plexure_core::graph::{Annotate, Layer, LayerField, ShapeKind};
    use plexure_core::{Change, Choices};

    let mut g = GraphBuilder::new();
    let img = g.add_node("img", None, vec![], "ndarray").unwrap();
    g.nodes[img.0].image = Some(ImageSpec::new("HxWx3", None, None).unwrap());
    let field = |name: &str, ty: &str, choices: Option<&[&str]>, default: &str| LayerField {
        name: name.into(),
        ty: ty.into(),
        choices: choices.map(|c| Choices {
            options: c.iter().map(|&o| o.to_owned()).collect(),
            multiple: false,
        }),
        default: default.into(),
    };
    let layers = vec![Layer {
        name: "Defect".into(),
        shape: ShapeKind::Point,
        fields: vec![
            field("verdict", "Verdict", Some(&["GOOD", "BAD"]), "GOOD"),
            field("seen", "bool", None, "false"),
        ],
    }];
    g.nodes[img.0].annotate = Some(Annotate { layers, key: None });
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let image = Some(Box::new(ImageInfo {
            #[cfg(feature = "imgui")]
            imgui: false,
            batch: None,
            dims: Some("HxWx3".into()),
            ..batch_info()
        }));
        s.engine.done(
            run,
            Output {
                image,
                ..Output::default()
            },
        )
    });
    let shape = Shape::Point {
        x: 1.0,
        y: 1.0,
        label: None,
        color: None,
    };
    mock.update(|s| {
        let item = Item {
            id: 3,
            index: None,
            shape: shape.clone(),
            values: vec!["BAD".into(), "false".into()],
        };
        let annotations = NodeAnnotations {
            at: Some("here".into()),
            layers: vec![vec![item]],
            ..NodeAnnotations::default()
        };
        s.annotations = [(img, annotations)].into();
    });
    steps(&mut harness);
    harness.get_by_label("show image of img").click();
    steps(&mut harness);

    // Without a label, the first choice is shown.
    harness.get_by_label("new verdict of img");
    harness.get_by_label("seen of annotation 1 of img").click();
    steps(&mut harness);
    let changes: Vec<Change> = std::mem::take(&mut mock.0.borrow_mut().edits)
        .into_iter()
        .map(|e| e.change)
        .collect();
    assert_eq!(
        changes,
        [Change::Update {
            layer: 0,
            id: 3,
            shape,
            values: vec!["BAD".into(), "true".into()],
        }]
    );
}

fn disabled(harness: &Harness<'static, PlexureApp>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().is_disabled()
}

fn shown_image(harness: &Harness<'static, PlexureApp>) -> ShownImage {
    harness.state().shown_images().remove(0)
}

#[test]
fn batches_are_stepped_through_fetching_one_image_at_a_time() {
    let (mock, mut harness) = with_open_image();
    let indices = |mock: &Mock| -> Vec<u64> {
        let state = mock.0.borrow();
        state.image_queries.iter().map(|q| q.index).collect()
    };
    harness.get_by_label("4 × 2 pixels · RGB · uint8 · values 0 to 255");
    assert_eq!(indices(&mock), [0]);
    assert!(disabled(&harness, "previous image of img"));

    harness.get_by_label("next image of img").click();
    steps(&mut harness);
    harness.get_by_label("next image of img").click();
    steps(&mut harness);
    harness.get_by_label("previous image of img").click();
    steps(&mut harness);
    assert_eq!(indices(&mock), [0, 1, 2, 1]);
    assert_eq!(shown_image(&harness).index, 1);

    // Typing an index; one beyond the batch is clamped.
    harness.get_by_label("image index of img").click();
    steps(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.event(egui::Event::Text("40".into()));
    steps(&mut harness);
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert_eq!(indices(&mock), [0, 1, 2, 1, 4]);
    assert!(disabled(&harness, "next image of img"));
}

#[test]
fn hovering_a_pixel_shows_its_index_and_exact_values() {
    let (_, mut harness) = with_open_image();
    harness.get_by_label("next image of img").click();
    steps(&mut harness);
    let shown = shown_image(&harness);
    assert_eq!(shown.size, [4, 2]);
    let scale = shown.image_rect.width() / 4.0;
    // The middle of the pixel at x 2, y 1.
    harness.hover_at(shown.image_rect.min + egui::vec2(2.5, 1.5) * scale);
    steps(&mut harness);
    let expected = "x 2, y 1 · index [1, 1, 2, :]\nR: 60   G: 1   B: 255";
    assert_eq!(shown_image(&harness).hover.as_deref(), Some(expected));
    harness.get_by_label(expected);

    // Outside the image there is nothing to tell.
    harness.hover_at(egui::pos2(1.0, 1.0));
    steps(&mut harness);
    assert_eq!(shown_image(&harness).hover, None);
}

#[test]
fn documents_have_the_whole_window_with_the_button_or_the_f_key() {
    let (_, mut harness) = with_open_image();
    let shown = shown_image(&harness);
    harness.get_by_label("Help");
    // The key, with the pointer over the document.
    harness.hover_at(shown.view.center());
    steps(&mut harness);
    harness.key_press(egui::Key::F);
    steps(&mut harness);
    assert!(harness.query_by_label("Help").is_none());
    assert!(harness.query_by_label("Graph").is_none());
    let full = shown_image(&harness);
    assert!(full.view.width() > shown.view.width());
    // The button, which is not there without the pointer.
    harness.get_by_label("🗕").click();
    steps(&mut harness);
    harness.get_by_label("Help");
    // Escape ends it too.
    harness.hover_at(shown_image(&harness).view.center());
    steps(&mut harness);
    harness.get_by_label("⛶").click();
    steps(&mut harness);
    assert!(harness.query_by_label("Help").is_none());
    harness.key_press(egui::Key::Escape);
    steps(&mut harness);
    harness.get_by_label("Help");
}

#[test]
fn the_pixel_tooltip_can_be_turned_off_for_all_images() {
    let (_, mut harness) = with_open_image();
    let shown = shown_image(&harness);
    harness.hover_at(shown.image_rect.center());
    steps(&mut harness);
    assert!(shown_image(&harness).hover.is_some());
    harness.get_by_label_contains("index [");
    harness.get_by_label("pixel tooltip of img").click();
    steps(&mut harness);
    assert!(harness.state().hide_pixel_tooltip);
    harness.hover_at(shown_image(&harness).image_rect.center());
    steps(&mut harness);
    assert!(harness.query_by_label_contains("index [").is_none());
}

#[test]
fn images_can_be_zoomed_panned_and_fitted_again() {
    let (_, mut harness) = with_open_image();
    let fitted = shown_image(&harness);
    assert!(fitted.view.expand(0.5).contains_rect(fitted.image_rect));

    // Zooming keeps the point under the pointer where it is.
    let pointer = fitted.image_rect.center() + egui::vec2(40.0, 10.0);
    let point = |s: &ShownImage| (pointer - s.image_rect.min) / s.image_rect.width();
    harness.hover_at(pointer);
    harness.event(egui::Event::Zoom(2.0));
    steps(&mut harness);
    let zoomed = shown_image(&harness);
    assert!((zoomed.image_rect.width() - 2.0 * fitted.image_rect.width()).abs() < 0.1);
    assert!((point(&zoomed) - point(&fitted)).length() < 0.001);

    let from = zoomed.view.center();
    harness.drag_at(from);
    harness.step();
    harness.hover_at(from + egui::vec2(30.0, 20.0));
    harness.step();
    harness.drop_at(from + egui::vec2(30.0, 20.0));
    steps(&mut harness);
    let panned = shown_image(&harness);
    let moved = panned.image_rect.min - zoomed.image_rect.min;
    assert!((moved - egui::vec2(30.0, 20.0)).length() < 1.0, "{moved:?}");

    harness.get_by_label("Fit").click();
    steps(&mut harness);
    assert_eq!(shown_image(&harness).image_rect, fitted.image_rect);
}

#[test]
fn arrays_that_cannot_be_shown_as_images_say_why() {
    let (_, harness) = with_image(Output {
        text: "[1 2 3]".into(),
        ty: "ndarray".into(),
        image_error: Some("ValueError: wrong shape".into()),
        ..Output::default()
    });
    harness.get_by_label("[1 2 3]");
    assert!(harness.query_by_label("show image of img").is_none());
    let mut harness = harness;
    open_details(&mut harness, "img, with warnings");
    harness.get_by_label_contains("Cannot show this as an image: ValueError: wrong shape");
}

#[test]
fn text_which_does_not_fit_can_be_opened_in_a_tab() {
    let mut g = GraphBuilder::new();
    for name in ["short", "long", "lines"] {
        g.add_node(name, None, vec![], "str").unwrap();
    }
    let long = "a long text ".repeat(30);
    let (mock, mut harness) = connected(g.build().unwrap());
    let requests = mock.0.borrow_mut().engine.take_requests();
    mock.update(|s| {
        for request in requests {
            let Request::Run { run, node, .. } = request else {
                continue;
            };
            let output = Output {
                text: ["brief", &long, "first\nsecond"][node].into(),
                ty: "str".into(),
                ..Output::default()
            };
            s.engine.done(run, output);
        }
    });
    steps(&mut harness);
    assert!(harness.query_by_label("show text of short").is_none());
    harness.get_by_label("show text of lines");

    // The buttons are right of the values, however long these are.
    let rect = |harness: &Harness<'static, PlexureApp>, label: &str| {
        harness.get_by_label(label).rect()
    };
    let open = rect(&harness, "show text of long");
    let menu = rect(&harness, "details of long");
    assert!(open.right() <= menu.left());
    assert_eq!(menu.left(), rect(&harness, "details of short").left());
    assert!(menu.right() <= 1200.0);

    harness.get_by_label("show text of lines").click();
    steps(&mut harness);
    assert!(has_tab(&harness, &format!("{} lines", icons::OPEN)));
    harness.get_by_label("first\nsecond");
}

/// Opens the menu of a node in the output table; `of` is its name, followed by
/// ", with warnings" if it has any.
fn open_details(harness: &mut Harness<'static, PlexureApp>, of: &str) {
    harness.get_by_label(&format!("details of {of}")).click();
    harness.run_steps(3);
}

/// Ticks or unticks an entry of the "View" menu.
fn toggle_view(harness: &mut Harness<'static, PlexureApp>, entry: &str) {
    harness.get_by_label("View").click();
    steps(harness);
    harness.get_by_role_and_label(Role::CheckBox, entry).click();
    steps(harness);
}

/// A session without a file, offering `top.py` and `sub/inner.py`.
fn browsing() -> (Mock, Harness<'static, PlexureApp>) {
    let mock = Mock::new(GraphBuilder::new().build().unwrap());
    let entry = |name: &str, is_dir| Entry {
        name: name.into(),
        is_dir,
    };
    mock.update(|s| {
        s.root = Some("/project".into());
        s.dirs.insert(
            String::new(),
            vec![entry("sub", true), entry("top.py", false)],
        );
        s.dirs.insert("sub".into(), vec![entry("inner.py", false)]);
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    (mock, harness(app))
}

#[test]
fn without_a_file_the_browser_is_open_and_a_file_can_be_chosen() {
    let (mock, mut harness) = browsing();
    steps(&mut harness);
    assert!(has(&harness, "No file loaded"));
    harness.get_by_label("/project");
    // Only the root is listed so far.
    assert_eq!(mock.calls(), ["list \"\""]);
    assert!(!has(&harness, "open sub/inner.py"));

    harness.get_by_label("sub/").click();
    steps(&mut harness);
    assert_eq!(mock.calls()[1], "list \"sub\"");
    harness.get_by_label("open sub/inner.py").click();
    steps(&mut harness);
    assert_eq!(mock.calls()[2], "open sub/inner.py");
    // The browser stays; the toolbar names the file.
    harness.get_by_label("open top.py");
    harness.get_by_label("sub/inner.py");

    // Closing and reopening lists anew, with the way to the file opened.
    toggle_view(&mut harness, "File browser");
    assert!(!has(&harness, "open top.py"));
    toggle_view(&mut harness, "File browser");
    harness.get_by_label("open sub/inner.py");
    harness.get_by_label("open top.py");
    assert_eq!(mock.calls()[3..], ["list \"\"", "list \"sub\""]);
}

#[test]
fn the_root_can_be_changed_and_is_remembered() {
    let memory = Memory::default();
    let (mock, _) = browsing();
    mock.update(|s| s.can_change_root = true);
    let mut harness = started(&mock, &memory);
    let change = |harness: &mut Harness<'static, PlexureApp>| {
        harness.get_by_label("Change root folder").click();
        steps(harness);
    };
    change(&mut harness);
    // Browsing to a folder in it.
    harness.get_by_label("a/").click();
    steps(&mut harness);
    harness.get_by_label("Use this folder").click();
    steps(&mut harness);
    assert!(mock.calls().contains(&"root /project/a".to_owned()));
    assert!(!has(&harness, "Use this folder"));
    // The browser shows it, listed anew.
    harness.get_by_label("/project/a");
    assert_eq!(harness.state().recent_roots(), ["/project/a", "/project"]);
    drop(harness);

    // After a restart the history is still there.
    let mut harness = started(&mock, &memory);
    change(&mut harness);
    harness.get_by_label("Recent");
    harness
        .get_by_label("remove /project from the history")
        .click();
    steps(&mut harness);
    assert_eq!(harness.state().recent_roots(), ["/project/a"]);
    assert!(!has(&harness, "Recent"));
}

#[test]
fn the_history_of_roots_leads_back() {
    let (mock, _) = browsing();
    mock.update(|s| s.can_change_root = true);
    let mut harness = started(&mock, &Memory::default());
    mock.update(|s| s.root = Some("/other".into()));
    steps(&mut harness);
    harness.get_by_label("Change root folder").click();
    steps(&mut harness);
    harness.get_by_label("/project").click();
    steps(&mut harness);
    assert!(mock.calls().contains(&"root /project".to_owned()));
}

#[test]
fn the_root_cannot_always_be_changed() {
    let (_, mut harness) = browsing();
    steps(&mut harness);
    assert!(!has(&harness, "Change root folder"));
}

#[test]
fn files_show_their_docstring_on_hover() {
    let (mock, mut harness) = browsing();
    mock.update(|s| {
        let doc = "What **top** does.".to_owned();
        s.file_docs.insert("top.py".into(), doc);
    });
    steps(&mut harness);
    harness.get_by_label("open top.py").hover();
    harness.run_steps(60);
    harness.get_by_label_contains("What");
    assert_eq!(mock.0.borrow().docs_asked, ["top.py"]);
}

#[test]
fn names_show_their_documentation_on_hover_and_long_ones_in_a_window() {
    let mut g = GraphBuilder::new();
    let long = format!("First part.\n\nMore to know.\n\n{}\nThe very end.", "More.\n\n".repeat(30));
    g.add_node("long", Some(long), vec![], "int").unwrap();
    g.add_node("brief", Some("Brief.\n\nBriefly said.".into()), vec![], "int")
        .unwrap();
    let p = g.add_parameter("int", Some("count".into()));
    g.parameters[p.0].limits = Limits {
            description: Some("How many.".into()),
            ..Limits::default()
        };
    let x = input("x", "int", Binding::Parameter { parameter: p });
    g.add_node("uses", None, vec![x], "int").unwrap();
    let (_, mut harness) = connected(g.build().unwrap());

    harness.get_by_role_and_label(Role::Button, "count").hover();
    harness.run_steps(60);
    harness.get_by_label("How many.");
    assert!(harness.query_all_by_label("int").next().is_some());

    harness.get_by_role_and_label(Role::Button, "brief").hover();
    harness.run_steps(60);
    harness.get_by_label("Briefly said.");
    assert!(!has(&harness, "Read more…"));

    harness.get_by_role_and_label(Role::Button, "long").hover();
    harness.run_steps(60);
    harness.get_by_label("More to know.");
    assert!(!has(&harness, "The very end."));
    // Over to the button, which the tooltip stays open for.
    harness.get_by_label("Read more…").hover();
    steps(&mut harness);
    harness.get_by_label("Read more…").click();
    steps(&mut harness);
    harness.get_by_label("The very end.");
    harness.get_by_label("Close").click();
    steps(&mut harness);
    assert!(!has(&harness, "The very end."));
}

#[test]
fn files_with_a_session_can_be_shut_down() {
    let (mock, mut harness) = browsing();
    mock.update(|s| {
        s.sessions = ["top.py", "/elsewhere/model.py"]
            .map(|file| plexure_core::OpenSession {
                file: file.into(),
                graph_version: 1,
            })
            .into();
        s.stats.sessions = vec![plexure_core::SessionMemory {
            file: "top.py".into(),
            python: Some(85 << 20),
            pyodide: Some(12 << 20),
        }];
    });
    steps(&mut harness);
    // To the right of its name.
    let name = harness.get_by_label("open top.py").rect();
    let button = harness.get_by_label("shut down top.py").rect();
    assert!(button.left() > name.right(), "{name:?} {button:?}");
    assert!(!has(&harness, "shut down sub/inner.py"));

    harness.get_by_label("shut down top.py").hover();
    harness.run_steps(40);
    harness.get_by_label("Python session: 85 MB");
    harness.get_by_label("Pyodide worker of this tab: 12 MB");

    harness.get_by_label("shut down top.py").click();
    steps(&mut harness);
    assert!(!has(&harness, "shut down top.py"));
    // Also of a file which is not below the root.
    harness.get_by_label("Running outside this folder");
    harness.get_by_label("shut down /elsewhere/model.py").click();
    steps(&mut harness);
    let calls = mock.calls();
    assert_eq!(
        calls[calls.len() - 2..],
        ["shutdown top.py", "shutdown /elsewhere/model.py"]
    );
}

#[test]
fn only_the_files_with_nodes_can_be_listed() {
    let memory = Memory::default();
    let (mock, _) = browsing();
    mock.update(|s| s.node_files = vec!["sub/inner.py".into()]);
    let mut harness = started(&mock, &memory);
    harness.get_by_label("open top.py");
    assert!(!mock.calls().contains(&"search".to_owned()));

    harness.get_by_label("Modules").click();
    steps(&mut harness);
    assert!(!has(&harness, "open top.py"));
    harness.get_by_label("open sub/inner.py").click();
    steps(&mut harness);
    assert!(mock.calls().contains(&"open sub/inner.py".to_owned()));

    // Refreshing searches again.
    mock.update(|s| s.node_files.clear());
    harness.get_by_label("Refresh").click();
    steps(&mut harness);
    assert!(has(&harness, "no files with plexure nodes"));
    // A file with a session stays, so that it can be shut down.
    mock.update(|s| {
        s.sessions = vec![plexure_core::OpenSession {
            file: "top.py".into(),
            graph_version: 1,
        }];
    });
    steps(&mut harness);
    harness.get_by_label("shut down top.py");
    drop(harness);

    // The choice is remembered.
    let mut harness = started(&mock, &memory);
    steps(&mut harness);
    assert!(has(&harness, "no files with plexure nodes") || has(&harness, "open top.py"));
    harness.get_by_label("Files").click();
    steps(&mut harness);
    harness.get_by_label("sub/");
}

#[test]
fn files_can_be_filtered_by_name() {
    let (mock, mut harness) = browsing();
    mock.update(|s| {
        s.all_files = vec!["sub/inner.py".into(), "top.py".into()];
        s.node_files = vec!["sub/inner.py".into()];
    });
    steps(&mut harness);
    let filter = |harness: &mut Harness<'static, PlexureApp>, text: &str| {
        harness.get_by_label("Filter files").focus();
        harness.run_steps(1);
        harness.get_by_label("Filter files").type_text(text);
        steps(harness);
    };
    let clear = |harness: &mut Harness<'static, PlexureApp>| {
        harness.get_by_label("Clear the filter").click();
        steps(harness);
    };

    // Also files in directories which were not opened. The field keeps the focus.
    filter(&mut harness, "s");
    harness.get_by_label("Filter files").type_text("nr");
    steps(&mut harness);
    harness.get_by_label("open sub/inner.py");
    assert!(!has(&harness, "open top.py"));
    assert!(harness.query_by_label("sub/").is_none());
    assert_eq!(mock.calls()[1..], ["search all"]);
    // Enter chooses the best match.
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert_eq!(mock.calls().last().unwrap(), "open sub/inner.py");
    clear(&mut harness);
    harness.get_by_label("sub/");

    // Among the modules only those are searched.
    harness.get_by_label("Modules").click();
    steps(&mut harness);
    filter(&mut harness, "top");
    assert!(has(&harness, "no matching files"));
    clear(&mut harness);
    harness.get_by_label("open sub/inner.py");
}

#[test]
fn with_a_file_the_browser_starts_closed() {
    let mock = Mock::new(sample());
    mock.update(|s| {
        s.root = Some("/project".into());
        s.file = Some("top.py".into());
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    steps(&mut harness);
    assert!(!has_tab(&harness, "Files"));
    assert!(!has(&harness, "Refresh"));
    assert!(mock.calls().is_empty());
}

#[test]
fn a_listing_that_fails_is_shown() {
    let (mock, mut harness) = browsing();
    mock.update(|s| s.dirs.clear());
    harness.get_by_label("Refresh").click();
    steps(&mut harness);
    harness.get_by_label("no such directory");
    mock.update(|s| {
        s.dirs.insert(String::new(), Vec::new());
    });
    harness.get_by_label("Refresh").click();
    steps(&mut harness);
    harness.get_by_label("no Python files");
}

#[test]
fn another_file_resets_where_boxes_were_moved_to() {
    let mock = Mock::new(sample());
    mock.update(|s| s.graph_file = Some("a.py".into()));
    let mut app = PlexureApp::from_snapshot(mock.snapshot());
    let at = app.layout.nodes[0].min;
    app.moved
        .insert(node_identity(&app.snapshot.graph, 0), at + egui::vec2(50.0, 0.0));
    app.apply(mock.snapshot());
    assert_eq!(app.moved.len(), 1);
    mock.update(|s| s.graph_file = Some("b.py".into()));
    app.apply(mock.snapshot());
    assert!(app.moved.is_empty());
    assert_eq!(app.layout.nodes[0].min, at);
}

#[test]
fn pipeline_and_pad_tabs_come_back_with_their_file() {
    let mock = Mock::new(sample());
    mock.update(|s| s.graph_file = Some("a.py".into()));
    let mut app = PlexureApp::from_snapshot(mock.snapshot());
    let target = crate::tap_view::TapTarget {
        node: "video".into(),
        element: "sink".into(),
        pad: "sink".into(),
    };
    app.pipelines.entry("video".into()).or_default().open = true;
    app.taps.entry(target.clone()).or_default().open = true;
    // Closed ones are not kept.
    app.pipelines.entry("other".into()).or_default();
    app.apply(mock.snapshot());

    mock.update(|s| s.graph_file = Some("b.py".into()));
    app.apply(mock.snapshot());
    assert!(app.pipelines.is_empty() && app.taps.is_empty());

    mock.update(|s| s.graph_file = Some("a.py".into()));
    app.apply(mock.snapshot());
    assert!(app.pipelines["video"].open && !app.pipelines.contains_key("other"));
    assert!(app.taps[&target].open);
}

/// The tree `{'count': 3, 'frame': <data frame>, 'picture': <image>,
/// 'inner': {'deeper': {'deepest': [True]}}, 'many': [0, 1, ..., 249]}`.
fn structure(path: &[u64], offset: u64) -> Result<ValuePage, String> {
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
            #[cfg(feature = "imgui")]
            imgui: false,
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

/// A node returning [`structure`], with its "Show value" button clicked.
fn structured() -> (Mock, Harness<'static, PlexureApp>, u64) {
    let mut g = GraphBuilder::new();
    let node = g.add_node("config", None, vec![], "dict").unwrap();
    g.nodes[node.0].displayable = true;
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    finish(&mock, run, true);
    steps(&mut harness);
    harness.get_by_label("show value of config").click();
    // The tab appears, after which the levels arrive one after the other.
    steps(&mut harness);
    steps(&mut harness);
    (mock, harness, run)
}

fn click_tab(harness: &mut Harness<'static, PlexureApp>, title: &str) {
    harness.get_by_role_and_label(Role::Tab, &titled(title)).click();
    steps(harness);
}

fn finish(mock: &Mock, run: u64, tree: bool) {
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: "{'count': 3, …}".into(),
                ty: "dict".into(),
                tree,
                ..Output::default()
            },
        )
    });
}

fn paths(mock: &Mock) -> Vec<Vec<u64>> {
    let state = mock.0.borrow();
    state.value_queries.iter().map(|q| q.path.clone()).collect()
}

#[test]
fn structured_results_are_shown_as_a_tree_fetched_as_it_is_opened() {
    let (mock, mut harness, _) = structured();
    harness.get_by_label("dict · 5 items");
    harness.get_by_label("'count'");
    // Small values near the result start out open; large ones and deep ones not.
    assert_eq!(paths(&mock), [vec![], vec![3], vec![3, 0]]);
    let rows = harness.state().shown_values()[0].rows.clone();
    assert!(rows.contains(&"config['count']: 3".into()), "{rows:?}");
    assert!(
        rows.contains(&"config['inner']['deeper']['deepest']: 1 item".into()),
        "{rows:?}"
    );
    assert!(!has(&harness, "True"));

    harness
        .get_by_label("toggle config['inner']['deeper']['deepest']")
        .click();
    steps(&mut harness);
    harness.get_by_label("True");

    harness.get_by_label("toggle config['many']").click();
    steps(&mut harness);
    assert_eq!(paths(&mock)[4..], [vec![4]]);
    let more = harness.get_by_label("show more of config['many']");
    more.scroll_to_me();
    steps(&mut harness);
    harness.get_by_label("show more of config['many']").click();
    steps(&mut harness);
    let offsets: Vec<u64> = mock.0.borrow().value_queries.iter().map(|q| q.offset).collect();
    assert_eq!(offsets[5..], [100]);

    // Only the rows in view are drawn.
    let rows = |harness: &Harness<'static, PlexureApp>| {
        harness.state().shown_values()[0].rows.clone()
    };
    let drawn = |harness: &Harness<'static, PlexureApp>, key: &str| {
        let row = format!("config{key}: ");
        rows(harness).iter().any(|r| r.starts_with(&row))
    };
    assert!(rows(&harness).len() < 50, "{:?}", rows(&harness));
    assert!(!drawn(&harness, "['many'][199]"));
    let scroll = |harness: &mut Harness<'static, PlexureApp>, y: f32| {
        // In the tree, below its summary.
        let summary = harness.get_by_label("dict · 5 items").rect();
        harness.hover_at(summary.left_bottom() + egui::vec2(20.0, 60.0));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run_steps(30);
    };
    scroll(&mut harness, -10_000.0);
    assert!(drawn(&harness, "['many'][199]"), "{:?}", rows(&harness));
    assert!(!drawn(&harness, "['count']"));
    // Rows keep their place, and work, when they were not drawn.
    let before = harness.get_by_label("show more of config['many']").rect();
    harness.run_steps(2);
    assert_eq!(harness.get_by_label("show more of config['many']").rect(), before);
    scroll(&mut harness, 10_000.0);
    assert!(drawn(&harness, "['count']"));
    harness.get_by_label("toggle config['many']").click();
    steps(&mut harness);
    harness.run_steps(30);
    assert!(!drawn(&harness, "['many'][0]"));

    // Closing the tree again.
    harness.get_by_label("show value of config").click();
    steps(&mut harness);
    assert!(harness.state().shown_values().is_empty());
}

#[test]
fn data_frames_and_images_in_a_tree_open_windows_of_their_own() {
    let (mock, mut harness, run) = structured();
    harness.get_by_label("show table of config['frame']").click();
    steps(&mut harness);
    let table_shown = harness.state().shown_tables();
    assert_eq!(table_shown[0].node, "config['frame']");
    assert_eq!(table_shown[0].rows[0], ["c0 r0", "c1 r0"]);
    // The table is in front of the tree now.
    assert!(harness.state().shown_values().is_empty());
    click_tab(&mut harness, "🔍 config");
    harness.get_by_label("show image of config['picture']").click();
    steps(&mut harness);

    let state = mock.0.borrow();
    let table = state.queries.last().unwrap();
    assert_eq!((table.run, table.path.clone()), (run, vec![1]));
    let image = state.image_queries.last().unwrap();
    assert_eq!((image.run, image.path.clone()), (run, vec![2]));
    drop(state);
    assert_eq!(harness.state().shown_images()[0].node, "config['picture']");
}

#[test]
fn a_tree_is_fetched_again_for_a_new_result() {
    let (mock, mut harness, run) = structured();
    harness.get_by_label("show table of config['frame']").click();
    steps(&mut harness);
    // The same node, computed again.
    mock.update(|s| {
        let graph = s.engine.graph().clone();
        s.engine.set_graph(graph);
    });
    steps(&mut harness);
    harness.get_by_label_contains("🔍 config");
    // What there was stays while it is computed.
    assert_eq!(harness.state().shown_tables()[0].rows[0], ["c0 r0", "c1 r0"]);
    harness.get_by_label("updating config['frame']");
    let next = mock.run_of(0);
    assert_ne!(next, run);
    mock.0.borrow_mut().value_queries.clear();
    finish(&mock, next, true);
    steps(&mut harness);
    let state = mock.0.borrow();
    assert!(state.value_queries.iter().all(|q| q.run == next));
    assert_eq!(state.queries.last().unwrap().run, next);
    drop(state);
    click_tab(&mut harness, "🔍 config");
    harness.get_by_label("'count'");

    // A result that is no longer structured says so instead.
    mock.update(|s| {
        let graph = s.engine.graph().clone();
        s.engine.set_graph(graph);
    });
    let last = mock.run_of(0);
    finish(&mock, last, false);
    steps(&mut harness);
    assert!(!has(&harness, "toggle config['inner']"));
    click_tab(&mut harness, "📋 config['frame']");
    assert!(has(&harness, "there is no such value in the result"));
}

/// A node with a `Colour` input and a `Mode` (flags) input.
fn choosing() -> (Mock, Harness<'static, PlexureApp>) {
    let choices = |options: &[&str], multiple| {
        Some(plexure_core::Choices {
            options: options.iter().map(|&o| o.to_owned()).collect(),
            multiple,
        })
    };
    let mut g = GraphBuilder::new();
    let mut colour = input("colour", "Colour", Binding::Implicit);
    colour.choices = choices(&["RED", "GREEN"], false);
    let mut mode = input("mode", "Mode", Binding::Implicit);
    mode.choices = choices(&["READ", "WRITE"], true);
    let node = g.add_node("n", None, vec![colour, mode], "Colour").unwrap();
    g.nodes[node.0].displayable = true;
    connected(g.build().unwrap())
}

#[test]
fn choices_are_made_in_a_dropdown() {
    let (mock, mut harness) = choosing();
    assert!(!has(&harness, "unsupported"));
    harness.get_by_label("value of n.colour").click();
    steps(&mut harness);
    harness.get_by_label("n.colour: GREEN").click();
    steps(&mut harness);
    assert_eq!(mock.calls(), ["set n.colour Some(\"GREEN\")"]);
    // Choosing closed the dropdown.
    assert!(!has(&harness, "n.colour: RED"));
    assert!(harness.state().choice_rects().is_empty());

    harness.get_by_label("value of n.colour").click();
    steps(&mut harness);
    harness.get_by_label("n.colour: unset").click();
    steps(&mut harness);
    assert_eq!(mock.calls()[1], "set n.colour None");
}

#[test]
fn any_number_of_flags_can_be_ticked() {
    let (mock, mut harness) = choosing();
    harness.get_by_label("value of n.mode").click();
    steps(&mut harness);
    // The dropdown stays open while ticking.
    for flag in ["WRITE", "READ", "WRITE", "READ"] {
        harness.get_by_label(&format!("n.mode: {flag}")).click();
        steps(&mut harness);
    }
    assert_eq!(
        mock.calls(),
        [
            "set n.mode Some(\"WRITE\")",
            "set n.mode Some(\"READ|WRITE\")",
            "set n.mode Some(\"READ\")",
            // Nothing ticked is a value too: no flags.
            "set n.mode Some(\"\")",
        ]
    );
    harness.get_by_label("n.mode: unset").click();
    steps(&mut harness);
    assert_eq!(mock.calls()[4], "set n.mode None");
}

#[test]
fn types_of_inputs_are_in_the_tooltip_of_their_name() {
    let ty = "Literal['alpha', 'beta', 'gamma', 'delta']";
    let mut g = GraphBuilder::new();
    g.add_node("n", None, vec![input("x", ty, Binding::Implicit)], "int")
        .unwrap();
    let (_, mut harness) = connected(g.build().unwrap());
    assert!(harness.query_by_label(ty).is_none());
    harness.get_by_role_and_label(Role::Button, "n.x").hover();
    harness.run_steps(60);
    harness.get_by_label(ty);
}

fn plot_graph() -> Graph {
    let mut g = GraphBuilder::new();
    g.add_node("plot", None, vec![], plexure_core::FIGURE)
        .unwrap();
    g.build().unwrap()
}

fn finish_plot(mock: &Mock, run: u64) {
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: "plot · 4 × 2 pixels".into(),
                ty: "Figure".into(),
                image: Some(Box::new(ImageInfo {
                    #[cfg(feature = "imgui")]
                    imgui: false,
                    dims: None,
                    batch: None,
                    width: 4,
                    height: 2,
                    channels: 4,
                    dtype: "uint8".into(),
                    note: None,
                    vmin: None,
                    vmax: None,
                    figure: true,
                })),
                ..Output::default()
            },
        )
    });
}

/// A computed plot, its tab open.
/// A plot whose node says it is a picture.
fn picture_graph() -> Graph {
    let mut graph = plot_graph().to_builder();
    let picture = PlotSettings {
        interactive: false,
        ..PlotSettings::default()
    };
    graph.nodes[0].plot = Some(picture);
    graph.build().unwrap()
}

fn with_plot() -> (Mock, Harness<'static, PlexureApp>) {
    with_plot_of(picture_graph())
}

fn with_plot_of(graph: Graph) -> (Mock, Harness<'static, PlexureApp>) {
    let (mock, mut harness) = connected(graph);
    let run = mock.run_of(0);
    finish_plot(&mock, run);
    steps(&mut harness);
    harness.get_by_label("show plot of plot").click();
    steps(&mut harness);
    (mock, harness)
}

#[test]
fn plots_have_their_own_button_and_no_pixel_tooltip() {
    let (mock, mut harness) = with_plot();
    assert!(!has(&harness, "show image of plot"));
    // The size it happens to be drawn at is not said.
    assert!(!has(&harness, "plot drawn"));
    // By default, as drawn when the node ran.
    assert_eq!(mock.0.borrow().image_queries.last().unwrap().plot, None);
    let shown = harness.state().shown_images()[0].clone();
    harness.hover_at(shown.image_rect.center());
    steps(&mut harness);
    assert_eq!(harness.state().shown_images()[0].hover, None);
}

fn choose(harness: &mut Harness<'static, PlexureApp>, label: &str) {
    harness.get_by_label(label).click();
    steps(harness);
}

fn last_plot(mock: &Mock) -> Option<PlotRender> {
    mock.0.borrow().image_queries.last().unwrap().plot
}

#[test]
fn plot_settings_choose_how_the_plot_is_drawn() {
    let (mock, mut harness) = with_plot();
    choose(&mut harness, "resolution fixed plot");
    let fixed = PlotRender {
        backend: PlotBackend::Agg,
        size: Some(RenderSize {
            width: 1280,
            height: 960,
            dpi_percent: 200,
        }),
    };
    assert_eq!(last_plot(&mock), Some(fixed));
    assert_eq!(harness.state().shown_images()[0].size, [1280, 960]);

    choose(&mut harness, "resolution area plot");
    let size = last_plot(&mock).unwrap().size.unwrap();
    let view = harness.state().shown_images()[0].view;
    let ppp = harness.ctx.pixels_per_point();
    assert_eq!(size.width, (view.width() * ppp).round() as u32);
    assert_eq!(size.height, (view.height() * ppp).round() as u32);
    assert_eq!(size.dpi_percent, (ppp * 100.0).round() as u32);
    // Resizing draws it again.
    harness.set_size(egui::vec2(900.0, 700.0));
    steps(&mut harness);
    steps(&mut harness);
    assert_ne!(last_plot(&mock).unwrap().size.unwrap(), size);

    choose(&mut harness, "backend svg plot");
    assert_eq!(
        last_plot(&mock),
        Some(PlotRender {
            backend: PlotBackend::Svg,
            size: None
        })
    );
    let shown = harness.state().shown_images()[0].clone();
    assert_eq!(shown.size, [40, 20]);
    // Rendered at the size it is seen.
    let [width, _] = shown.svg.unwrap();
    let ppp = harness.ctx.pixels_per_point();
    assert!((width as f32 - shown.image_rect.width() * ppp).abs() <= 2.0);

    choose(&mut harness, "backend agg plot");
    choose(&mut harness, "resolution figure plot");
    assert_eq!(last_plot(&mock), None);
}

#[test]
fn plots_are_drawn_as_the_node_says_until_chosen() {
    let mut graph = plot_graph().to_builder();
    let svg = PlotSettings {
        backend: PlotBackend::Svg,
        interactive: false,
        ..PlotSettings::default()
    };
    graph.nodes[0].plot = Some(svg);
    let graph = graph.build().unwrap();
    let (mock, mut harness) = with_plot_of(graph);
    assert_eq!(last_plot(&mock).map(|p| p.backend), Some(PlotBackend::Svg));

    assert!(disabled(&harness, "defaults plot"));
    choose(&mut harness, "backend agg plot");
    // Agg at the figure's size: as drawn when the node ran.
    assert_eq!(harness.state().shown_images()[0].svg, None);
    choose(&mut harness, "defaults plot");
    assert!(harness.state().shown_images()[0].svg.is_some());
}

#[test]
fn images_have_no_plot_settings() {
    let (_mock, harness) = with_open_image();
    assert!(!has(&harness, "interactive img"));
    assert!(!has(&harness, "backend svg img"));
}

#[test]
fn plot_settings_are_as_they_were_after_a_restart() {
    let mock = of_file(picture_graph());
    let memory = Memory::default();
    let mut harness = started(&mock, &memory);
    let run = mock.run_of(0);
    finish_plot(&mock, run);
    steps(&mut harness);
    harness.get_by_label("show plot of plot").click();
    steps(&mut harness);
    choose(&mut harness, "backend svg plot");
    drop(harness);

    mock.0.borrow_mut().image_queries.clear();
    let mut harness = started(&mock, &memory);
    steps(&mut harness);
    assert_eq!(last_plot(&mock).map(|p| p.backend), Some(PlotBackend::Svg));
}

/// Computes node `node` of the same graph again, as on a reload; returns its run.
fn compute_again(mock: &Mock, harness: &mut Harness<'static, PlexureApp>) -> u64 {
    mock.update(|s| {
        let graph = s.engine.graph().clone();
        s.engine.set_graph(graph);
    });
    let run = mock.run_of(0);
    steps(harness);
    run
}

#[test]
fn an_image_stays_until_the_new_one_is_there() {
    let (mock, mut harness) = with_plot();
    let run = compute_again(&mock, &mut harness);
    let shown = shown_image(&harness);
    assert!(shown.updating);
    assert_eq!(shown.size, [4, 2]);
    harness.get_by_label("updating plot");
    let asked = mock.0.borrow().image_queries.len();

    finish_plot(&mock, run);
    steps(&mut harness);
    assert!(!shown_image(&harness).updating);
    assert!(!has(&harness, "updating plot"));
    let state = mock.0.borrow();
    assert_eq!(state.image_queries.len(), asked + 1);
    assert_eq!(state.image_queries.last().unwrap().run, run);
}

#[test]
fn a_failure_replaces_what_was_shown() {
    let (mock, mut harness) = with_plot();
    let run = compute_again(&mock, &mut harness);
    mock.update(|s| {
        s.engine.failed(
            run,
            Failure {
                message: "ValueError: boom".into(),
                details: "trace".into(),
            },
        )
    });
    steps(&mut harness);
    assert!(harness.state().shown_images().is_empty());
}

#[test]
fn rows_stay_until_the_new_ones_are_there() {
    let (mock, mut harness) = with_table();
    let run = compute_again(&mock, &mut harness);
    harness.get_by_label("updating frame");
    assert_eq!(harness.state().shown_tables()[0].rows[0], ["c0 r0", "c1 r0"]);
    // Nothing is asked of a result that is not there.
    assert!(mock.0.borrow().queries.iter().all(|q| q.run != run));

    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                table: Some(TableInfo {
                    rows: 3,
                    columns: [Column {
                        name: "a".into(),
                        dtype: "Int64".into(),
                    }]
                    .into(),
                }),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    assert!(!has(&harness, "updating frame"));
    harness.get_by_label("3 rows × 1 columns");
    assert_eq!(mock.0.borrow().queries.last().unwrap().run, run);
}

#[test]
fn a_tree_stays_until_the_new_one_is_there() {
    let (mock, mut harness, _) = structured();
    let before = harness.state().shown_values()[0].rows.clone();
    mock.0.borrow_mut().value_queries.clear();
    let run = compute_again(&mock, &mut harness);
    harness.get_by_label("updating config");
    assert_eq!(harness.state().shown_values()[0].rows, before);
    assert!(mock.0.borrow().value_queries.is_empty());

    finish(&mock, run, true);
    steps(&mut harness);
    steps(&mut harness);
    steps(&mut harness);
    assert!(!has(&harness, "updating config"));
    assert_eq!(harness.state().shown_values()[0].rows, before);
    assert!(mock.0.borrow().value_queries.iter().all(|q| q.run == run));
}

// --- Keeping state -----------------------------------------------------------

/// A store in memory, which outlives the app as a database would.
#[derive(Clone, Default)]
struct Memory(Rc<RefCell<BTreeMap<String, String>>>);

impl Store for Memory {
    fn write(&mut self, entries: &[(String, String)]) {
        self.0.borrow_mut().extend(entries.iter().cloned());
    }
}

/// The app as it starts with `memory`, showing the session of `mock`.
fn started(mock: &Mock, memory: &Memory) -> Harness<'static, PlexureApp> {
    let entries = memory.0.borrow().clone();
    let app = PlexureApp::from_snapshot(mock.snapshot())
        .with_backend(mock.clone())
        .with_store(entries, memory.clone());
    let mut harness = harness(app);
    steps(&mut harness);
    harness
}

/// A session showing `graph` of the file `a.py`.
fn of_file(graph: Graph) -> Mock {
    let mock = Mock::new(graph);
    mock.update(|s| {
        s.root = Some("/project".into());
        s.file = Some("a.py".into());
        s.graph_file = Some("a.py".into());
    });
    mock
}

#[test]
fn toggles_values_and_layout_are_as_they_were_after_a_restart() {
    let memory = Memory::default();
    let mock = of_file(sample());
    mock.0.borrow_mut().in_browser = true;
    let mut harness = started(&mock, &memory);
    open_reload_settings(&mut harness);
    for label in [
        "Highlight the Reload button",
        "Two workers: one spare",
        "Highlight related",
    ] {
        harness.query_all_by_label(label).next().unwrap().click();
        steps(&mut harness);
    }
    choose_highlight(&mut harness, "Downstream");
    choose_highlight(&mut harness, "Overlays");
    mock.update(|s| s.engine.set_parameter(SCALE, Some("2.5".into())));
    let app = harness.state_mut();
    app.hide_pixel_tooltip = true;
    app.moved
        .insert(node_identity(&sample(), 0), egui::pos2(-40.0, 300.0));
    app.relayout();
    app.toggle_selection(Selection::Node(NodeId(1)));
    app.scene_rect = Rect::from_min_max(egui::pos2(-100.0, 0.0), egui::pos2(700.0, 500.0));
    steps(&mut harness);
    let before = harness.state().highlight();
    let view = harness.state().graph_to_screen();
    drop(harness);

    // A new session knows nothing, and awaits what to restore.
    let mock = of_file(sample());
    mock.0.borrow_mut().in_browser = true;
    mock.update(|s| s.awaiting_restore = true);
    let harness = started(&mock, &memory);
    let app = harness.state();
    assert_eq!(app.on_change(), OnChange::Highlight);
    assert_eq!(app.pyodide_mode(), PyodideMode::Two);
    assert_eq!(
        mock.0.borrow().restores[0].pyodide,
        Some(PyodideMode::Two)
    );
    assert!(app.highlighting());
    assert!(app.hide_pixel_tooltip);
    assert_eq!(app.highlight_settings().directions, Directions::Downstream);
    assert!(app.highlight_settings().edges.contains(&EdgeGroup::Overlay));
    assert_eq!(app.highlight(), before);
    assert_eq!(app.layout().nodes[0].min, egui::pos2(-40.0, 300.0));
    assert_eq!(app.graph_to_screen(), view);

    let restore = mock.0.borrow().restores[0].clone();
    assert_eq!(restore.file.as_deref(), Some("a.py"));
    let values = &restore.values["/project/a.py"];
    assert!(
        values
            .iter()
            .any(|v| v.label == "scale" && v.text.as_deref() == Some("2.5"))
    );
    // What the new session shows before restoring is not kept.
    drop(harness);
    let harness = started(&mock, &memory);
    assert_eq!(mock.0.borrow().restores.last(), Some(&restore));
    drop(harness);
}

#[test]
fn each_file_keeps_its_own_layout() {
    let memory = Memory::default();
    let mock = of_file(sample());
    let mut harness = started(&mock, &memory);
    let moved = egui::pos2(-40.0, 300.0);
    let app = harness.state_mut();
    app.moved.insert(node_identity(&sample(), 0), moved);
    app.relayout();
    let show = |mock: &Mock, file: &str| {
        mock.update(|s| {
            s.file = Some(file.into());
            s.graph_file = Some(file.into());
        });
    };
    show(&mock, "b.py");
    steps(&mut harness);
    assert_ne!(harness.state().layout().nodes[0].min, moved);
    show(&mock, "a.py");
    steps(&mut harness);
    assert_eq!(harness.state().layout().nodes[0].min, moved);
}

fn is_dark(harness: &Harness<'static, PlexureApp>) -> bool {
    harness.ctx.global_style().visuals.dark_mode
}

#[test]
fn the_theme_can_be_switched_and_the_session_is_told() {
    let (mock, mut harness) = connected(sample());
    steps(&mut harness);
    // Without a preference of the system, egui is dark.
    assert!(is_dark(&harness));
    assert_eq!(mock.0.borrow().themes, [true]);

    toggle(&mut harness, "Dark mode");
    assert!(!is_dark(&harness));
    assert_eq!(mock.0.borrow().themes, [true, false]);
    toggle(&mut harness, "Dark mode");
    assert!(is_dark(&harness));
    assert_eq!(mock.0.borrow().themes, [true, false, true]);

    // Chosen elsewhere (another browser tab): followed, not sent back.
    mock.update(|s| s.dark = Some(false));
    steps(&mut harness);
    assert!(!is_dark(&harness));
    assert_eq!(mock.0.borrow().themes.len(), 3);
}

#[test]
fn the_theme_is_as_it_was_after_a_restart() {
    let memory = Memory::default();
    let mock = of_file(sample());
    let mut harness = started(&mock, &memory);
    toggle(&mut harness, "Dark mode");
    assert!(!is_dark(&harness));
    drop(harness);

    // A new session is told with what it restores.
    let mock = of_file(sample());
    mock.update(|s| s.awaiting_restore = true);
    let harness = started(&mock, &memory);
    assert!(!is_dark(&harness));
    assert_eq!(mock.0.borrow().restores[0].dark, Some(false));
}

/// A session with a computed data frame of the file `a.py`.
fn frame_of_file() -> Mock {
    let mut graph = GraphBuilder::new();
    graph
        .add_node("frame", None, vec![], "polars.DataFrame")
        .unwrap();
    let mock = of_file(graph.build().unwrap());
    let run = mock.run_of(0);
    let column = Column {
        name: "n".into(),
        dtype: "Int64".into(),
    };
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: "a table".into(),
                ty: "DataFrame".into(),
                table: Some(TableInfo {
                    rows: 1000,
                    columns: [column].into(),
                }),
                ..Output::default()
            },
        );
    });
    mock
}

/// The title of the tab of a panel or document, given without its icon.
fn titled(name: &str) -> String {
    let icon = match name {
        "Graph" => icons::GRAPH,
        "Files" => icons::FILES,
        "Inputs & Outputs" => icons::LIVE,
        "Runs" => icons::RUNS,
        "Logging" => icons::LOGGING,
        _ => return name.to_owned(),
    };
    format!("{icon} {name}")
}

fn has_tab(harness: &Harness<'static, PlexureApp>, title: &str) -> bool {
    harness
        .query_by_role_and_label(Role::Tab, &titled(title))
        .is_some()
}

fn tab_rect(harness: &Harness<'static, PlexureApp>, title: &str) -> Rect {
    harness.get_by_role_and_label(Role::Tab, &titled(title)).rect()
}

/// Drags a tab by its title to `to`.
fn drag_tab(harness: &mut Harness<'static, PlexureApp>, title: &str, to: egui::Pos2) {
    let from = tab_rect(harness, title).center();
    harness.hover_at(from);
    harness.drag_at(from);
    harness.step();
    harness.hover_at(from + (to - from) / 2.0);
    harness.step();
    harness.hover_at(to);
    // The drop targets appear after a moment.
    harness.run_steps(30);
    harness.drop_at(to);
    steps(harness);
}

#[test]
fn documents_open_as_tabs_of_the_main_area() {
    let mock = frame_of_file();
    let mut harness = started(&mock, &Memory::default());
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    let graph = tab_rect(&harness, "Graph");
    let table = tab_rect(&harness, "📋 frame");
    assert_eq!(graph.top(), table.top());
    assert_eq!(harness.state().shown_tables().len(), 1);

    // Hidden behind the graph, the button brings it back instead of closing it.
    click_tab(&mut harness, "Graph");
    assert!(harness.state().shown_tables().is_empty());
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    assert_eq!(harness.state().shown_tables().len(), 1);
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    assert!(!has_tab(&harness, "📋 frame"));

    // Closing the tab itself.
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    let tab = tab_rect(&harness, "📋 frame");
    harness
        .query_all_by_label("Close tab")
        .find(|close| tab.contains(close.rect().center()))
        .expect("the tab can be closed")
        .click();
    steps(&mut harness);
    assert!(!has_tab(&harness, "📋 frame"));
    assert!(!harness.state().tables.values().any(|t| t.open));
}

#[test]
fn panels_can_be_closed_and_shown_again() {
    let (_, mut harness) = connected(sample());
    let panels = ["Graph", "Inputs & Outputs", "Runs", "Logging"];
    for title in panels {
        assert!(has_tab(&harness, title), "{title}");
    }
    // Down to nothing, and back.
    for title in panels {
        toggle_view(&mut harness, title);
        assert!(!has_tab(&harness, title), "{title}");
    }
    assert!(harness.query_by_label("Some very complex computation").is_none());
    for title in panels {
        toggle_view(&mut harness, title);
        assert!(has_tab(&harness, title), "{title}");
    }
    toggle_view(&mut harness, "Graph");
    harness.get_by_label("View").click();
    steps(&mut harness);
    harness.get_by_label("Reset layout").click();
    steps(&mut harness);
    assert!(has_tab(&harness, "Graph"));
}

#[test]
fn documents_open_without_the_graph_and_it_stays_hidden_after_a_restart() {
    let memory = Memory::default();
    let mock = frame_of_file();
    let mut harness = started(&mock, &memory);
    toggle_view(&mut harness, "Graph");
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    assert_eq!(harness.state().shown_tables().len(), 1);
    drop(harness);

    let mock = frame_of_file();
    let harness = started(&mock, &memory);
    assert!(!has_tab(&harness, "Graph"));
    assert!(has_tab(&harness, "📋 frame"));
}

#[test]
fn the_file_browser_can_only_be_moved_to_the_left_or_right() {
    let (_, mut harness) = browsing();
    steps(&mut harness);
    assert_eq!(harness.state().docking.files_side(), Some(false));
    let width = harness.ctx.content_rect().width();

    // Into the group of the graph, and below it: it stays where it was.
    let graph = tab_rect(&harness, "Graph");
    for to in [
        graph.center_bottom() + egui::vec2(100.0, 200.0),
        tab_rect(&harness, "Runs").center() + egui::vec2(0.0, 60.0),
    ] {
        drag_tab(&mut harness, "Files", to);
        assert_eq!(harness.state().docking.files_side(), Some(false), "{to:?}");
    }

    // Into the group of the inputs, on the right.
    let inputs = tab_rect(&harness, "Inputs & Outputs");
    drag_tab(
        &mut harness,
        "Files",
        egui::pos2(width - 100.0, inputs.center().y),
    );
    assert_eq!(harness.state().docking.files_side(), Some(true));
}

#[test]
fn the_layout_is_as_it_was_after_restarts() {
    let memory = Memory::default();
    let mock = frame_of_file();
    let mut harness = started(&mock, &memory);
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    // The running computations join the group of the inputs, the table floats.
    let inputs = tab_rect(&harness, "Inputs & Outputs");
    drag_tab(&mut harness, "Runs", inputs.right_center() + egui::vec2(40.0, 0.0));
    let running = tab_rect(&harness, "Runs");
    assert_eq!(running.top(), inputs.top());
    let surface = harness
        .state_mut()
        .docking
        .state()
        .find_tab(&Tab::Table(value_view::Target::result("frame")))
        .unwrap();
    harness
        .state_mut()
        .docking
        .state()
        .detach_tab(surface, Rect::from_min_size(egui::pos2(60.0, 120.0), egui::vec2(500.0, 400.0)));
    steps(&mut harness);
    harness.get_by_label("sort by n").click();
    steps(&mut harness);
    let titles = ["Graph", "Inputs & Outputs", "Runs", "📋 frame"];
    let places = |harness: &Harness<'static, PlexureApp>| titles.map(|t| tab_rect(harness, t));
    let before = places(&harness);
    drop(harness);

    // Several restarts, so that nothing creeps.
    for _ in 0..3 {
        let mock = frame_of_file();
        let mut harness = started(&mock, &memory);
        steps(&mut harness);
        assert_eq!(places(&harness), before);
        harness.get_by_label("sort by n (ascending)");
        drop(harness);
    }
}

#[test]
fn icon_buttons_say_what_they_do_on_hover() {
    let (_mock, mut harness) = with_plot();
    let hover = |harness: &mut Harness<'static, PlexureApp>, label: &str| {
        harness.get_by_label(label).hover();
        // The tooltip comes after the pointer rests.
        for _ in 0..30 {
            harness.step();
        }
    };
    hover(&mut harness, "show plot of plot");
    harness.get_by_label("Show plot");
    choose(&mut harness, "interactive plot");
    hover(&mut harness, "pan plot");
    harness.get_by_label_contains("Pan: drag to pan");
    hover(&mut harness, "Dark mode");
    harness.get_by_label_contains("Dark mode: switch");
}

/// The icons are in egui's fonts, which have only some symbols.
#[test]
fn every_icon_has_a_glyph() {
    let harness = harness(PlexureApp::default());
    harness.ctx.fonts_mut(|fonts| {
        let font = egui::FontId::proportional(14.0);
        let others = [crate::LOGO, "🌙", "⟳", "🔃"];
        for &icon in others.iter().chain(icons::ALL) {
            assert!(fonts.has_glyphs(&font, icon), "{icon}");
        }
    });
}

#[test]
fn browser_nodes_are_marked_in_the_graph() {
    let mut graph = sample().to_builder();
    let last = graph.nodes.last().unwrap().id;
    let name = graph.nodes[last.0].name.clone();
    graph.nodes[last.0].browser = true;
    let graph = graph.build().unwrap();
    let (_, mut harness) = connected(graph.clone());
    steps(&mut harness);
    harness.get_by_label(&format!("{name} is a browser node"));
    let marks = harness.query_all_by_label_contains("is a browser node");
    assert_eq!(marks.count(), 1);
}

#[test]
fn kept_results_say_where_they_are_from_and_can_be_cleared() {
    let mut graph = sample().to_builder();
    let storage = plexure_core::Storage {
        cache: true,
        ..plexure_core::Storage::default()
    };
    graph.nodes[1].storage = storage;
    let graph = graph.build().unwrap();
    let mock = Mock::new(graph);
    let run = mock.run_of(0);
    mock.update(|s| s.engine.done(run, Output::default()));
    let run = mock.run_of(1);
    mock.update(|s| s.engine.done(run, Output::default()));
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    harness.run();
    let origin = |harness: &Harness<'static, PlexureApp>, node| {
        live_view::origin_text(harness.state(), NodeId(node))
    };
    // Only of nodes which keep results.
    assert_eq!(origin(&harness, 0), None);
    assert_eq!(origin(&harness, 1), Some("computed"));
    // Said by the menu, not in the row.
    assert!(harness.query_by_label_contains("computed").is_none());
    assert!(harness.query_by_label("recompute answer").is_none());
    let info = live_view::results_info(harness.state(), NodeId(1)).unwrap();
    assert!(info.starts_with("computed\n"), "{info}");
    open_details(&mut harness, "answer");
    harness.get_by_label(&info);

    // The buttons of the menus are at the right, one below the other.
    let left = |label: &str| harness.get_by_label(label).rect().left();
    assert_eq!(left("details of bar"), left("details of compute"));
    assert_eq!(left("details of answer"), left("details of compute"));

    // Clearing is for these and what is upstream of them, after asking.
    open_details(&mut harness, "bar");
    assert!(harness.query_by_label("clear bar").is_none());
    open_details(&mut harness, "compute");
    harness.get_by_label("clear compute").click();
    harness.run();
    harness.get_by_label("Remove all stored results of answer? What is shown stays.");
    harness.get_by_label("Cancel").click();
    harness.run();
    assert!(mock.calls().is_empty());
    open_details(&mut harness, "answer");
    harness.get_by_label("clear answer").click();
    harness.run();
    harness.get_by_label("Clear results").click();
    harness.run();
    assert_eq!(mock.calls(), ["clear 1"]);
    assert!(harness.query_by_label("Cancel").is_none());
    assert_eq!(origin(&harness, 1), Some("computed"));

    // Any node with values can be computed again.
    open_details(&mut harness, "bar");
    assert!(harness.get_by_label("recompute bar").accesskit_node().is_disabled());
    open_details(&mut harness, "compute");
    harness.get_by_label("recompute compute").click();
    harness.run_steps(3);
    assert_eq!(mock.calls(), ["clear 1", "recompute 0"]);
    assert_eq!(origin(&harness, 1), None);
}

#[test]
fn db_nodes_say_how_they_are_kept() {
    let mut graph = sample().to_builder();
    let storage = plexure_core::Storage {
        persist: true,
        version: Some("3".into()),
        ..plexure_core::Storage::default()
    };
    graph.nodes[1].storage = storage;
    let graph = graph.build().unwrap();
    // Not of a type the database takes.
    let why = "the return annotation is `str`";
    let mock = Mock::new(graph);
    mock.update(|s| {
        s.database = Some("/data/results.sqlite3".into());
        s.engine.set_database(Some(plexure_core::Database {
            annotations: Default::default(),
            results: Box::new(NoResults),
            tables: [(NodeId(1), Err(why.to_owned()))].into(),
            data: None,
        }));
        let graph = s.engine.graph().clone();
        s.engine.set_graph(graph);
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    harness.run_steps(3);
    assert!(harness.query_by_label_contains("results.sqlite3").is_none());
    open_details(&mut harness, "answer, with warnings");
    harness.get_by_label_contains("Database: /data/results.sqlite3");
    harness.get_by_label("warning");
    harness.get_by_label_contains("Results are not kept in the database: the return");
    assert_eq!(
        live_view::database_info(harness.state(), NodeId(1)).unwrap(),
        "Results are kept in the database, version \"3\". Changes to the code of these \
         unversioned nodes upstream are not noticed: compute."
    );
}

#[test]
fn db_nodes_with_files_say_where_they_are() {
    let mut graph = sample().to_builder();
    let storage = plexure_core::Storage {
        persist: true,
        version: Some("1".into()),
        ..plexure_core::Storage::default()
    };
    graph.nodes[1].storage = storage;
    graph.nodes[1].stored_as = Some(plexure_core::ResultKind::Array);
    let graph = graph.build().unwrap();
    let mock = Mock::new(graph);
    mock.update(|s| s.data_storage = Some("/data/files".into()));
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    harness.run_steps(3);
    open_details(&mut harness, "answer");
    harness.get_by_label_contains("Data storage: /data/files");
    harness.get_by_label("clear answer").click();
    harness.run_steps(3);
    harness.get_by_label_contains("removed for all who share it, with their files.");
}

#[derive(Debug)]
struct NoResults;

impl plexure_core::Results for NoResults {
    fn annotations(
        &mut self,
        _: &plexure_core::annotations::Table,
    ) -> Result<Vec<plexure_core::annotations::Row>, String> {
        Ok(Vec::new())
    }

    fn put_annotation(
        &mut self,
        _: &plexure_core::annotations::Table,
        _: Option<i64>,
        _: &plexure_core::annotations::Row,
    ) -> Result<i64, String> {
        Ok(1)
    }

    fn remove_annotation(
        &mut self,
        _: &plexure_core::annotations::Table,
        _: i64,
    ) -> Result<(), String> {
        Ok(())
    }

    fn load(
        &mut self,
        _: &plexure_core::database::Table,
        _: &[plexure_core::database::Cell],
    ) -> Result<Option<plexure_core::database::Stored>, String> {
        Ok(None)
    }
    fn save(
        &mut self,
        _: &plexure_core::database::Table,
        _: &[plexure_core::database::Cell],
        _: &plexure_core::database::Stored,
    ) -> Result<(), String> {
        Ok(())
    }
    fn discard(&mut self, _: &plexure_core::database::Table, _: &plexure_core::database::Stored) {}
    fn clear(&mut self, _: &plexure_core::database::Table) -> Result<(), String> {
        Ok(())
    }
    fn count(&mut self, _: &plexure_core::database::Table) -> Result<u64, String> {
        Ok(0)
    }
    fn read(
        &mut self,
        _: &plexure_core::database::Table,
        _: Option<(usize, bool)>,
        _: u64,
        _: Option<u64>,
    ) -> Result<Vec<Vec<plexure_core::database::Cell>>, String> {
        Ok(Vec::new())
    }
    fn read_keys(
        &mut self,
        _: &plexure_core::database::Table,
        _: Option<(usize, bool)>,
        _: u64,
        _: Option<u64>,
    ) -> Result<Vec<Vec<plexure_core::database::Cell>>, String> {
        Ok(Vec::new())
    }
}

/// A database with two rows of whatever table, until it is cleared.
#[derive(Debug, Default)]
struct TwoRows {
    cleared: bool,
}

impl plexure_core::Results for TwoRows {
    fn annotations(
        &mut self,
        _: &plexure_core::annotations::Table,
    ) -> Result<Vec<plexure_core::annotations::Row>, String> {
        Ok(Vec::new())
    }

    fn put_annotation(
        &mut self,
        _: &plexure_core::annotations::Table,
        _: Option<i64>,
        _: &plexure_core::annotations::Row,
    ) -> Result<i64, String> {
        Ok(1)
    }

    fn remove_annotation(
        &mut self,
        _: &plexure_core::annotations::Table,
        _: i64,
    ) -> Result<(), String> {
        Ok(())
    }

    fn load(
        &mut self,
        _: &plexure_core::database::Table,
        _: &[plexure_core::database::Cell],
    ) -> Result<Option<plexure_core::database::Stored>, String> {
        Ok(None)
    }
    fn save(
        &mut self,
        _: &plexure_core::database::Table,
        _: &[plexure_core::database::Cell],
        _: &plexure_core::database::Stored,
    ) -> Result<(), String> {
        Ok(())
    }
    fn discard(&mut self, _: &plexure_core::database::Table, _: &plexure_core::database::Stored) {}
    fn read_keys(
        &mut self,
        table: &plexure_core::database::Table,
        sort: Option<(usize, bool)>,
        offset: u64,
        limit: Option<u64>,
    ) -> Result<Vec<Vec<plexure_core::database::Cell>>, String> {
        let rows = self.read(table, sort, offset, limit)?;
        // The fields but the result, which is all there is to these.
        Ok(rows.into_iter().map(|mut row| {
            row.truncate(table.columns.len());
            row
        })
        .collect())
    }

    fn clear(&mut self, _: &plexure_core::database::Table) -> Result<(), String> {
        self.cleared = true;
        Ok(())
    }
    fn count(&mut self, _: &plexure_core::database::Table) -> Result<u64, String> {
        Ok(if self.cleared { 0 } else { 2 })
    }
    fn read(
        &mut self,
        table: &plexure_core::database::Table,
        _: Option<(usize, bool)>,
        offset: u64,
        _: Option<u64>,
    ) -> Result<Vec<Vec<plexure_core::database::Cell>>, String> {
        use plexure_core::ValueType;
        use plexure_core::database::Cell;
        let rows = if self.cleared { 0 } else { 2 };
        Ok((offset..rows)
            .map(|row| {
                let cell = |ty| match ty {
                    ValueType::Float => Cell::Real(row as f64 + 0.5),
                    ValueType::Int | ValueType::Bool => Cell::Int(row as i64),
                    ValueType::Str | ValueType::Path => Cell::Text(format!("row {row}")),
                };
                table.fields.iter().map(|f| cell(f.ty)).collect()
            })
            .collect())
    }
}

#[test]
fn the_stored_results_of_db_nodes_are_shown_as_tables() {
    let mut graph = sample().to_builder();
    let storage = plexure_core::Storage {
        persist: true,
        version: Some("1".into()),
        ..plexure_core::Storage::default()
    };
    let node = NodeId(1);
    graph.nodes[node.0].storage = storage;
    graph.nodes[1].returns = "int".into();
    graph.nodes[1].inputs.push(input("which", "int", Binding::Implicit));
    let graph = graph.build().unwrap();
    let table = plexure_core::database::table(&graph, node, "a.py").unwrap();
    let columns: Vec<String> = table.fields.iter().map(|f| f.name.clone()).collect();
    let mock = Mock::new(graph);
    mock.update(|s| {
        s.engine.set_database(Some(plexure_core::Database {
            annotations: Default::default(),
            results: Box::<TwoRows>::default(),
            tables: [(node, Ok(table))].into(),
            data: None,
        }));
        let graph = s.engine.graph().clone();
        s.engine.set_graph(graph);
    });
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    let mut harness = harness(app);
    steps(&mut harness);
    open_details(&mut harness, "answer");
    harness.get_by_label("show stored results of answer").click();
    // Its rows can be selected without `select`: they restore the parameters.
    steps(&mut harness);
    steps(&mut harness);
    let shown = harness.state().shown_tables();
    assert_eq!(shown[0].node, "answer (stored)");
    let headers: Vec<&str> = shown[0].headers.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(headers, columns);
    assert_eq!(shown[0].rows.len(), 2);
    assert_eq!(shown[0].rows[1].last().unwrap(), "1");

    harness.get_by_label("row 2 of answer (stored)").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(mock.calls().contains(&"select 1".to_owned()));
    assert_eq!(harness.state().shown_tables()[0].selected, Some(1));
    harness.get_by_label("unselect row of answer (stored)").click();
    steps(&mut harness);
    steps(&mut harness);
    assert_eq!(harness.state().shown_tables()[0].selected, None);

    // Clearing empties it.
    mock.update(|s| s.engine.clear_results(node));
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label_contains("0 rows");
}

/// A plot of a node which says nothing: interactive.
fn with_interactive_plot() -> (Mock, Harness<'static, PlexureApp>) {
    with_plot_of(plot_graph())
}

fn plot_events(mock: &Mock) -> Vec<PlotEvent> {
    let state = mock.0.borrow();
    state
        .frame_queries
        .iter()
        .flat_map(|q| q.events.clone())
        .collect()
}

#[test]
fn interactive_plots_are_drawn_at_the_size_of_their_tab() {
    let (mock, harness) = with_interactive_plot();
    let shown = harness.state().shown_images()[0].clone();
    let state = mock.0.borrow();
    assert!(state.image_queries.is_empty());
    let query = &state.frame_queries[0];
    assert!(query.full);
    let ppp = harness.ctx.pixels_per_point();
    assert!((query.width as f32 - shown.view.width() * ppp).abs() <= 1.0);
    assert!((query.height as f32 - shown.view.height() * ppp).abs() <= 1.0);
    // Once it has the picture, nothing more is asked.
    assert_eq!(state.frame_queries.len(), 1);
    assert_eq!(shown.plot.unwrap().frames, 1);
}

#[test]
fn the_mouse_and_toolbar_go_to_an_interactive_plot() {
    let (mock, mut harness) = with_interactive_plot();
    harness.get_by_label("pan plot").click();
    steps(&mut harness);
    assert_eq!(plot_events(&mock), [PlotEvent::Pan]);
    let shown = harness.state().shown_images()[0].clone();
    assert_eq!(shown.plot.unwrap().mode, ToolMode::Pan);

    let from = shown.view.center();
    let to = from + egui::vec2(40.0, 10.0);
    harness.drag_at(from);
    harness.step();
    harness.hover_at(to);
    harness.step();
    harness.drop_at(to);
    steps(&mut harness);
    let at = |pos: egui::Pos2| pos - shown.view.min;
    let events = plot_events(&mock);
    let press = events
        .iter()
        .position(|e| matches!(e, PlotEvent::Press { button: 1, .. }))
        .unwrap();
    let PlotEvent::Press { x, y, .. } = events[press] else {
        unreachable!()
    };
    assert_eq!((x, y), (at(from).x, at(from).y));
    assert!(events[press..].contains(&PlotEvent::Release {
        x: at(to).x,
        y: at(to).y,
        button: 1
    }));

    harness.hover_at(from);
    harness.event(egui::Event::Text("a".into()));
    steps(&mut harness);
    let down = |e: &PlotEvent| matches!(e, PlotEvent::Key { key, down: true, .. } if key == "a");
    assert!(plot_events(&mock).iter().any(down));
}

#[test]
fn panning_is_previewed_and_events_wait_for_the_answer() {
    let (mock, mut harness) = with_interactive_plot();
    harness.get_by_label("pan plot").click();
    steps(&mut harness);
    let before = mock.0.borrow().frame_queries.len();
    mock.0.borrow_mut().hold_frames = true;
    let from = harness.state().shown_images()[0].view.center();
    harness.drag_at(from);
    harness.step();
    for i in 1..5 {
        harness.hover_at(from + egui::vec2(10.0 * i as f32, 0.0));
        harness.step();
    }
    // One request until it is answered, and the picture moves meanwhile.
    assert_eq!(mock.0.borrow().frame_queries.len(), before + 1);
    assert!(harness.state().shown_images()[0].plot.as_ref().unwrap().preview);
    mock.0.borrow_mut().hold_frames = false;
    harness.drop_at(from + egui::vec2(40.0, 0.0));
    steps(&mut harness);
    // The motions meanwhile were merged.
    let state = mock.0.borrow();
    let next = &state.frame_queries[before + 1].events;
    let motions = next.iter().filter(|e| matches!(e, PlotEvent::Motion { .. }));
    assert_eq!(motions.count(), 1);
    drop(state);
    assert!(!harness.state().shown_images()[0].plot.as_ref().unwrap().preview);
}

#[test]
fn the_bar_switches_between_interactive_and_picture() {
    let (mock, mut harness) = with_interactive_plot();
    assert!(has(&harness, "home plot"));
    // The choices of a picture are not for interactive plots.
    assert!(!has(&harness, "backend svg plot"));
    assert!(disabled(&harness, "defaults plot"));

    choose(&mut harness, "interactive plot");
    assert!(!has(&harness, "home plot"));
    assert_eq!(mock.0.borrow().image_queries.len(), 1);
    choose(&mut harness, "resolution fixed plot");
    assert!(has(&harness, "plot width"));
    // SVG has no resolution.
    choose(&mut harness, "backend svg plot");
    assert!(!has(&harness, "resolution fixed plot"));

    choose(&mut harness, "defaults plot");
    assert!(has(&harness, "home plot"));
    assert!(!has(&harness, "backend svg plot"));
}

#[test]
fn back_and_forward_need_somewhere_to_go() {
    let (mock, mut harness) = with_interactive_plot();
    assert!(disabled(&harness, "back plot"));
    assert!(disabled(&harness, "forward plot"));
    mock.0.borrow_mut().history = (true, false);
    choose(&mut harness, "home plot");
    assert!(!disabled(&harness, "back plot"));
    assert!(disabled(&harness, "forward plot"));
}

#[test]
fn failing_callbacks_and_timers_of_interactive_plots() {
    let (mock, mut harness) = with_interactive_plot();
    mock.0.borrow_mut().frame_error = Some("ValueError: in a callback".into());
    mock.0.borrow_mut().timer_ms = Some(1);
    harness.get_by_label("home plot").click();
    steps(&mut harness);
    // Time passes with the steps, so ticks are asked for.
    assert!(plot_events(&mock).contains(&PlotEvent::Tick));
    assert!(has(&harness, "ValueError: in a callback"));
    mock.0.borrow_mut().frame_error = None;
    mock.0.borrow_mut().timer_ms = None;
    steps(&mut harness);
    // Kept until dismissed.
    harness.get_by_label("dismiss the error of plot").click();
    steps(&mut harness);
    assert!(!has(&harness, "ValueError: in a callback"));
}

/// k (an int with a step), mode (choices of floats); n(k, mode); bounds(n)
/// -> Parameter[float]; select(bounds)
fn limited() -> Graph {
    let mut g = GraphBuilder::new();
    let k = g.add_parameter("int", Some("k".into()));
    g.parameters[k.0].limits = Limits {
            min: Some("1".into()),
            max: Some("9".into()),
            step: Some("2".into()),
            default: Some("3".into()),
            ..Limits::default()
        };
    let mode = g.add_parameter("float", Some("mode".into()));
    g.parameters[mode.0].limits = Limits {
            choices: Some(vec![
                ValueChoice {
                    label: "Fast".into(),
                    value: "0.1".into(),
                },
                ValueChoice {
                    label: "Exact".into(),
                    value: "0.001".into(),
                },
            ]),
            ..Limits::default()
        };
    let n = g
        .add_node(
            "n",
            None,
            vec![
                input("k", "int", Binding::Parameter { parameter: k }),
                input("mode", "float", Binding::Parameter { parameter: mode }),
            ],
            "int",
        )
        .unwrap();
    let x = input("x", "int", Binding::Node { node: n });
    let bounds = g
        .add_node("bounds", None, vec![x], "Parameter[str]")
        .unwrap();
    let p = g.add_parameter("str", Some("bounds".into()));
    g.parameters[p.0].source = Some(bounds);
    let t = input("t", "str", Binding::Parameter { parameter: p });
    g.add_node("select", None, vec![t], "int").unwrap();
    g.build().unwrap()
}

fn value_of(mock: &Mock, label: &str) -> Option<String> {
    let state = mock.0.borrow();
    let graph = state.engine.graph();
    let params = state.engine.params();
    let param = params.iter().find(|p| graph.parameter_label(p.key) == label);
    param.expect("there is such a parameter").state.text.clone()
}

#[test]
fn a_step_has_arrows_as_buttons_and_keys() {
    let (mock, mut harness) = connected(limited());
    assert_eq!(value_of(&mock, "k").as_deref(), Some("3"));
    harness.get_by_label("increase k").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "k").as_deref(), Some("5"));
    harness.get_by_label("decrease k").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "k").as_deref(), Some("3"));
    // Only a step gives arrows.
    assert!(!has(&harness, "increase mode"));

    harness.get_by_label("value of k").focus();
    steps(&mut harness);
    for expected in ["5", "7", "9", "9"] {
        harness.key_press(egui::Key::ArrowUp);
        steps(&mut harness);
        assert_eq!(value_of(&mock, "k").as_deref(), Some(expected));
        let field = harness.get_by_label("value of k");
        assert_eq!(field.accesskit_node().value().as_deref(), Some(expected));
        assert!(field.accesskit_node().is_focused());
    }
    harness.key_press(egui::Key::ArrowDown);
    steps(&mut harness);
    assert_eq!(value_of(&mock, "k").as_deref(), Some("7"));
}

#[test]
fn what_is_not_a_multiple_of_the_step_can_be_typed() {
    let (mock, mut harness) = connected(limited());
    harness.get_by_label("value of k").focus();
    steps(&mut harness);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.get_by_label("value of k").type_text("4");
    steps(&mut harness);
    // An arrow steps from what is typed.
    harness.key_press(egui::Key::ArrowUp);
    steps(&mut harness);
    assert_eq!(value_of(&mock, "k").as_deref(), Some("6"));
}

#[test]
fn value_choices_are_made_in_a_dropdown_by_their_labels() {
    let (mock, mut harness) = connected(limited());
    harness.get_by_label("value of mode").click();
    steps(&mut harness);
    harness.get_by_label("mode: Exact").click();
    steps(&mut harness);
    assert_eq!(mock.calls(), ["set mode Some(\"Exact\")"]);
}

#[test]
fn a_defined_parameter_waits_for_its_node() {
    let (mock, mut harness) = connected(limited());
    let disabled = |harness: &Harness<'static, PlexureApp>| {
        let field = harness.get_by_label("value of bounds");
        field.accesskit_node().is_disabled()
    };
    assert!(disabled(&harness));
    harness.get_by_label("value of mode").click();
    steps(&mut harness);
    harness.get_by_label("mode: Fast").click();
    steps(&mut harness);
    let run = mock.run_of(0);
    mock.update(|s| s.engine.done(run, Output::default()));
    let run = mock.run_of(1);
    let limits = Limits {
        max_length: Some(3),
        ..Limits::default()
    };
    mock.update(|s| {
        let output = Output {
            parameter: Some(Box::new(limits)),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    assert!(!disabled(&harness));
    assert!(!has(&harness, "invalid"));
    type_into(&mut harness, "bounds", "long");
    assert!(has(&harness, "invalid"));
}

#[test]
fn highlighting_follows_definitions_when_chosen() {
    use Relation::{Selected, Upstream};
    let (_, mut harness) = connected(limited());
    click_name(&mut harness, "select");
    toggle(&mut harness, "Highlight related");
    let bounds = ParamKey::Explicit {
        parameter: ParamId(2),
    };
    assert_eq!(
        harness.state().highlight(),
        highlighted(&[(bounds, Upstream)], &[(2, Selected)])
    );
    choose_highlight(&mut harness, "Parameter definitions");
    let explicit = |i| ParamKey::Explicit {
        parameter: ParamId(i),
    };
    assert_eq!(
        harness.state().highlight(),
        highlighted(
            &[(explicit(0), Upstream), (explicit(1), Upstream), (bounds, Upstream)],
            &[(0, Upstream), (1, Upstream), (2, Selected)]
        )
    );
}

/// A node whose rows set `sample` (column `a`) and `other` (column `b`).
fn with_selectable_table() -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = GraphBuilder::new();
    let frame = g
        .add_node("frame", None, vec![], "polars.DataFrame")
        .unwrap();
    let selectors = ["a", "b"].map(|column| plexure_core::Selector {
        column: column.into(),
        parameter: g.add_parameter("int", Some(format!("sample {column}"))),
    });
    g.nodes[frame.0].select = selectors.into();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    let column = |name: &str| Column {
        name: name.into(),
        dtype: "Int64".into(),
    };
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: format!("{ROWS} rows × 2 columns"),
                ty: "DataFrame".into(),
                table: Some(TableInfo {
                    rows: ROWS,
                    columns: [column("a"), column("b")].into(),
                }),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("show table of frame").click();
    steps(&mut harness);
    (mock, harness)
}

fn values(mock: &Mock) -> Vec<Option<String>> {
    let params = mock.0.borrow().engine.params();
    params.into_iter().map(|p| p.state.text).collect()
}

fn selected_row(harness: &Harness<'static, PlexureApp>) -> Option<usize> {
    harness.state().shown_tables()[0].selected
}

#[test]
fn selecting_a_row_sets_its_parameters_and_highlights_it() {
    let (mock, mut harness) = with_selectable_table();
    assert_eq!(selected_row(&harness), None);
    harness.get_by_label("row 3 of frame").click();
    steps(&mut harness);
    assert_eq!(values(&mock), [Some("2".into()), Some("2".into())]);
    assert_eq!(selected_row(&harness), Some(2));

    // Clicking it again does nothing.
    harness.get_by_label("row 3 of frame").click();
    steps(&mut harness);
    assert_eq!(mock.calls(), ["select 2"]);

    harness.get_by_label("row 5 of frame").click();
    steps(&mut harness);
    assert_eq!(values(&mock), [Some("4".into()), Some("4".into())]);
    assert_eq!(selected_row(&harness), Some(4));

    harness.get_by_label("unselect row of frame").click();
    steps(&mut harness);
    assert_eq!(values(&mock), [None, None]);
    assert_eq!(selected_row(&harness), None);
}

#[test]
fn typing_another_value_removes_the_highlight() {
    let (mock, mut harness) = with_selectable_table();
    harness.get_by_label("row 3 of frame").click();
    steps(&mut harness);
    type_into(&mut harness, "sample a", "7");
    assert_eq!(values(&mock), [Some("27".into()), Some("2".into())]);
    assert_eq!(selected_row(&harness), None);
}

#[test]
fn tables_of_nodes_without_select_cannot_be_selected_in() {
    let (_, harness) = with_table();
    assert!(harness.query_by_label("row 1 of frame").is_none());
    assert!(harness.query_by_label("unselect row of frame").is_none());
}

#[test]
fn long_runs_show_progress_and_can_be_cancelled() {
    let mut g = GraphBuilder::new();
    let input = |name: &str, binding| Input {
        name: name.into(),
        ty: "object".into(),
        binding,
        default: None,
        choices: None,
    };
    let inputs = vec![
        input("report", Binding::Progress),
        input("stop", Binding::Cancel),
    ];
    g.add_node("slow", None, inputs, "int").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| s.engine.progress(run, 1.0, Some(4.0), 1.0));
    steps(&mut harness);
    // In the Runs panel and the output table.
    assert_eq!(harness.query_all_by_label_contains("25% (1/4)").count(), 2);

    // Both places have a button; this is that of the output table.
    harness.get_by_label("cancel slow").click();
    steps(&mut harness);
    assert!(has(&harness, "cancelling…"));
    mock.update(|s| s.engine.cancelled(run));
    steps(&mut harness);
    assert!(has(&harness, "cancelled"));

    harness.get_by_label("run slow again").click();
    steps(&mut harness);
    harness.get_by_label("cancel running slow").click();
    steps(&mut harness);
    assert!(has(&harness, "cancelling…"));
}

#[test]
fn calls_are_confirmed_in_the_runs_panel_or_the_row() {
    let mut g = GraphBuilder::new();
    let costly = g.add_node("costly", None, vec![], "dict").unwrap();
    g.nodes[costly.0].displayable = true;
    g.nodes[costly.0].confirm = true;
    let (mock, mut harness) = connected(g.build().unwrap());
    assert!(has(&harness, "needs confirmation"));
    harness.get_by_label("costly: blocked");

    harness.get_by_label("confirm running costly").click();
    steps(&mut harness);
    let run = mock.run_of(0);
    finish(&mock, run, true);
    steps(&mut harness);
    harness.get_by_label("show value of costly").click();
    steps(&mut harness);
    steps(&mut harness);

    // The previous result stays, said to be outdated.
    mock.update(|s| s.engine.recompute(NodeId(0)));
    steps(&mut harness);
    assert!(has(&harness, "costly is outdated: waiting for confirmation"));
    harness.get_by_label("confirm costly").click();
    steps(&mut harness);
    assert!(!has(&harness, "needs confirmation"));
    mock.run_of(0);
}

#[test]
fn lazy_nodes_are_computed_for_their_tabs_or_on_request() {
    let mut g = GraphBuilder::new();
    let config = g.add_node("config", None, vec![], "dict").unwrap();
    g.nodes[config.0].displayable = true;
    g.nodes[config.0].view = Some(plexure_core::ViewKind::Value);
    g.nodes[config.0].lazy = true;
    let number = g.add_node("number", None, vec![], "int").unwrap();
    g.nodes[number.0].lazy = true;
    let (mock, mut harness) = connected(g.build().unwrap());
    let running = || mock.0.borrow().engine.active().count();
    assert_eq!(running(), 0);
    assert!(has(&harness, "not computed"));

    // The button is there before the result, going by the annotation.
    harness.get_by_label("show value of config").click();
    steps(&mut harness);
    assert_eq!(running(), 1);
    let run = mock.run_of(0);
    finish(&mock, run, true);
    steps(&mut harness);
    steps(&mut harness);

    // Closed, nothing shows it any more.
    harness.get_by_label("show value of config").click();
    steps(&mut harness);
    mock.update(|s| s.engine.recompute(NodeId(0)));
    steps(&mut harness);
    mock.update(|s| s.engine.recompute(NodeId(0)));
    steps(&mut harness);

    harness.get_by_label("compute number").click();
    steps(&mut harness);
    mock.run_of(1);
}

fn set_offline(mock: &Mock, harness: &mut Harness<'static, PlexureApp>, offline: bool) {
    mock.0.borrow_mut().offline = offline;
    steps(harness);
}

#[test]
fn what_needs_the_server_is_disabled_while_it_is_offline() {
    let (mock, mut harness) = connected(sample());
    steps(&mut harness);
    assert!(!has(&harness, "OFFLINE"));
    let needing = ["Reload", "value of scale"];
    for label in needing {
        assert!(!disabled(&harness, label), "{label}");
    }

    set_offline(&mock, &mut harness, true);
    harness.get_by_label_contains("OFFLINE");
    for label in needing {
        assert!(disabled(&harness, label), "{label}");
    }
    // What the page can do by itself.
    assert!(!disabled(&harness, "Dark mode"));
    assert!(!disabled(&harness, "Reset view"));

    set_offline(&mock, &mut harness, false);
    assert!(!has(&harness, "OFFLINE"));
    for label in needing {
        assert!(!disabled(&harness, label), "{label}");
    }
}

#[test]
fn an_offline_table_keeps_its_rows_and_is_fetched_anew_afterwards() {
    let (mock, mut harness) = with_table();
    let queries = || mock.0.borrow().queries.len();
    assert_eq!(queries(), 1);

    set_offline(&mock, &mut harness, true);
    harness.get_by_label("c0 r0");
    assert!(disabled(&harness, "sort by b"));
    // Nothing is asked, also for rows which are not there.
    let bar = harness.get_by_label("scroll table of frame").rect();
    harness.drag_at(bar.center_top() + egui::vec2(0.0, 2.0));
    harness.step();
    harness.hover_at(bar.center_bottom());
    harness.step();
    harness.drop_at(bar.center_bottom());
    steps(&mut harness);
    assert_eq!(queries(), 1);

    set_offline(&mock, &mut harness, false);
    assert_eq!(queries(), 2);
    assert!(!disabled(&harness, "sort by b"));
}

#[test]
fn rows_cannot_be_selected_offline() {
    let (mock, mut harness) = with_selectable_table();
    set_offline(&mock, &mut harness, true);
    harness.get_by_label("c0 r2");
    assert!(harness.query_by_label("row 3 of frame").is_none());
    set_offline(&mock, &mut harness, false);
    harness.get_by_label("row 3 of frame");
}

/// data (a csv file), name (searched recent values), size (searched choices);
/// n(data, name, size)
fn picking() -> Graph {
    let mut g = GraphBuilder::new();
    let data = g.add_parameter("pathlib.Path", Some("data".into()));
    g.parameters[data.0].limits = Limits {
        extensions: vec![".csv".into()],
        ..Limits::default()
    };
    let name = g.add_parameter("str", Some("name".into()));
    g.parameters[name.0].limits = Limits {
        keep_recent: Some(5),
        enable_search: true,
        ..Limits::default()
    };
    let size = g.add_parameter("str", Some("size".into()));
    let choice = |label: &str| ValueChoice {
        label: label.into(),
        value: label.into(),
    };
    g.parameters[size.0].limits = Limits {
        choices: Some(["small", "medium", "large"].map(choice).into()),
        enable_search: true,
        ..Limits::default()
    };
    let inputs = [(data, "data", "pathlib.Path"), (name, "name", "str"), (size, "size", "str")]
        .map(|(parameter, n, ty)| input(n, ty, Binding::Parameter { parameter }));
    g.add_node("n", None, inputs.into(), "int").unwrap();
    g.build().unwrap()
}

#[test]
fn a_path_is_picked_among_the_files_it_may_be() {
    let (mock, mut harness) = connected(picking());
    harness.get_by_label("pick data").click();
    steps(&mut harness);
    assert!(has(&harness, "pick b.csv"));
    harness.get_by_label("pick data/").click();
    steps(&mut harness);
    // Only what the parameter takes.
    assert!(!has(&harness, "notes.txt"));
    harness.get_by_label("pick a.csv").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "data").as_deref(), Some("data/a.csv"));
    assert!(!has(&harness, "pick a.csv"));
    // Where the value is, the next time.
    harness.get_by_label("pick data").click();
    steps(&mut harness);
    assert!(has(&harness, "pick a.csv"));
}

#[test]
fn recent_values_are_searched_picked_and_forgotten() {
    let (mock, mut harness) = connected(picking());
    for text in ["alpha", "beta", "gamma"] {
        harness.get_by_label("value of name").focus();
        steps(&mut harness);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        type_into(&mut harness, "name", text);
    }
    harness.get_by_label("recent values of name").click();
    steps(&mut harness);
    assert!(has(&harness, "name: alpha"));
    harness.get_by_label("search name").type_text("bt");
    steps(&mut harness);
    assert!(!has(&harness, "name: alpha"));
    harness.get_by_label("name: beta").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "name").as_deref(), Some("beta"));

    // Opened again, the search starts anew.
    harness.get_by_label("recent values of name").click();
    steps(&mut harness);
    harness.get_by_label("forget alpha of name").click();
    steps(&mut harness);
    assert!(!has(&harness, "name: alpha"));
    assert!(has(&harness, "name: gamma"));
    assert_eq!(mock.calls().last().map(String::as_str), Some("forget alpha"));
}

#[test]
fn choices_are_searched() {
    let (mock, mut harness) = connected(picking());
    harness.get_by_label("value of size").click();
    steps(&mut harness);
    harness.get_by_label("search size").type_text("md");
    steps(&mut harness);
    assert!(has(&harness, "size: medium"));
    assert!(!has(&harness, "size: small"));
    // Enter takes the best match.
    harness.key_press(egui::Key::Enter);
    steps(&mut harness);
    assert_eq!(value_of(&mock, "size").as_deref(), Some("medium"));
    assert!(!has(&harness, "size: medium"));

    harness.get_by_label("value of size").click();
    steps(&mut harness);
    harness.get_by_label("size: large").click();
    steps(&mut harness);
    assert_eq!(value_of(&mock, "size").as_deref(), Some("large"));
}

/// One white triangle with a texture of one pixel.
#[cfg(feature = "imgui")]
fn triangle() -> (plexure_core::ImGuiFrame, Vec<u8>) {
    let frame = plexure_core::ImGuiFrame {
        textures: vec![plexure_core::Texture {
            id: 7,
            version: 2,
            width: 1,
            height: 1,
            nearest: false,
        }],
        alive: vec![7],
        lists: vec![plexure_core::DrawList {
            vertices: 3,
            indices: 3,
            commands: vec![plexure_core::DrawCommand {
                clip: [0.0, 0.0, 100.0, 100.0],
                texture: 7,
                first_vertex: 0,
                first_index: 0,
                indices: 3,
            }],
        }],
    };
    let mut data = vec![255; 4];
    for [x, y] in [[0.0_f32, 0.0], [50.0, 0.0], [0.0, 50.0]] {
        for value in [x, y, 0.0, 0.0] {
            data.extend(value.to_le_bytes());
        }
        data.extend([255; 4]);
    }
    for index in 0..3_u32 {
        data.extend(index.to_le_bytes());
    }
    (frame, data)
}

#[test]
#[cfg(feature = "imgui")]
fn imgui_views_are_painted_and_keep_drags_across_runs() {
    let mut g = GraphBuilder::new();
    g.add_node("plot", None, vec![], plexure_core::IMGUI)
        .unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    mock.0.borrow_mut().imgui_frame = Some(triangle());
    let run = mock.run_of(0);
    mock.update(|s| {
        s.engine.done(
            run,
            Output {
                text: "ImGui view".into(),
                ty: "ImGui".into(),
                image: Some(Box::new(imgui_info())),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("show plot of plot").click();
    steps(&mut harness);
    // Neither matplotlib's toolbar nor its settings.
    assert!(!has(&harness, "home plot"));
    assert!(has(&harness, "ImGui view of plot"));
    let shown = harness.state().shown_images()[0].clone();
    assert_eq!(shown.plot.unwrap().frames, 1);
    assert!(mock.0.borrow().frame_queries[0].textures.is_empty());

    harness.drag_at(shown.view.center());
    steps(&mut harness);
    let sent = mock.0.borrow().frame_queries.last().unwrap().textures.clone();
    assert_eq!(
        sent,
        [plexure_core::TextureVersion { id: 7, version: 2 }]
    );

    // The node runs again in the middle of the drag: it is still held, and the
    // release reaches the new run.
    let from = shown.view.center();
    let released = |mock: &Mock| {
        let state = mock.0.borrow();
        let queries = state.frame_queries.iter();
        queries
            .filter(|q| q.events.iter().any(|e| matches!(e, PlotEvent::Release { .. })))
            .map(|q| q.run)
            .collect::<Vec<_>>()
    };
    assert!(released(&mock).is_empty());
    mock.update(|s| s.engine.recompute(plexure_core::NodeId(0)));
    steps(&mut harness);
    assert!(has(&harness, "ImGui view of plot"));
    assert!(harness.state().shown_images()[0].updating);
    harness.drop_at(from);
    steps(&mut harness);
    assert!(released(&mock).is_empty());
    let again = mock.run_of(0);
    assert_ne!(again, run);
    mock.update(|s| {
        s.engine.done(
            again,
            Output {
                text: "ImGui view".into(),
                ty: "ImGui".into(),
                image: Some(Box::new(imgui_info())),
                ..Output::default()
            },
        )
    });
    steps(&mut harness);
    assert_eq!(released(&mock), [again]);
}

#[cfg(feature = "imgui")]
fn imgui_info() -> ImageInfo {
    ImageInfo {
        imgui: true,
        dims: None,
        batch: None,
        width: 640,
        height: 480,
        channels: 4,
        dtype: "uint8".into(),
        note: None,
        vmin: None,
        vmax: None,
        figure: true,
    }
}

#[test]
fn pipeline_tabs_can_have_the_whole_window_too() {
    use plexure_core::PipelineInfo;
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            pipeline: Some(PipelineInfo { elements: 2 }),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    harness.get_by_label("show pipeline of video").click();
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label("Help");
    // The button, shown while the pointer is over the tab.
    harness.hover_at(egui::pos2(400.0, 300.0));
    steps(&mut harness);
    harness.get_by_label("⛶").click();
    steps(&mut harness);
    assert!(harness.query_by_label("Help").is_none());
    harness.key_press(egui::Key::F);
    steps(&mut harness);
    harness.get_by_label("Help");
}

#[test]
fn pipelines_are_played_and_their_properties_set() {
    use plexure_core::{PipelineAction, PipelineInfo};
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            pipeline: Some(PipelineInfo { elements: 2 }),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    harness.get_by_label("show pipeline of video").click();
    steps(&mut harness);
    steps(&mut harness);
    let caps = "caps from source to sink: video/x-raw, width=(int)64, height=(int)48";
    assert!(harness.query_by_label(caps).is_none());

    harness.get_by_label("play video").click();
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label(caps);
    // In the bar of the tab, and in the header of the outputs list.
    assert_eq!(harness.get_all_by_label("playing").count(), 2);

    // The drawing is zoomed to fit, which a click by position does not know.
    harness.get_by_label("element source").click_accesskit();
    steps(&mut harness);
    steps(&mut harness);
    type_property(&mut harness, "value of source.pattern", "ball");
    let set = PipelineAction::Set {
        element: "source".into(),
        property: "pattern".into(),
        value: "smpteball".into(),
    };
    let queries = mock.0.borrow().pipeline_queries.clone();
    assert!(queries.iter().any(|q| q.action.as_ref() == Some(&set)), "{queries:?}");
}

#[test]
fn a_description_which_is_wrong_says_what_may_have_been_meant() {
    use plexure_core::{Finding, Severity};
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "videotestsrc ! vidoeconvert".into(),
            ty: "str".into(),
            pipeline_error: Some("no element \"vidoeconvert\"".into()),
            pipeline_findings: vec![Finding {
                severity: Severity::Error,
                message: "there is no element 'vidoeconvert'".into(),
                hint: Some("did you mean videoconvert?".into()),
                element: None,
            }],
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    // The button of the tab is there, so the error is not only in the details.
    harness.get_by_label("show pipeline of video").click();
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label_contains("there is no element 'vidoeconvert'");
    harness.get_by_label("did you mean videoconvert?");
}

#[test]
fn a_change_of_state_which_hangs_says_what_it_waits_for() {
    use plexure_core::PipelineInfo;
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    mock.0.borrow_mut().stuck_pipeline = true;
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            pipeline: Some(PipelineInfo { elements: 2 }),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    harness.get_by_label("show pipeline of video").click();
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label_contains("Changing to paused takes long");
    harness.get_by_label_contains("first buffer");
    harness.get_by_label("sink").click();
    steps(&mut harness);
    steps(&mut harness);
    let queries = mock.0.borrow().pipeline_queries.clone();
    assert!(queries.iter().any(|q| q.element.as_deref() == Some("sink")), "{queries:?}");

    // When it is done, so is the report, and the latency is told.
    mock.0.borrow_mut().stuck_pipeline = false;
    harness.get_by_label("play video").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(harness.query_by_label_contains("takes long").is_none());
    harness.get_by_label("live, latency 20 ms to unlimited");
}

#[test]
fn the_pipelines_panel_lists_those_of_all_files_and_controls_them() {
    use plexure_core::PipelineAction;
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    harness.state_mut().docking.add_panel(crate::dock::Tab::Pipelines);
    steps(&mut harness);
    steps(&mut harness);
    // Both files, each with its node and how many elements it has.
    harness.get_by_label("a.py");
    harness.get_by_label("b.py");
    harness.get_by_label("audio");
    assert_eq!(harness.get_all_by_label("stopped").count(), 2);

    // The pipeline of the file which is not shown is told to play from here.
    harness.get_by_label("play audio of b.py from the list").click();
    steps(&mut harness);
    steps(&mut harness);
    let queries = mock.0.borrow().list_queries.clone();
    let told = queries.iter().find_map(|q| q.control.as_ref()).expect("an action");
    assert_eq!((told.0.as_str(), told.1.run, &told.1.action), ("b.py", 2, &PipelineAction::Play));
    harness.get_by_label("playing");
    // What would change nothing is disabled: it is playing, and not stopped.
    let disabled = |harness: &Harness<'static, PlexureApp>, what: &str, node: &str, file: &str| {
        let label = format!("{what} {node} of {file} from the list");
        harness.get_by_label(&label).accesskit_node().is_disabled()
    };
    assert!(disabled(&harness, "play", "audio", "b.py"));
    assert!(!disabled(&harness, "pause", "audio", "b.py"));
    assert!(!disabled(&harness, "stop", "audio", "b.py"));
    // And one which is stopped cannot be stopped.
    assert!(disabled(&harness, "stop", "video", "a.py"));
    assert!(!disabled(&harness, "play", "video", "a.py"));

    // Only that of the shown file can be opened.
    assert!(harness.query_by_label("open pipeline audio of b.py").is_none());
    harness.get_by_label("open pipeline video of a.py").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(harness.state().pipelines.get("video").is_some_and(|v| v.open));
}

#[test]
fn outputs_list_a_pipeline_as_a_tree_of_elements_and_pads() {
    use plexure_core::{PipelineAction, PipelineInfo};
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            pipeline: Some(PipelineInfo { elements: 2 }),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    // Without any tab, it is asked about, so that the header says how it is.
    steps(&mut harness);
    assert!(!mock.0.borrow().pipeline_queries.is_empty());
    assert!(!harness.state().pipelines["video"].open);

    // The buttons of the header are those of the tab, without text.
    harness.get_by_label("play video in outputs").click();
    steps(&mut harness);
    steps(&mut harness);
    let queries = mock.0.borrow().pipeline_queries.clone();
    assert!(queries.iter().any(|q| q.action == Some(PipelineAction::Play)), "{queries:?}");
    harness.get_by_label("playing");

    // Elements, and under each of them its pads.
    assert!(harness.query_by_label("probe source.src").is_none());
    harness.get_by_label("pipeline outline of video").click();
    steps(&mut harness);
    harness.get_by_label("source").click();
    steps(&mut harness);
    harness.get_by_label("probe source.src").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(harness.state().taps.keys().any(|t| t.element == "source" && t.pad == "src"));
}

#[test]
fn the_pads_of_an_element_say_what_they_promise_and_what_they_answer() {
    use plexure_core::PipelineInfo;
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            pipeline: Some(PipelineInfo { elements: 2 }),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    harness.get_by_label("show pipeline of video").click();
    steps(&mut harness);
    harness.get_by_label("element source").click_accesskit();
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label("src: not negotiated · narrower than its template").click();
    steps(&mut harness);
    harness.get_by_label("Answers now");
    harness.get_by_label("Template pad");
    harness.get_by_label("linked to sink.sink");
    // What is not there yet is told of too.
    harness.get_by_label("Pad templates").click();
    steps(&mut harness);
    harness.get_by_label("source src_%u: on request: 0 now");
}

#[test]
fn a_link_which_cannot_be_negotiated_says_where_the_pads_differ() {
    use plexure_core::PipelineInfo;
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    mock.0.borrow_mut().incompatible_pipeline = true;
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            pipeline: Some(PipelineInfo { elements: 2 }),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    harness.get_by_label("show pipeline of video").click();
    steps(&mut harness);
    steps(&mut harness);
    // Where it fails is on the link, before anything was started.
    harness
        .get_by_label("negotiation from source to sink: ⚠ format")
        .click_accesskit();
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label_contains("Negotiation fails here");
    harness.get_by_label("(string)I420");
    harness.get_by_label("(string)RGBA");
    // A second click closes it.
    harness
        .get_by_label("negotiation from source to sink: ⚠ format")
        .click_accesskit();
    steps(&mut harness);
    steps(&mut harness);
    assert!(harness.query_by_label_contains("Negotiation fails here").is_none());
}

#[test]
fn messages_of_a_pipeline_name_their_element() {
    use plexure_core::{PipelineAction, PipelineInfo};
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            pipeline: Some(PipelineInfo { elements: 2 }),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    harness.get_by_label("show pipeline of video").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(harness.query_by_label_contains("stream refused").is_none());

    harness.get_by_label("play video").click();
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label_contains("stream refused");
    harness.get_by_label_contains("not-negotiated");
    assert!(
        !mock.0.borrow().pipeline_queries.iter().any(|q| q.element.is_some()),
        "nothing is selected yet"
    );

    // Its element is selected through the message.
    harness.get_by_label("sink.sink").click();
    steps(&mut harness);
    steps(&mut harness);
    let queries = mock.0.borrow().pipeline_queries.clone();
    assert!(queries.iter().any(|q| q.element.as_deref() == Some("sink")), "{queries:?}");
    assert!(queries.iter().all(|q| q.action != Some(PipelineAction::Stop)));
}

/// Appends `text` to the field labelled `label` and presses Enter.
fn type_property(harness: &mut Harness<'static, PlexureApp>, label: &str, text: &str) {
    harness.get_by_label(label).focus();
    steps(harness);
    harness.get_by_label(label).type_text(text);
    steps(harness);
    harness.key_press(egui::Key::Enter);
    steps(harness);
}

#[test]
fn pads_are_viewed_live_and_frozen_only_while_in_view() {
    use plexure_core::PipelineInfo;
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            pipeline: Some(PipelineInfo { elements: 2 }),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    harness.get_by_label("show pipeline of video").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(mock.0.borrow().tap_queries.is_empty());
    harness.get_by_label("element sink").click_accesskit();
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label("view sink.sink").click();
    harness.run_steps(12);

    // Live: scaled to the tab, again and again.
    let live = mock.0.borrow().tap_queries.clone();
    assert!(live.len() > 1, "{live:?}");
    assert!(live.iter().all(|q| !q.hold && q.limit.is_some()));
    assert_eq!(live[0].pad, "sink");
    let shown = harness.state().shown_images();
    assert_eq!(shown[0].size, [64, 32]);
    harness.get_by_label("1.000000 s");

    // Frozen: the full one, once.
    harness.get_by_label("freeze video · sink.sink").click();
    harness.run_steps(12);
    let queries = mock.0.borrow().tap_queries.clone();
    let held: Vec<_> = queries.iter().filter(|q| q.hold).collect();
    assert_eq!(held.len(), 1, "{queries:?}");
    assert_eq!((held[0].limit, held[0].have), (None, 0));
    assert_eq!(harness.state().shown_images()[0].size, [128, 64]);
    harness.run_steps(12);
    assert_eq!(mock.0.borrow().tap_queries.len(), queries.len());

    // Hidden behind another tab: nothing is asked.
    harness.get_by_label("live video · sink.sink").click();
    harness.run_steps(8);
    harness.get_by_label("🔀 Graph").click();
    harness.run_steps(4);
    let before = mock.0.borrow().tap_queries.len();
    assert!(before > queries.len());
    harness.run_steps(12);
    assert_eq!(mock.0.borrow().tap_queries.len(), before);
}
