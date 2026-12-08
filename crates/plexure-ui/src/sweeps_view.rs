//! The "Sweeps" panel: the sweeps of the file shown (see `plexure_core::sweep`)
//! with how far they are, and the editor which makes them: which nodes (those
//! keeping results), which `confirm` nodes they may run, and for which of their
//! parameters which values.

use crate::dock::Tab;
use crate::{PlexureApp, Request, icons};
use egui::{RichText, Ui};
use plexure_core::sweep::{self, CONFIRM_ABOVE, ResolvedSweep};
use plexure_core::{
    Axis, Graph, Param, ParamKey, Sweep, SweepId, SweepStatus, SweepValues, UiAction,
};
use std::collections::BTreeSet;

/// What the panel keeps between frames.
#[derive(Default)]
pub(crate) struct SweepsView {
    /// The sweep being made or changed, while it is.
    editor: Option<Editor>,
}

/// How an axis is given its values in the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    List,
    Range,
    AllChoices,
    Recent,
}

/// A parameter given values, as entered.
#[derive(Clone, Debug)]
struct AxisDraft {
    label: String,
    ty: String,
    mode: Mode,
    list: String,
    start: String,
    stop: String,
    step: String,
}

impl AxisDraft {
    fn new(label: String, ty: String) -> Self {
        Self {
            label,
            ty,
            mode: Mode::List,
            list: String::new(),
            start: String::new(),
            stop: String::new(),
            step: String::new(),
        }
    }

    fn from_axis(axis: &Axis) -> Self {
        let mut draft = Self::new(axis.label.clone(), axis.ty.clone());
        match &axis.values {
            SweepValues::List { values } => draft.list = values.join(", "),
            SweepValues::Range { start, stop, step } => {
                draft.mode = Mode::Range;
                draft.start = start.clone();
                draft.stop = stop.clone();
                draft.step = step.clone();
            }
            SweepValues::AllChoices => draft.mode = Mode::AllChoices,
            SweepValues::Recent => draft.mode = Mode::Recent,
        }
        draft
    }

    fn axis(&self) -> Axis {
        let values = match self.mode {
            Mode::List => SweepValues::List {
                values: self
                    .list
                    .split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .collect(),
            },
            Mode::Range => SweepValues::Range {
                start: self.start.clone(),
                stop: self.stop.clone(),
                step: self.step.clone(),
            },
            Mode::AllChoices => SweepValues::AllChoices,
            Mode::Recent => SweepValues::Recent,
        };
        Axis {
            label: self.label.clone(),
            ty: self.ty.clone(),
            values,
        }
    }
}

/// A sweep being made or changed.
#[derive(Clone, Debug)]
struct Editor {
    /// The automatic sweep it changes, if it is one.
    editing: Option<SweepId>,
    name: String,
    /// By name.
    targets: BTreeSet<String>,
    confirmed: BTreeSet<String>,
    /// The parameters given values, in the order they were added.
    axes: Vec<AxisDraft>,
    automatic: bool,
    parallel: u32,
    /// The user said to run more than [`CONFIRM_ABOVE`] combinations.
    many: bool,
}

impl Editor {
    fn new(target: Option<String>) -> Self {
        Self {
            editing: None,
            name: String::new(),
            targets: target.into_iter().collect(),
            confirmed: BTreeSet::new(),
            axes: Vec::new(),
            automatic: false,
            parallel: 1,
            many: false,
        }
    }

    fn from_sweep(sweep: &Sweep) -> Self {
        Self {
            editing: Some(sweep.id),
            name: sweep.name.clone(),
            targets: sweep.targets.iter().cloned().collect(),
            confirmed: sweep.confirmed.iter().cloned().collect(),
            axes: sweep.axes.iter().map(AxisDraft::from_axis).collect(),
            automatic: sweep.automatic,
            parallel: sweep.parallel.max(1),
            many: false,
        }
    }

    fn sweep(&self) -> Sweep {
        Sweep {
            id: self.editing.unwrap_or(0),
            name: self.name.trim().to_owned(),
            targets: self.targets.iter().cloned().collect(),
            confirmed: self.confirmed.iter().cloned().collect(),
            axes: self.axes.iter().map(AxisDraft::axis).collect(),
            automatic: self.automatic,
            parallel: self.parallel.max(1),
        }
    }
}

/// Opens the editor for a new sweep of `node`, and the panel.
pub(crate) fn sweep_node(app: &mut PlexureApp, node: &str) {
    app.sweeps.editor = Some(Editor::new(Some(node.to_owned())));
    app.requests.push(Request {
        tab: Tab::Sweeps,
        figure: false,
    });
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    if app.sweeps.editor.is_some() {
        editor(app, ui);
        ui.separator();
    } else {
        let enabled = app.connected() && !sweep::candidates(&app.snapshot.graph).is_empty();
        let button = ui.add_enabled(
            enabled,
            egui::Button::new(format!("{} New sweep", icons::SWEEP)),
        );
        let hint = "Compute nodes which keep results for many values of their parameters, \
                    in the background";
        if button.on_hover_text(hint).clicked() {
            app.sweeps.editor = Some(Editor::new(None));
        }
    }
    let statuses = app.snapshot.sweeps.clone();
    if statuses.is_empty() {
        ui.weak("no sweeps");
        return;
    }
    for status in &statuses {
        ui.separator();
        sweep_row(app, ui, status);
    }
}

/// A sweep, how far it is and what can be done with it.
fn sweep_row(app: &mut PlexureApp, ui: &mut Ui, status: &SweepStatus) {
    let sweep = &status.sweep;
    let title = sweep.title();
    let mut action = None;
    ui.horizontal(|ui| {
        ui.strong(&title);
        let kind = if sweep.automatic { "automatic" } else { "once" };
        ui.weak(kind);
        let enabled = app.connected();
        if !status.broken && !status.finished() {
            let (text, hint, paused) = if status.paused {
                (
                    format!("{} Resume", icons::RUN),
                    "Start combinations again",
                    false,
                )
            } else {
                (
                    format!("{} Pause", icons::PAUSE),
                    "Start no more combinations",
                    true,
                )
            };
            let button = ui.add_enabled(enabled, egui::Button::new(text).small());
            if button.on_hover_text(hint).clicked() {
                action = Some(if paused {
                    UiAction::PauseSweep { id: sweep.id }
                } else {
                    UiAction::ResumeSweep { id: sweep.id }
                });
            }
        }
        if sweep.automatic {
            let edit = ui.add_enabled(enabled, egui::Button::new("Edit").small());
            if edit.on_hover_text("Change this sweep").clicked() {
                app.sweeps.editor = Some(Editor::from_sweep(sweep));
            }
            let delete = ui.add_enabled(
                enabled,
                egui::Button::new(format!("{} Delete", icons::CLEAR)).small(),
            );
            if delete
                .on_hover_text("Forget this automatic sweep")
                .clicked()
            {
                let kept = automatic(app).into_iter().filter(|s| s.id != sweep.id);
                action = Some(UiAction::SetSweeps {
                    sweeps: kept.collect(),
                });
            }
        } else {
            let (text, hint) = if status.finished() || status.broken {
                ("Dismiss", "Forget this sweep")
            } else {
                ("Cancel", "End this sweep: what is underway finishes")
            };
            let button = ui.add_enabled(
                enabled,
                egui::Button::new(format!("{} {text}", icons::CANCEL)).small(),
            );
            if button.on_hover_text(hint).clicked() {
                action = Some(UiAction::CancelSweep { id: sweep.id });
            }
        }
    });
    if !status.broken {
        let fraction = if status.total == 0 {
            1.0
        } else {
            status.done as f32 / status.total as f32
        };
        let failed = match status.failed {
            0 => String::new(),
            n => format!(", {n} failed"),
        };
        let state = if status.finished() {
            "finished"
        } else if status.paused {
            "paused"
        } else if status.current.is_empty() {
            "waiting"
        } else {
            "computing"
        };
        let text = format!("{}/{} done{failed}, {state}", status.done, status.total);
        let bar = egui::ProgressBar::new(fraction)
            .desired_width(240.0)
            .text(RichText::new(&text).small());
        let label = format!("{title}: {text}");
        ui.add(bar)
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, &label));
    }
    for current in &status.current {
        ui.weak(format!("computing {current}"));
    }
    let warning = ui.visuals().warn_fg_color;
    for problem in &status.problems {
        ui.label(RichText::new(problem).color(warning));
    }
    if !status.failures.is_empty() {
        let id = ui.scope_id().with(("failures", sweep.id));
        egui::CollapsingHeader::new(format!("Failures ({})", status.failed))
            .id_salt(id)
            .show(ui, |ui| {
                for failure in &status.failures {
                    ui.label(format!("{}: {}", failure.values, failure.message));
                }
            });
    }
    if let (Some(action), Some(backend)) = (action, &mut app.backend) {
        backend.send(ui.ctx(), action);
        ui.ctx().request_repaint();
    }
}

/// The automatic sweeps of the file shown.
fn automatic(app: &PlexureApp) -> Vec<Sweep> {
    let statuses = app.snapshot.sweeps.iter();
    let automatic = statuses.filter(|s| s.sweep.automatic);
    automatic.map(|s| s.sweep.clone()).collect()
}

/// The parameter of the graph a draft names.
fn key_of(graph: &Graph, keys: &[ParamKey], draft: &AxisDraft) -> Option<ParamKey> {
    keys.iter().copied().find(|&key| {
        graph.parameter_label(key) == draft.label && graph.parameter_type(key) == draft.ty
    })
}

fn editor(app: &mut PlexureApp, ui: &mut Ui) {
    let Some(mut editor) = app.sweeps.editor.take() else {
        return;
    };
    let graph = app.snapshot.graph.clone();
    let params = app.snapshot.params.clone();
    let mut close = false;
    let heading = if editor.editing.is_some() {
        "Change the sweep"
    } else {
        "New sweep"
    };
    ui.strong(heading);
    ui.horizontal(|ui| {
        ui.label("Name:");
        ui.add(
            egui::TextEdit::singleline(&mut editor.name)
                .hint_text("the names of the nodes")
                .desired_width(200.0),
        );
    });

    ui.label("Nodes to compute:");
    let candidates = sweep::candidates(&graph);
    ui.horizontal_wrapped(|ui| {
        for id in candidates {
            let name = graph.nodes()[id.0].name.clone();
            let mut chosen = editor.targets.contains(&name);
            let response = ui.checkbox(&mut chosen, &name);
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::CheckBox,
                    true,
                    chosen,
                    format!("compute {name}"),
                )
            });
            if response.changed() {
                if chosen {
                    editor.targets.insert(name);
                } else {
                    editor.targets.remove(&name);
                }
            }
        }
    });
    let targets: Vec<_> = editor
        .targets
        .iter()
        .filter_map(|name| graph.nodes().iter().find(|n| &n.name == name).map(|n| n.id))
        .collect();

    let confirm = sweep::confirm_nodes(&graph, &targets);
    if !confirm.is_empty() {
        ui.label("Nodes to be confirmed, which it runs in every combination:");
        ui.horizontal_wrapped(|ui| {
            for id in confirm {
                let name = graph.nodes()[id.0].name.clone();
                let mut included = editor.confirmed.contains(&name);
                let response = ui.checkbox(&mut included, &name);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::CheckBox,
                        true,
                        included,
                        format!("include {name}"),
                    )
                });
                let response = response.on_hover_text(
                    "It asks to be confirmed: ticking it confirms its calls for every \
                     combination of this sweep",
                );
                if response.changed() {
                    if included {
                        editor.confirmed.insert(name);
                    } else {
                        editor.confirmed.remove(&name);
                    }
                }
            }
        });
    }

    let offered = sweep::offered_parameters(&graph, &targets);
    if !offered.is_empty() {
        ui.label("Parameters: those not given values keep the value of the inputs.");
    }
    egui::Grid::new("sweep axes").num_columns(2).show(ui, |ui| {
        for &key in &offered {
            axis_row(ui, &graph, &params, &mut editor, key);
            ui.end_row();
        }
    });
    // Those which are not offered do not count.
    editor
        .axes
        .retain(|draft| key_of(&graph, &offered, draft).is_some());

    ui.horizontal(|ui| {
        ui.label("At once:");
        ui.add(egui::DragValue::new(&mut editor.parallel).range(1..=64))
            .on_hover_text("How many combinations are computed at a time");
        ui.checkbox(&mut editor.automatic, "Automatic")
            .on_hover_text(
                "Saved with the file, and run whenever the session is idle: after a \
                 reload, a Recompute or a Clear it computes what is missing",
            );
    });

    let sweep = editor.sweep();
    let resolved: Result<ResolvedSweep, Vec<String>> = sweep.resolve(&graph, &params);
    // How many there are also before the nodes to be confirmed are included.
    let mut probe = sweep.clone();
    let confirm = sweep::confirm_nodes(&graph, &targets).into_iter();
    probe.confirmed = confirm.map(|id| graph.nodes()[id.0].name.clone()).collect();
    if let (Err(_), Ok(probed)) = (&resolved, probe.resolve(&graph, &params)) {
        count_label(ui, probed.count());
    }
    let ready = match &resolved {
        Ok(resolved) => {
            let count = resolved.count();
            count_label(ui, count);
            for warning in &resolved.warnings {
                ui.label(RichText::new(warning).color(ui.visuals().warn_fg_color));
            }
            if count > CONFIRM_ABOVE {
                ui.checkbox(&mut editor.many, format!("Compute all {count}"));
            }
            count <= CONFIRM_ABOVE || editor.many
        }
        Err(problems) => {
            let color = ui.visuals().error_fg_color;
            for problem in problems {
                ui.label(RichText::new(problem).color(color));
            }
            false
        }
    };
    let mut action = None;
    ui.horizontal(|ui| {
        let enabled = ready && app.connected();
        if editor.automatic {
            let save = ui.add_enabled(enabled, egui::Button::new("Save"));
            save.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, "save sweep")
            });
            if save
                .on_hover_text("Keep it with the file and run it")
                .clicked()
            {
                let mut sweeps = automatic(app);
                let mut sweep = sweep.clone();
                if let Some(i) = sweeps.iter().position(|s| Some(s.id) == editor.editing) {
                    sweeps[i] = sweep;
                } else {
                    let ids = app.snapshot.sweeps.iter().map(|s| s.sweep.id);
                    sweep.id = ids.max().unwrap_or(0) + 1;
                    sweeps.push(sweep);
                }
                action = Some(UiAction::SetSweeps { sweeps });
                close = true;
            }
        } else {
            let start = ui.add_enabled(enabled, egui::Button::new(format!("{} Start", icons::RUN)));
            start.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, "start sweep")
            });
            if start.on_hover_text("Run it once").clicked() {
                // Run once, it is no longer one of the automatic ones.
                if let Some(id) = editor.editing {
                    let kept = automatic(app).into_iter().filter(|s| s.id != id);
                    if let Some(backend) = &mut app.backend {
                        backend.send(
                            ui.ctx(),
                            UiAction::SetSweeps {
                                sweeps: kept.collect(),
                            },
                        );
                    }
                }
                action = Some(UiAction::StartSweep {
                    sweep: sweep.clone(),
                });
                close = true;
            }
        }
        if ui.button("Close").on_hover_text("Leave it").clicked() {
            close = true;
        }
    });
    if let (Some(action), Some(backend)) = (action, &mut app.backend) {
        backend.send(ui.ctx(), action);
        ui.ctx().request_repaint();
    }
    if !close {
        app.sweeps.editor = Some(editor);
    }
}

/// Says how many combinations there are.
fn count_label(ui: &mut Ui, count: usize) {
    let text = match count {
        1 => "1 combination".to_owned(),
        n => format!("{n} combinations"),
    };
    ui.label(&text)
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
}

/// A parameter of the editor: whether it is given values, and which.
fn axis_row(ui: &mut Ui, graph: &Graph, params: &[Param], editor: &mut Editor, key: ParamKey) {
    let label = graph.parameter_label(key);
    let ty = graph.parameter_type(key).to_owned();
    let param = params.iter().find(|p| p.key == key);
    let limits = param.and_then(|p| p.limits.as_ref()).or_else(|| match key {
        ParamKey::Explicit { parameter } => graph.parameter(parameter).map(|p| &p.limits),
        ParamKey::Implicit { .. } => None,
    });
    let position = editor
        .axes
        .iter()
        .position(|d| d.label == label && d.ty == ty);
    let mut swept = position.is_some();
    let response = ui.checkbox(&mut swept, &label);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, true, swept, format!("vary {label}"))
    });
    let current = param
        .and_then(|p| p.state.text.clone())
        .unwrap_or_else(|| "no value".into());
    if response.changed() {
        match position {
            Some(i) => {
                editor.axes.remove(i);
            }
            None => {
                let mut draft = AxisDraft::new(label.clone(), ty.clone());
                if sweep::has_choices(graph, key, limits) {
                    draft.mode = Mode::AllChoices;
                }
                editor.axes.push(draft);
            }
        }
    }
    let Some(draft) = editor
        .axes
        .iter_mut()
        .find(|d| d.label == label && d.ty == ty)
    else {
        ui.weak(format!("keeps {current}"));
        return;
    };
    ui.horizontal(|ui| {
        let choices = sweep::has_choices(graph, key, limits);
        let range = sweep::has_range(graph, key, limits);
        let recent = param.is_some_and(|p| !p.recent.is_empty());
        let modes = [
            (Mode::List, "values", true),
            (Mode::Range, "range", range),
            (Mode::AllChoices, "all choices", choices),
            (Mode::Recent, "recent values", recent),
        ];
        for (mode, text, offered) in modes {
            if offered {
                let chosen = draft.mode == mode;
                let response = ui.selectable_label(chosen, text);
                let name = format!("{text} for {label}");
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, chosen, &name)
                });
                if response.clicked() {
                    draft.mode = mode;
                }
            }
        }
        match draft.mode {
            Mode::List => {
                let edit = egui::TextEdit::singleline(&mut draft.list)
                    .hint_text("separated by commas")
                    .desired_width(160.0);
                let field = format!("values of {label}");
                ui.add(edit)
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &field));
            }
            Mode::Range => {
                for (name, text) in [
                    ("from", &mut draft.start),
                    ("to", &mut draft.stop),
                    ("step", &mut draft.step),
                ] {
                    ui.label(name);
                    let field = format!("{name} of {label}");
                    let edit = egui::TextEdit::singleline(text).desired_width(50.0);
                    ui.add(edit).widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, &field)
                    });
                }
            }
            Mode::AllChoices | Mode::Recent => {}
        }
    });
}
