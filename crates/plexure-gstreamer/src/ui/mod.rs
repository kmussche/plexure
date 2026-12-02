//! The egui half of the plugin: the pipeline tabs, the tabs of the buffers which
//! pass a pad, the "Pipelines" panel and the outline of a pipeline in the list
//! of outputs. State lives in [`Pipelines`], which the app owns as a
//! [`UiPlugin`].

mod icons;
mod pipeline_view;
mod pipelines_view;
mod tap_view;
#[cfg(test)]
mod tests;

use crate::NAME;
use crate::model::{Pipeline, PipelineInfo, PipelineQuery};
use egui::{Context, Ui};
use pipeline_view::{PipelineView, SavedPipeline};
use pipelines_view::PipelineListView;
use plexure_core::protocol::Output;
use plexure_core::{PluginAllData, PluginData, PluginQuery};
use plexure_ui::{Host, PluginPanel, PluginTab, ShownImage, UiPlugin};
use serde::Serialize;
use serde_json::Value as Json;
use std::collections::BTreeMap;
use tap_view::{SavedTap, TapTarget, TapView};

/// The id of the panel listing the pipelines of all files.
const LIST: &str = "list";

/// The plugin to give to the app (see `plexure-ext`).
pub fn ui_plugin() -> Box<dyn UiPlugin> {
    Box::new(Pipelines::default())
}

/// What the plugin shows, and how.
#[derive(Default)]
pub struct Pipelines {
    /// The pipelines of nodes, by node name.
    views: BTreeMap<String, PipelineView>,
    /// The pads of pipelines being looked at.
    taps: BTreeMap<TapTarget, TapView>,
    /// The pipelines of all files, in the panel.
    list: PipelineListView,
}

/// What a key of a tab names.
enum Key {
    Pipeline(String),
    Tap(TapTarget),
}

fn pipeline_key(node: &str) -> String {
    format!("pipeline:{node}")
}

fn tap_key(target: &TapTarget) -> String {
    format!(
        "tap:{}",
        serde_json::to_string(target).expect("serializable")
    )
}

fn parse_key(key: &str) -> Option<Key> {
    if let Some(node) = key.strip_prefix("pipeline:") {
        Some(Key::Pipeline(node.to_owned()))
    } else {
        let target = key.strip_prefix("tap:")?;
        Some(Key::Tap(serde_json::from_str(target).ok()?))
    }
}

/// What the worker said about a result.
fn info_of(output: &Output) -> PipelineInfo {
    output
        .plugin
        .get(NAME)
        .and_then(|entry| serde_json::from_value(entry.clone()).ok())
        .unwrap_or_default()
}

/// Asks the worker something about a pipeline.
fn ask(host: &mut Host, ctx: &Context, op: &str, query: &impl Serialize) {
    host.request(
        ctx,
        PluginQuery {
            plugin: NAME.to_owned(),
            op: op.to_owned(),
            payload: serde_json::to_value(query).expect("serializable"),
        },
    );
}

impl UiPlugin for Pipelines {
    fn name(&self) -> &'static str {
        NAME
    }

    fn tabs(&self) -> Vec<PluginTab> {
        let pipelines = self
            .views
            .iter()
            .filter(|(_, v)| v.open)
            .map(|(node, _)| PluginTab {
                key: pipeline_key(node),
                node: Some(node.clone()),
            });
        let taps = self
            .taps
            .iter()
            .filter(|(_, v)| v.open)
            .map(|(target, _)| PluginTab {
                key: tap_key(target),
                node: Some(target.node.clone()),
            });
        pipelines.chain(taps).collect()
    }

    fn is_open(&self, key: &str) -> bool {
        match parse_key(key) {
            Some(Key::Pipeline(node)) => self.views.get(&node).is_some_and(|v| v.open),
            Some(Key::Tap(target)) => self.taps.get(&target).is_some_and(|v| v.open),
            None => false,
        }
    }

    fn set_open(&mut self, key: &str, open: bool) {
        match parse_key(key) {
            Some(Key::Pipeline(node)) if open || self.views.contains_key(&node) => {
                self.views.entry(node).or_default().open = open;
            }
            Some(Key::Tap(target)) if open || self.taps.contains_key(&target) => {
                self.taps.entry(target).or_default().open = open;
            }
            Some(_) => {}
            None => {}
        }
    }

    fn title(&self, key: &str) -> String {
        match parse_key(key) {
            Some(Key::Pipeline(node)) => format!("{} {node}", icons::PIPELINE),
            Some(Key::Tap(target)) => format!("{} {}", icons::IMAGE, target.label()),
            None => key.to_owned(),
        }
    }

    fn show_tab(&mut self, host: &mut Host, ui: &mut Ui, key: &str) {
        match parse_key(key) {
            Some(Key::Pipeline(node)) => pipeline_view::show(self, host, ui, &node),
            Some(Key::Tap(target)) => tap_view::show(self, host, ui, &target),
            None => {}
        }
    }

    fn panels(&self) -> &'static [PluginPanel] {
        &[PluginPanel {
            id: LIST,
            title: "Pipelines",
            icon: icons::PIPELINE,
        }]
    }

    fn show_panel(&mut self, host: &mut Host, ui: &mut Ui, _panel: &str) {
        pipelines_view::show(&mut self.list, host, ui);
    }

    fn output(&mut self, host: &mut Host, ui: &mut Ui, node: &str, run: u64, entry: &Json) {
        if serde_json::from_value::<PipelineInfo>(entry.clone()).is_ok_and(|i| i.error.is_none()) {
            pipeline_view::outline(self, host, ui, node, run);
        }
    }

    fn button(&mut self, host: &mut Host, ui: &mut Ui, node: &str, _entry: Option<&Json>) {
        let open = self.views.get(node).is_some_and(|v| v.open);
        // With an error too: the tab says what is wrong with the description.
        if host.show_button(ui, open, icons::PIPELINE, "pipeline", node) {
            host.toggle_tab(NAME, &pipeline_key(node));
        }
    }

    fn warning(&self, entry: &Json) -> Option<String> {
        let info: PipelineInfo = serde_json::from_value(entry.clone()).ok()?;
        info.error
            .map(|error| format!("Cannot show this as a pipeline: {error}"))
    }

    fn receive(&mut self, data: &PluginData) {
        match data.query.op.as_str() {
            "pipeline" => {
                let Ok(query) = serde_json::from_value::<PipelineQuery>(data.query.payload.clone())
                else {
                    return;
                };
                let content = data.reply.content.clone().and_then(|json| {
                    serde_json::from_value::<Pipeline>(json).map_err(|e| e.to_string())
                });
                for view in self.views.values_mut() {
                    view.receive(&query, &content);
                }
            }
            "tap" => {
                if let Some(view) = self.taps.values_mut().find(|v| v.awaits(&data.query)) {
                    view.receive(&data.reply);
                }
            }
            _ => {}
        }
    }

    fn receive_all(&mut self, data: &PluginAllData) {
        self.list.receive(data);
    }

    fn sync(&mut self) {
        // What the outputs list showed a moment ago keeps its data too.
        for view in self.views.values_mut() {
            if !view.open && !view.listed {
                view.unload();
            }
            view.listed = false;
        }
        for tap in self.taps.values_mut().filter(|v| !v.open) {
            tap.unload();
        }
    }

    fn stop_waiting(&mut self) {
        self.views.values_mut().for_each(|v| v.stop_waiting());
        self.list.stop_waiting();
        self.taps.values_mut().for_each(|v| v.stop_waiting());
    }

    fn unload(&mut self) {
        self.views.values_mut().for_each(|v| v.unload());
        self.taps.values_mut().for_each(|v| v.unload());
    }

    fn clear(&mut self) {
        self.views.clear();
        self.taps.clear();
    }

    fn forget_shown(&mut self) {
        self.taps.values_mut().for_each(|t| t.image.forget_shown());
    }

    fn shown_images(&self) -> Vec<ShownImage> {
        self.taps
            .values()
            .filter_map(|t| t.image.shown().cloned())
            .collect()
    }

    fn save(&self) -> Vec<(String, Json)> {
        let pipelines = self.views.iter().filter_map(|(node, v)| {
            Some((pipeline_key(node), serde_json::to_value(v.saved()?).ok()?))
        });
        let taps = self.taps.iter().filter_map(|(target, v)| {
            Some((tap_key(target), serde_json::to_value(v.saved()?).ok()?))
        });
        pipelines.chain(taps).collect()
    }

    fn restore(&mut self, entries: Vec<(String, Json)>) {
        self.views.clear();
        self.taps.clear();
        for (key, value) in entries {
            match parse_key(&key) {
                Some(Key::Pipeline(node)) => {
                    if let Ok(saved) = serde_json::from_value::<SavedPipeline>(value) {
                        self.views.insert(node, PipelineView::restored(saved));
                    }
                }
                Some(Key::Tap(target)) => {
                    if let Ok(saved) = serde_json::from_value::<SavedTap>(value) {
                        self.taps.insert(target, TapView::restored(saved));
                    }
                }
                None => {}
            }
        }
    }
}
