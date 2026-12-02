//! The "Pipelines" panel: the GStreamer pipelines of all files a session keeps,
//! also of those which are not shown, whose workers go on. Each has buttons to
//! play, pause and stop it. The pipelines of the file shown can be opened in a
//! tab; to see those of another file, show that file.

use super::{icons, pipeline_key};
use crate::model::{
    PipelineAction, PipelineControl, PipelineState, PipelineSummary, RunningPipeline,
};
use egui::{RichText, Ui};
use plexure_core::{PluginAllData, PluginAllQuery};
use plexure_ui::{Host, spinner};
use std::collections::VecDeque;
use std::time::Duration;

/// Seconds between questions while something plays or changes its state.
const BUSY_INTERVAL: f64 = 0.5;
/// And else: as often as the idle UI is drawn anyway.
const IDLE_INTERVAL: f64 = 1.0;

/// What the panel knows, asked about only while it is drawn.
#[derive(Debug, Default)]
pub(crate) struct PipelineListView {
    list: Option<Vec<RunningPipeline>>,
    error: Option<String>,
    /// The question without an answer yet.
    waiting: Option<PluginAllQuery>,
    /// What is still to be done: the file and what to do with one of its pipelines.
    actions: VecDeque<(String, PipelineControl)>,
    /// Egui time of the last question.
    asked_at: Option<f64>,
}

impl PipelineListView {
    pub(crate) fn receive(&mut self, data: &PluginAllData) {
        if self.waiting.as_ref() != Some(&data.query) {
            return;
        }
        self.waiting = None;
        match &data.content {
            Ok(files) => {
                let mut list = Vec::new();
                let mut errors = Vec::new();
                for file in files {
                    let summaries = file.content.clone().and_then(|json| {
                        serde_json::from_value::<Vec<PipelineSummary>>(json)
                            .map_err(|e| e.to_string())
                    });
                    match summaries {
                        Ok(summaries) => list.extend(summaries.into_iter().map(|summary| {
                            RunningPipeline {
                                file: file.file.clone(),
                                shown: file.shown,
                                node: file
                                    .nodes
                                    .get(summary.node_index)
                                    .cloned()
                                    .unwrap_or_default(),
                                summary,
                            }
                        })),
                        Err(error) => errors.push(format!("{}: {error}", file.file)),
                    }
                }
                list.sort_by(|a, b| (&a.file, a.summary.run).cmp(&(&b.file, b.summary.run)));
                match errors.first() {
                    Some(error) if list.is_empty() => self.error = Some(error.clone()),
                    _ => {
                        self.list = Some(list);
                        self.error = None;
                    }
                }
            }
            Err(error) => self.error = Some(error.clone()),
        }
    }

    fn busy(&self) -> bool {
        let list = self.list.iter().flatten();
        list.into_iter()
            .any(|p| p.summary.state == PipelineState::Playing || p.summary.pending.is_some())
    }

    fn interval(&self) -> f64 {
        if self.busy() {
            BUSY_INTERVAL
        } else {
            IDLE_INTERVAL
        }
    }

    /// What to ask now, if anything.
    fn question(&mut self, now: f64) -> Option<PluginAllQuery> {
        if self.waiting.is_some() {
            return None;
        }
        let due = self
            .asked_at
            .is_none_or(|at| now - at >= self.interval() - 0.01);
        if self.actions.is_empty() && !due {
            return None;
        }
        let control = self.actions.pop_front();
        let query = PluginAllQuery {
            plugin: crate::NAME.to_owned(),
            op: "pipelines".to_owned(),
            payload: serde_json::Value::Null,
            target: control
                .and_then(|(file, control)| Some((file, serde_json::to_value(control).ok()?))),
        };
        self.waiting = Some(query.clone());
        self.asked_at = Some(now);
        Some(query)
    }

    /// Forgets what was asked: the session is another, or went away.
    pub(crate) fn stop_waiting(&mut self) {
        self.waiting = None;
        self.asked_at = None;
    }
}

fn state_text(pipeline: &RunningPipeline) -> String {
    let name = |state| match state {
        PipelineState::Null => "stopped",
        PipelineState::Ready => "ready",
        PipelineState::Paused => "paused",
        PipelineState::Playing => "playing",
    };
    let summary = &pipeline.summary;
    match summary.pending {
        Some(pending) => format!("{} to {}", name(summary.state), name(pending)),
        None => name(summary.state).to_owned(),
    }
}

pub(crate) fn show(view: &mut PipelineListView, host: &mut Host, ui: &mut Ui) {
    let now = ui.input(|i| i.time);
    let reachable = host.connected() && !host.offline();
    let mut open = None;
    match (&view.list, &view.error) {
        (None, None) => {
            spinner(ui);
        }
        (None, Some(error)) => {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        (Some(list), error) if list.is_empty() => {
            ui.weak("No pipelines: a node returning a GStreamer pipeline makes one.");
            if let Some(error) = error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        }
        (Some(list), error) => {
            if let Some(error) = error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            let mut actions = Vec::new();
            egui::Grid::new("all-pipelines")
                .num_columns(6)
                .striped(true)
                .show(ui, |ui| {
                    for title in ["File", "Node", "State", "Elements", "Messages", ""] {
                        ui.strong(title);
                    }
                    ui.end_row();
                    for pipeline in list {
                        row(ui, pipeline, reachable, &mut open, &mut actions);
                        ui.end_row();
                    }
                });
            view.actions.extend(actions);
        }
    }
    if reachable && let Some(query) = view.question(now) {
        host.request_all(ui.ctx(), query);
    }
    ui.ctx()
        .request_repaint_after(Duration::from_secs_f64(view.interval()));
    if let Some(node) = open {
        host.toggle_tab(crate::NAME, &pipeline_key(&node));
    }
}

/// One pipeline: where it is, how it is, and the buttons to change that.
fn row(
    ui: &mut Ui,
    pipeline: &RunningPipeline,
    reachable: bool,
    open: &mut Option<String>,
    actions: &mut Vec<(String, PipelineControl)>,
) {
    let summary = &pipeline.summary;
    let weak = |text: &str| RichText::new(text.to_owned()).weak();
    if pipeline.shown {
        ui.label(weak(&pipeline.file));
        let link = ui.link(&pipeline.node).on_hover_text("Open its tab");
        link.widget_info(|| {
            let label = format!("open pipeline {} of {}", pipeline.node, pipeline.file);
            egui::WidgetInfo::labeled(egui::Role::Button, true, label)
        });
        if link.clicked() {
            *open = Some(pipeline.node.clone());
        }
    } else {
        ui.label(&pipeline.file)
            .on_hover_text("Show this file to open its pipelines");
        ui.label(&pipeline.node);
    }
    ui.label(state_text(pipeline));
    ui.label(summary.elements.to_string());
    let mut messages = RichText::new(format!(
        "{} errors, {} warnings",
        summary.errors, summary.warnings
    ));
    if summary.errors > 0 {
        messages = messages.color(ui.visuals().error_fg_color);
    } else if summary.warnings > 0 {
        messages = messages.color(ui.visuals().warn_fg_color);
    } else {
        messages = messages.weak();
    }
    ui.label(messages);
    ui.horizontal(|ui| {
        for (icon, label, action) in [
            (icons::PLAY, "Play", PipelineAction::Play),
            (icons::PAUSE, "Pause", PipelineAction::Pause),
            (icons::STOP, "Stop", PipelineAction::Stop),
        ] {
            let changes = action.changes(summary.state, summary.pending);
            let button = ui.add_enabled(reachable && changes, egui::Button::new(icon));
            button.widget_info(|| {
                let text = format!(
                    "{} {} of {} from the list",
                    label.to_lowercase(),
                    pipeline.node,
                    pipeline.file
                );
                egui::WidgetInfo::labeled(egui::Role::Button, true, text)
            });
            if button.on_hover_text(label).clicked() {
                let control = PipelineControl {
                    run: summary.run,
                    action,
                };
                actions.push((pipeline.file.clone(), control));
                ui.ctx().request_repaint();
            }
        }
        if let Some(refused) = &summary.refused {
            ui.colored_label(ui.visuals().error_fg_color, refused);
        }
    });
}
