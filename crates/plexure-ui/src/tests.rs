use super::*;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use plexure_core::protocol::{Failure, Output, Request};
use plexure_core::{Binding, Column, Engine, Input, ParamId, TableInfo};
use plexure_core::{Page, PageQuery, Sort};
use std::cell::RefCell;
use std::rc::Rc;

fn input(name: &str, ty: &str, binding: Binding) -> Input {
    Input {
        name: name.into(),
        ty: ty.into(),
        binding,
        default: None,
    }
}

/// compute; answer(compute); bar(scale, y); odd(items: list) -> dict
fn sample() -> Graph {
    let mut g = Graph::new();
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
    g
}

const SCALE: ParamKey = ParamKey::Explicit {
    parameter: ParamId(0),
};

/// A session without a worker: the test plays that part.
#[derive(Clone, Default)]
struct Mock(Rc<RefCell<MockState>>);

#[derive(Default)]
struct MockState {
    engine: Engine,
    calls: Vec<String>,
    changed: bool,
    error: Option<String>,
    queries: Vec<PageQuery>,
    pages: Vec<Page>,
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
            error: state.error.clone(),
            running: state
                .engine
                .active()
                .map(|a| plexure_core::Run {
                    id: a.run,
                    node: a.node,
                    elapsed_secs: 2.0,
                    stale: a.stale,
                })
                .collect(),
            ..Snapshot::default()
        }
    }

    fn update(&self, change: impl FnOnce(&mut MockState)) {
        let mut state = self.0.borrow_mut();
        change(&mut state);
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
    /// Answers right away: cell `c<column> r<row>`, the row counted from the end
    /// when sorted descending.
    fn request_page(&mut self, _: &Context, query: PageQuery) {
        let mut state = self.0.borrow_mut();
        state.queries.push(query);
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
        state.pages.push(Page {
            query,
            rows: Ok(rows),
        });
    }
    fn poll_pages(&mut self, _: &Context) -> Vec<Page> {
        std::mem::take(&mut self.0.borrow_mut().pages)
    }
    fn reload(&mut self, _: &Context) {
        self.0.borrow_mut().calls.push("reload".into());
    }
    fn reload_if_changed(&mut self, _: &Context) {
        self.0.borrow_mut().calls.push("check".into());
    }
    fn set_parameter(&mut self, _: &Context, key: ParamKey, text: Option<String>) {
        self.update(|s| {
            let label = s.engine.graph().parameter_label(key);
            s.calls.push(format!("set {label} {text:?}"));
            s.engine.set_parameter(key, text);
        });
    }
    fn poll(&mut self, _: &Context) -> Option<Snapshot> {
        let changed = std::mem::take(&mut self.0.borrow_mut().changed);
        changed.then(|| self.snapshot())
    }
}

fn harness(app: PlexureApp) -> Harness<'static, PlexureApp> {
    Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .build_ui_state(|ui, app: &mut PlexureApp| app.show(ui), app)
}

fn connected(graph: Graph) -> (Mock, Harness<'static, PlexureApp>) {
    let mock = Mock::new(graph);
    let app = PlexureApp::from_snapshot(mock.snapshot()).with_backend(mock.clone());
    (mock, harness(app))
}

/// Spinners repaint forever, so step instead of running until idle.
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
    assert!(has(&harness, "compute · "));

    type_into(&mut harness, "scale", "2.5");
    assert_eq!(mock.calls(), ["set scale Some(\"2.5\")"]);

    mock.update(|s| {
        s.engine.done(
            compute,
            Output {
                text: "42".into(),
                ty: "int".into(),
                mismatch: false,
                table: None,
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
fn bool_parameters_have_an_unset_state() {
    let mut g = Graph::new();
    g.add_node(
        "n",
        None,
        vec![input("flag", "bool", Binding::Implicit)],
        "bool",
    )
    .unwrap();
    let (mock, mut harness) = connected(g);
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
                table: None,
            },
        )
    });
    steps(&mut harness);
    harness.get_by_label("four");
    harness.get_by_label("warning");
}

#[test]
fn replaced_runs_are_listed_as_stale() {
    let mut g = Graph::new();
    g.add_node(
        "slow",
        None,
        vec![input("x", "int", Binding::Implicit)],
        "int",
    )
    .unwrap();
    let (_, mut harness) = connected(g);
    type_into(&mut harness, "slow.x", "1");
    harness.get_by_label("unset slow.x").click();
    steps(&mut harness);
    assert!(has(&harness, "slow (stale) · "));
    assert!(has(&harness, "waiting for input"));
}

#[test]
fn clicking_names_highlights_sets_and_clicking_again_clears() {
    let (_, mut harness) = connected(sample());
    click_name(&mut harness, "scale");
    let highlight = harness.state().highlight();
    assert_eq!(highlight.params, BTreeSet::from([SCALE]));
    assert_eq!(highlight.nodes, BTreeSet::from([NodeId(2)]));

    click_name(&mut harness, "bar");
    let highlight = harness.state().highlight();
    assert_eq!(highlight.nodes, BTreeSet::from([NodeId(2)]));
    assert_eq!(highlight.params.len(), 2);

    click_name(&mut harness, "bar");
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
    let mut bigger = sample();
    bigger.add_node("new", None, vec![], "int").unwrap();
    mock.update(|s| s.engine.set_graph(bigger));
    steps(&mut harness);
    assert_eq!(harness.state().layout().nodes[0].min, after);
}

#[test]
fn reload_button_reloads() {
    let (mock, mut harness) = connected(Graph::new());
    harness.get_by_label("Reload").click();
    harness.run();
    assert_eq!(mock.calls(), ["reload"]);

    mock.update(|s| s.engine.set_graph(sample()));
    steps(&mut harness);
    assert!(has(&harness, "answer"));
}

#[test]
fn nothing_is_reloaded_by_default() {
    let (mock, mut harness) = connected(Graph::new());
    harness.run_steps(20);
    assert!(mock.calls().is_empty());
    assert!(!harness.state().watching());
}

#[test]
fn watching_checks_for_changes_and_disables_reload() {
    let (mock, mut harness) = connected(Graph::new());
    harness.get_by_label("Watch for changes").click();
    harness.run_steps(20);
    assert!(harness.state().watching());
    assert!(mock.calls().iter().all(|c| c == "check"));
    assert!(!mock.calls().is_empty());
    assert!(harness.get_by_label("Reload").accesskit_node().is_disabled());
}

#[test]
fn without_a_backend_reloading_is_disabled() {
    let harness = harness(PlexureApp::default());
    for label in ["Reload", "Watch for changes"] {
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
        watch: true,
        ..Snapshot::default()
    });
    assert!(app.watching());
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

const ROWS: u64 = 10_000_000;

/// A session with a computed data frame of [`ROWS`] rows, its table open.
fn with_table() -> (Mock, Harness<'static, PlexureApp>) {
    let mut g = Graph::new();
    g.add_node("frame", None, vec![], "polars.DataFrame")
        .unwrap();
    let (mock, mut harness) = connected(g);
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
                    columns: vec![column("a"), column("b")],
                }),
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
    // In the output table and in the window.
    assert_eq!(
        harness
            .query_all_by_label("10000000 rows × 2 columns")
            .count(),
        2
    );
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
    let last = *mock.0.borrow().queries.last().unwrap();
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
    let mut g = Graph::new();
    g.add_node(
        "n",
        None,
        vec![input("frame", "polars.DataFrame", Binding::Implicit)],
        "int",
    )
    .unwrap();
    let (_, harness) = connected(g);
    harness.get_by_label("unsupported data type: polars.DataFrame");
}
