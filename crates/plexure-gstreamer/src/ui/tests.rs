//! Tests of the views, with a mock session whose worker is played by [`Fake`].

use super::*;
use crate::model::{
    Element, Link, Message, MetaSection, Pipeline, PipelineAction, PipelineControl, PipelineState,
    PipelineSummary, Property, Severity, Tap, TapPicture,
};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use plexure_core::protocol::Output;
use plexure_core::{Dtype, FileReply, GraphBuilder, PluginAllQuery, PluginQuery, PluginReply};
use plexure_ui::PlexureApp;
use plexure_ui::testing::{Mock, sample, steps};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What the worker of the plugin is asked, and how its pipeline is.
#[derive(Default)]
struct Fake {
    pipeline_queries: RefCell<Vec<PipelineQuery>>,
    tap_queries: RefCell<Vec<crate::model::TapQuery>>,
    list_queries: RefCell<Vec<PluginAllQuery>>,
    /// Its link is one the pads of which have nothing in common.
    incompatible: Cell<bool>,
    /// Its change of state has hung for 3 s, waiting for the sink.
    stuck: Cell<bool>,
    /// Its queries about a pipeline fail.
    failing: Cell<bool>,
}

impl Fake {
    /// A source linked to a sink, playing once told to.
    fn pipeline(&self, query: &PipelineQuery) -> Pipeline {
        self.pipeline_queries.borrow_mut().push(query.clone());
        let played = self
            .pipeline_queries
            .borrow()
            .iter()
            .any(|q| q.action == Some(PipelineAction::Play));
        let element = |path: &str, sinks: &[&str], sources: &[&str]| Element {
            path: path.into(),
            factory: format!("{path}factory"),
            sinks: sinks.iter().map(|&s| s.to_owned()).collect(),
            sources: sources.iter().map(|&s| s.to_owned()).collect(),
        };

        Pipeline {
            state: if played {
                PipelineState::Playing
            } else {
                PipelineState::Null
            },
            elements: vec![
                element("source", &[], &["src"]),
                element("sink", &["sink"], &[]),
            ],
            links: vec![Link {
                from: 0,
                from_pad: "src".into(),
                to: 1,
                to_pad: "sink".into(),
                caps: played.then(|| "video/x-raw, width=(int)64, height=(int)48".into()),
                status: if played {
                    crate::model::LinkStatus::Negotiated
                } else if self.incompatible.get() {
                    crate::model::LinkStatus::Incompatible
                } else {
                    crate::model::LinkStatus::Pending
                },
                upstream: self
                    .incompatible
                    .get()
                    .then(|| "video/x-raw, format=(string)I420".into()),
                downstream: self
                    .incompatible
                    .get()
                    .then(|| "video/x-raw, format=(string)RGBA".into()),
                conflicts: if self.incompatible.get() {
                    vec![crate::model::Conflict {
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
            pending: self.stuck.get().then_some(PipelineState::Paused),
            waiting: self.stuck.get().then_some(3.0),
            lagging: if self.stuck.get() {
                vec![crate::model::Lagging {
                    element: "sink".into(),
                    state: PipelineState::Ready,
                    pending: Some(PipelineState::Paused),
                    result: "async".into(),
                }]
            } else {
                Vec::new()
            },
            latency: played.then_some(crate::model::Latency {
                live: true,
                min: 0.02,
                max: None,
            }),
            pads: query.element.as_deref().map(|path| {
                let source = path == "source";
                vec![crate::model::PadInfo {
                    name: if source { "src" } else { "sink" }.into(),
                    source,
                    template: Some("pad".into()),
                    presence: Some(crate::model::Presence::Always),
                    template_caps: Some("ANY".into()),
                    answers: "video/x-raw, format=(string)I420".into(),
                    current: played.then(|| "video/x-raw, width=(int)64".into()),
                    linked: true,
                    peer: Some(if source { "sink.sink" } else { "source.src" }.into()),
                }]
            }),
            templates: query.element.is_some().then(|| {
                vec![crate::model::PadTemplate {
                    name: "src_%u".into(),
                    source: true,
                    presence: crate::model::Presence::Request,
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
        }
    }

    /// A new buffer of 128 by 64 gray pixels each time, unless held.
    fn tap(&self, query: &crate::model::TapQuery) -> Tap {
        self.tap_queries.borrow_mut().push(query.clone());
        let [width, height] = if query.limit.is_some() {
            [64, 32]
        } else {
            [128, 64]
        };

        Tap {
            serial: self.tap_queries.borrow().len() as u64,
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
        }
    }

    /// Two files: the one shown, and one which is not, whose pipeline plays once
    /// it was told to.
    fn files(&self, query: &PluginAllQuery) -> Vec<FileReply> {
        self.list_queries.borrow_mut().push(query.clone());
        let played = self.list_queries.borrow().iter().any(|q| {
            q.target.as_ref().is_some_and(|(file, c)| {
                file == "b.py"
                    && serde_json::from_value::<PipelineControl>(c.clone())
                        .is_ok_and(|c| c.action == PipelineAction::Play)
            })
        });
        let summary = |run, state| PipelineSummary {
            run,
            node_index: 0,
            state,
            pending: None,
            elements: 3,
            errors: 0,
            warnings: 1,
            refused: None,
        };
        let file = |name: &str, shown, node: &str, summary| FileReply {
            file: name.into(),
            shown,
            nodes: vec![node.into()],
            content: Ok(json!([summary])),
        };
        vec![
            file("a.py", true, "video", summary(1, PipelineState::Null)),
            file(
                "b.py",
                false,
                "audio",
                summary(
                    2,
                    if played {
                        PipelineState::Playing
                    } else {
                        PipelineState::Null
                    },
                ),
            ),
        ]
    }
}

/// An app with the plugin, whose session is answered by the [`Fake`].
fn connected(graph: plexure_core::Graph) -> (Mock, Rc<Fake>, Harness<'static, PlexureApp>) {
    let mock = Mock::new(graph);
    let fake = Rc::new(Fake::default());
    let pipelines = fake.clone();
    mock.0.borrow_mut().plugin_handler = Some(Rc::new(move |query: &PluginQuery, _| {
        let reply = |content: serde_json::Value| PluginReply {
            content: Ok(content),
            data: Vec::new(),
        };
        match query.op.as_str() {
            "pipeline" if pipelines.failing.get() => PluginReply::failed("the worker is gone"),
            "pipeline" => {
                let asked = serde_json::from_value(query.payload.clone()).unwrap();
                reply(serde_json::to_value(pipelines.pipeline(&asked)).unwrap())
            }
            "tap" => {
                let asked = serde_json::from_value(query.payload.clone()).unwrap();
                let mut tap = pipelines.tap(&asked);
                let data = std::mem::take(&mut tap.data);
                PluginReply {
                    content: Ok(serde_json::to_value(tap).unwrap()),
                    data,
                }
            }
            other => PluginReply::failed(format!("no {other}")),
        }
    }));
    let lists = fake.clone();
    mock.0.borrow_mut().plugin_all_handler = Some(Rc::new(move |query: &PluginAllQuery, _| {
        Ok(lists.files(query))
    }));
    let app = PlexureApp::from_snapshot(mock.snapshot())
        .with_plugins(vec![ui_plugin()])
        .with_backend(mock.clone());
    let harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut PlexureApp| app.show(ui), app);
    (mock, fake, harness)
}

/// What the worker says of a result which is a pipeline of so many elements.
fn info(elements: u32) -> std::collections::BTreeMap<String, serde_json::Value> {
    [("gstreamer".to_owned(), json!({ "elements": elements }))].into()
}

fn is_open(harness: &Harness<'static, PlexureApp>, key: &str) -> bool {
    harness.state().plugin("gstreamer").unwrap().is_open(key)
}

#[test]
fn pipeline_and_pad_tabs_come_back_with_their_file() {
    let mock = Mock::new(sample());
    mock.update(|s| s.graph_file = Some("a.py".into()));
    let mut app = PlexureApp::from_snapshot(mock.snapshot()).with_plugins(vec![ui_plugin()]);
    let target = TapTarget {
        node: "video".into(),
        element: "sink".into(),
        pad: "sink".into(),
    };
    let (pipeline, tap) = (pipeline_key("video"), tap_key(&target));
    let plugin = app.plugin_mut("gstreamer").unwrap();
    plugin.set_open(&pipeline, true);
    plugin.set_open(&tap, true);
    // Closed ones are not kept.
    plugin.set_open(&pipeline_key("other"), false);
    app.apply(mock.snapshot());

    mock.update(|s| s.graph_file = Some("b.py".into()));
    app.apply(mock.snapshot());
    assert!(app.plugin("gstreamer").unwrap().tabs().is_empty());

    mock.update(|s| s.graph_file = Some("a.py".into()));
    app.apply(mock.snapshot());
    let plugin = app.plugin("gstreamer").unwrap();
    assert!(plugin.is_open(&pipeline) && plugin.is_open(&tap));
    assert!(!plugin.is_open(&pipeline_key("other")));
    assert_eq!(plugin.tabs().len(), 2);
}

#[test]
fn pipeline_tabs_can_have_the_whole_window_too() {
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, _fake, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            plugin: info(2),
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
    use crate::model::PipelineAction;
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, fake, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            plugin: info(2),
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
    let queries = fake.pipeline_queries.borrow().clone();
    assert!(
        queries.iter().any(|q| q.action.as_ref() == Some(&set)),
        "{queries:?}"
    );
}

#[test]
fn a_description_which_is_wrong_says_what_may_have_been_meant() {
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, _fake, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "videotestsrc ! vidoeconvert".into(),
            ty: "str".into(),
            plugin: [(
                "gstreamer".to_owned(),
                serde_json::json!({
                    "error": "no element \"vidoeconvert\"",
                    "findings": [{
                        "severity": "error",
                        "message": "there is no element 'vidoeconvert'",
                        "hint": "did you mean videoconvert?",
                    }],
                }),
            )]
            .into(),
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
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, fake, mut harness) = connected(g.build().unwrap());
    fake.stuck.set(true);
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            plugin: info(2),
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
    let queries = fake.pipeline_queries.borrow().clone();
    assert!(
        queries.iter().any(|q| q.element.as_deref() == Some("sink")),
        "{queries:?}"
    );

    // When it is done, so is the report, and the latency is told.
    fake.stuck.set(false);
    harness.get_by_label("play video").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(harness.query_by_label_contains("takes long").is_none());
    harness.get_by_label("live, latency 20 ms to unlimited");
}

#[test]
fn the_pipelines_panel_lists_those_of_all_files_and_controls_them() {
    use crate::model::PipelineAction;
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (_mock, fake, mut harness) = connected(g.build().unwrap());
    harness.state_mut().show_panel("gstreamer", "list");
    steps(&mut harness);
    steps(&mut harness);
    // Both files, each with its node and how many elements it has.
    harness.get_by_label("a.py");
    harness.get_by_label("b.py");
    harness.get_by_label("audio");
    assert_eq!(harness.get_all_by_label("stopped").count(), 2);

    // The pipeline of the file which is not shown is told to play from here.
    harness
        .get_by_label("play audio of b.py from the list")
        .click();
    steps(&mut harness);
    steps(&mut harness);
    let queries = fake.list_queries.borrow().clone();
    let (file, control) = queries
        .iter()
        .find_map(|q| q.target.clone())
        .expect("an action");
    let told: PipelineControl = serde_json::from_value(control).unwrap();
    assert_eq!(
        (file.as_str(), told.run, &told.action),
        ("b.py", 2, &PipelineAction::Play)
    );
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
    assert!(
        harness
            .query_by_label("open pipeline audio of b.py")
            .is_none()
    );
    harness.get_by_label("open pipeline video of a.py").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(is_open(&harness, &pipeline_key("video")));
}

#[test]
fn outputs_list_a_pipeline_as_a_tree_of_elements_and_pads() {
    use crate::model::PipelineAction;
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, fake, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            plugin: info(2),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    // Without any tab, it is asked about, so that the header says how it is.
    steps(&mut harness);
    assert!(!fake.pipeline_queries.borrow().is_empty());
    assert!(!is_open(&harness, &pipeline_key("video")));

    // The buttons of the header are those of the tab, without text.
    harness.get_by_label("play video in outputs").click();
    steps(&mut harness);
    steps(&mut harness);
    let queries = fake.pipeline_queries.borrow().clone();
    assert!(
        queries
            .iter()
            .any(|q| q.action == Some(PipelineAction::Play)),
        "{queries:?}"
    );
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
    let target = TapTarget {
        node: "video".into(),
        element: "source".into(),
        pad: "src".into(),
    };
    assert!(is_open(&harness, &tap_key(&target)));
}

#[test]
fn the_outline_says_when_the_pipeline_cannot_be_asked_about_and_recovers() {
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, fake, mut harness) = connected(g.build().unwrap());
    fake.failing.set(true);
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            plugin: info(2),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    for _ in 0..4 {
        steps(&mut harness);
    }
    harness.get_by_label("unknown");
    harness.get_by_label("\u{26a0}");
    // The buttons do not wait for a state.
    assert!(!harness.get_by_label("play video in outputs").accesskit_node().is_disabled());
    // It asks again, and a good answer shows the state.
    fake.failing.set(false);
    for _ in 0..6 {
        harness.step();
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    harness.get_by_label("stopped");
    assert!(harness.query_by_label("unknown").is_none());
}

#[test]
fn the_pads_of_an_element_say_what_they_promise_and_what_they_answer() {
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, _fake, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            plugin: info(2),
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
    harness
        .get_by_label("src: not negotiated · narrower than its template")
        .click();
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
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, fake, mut harness) = connected(g.build().unwrap());
    fake.incompatible.set(true);
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            plugin: info(2),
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
    assert!(
        harness
            .query_by_label_contains("Negotiation fails here")
            .is_none()
    );
}

#[test]
fn messages_of_a_pipeline_name_their_element() {
    use crate::model::PipelineAction;
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, fake, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            plugin: info(2),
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
        !fake
            .pipeline_queries
            .borrow()
            .iter()
            .any(|q| q.element.is_some()),
        "nothing is selected yet"
    );

    // Its element is selected through the message.
    harness.get_by_label("sink.sink").click();
    steps(&mut harness);
    steps(&mut harness);
    let queries = fake.pipeline_queries.borrow().clone();
    assert!(
        queries.iter().any(|q| q.element.as_deref() == Some("sink")),
        "{queries:?}"
    );
    assert!(
        queries
            .iter()
            .all(|q| q.action != Some(PipelineAction::Stop))
    );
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
    let mut g = GraphBuilder::new();
    g.add_node("video", None, vec![], "str").unwrap();
    let (mock, fake, mut harness) = connected(g.build().unwrap());
    let run = mock.run_of(0);
    mock.update(|s| {
        let output = Output {
            text: "pipeline of 2 elements".into(),
            ty: "str".into(),
            plugin: info(2),
            ..Output::default()
        };
        s.engine.done(run, output);
    });
    steps(&mut harness);
    harness.get_by_label("show pipeline of video").click();
    steps(&mut harness);
    steps(&mut harness);
    assert!(fake.tap_queries.borrow().is_empty());
    harness.get_by_label("element sink").click_accesskit();
    steps(&mut harness);
    steps(&mut harness);
    harness.get_by_label("view sink.sink").click();
    harness.run_steps(12);

    // Live: scaled to the tab, again and again.
    let live = fake.tap_queries.borrow().clone();
    assert!(live.len() > 1, "{live:?}");
    assert!(live.iter().all(|q| !q.hold && q.limit.is_some()));
    assert_eq!(live[0].pad, "sink");
    let shown = harness.state().shown_images();
    assert_eq!(shown[0].size, [64, 32]);
    harness.get_by_label("1.000000 s");

    // Frozen: the full one, once.
    harness.get_by_label("freeze video · sink.sink").click();
    harness.run_steps(12);
    let queries = fake.tap_queries.borrow().clone();
    let held: Vec<_> = queries.iter().filter(|q| q.hold).collect();
    assert_eq!(held.len(), 1, "{queries:?}");
    assert_eq!((held[0].limit, held[0].have), (None, 0));
    assert_eq!(harness.state().shown_images()[0].size, [128, 64]);
    harness.run_steps(12);
    assert_eq!(fake.tap_queries.borrow().len(), queries.len());

    // Hidden behind another tab: nothing is asked.
    harness.get_by_label("live video · sink.sink").click();
    harness.run_steps(8);
    harness.get_by_label("🔀 Graph").click();
    harness.run_steps(4);
    let before = fake.tap_queries.borrow().len();
    assert!(before > queries.len());
    harness.run_steps(12);
    assert_eq!(fake.tap_queries.borrow().len(), before);
}
