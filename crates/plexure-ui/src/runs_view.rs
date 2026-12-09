//! The "Runs" panel: the calls waiting to be confirmed, the computations which
//! are underway and those which ended, with the parameters each is of.

use crate::live_view::{progress_bar, since};
use crate::records::Update;
use crate::spinner::spinner;
use crate::{PlexureApp, icons};
use egui::{Align, Layout, RichText, Ui};
use plexure_core::{NodeId, NodeState, Outcome, Run, RunParam, RunRecord};
use plexure_core::{ROOT_CONTEXT, UiAction};

pub type RunUpdate = Update<RunRecord>;

/// The longest a value is shown as; hovering shows all of it.
const VALUE_LENGTH: usize = 30;

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    let blocked = blocked(app);
    let ended = app.runs.iter().next().is_some();
    if app.snapshot.running.is_empty() && blocked.is_empty() && !ended {
        ui.weak("none");
        return;
    }
    if ended {
        let clear = ui.small_button(format!("{} Clear", icons::CLEAR));
        clear.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear the runs"));
        if clear.on_hover_text("Forget the runs which ended").clicked() {
            app.runs.clear();
            if let Some(backend) = &mut app.backend {
                backend.send(ui.ctx(), UiAction::ClearRuns);
            }
            ui.ctx().request_repaint();
        }
    }
    let mut confirm = None;
    let mut cancel = None;
    egui::Grid::new("runs")
        .num_columns(5)
        .striped(true)
        .show(ui, |ui| {
            for title in ["Node", "Status", "Started", "Duration", "Parameters"] {
                ui.strong(title);
            }
            ui.end_row();
            // First, as they are for the user to act on.
            for &(node, run) in &blocked {
                if blocked_row(app, ui, node, run) {
                    confirm = Some(run);
                }
            }
            // The latest first.
            let mut running: Vec<&Run> = app.snapshot.running.iter().collect();
            running.sort_by_key(|run| std::cmp::Reverse(run.id));
            for run in running {
                if running_row(app, ui, run) {
                    cancel = Some(run.id);
                }
            }
            for record in app.runs.iter().rev() {
                ended_row(app, ui, record);
            }
        });
    if let Some(backend) = &mut app.backend {
        if let Some(run) = confirm {
            backend.send(
                ui.ctx(),
                UiAction::Confirm {
                    run,
                    context: ROOT_CONTEXT,
                },
            );
            ui.ctx().request_repaint();
        }
        if let Some(run) = cancel {
            backend.send(ui.ctx(), UiAction::Cancel { run });
            ui.ctx().request_repaint();
        }
    }
}

/// The calls waiting to be confirmed, as node and what to confirm.
fn blocked(app: &PlexureApp) -> Vec<(NodeId, u64)> {
    let states = app.snapshot.nodes.iter().enumerate();
    states
        .filter_map(|(i, state)| match *state {
            NodeState::Blocked { node, run } if node.0 == i => Some((node, run)),
            _ => None,
        })
        .collect()
}

fn node_name(app: &PlexureApp, node: NodeId) -> &str {
    app.snapshot
        .graph
        .node(node)
        .map_or("?", |n| n.name.as_str())
}

/// The name of the node of a row, which also says how it stands to those not
/// seeing the row. Hovering it says where the run was: what to look at if it
/// does not end.
fn name_cell(ui: &mut Ui, name: &str, state: &str, details: &str) {
    let label = format!("{name}: {state}");
    let response = ui.label(name);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
    if !details.is_empty() {
        response.on_hover_text(details);
    }
}

/// Which worker a run was sent to, for which context, and when.
fn whereabouts(app: &PlexureApp, run: &Run, since: f64) -> String {
    let sent = match run.sent_secs {
        Some(secs) => format!("sent {} ago", duration_text(secs + since)),
        None => "not sent yet".to_owned(),
    };
    let place = app.run_context_name(run.context, run.hidden);
    format!("Run {}, worker {}, {sent}, for {place}", run.id, run.worker)
}

/// A call waiting to be confirmed; whether it was.
fn blocked_row(app: &PlexureApp, ui: &mut Ui, node: NodeId, run: u64) -> bool {
    let name = node_name(app, node);
    name_cell(ui, name, "blocked", "");
    let enabled = app.reaches(run);
    let button = ui.add_enabled(enabled, egui::Button::new("Confirm").small());
    button.widget_info(|| {
        let label = format!("confirm running {name}");
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)
    });
    let confirmed = button.on_hover_text("Run this node").clicked();
    ui.label("");
    ui.label("");
    // What it would run with.
    let graph = &app.snapshot.graph;
    let values: Vec<RunParam> = graph
        .parameter_set(node)
        .iter()
        .map(|&key| RunParam {
            name: graph.parameter_label(key),
            value: app
                .snapshot
                .params
                .iter()
                .find(|p| p.key == key)
                .and_then(|p| p.state.text.clone()),
        })
        .collect();
    parameters(ui, &values, None);
    ui.end_row();
    confirmed
}

/// A computation underway; whether it was asked to stop.
fn running_row(app: &PlexureApp, ui: &mut Ui, run: &Run) -> bool {
    let name = node_name(app, run.node);
    // Time passed since the snapshot was taken.
    let since = since(app, ui);
    let mut cancel = false;
    let state = if run.stale { "stale" } else { "running" };
    name_cell(ui, name, state, &whereabouts(app, run, since));
    ui.horizontal(|ui| {
        spinner(ui);
        if let Some(progress) = &run.progress {
            progress_bar(ui, progress, since, 180.0);
        }
        if run.stale {
            ui.weak("stale")
                .on_hover_text("Its result will be discarded");
        }
        if run.cancelling {
            ui.weak("cancelling…");
        } else if run.cancellable {
            let enabled = app.reaches(run.id);
            let button = ui.add_enabled(enabled, egui::Button::new("Cancel").small());
            button.widget_info(|| {
                let label = format!("cancel running {name}");
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)
            });
            cancel = button.on_hover_text("Ask the node to stop").clicked();
        }
    });
    ui.label(&run.started);
    duration(ui, run.elapsed_secs + since);
    parameters(ui, &run.params, run.job.as_deref());
    ui.end_row();
    cancel
}

fn ended_row(app: &PlexureApp, ui: &mut Ui, record: &RunRecord) {
    let state = match record.outcome {
        Outcome::Done => "done",
        Outcome::Failed { .. } => "failed",
        Outcome::Cancelled => "cancelled",
        Outcome::Discarded => "discarded",
        Outcome::Interrupted => "interrupted",
        Outcome::Lost => "lost",
    };
    let place = app.run_context_name(record.context, record.hidden);
    let details = format!("Worker {}, for {place}", record.worker);
    name_cell(ui, &record.node, state, &details);
    let (color, hint) = match &record.outcome {
        Outcome::Done => (None, None),
        Outcome::Failed { message, details } => {
            let hint = if details.is_empty() { message } else { details };
            let color = ui.visuals().error_fg_color;
            (Some(color), Some(RichText::new(hint).monospace()))
        }
        Outcome::Cancelled => (Some(ui.visuals().weak_text_color()), None),
        Outcome::Discarded => {
            let hint = "An input changed, or it was computed again, while it ran";
            (Some(ui.visuals().weak_text_color()), Some(hint.into()))
        }
        Outcome::Interrupted => {
            let hint = "The file was reloaded before it was over";
            (Some(ui.visuals().weak_text_color()), Some(hint.into()))
        }
        Outcome::Lost => {
            let hint = "The worker did not know this run, though it had been sent to it, \
                        so it was computed again";
            (Some(ui.visuals().warn_fg_color), Some(hint.into()))
        }
    };
    let mut text = RichText::new(state);
    if let Some(color) = color {
        text = text.color(color);
    }
    let response = ui.label(text);
    if let Some(hint) = hint {
        response.on_hover_text(hint);
    }
    ui.label(&record.started);
    duration(ui, record.duration_secs);
    parameters(ui, &record.params, record.job.as_deref());
    ui.end_row();
}

/// How long something took.
pub(crate) fn duration_text(secs: f64) -> String {
    if secs < 60.0 {
        return format!("{secs:.1} s");
    }
    let secs = secs.round() as u64;
    format!("{} min {:02} s", secs / 60, secs % 60)
}

fn duration(ui: &mut Ui, secs: f64) {
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.label(duration_text(secs));
    });
}

/// `name=value` for each, with long values cut off.
fn parameter_text(params: &[RunParam], length: usize, separator: &str) -> String {
    let one = |param: &RunParam| {
        let value = match param.value.as_deref() {
            None => "unset".to_owned(),
            Some("") => "\"\"".to_owned(),
            Some(text) => {
                let mut short: String = text.chars().take(length).collect();
                if short.len() < text.len() {
                    short.push('…');
                }
                short.replace('\n', " ")
            }
        };
        format!("{}={value}", param.name)
    };
    params.iter().map(one).collect::<Vec<_>>().join(separator)
}

/// The parameters of a run, marked if it is of `job` (the job and its
/// combination).
fn parameters(ui: &mut Ui, params: &[RunParam], job: Option<&str>) {
    ui.horizontal(|ui| {
        if let Some(job) = job {
            let label = format!("of the job {job}");
            ui.label(icons::JOB)
                .on_hover_text(&label)
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
        }
        if params.is_empty() {
            ui.weak("none");
            return;
        }
        let text = parameter_text(params, VALUE_LENGTH, ", ");
        let all = parameter_text(params, usize::MAX, "\n");
        ui.add(egui::Label::new(text).extend()).on_hover_text(all);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_and_durations_are_short() {
        let param = |name: &str, value: Option<&str>| RunParam {
            name: name.into(),
            value: value.map(str::to_owned),
        };
        let params = [
            param("a", Some("abcdef")),
            param("b", None),
            param("c", Some("")),
        ];
        assert_eq!(parameter_text(&params, 3, ", "), "a=abc…, b=unset, c=\"\"");
        assert_eq!(duration_text(0.44), "0.4 s");
        assert_eq!(duration_text(125.2), "2 min 05 s");
    }
}
