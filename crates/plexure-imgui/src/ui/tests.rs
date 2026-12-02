//! Tests of the view, with a mock session which draws a triangle.

use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use plexure_core::protocol::Output;
use plexure_core::{GraphBuilder, ImageInfo, PlotEvent};
use plexure_ui::PlexureApp;
use plexure_ui::testing::{Mock, has, steps};

/// An app with the plugin, whose session is the mock.
fn connected(graph: plexure_core::Graph) -> (Mock, Harness<'static, PlexureApp>) {
    plexure_core::plugin::register(&[&crate::IMGUI_PLUGIN]);
    let mock = Mock::new(graph);
    let app = PlexureApp::from_snapshot(mock.snapshot())
        .with_plugins(vec![ui_plugin()])
        .with_backend(mock.clone());
    let harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut PlexureApp| app.show(ui), app);
    (mock, harness)
}

/// One white triangle with a texture of one pixel.
fn triangle() -> (serde_json::Value, Vec<u8>) {
    let frame = crate::model::ImGuiFrame {
        textures: vec![crate::model::Texture {
            id: 7,
            version: 2,
            width: 1,
            height: 1,
            nearest: false,
        }],
        alive: vec![7],
        lists: vec![crate::model::DrawList {
            vertices: 3,
            indices: 3,
            commands: vec![crate::model::DrawCommand {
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
    (serde_json::to_value(frame).unwrap(), data)
}

#[test]
fn imgui_views_are_painted_and_keep_drags_across_runs() {
    plexure_core::plugin::register(&[&crate::IMGUI_PLUGIN]);
    let mut g = GraphBuilder::new();
    g.add_node("plot", None, vec![], crate::IMGUI).unwrap();
    let (mock, mut harness) = connected(g.build().unwrap());
    mock.0.borrow_mut().drawn_frame = Some(triangle());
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
    assert!(has(&harness, "drawn view of plot"));
    let shown = harness.state().shown_images()[0].clone();
    assert_eq!(shown.plot.unwrap().frames, 1);
    assert_eq!(mock.0.borrow().frame_queries[0].held, serde_json::json!([]));

    harness.drag_at(shown.view.center());
    steps(&mut harness);
    let sent = mock.0.borrow().frame_queries.last().unwrap().held.clone();
    assert_eq!(sent, serde_json::json!([{"id": 7, "version": 2}]));

    // The node runs again in the middle of the drag: it is still held, and the
    // release reaches the new run.
    let from = shown.view.center();
    let released = |mock: &Mock| {
        let state = mock.0.borrow();
        let queries = state.frame_queries.iter();
        queries
            .filter(|q| {
                q.events
                    .iter()
                    .any(|e| matches!(e, PlotEvent::Release { .. }))
            })
            .map(|q| q.run)
            .collect::<Vec<_>>()
    };
    assert!(released(&mock).is_empty());
    mock.update(|s| s.engine.recompute(plexure_core::NodeId(0)));
    steps(&mut harness);
    assert!(has(&harness, "drawn view of plot"));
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

fn imgui_info() -> ImageInfo {
    ImageInfo {
        source: Some(crate::NAME.into()),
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
