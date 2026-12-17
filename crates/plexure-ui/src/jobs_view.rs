//! The "Jobs" panel: the jobs of the file shown (see `plexure_core::job`)
//! with how far they are, and the editor which makes them: which nodes (those
//! keeping results), which `confirm` nodes they may run, and for which of their
//! parameters which values.

use crate::dock::Tab;
use crate::{PlexureApp, Request, icons};
use egui::{RichText, Ui};
use plexure_core::job::{self, CONFIRM_ABOVE, ResolvedJob};
use plexure_core::{
    Axis, Export, Graph, Job, JobId, JobStatus, JobValues, Param, ParamKey, PendingFile, ScopeId,
    UiAction,
};
use std::collections::BTreeSet;

/// What the panel keeps between frames.
#[derive(Default)]
pub(crate) struct JobsView {
    /// The job being made or changed, while it is.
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
            JobValues::List { values } => draft.list = values.join(", "),
            JobValues::Range { start, stop, step } => {
                draft.mode = Mode::Range;
                draft.start = start.clone();
                draft.stop = stop.clone();
                draft.step = step.clone();
            }
            JobValues::AllChoices => draft.mode = Mode::AllChoices,
            JobValues::Recent => draft.mode = Mode::Recent,
        }
        draft
    }

    fn axis(&self) -> Axis {
        let values = match self.mode {
            Mode::List => JobValues::List {
                values: self
                    .list
                    .split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .collect(),
            },
            Mode::Range => JobValues::Range {
                start: self.start.clone(),
                stop: self.stop.clone(),
                step: self.step.clone(),
            },
            Mode::AllChoices => JobValues::AllChoices,
            Mode::Recent => JobValues::Recent,
        };
        Axis {
            label: self.label.clone(),
            ty: self.ty.clone(),
            values,
        }
    }
}

/// A job being made or changed.
#[derive(Clone, Debug)]
struct Editor {
    /// The automatic job it changes, if it is one.
    editing: Option<JobId>,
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
    /// What is written to files.
    exports: Vec<Export>,
    /// What their paths are relative to: the root if `None`.
    base: Option<String>,
    /// The scope the combinations are below.
    scope: Option<ScopeId>,
}

impl Editor {
    fn new(target: Option<String>, scope: Option<ScopeId>) -> Self {
        Self {
            editing: None,
            name: String::new(),
            targets: target.into_iter().collect(),
            confirmed: BTreeSet::new(),
            axes: Vec::new(),
            automatic: false,
            parallel: 1,
            many: false,
            exports: Vec::new(),
            base: None,
            scope,
        }
    }

    /// Changes `job`, whose scope is `main` if it has none.
    fn from_job(job: &Job, main: Option<ScopeId>) -> Self {
        Self {
            editing: Some(job.id),
            name: job.name.clone(),
            targets: job.targets.iter().cloned().collect(),
            confirmed: job.confirmed.iter().cloned().collect(),
            axes: job.axes.iter().map(AxisDraft::from_axis).collect(),
            automatic: job.automatic,
            parallel: job.parallel.max(1),
            many: false,
            exports: job.exports.clone(),
            base: job.base.clone(),
            scope: job.scope.or(main),
        }
    }

    /// A new job like `job`, the one of the code say: saved or run, it is one
    /// of the user's, which may be changed. It does not run by itself.
    fn copy_of(job: &Job, main: Option<ScopeId>) -> Self {
        let mut copy = Self::from_job(job, main);
        copy.editing = None;
        copy.automatic = false;
        copy.name = format!("{} (copy)", job.title());
        copy
    }

    fn job(&self) -> Job {
        Job {
            id: self.editing.unwrap_or(0),
            name: self.name.trim().to_owned(),
            targets: self.targets.iter().cloned().collect(),
            confirmed: self.confirmed.iter().cloned().collect(),
            axes: self.axes.iter().map(AxisDraft::axis).collect(),
            automatic: self.automatic,
            parallel: self.parallel.max(1),
            exports: self.exports.clone(),
            base: self.base.clone(),
            scope: self.scope,
            from_code: false,
        }
    }
}

/// Opens the editor for a new job of `node`, and the panel.
pub(crate) fn job_node(app: &mut PlexureApp, node: &str) {
    let scope = app.selected_scope().map(|s| s.id);
    app.jobs.editor = Some(Editor::new(Some(node.to_owned()), scope));
    app.requests.push(Request::new(Tab::Jobs, false));
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    if app.jobs.editor.is_some() {
        editor(app, ui);
        ui.separator();
    } else {
        let enabled = app.connected() && !job::candidates(&app.snapshot.graph).is_empty();
        let button = ui.add_enabled(
            enabled,
            egui::Button::new(format!("{} New job", icons::JOB)),
        );
        let hint = "Compute nodes which keep results for many values of their parameters, \
                    in the background";
        if button.on_hover_text(hint).clicked() {
            let scope = app.selected_scope().map(|s| s.id);
            app.jobs.editor = Some(Editor::new(None, scope));
        }
    }
    let statuses = app.snapshot.jobs.clone();
    if statuses.is_empty() {
        ui.weak("no jobs");
        return;
    }
    for status in &statuses {
        ui.separator();
        job_row(app, ui, status);
    }
}

/// A job, how far it is and what can be done with it.
fn job_row(app: &mut PlexureApp, ui: &mut Ui, status: &JobStatus) {
    let job = &status.job;
    let title = job.title();
    let mut action = None;
    ui.horizontal(|ui| {
        ui.strong(&title);
        let kind = if job.automatic { "automatic" } else { "once" };
        ui.weak(kind);
        if let Some(scope) = status.scope.as_ref().filter(|_| app.several_scopes()) {
            ui.weak(format!("in {scope}"))
                .on_hover_text("The scope whose values it takes");
        }
        if job.from_code {
            action = code_buttons(app, ui, status);
        } else {
            action = saved_buttons(app, ui, status);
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
        let state = if status.idle {
            "not started"
        } else if status.finished() {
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
    if job.from_code {
        definition(ui, job);
    }
    for current in &status.current {
        ui.weak(format!("computing {current}"));
    }
    let warning = ui.visuals().warn_fg_color;
    for problem in &status.problems {
        ui.label(RichText::new(problem).color(warning));
    }
    previews(app, ui, job);
    for export in &status.exports {
        let mut text = format!(
            "{} to {}: {} written, {} unchanged",
            export.node, export.path, export.written, export.unchanged
        );
        if export.pending > 0 {
            text.push_str(&format!(", {} waiting", export.pending));
        }
        if export.failed > 0 {
            text.push_str(&format!(", {} failed", export.failed));
        }
        ui.weak(text);
    }
    if action.is_none() {
        action = pending_rows(app, ui, job.id, &status.pending);
    }
    if !status.failures.is_empty() {
        let id = ui.scope_id().with(("failures", job.id));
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

/// Where the first file of each export of `job` goes, in full, with what is
/// wrong with its pattern.
fn previews(app: &PlexureApp, ui: &mut Ui, job: &Job) {
    if job.exports.is_empty() {
        return;
    }
    let graph = &app.snapshot.graph;
    let params = &app.snapshot.params;
    let resolved = job.resolve(graph, params);
    let problems = job.export_problems(graph, params);
    for (i, export) in job.exports.iter().enumerate() {
        let file = resolved
            .as_ref()
            .ok()
            .and_then(|r| crate::export_fields::first_file(app, graph, job, r, i));
        let problem = problems.get(i).cloned().flatten();
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("{}:", export.node));
            crate::export_fields::preview(ui, file.as_deref(), problem.as_deref());
        });
    }
}

/// The buttons of a job made in the UI or by the command line: pause and
/// resume, change and delete an automatic one, end one run once.
fn saved_buttons(app: &mut PlexureApp, ui: &mut Ui, status: &JobStatus) -> Option<UiAction> {
    let job = &status.job;
    let enabled = app.connected();
    let mut action = None;
    if !status.broken && !status.finished() {
        action = pause_button(ui, status, enabled);
    }
    if job.automatic {
        let edit = ui.add_enabled(enabled, egui::Button::new("Edit").small());
        if edit.on_hover_text("Change this job").clicked() {
            let main = app.main_scope().map(|s| s.id);
            app.jobs.editor = Some(Editor::from_job(job, main));
        }
        let delete = ui.add_enabled(
            enabled,
            egui::Button::new(format!("{} Delete", icons::CLEAR)).small(),
        );
        if delete.on_hover_text("Forget this automatic job").clicked() {
            action = Some(UiAction::DeleteJob { id: job.id });
        }
    } else {
        let (text, hint) = if status.finished() || status.broken {
            ("Dismiss", "Forget this job")
        } else {
            ("Cancel", "End this job: what is underway finishes")
        };
        let button = ui.add_enabled(
            enabled,
            egui::Button::new(format!("{} {text}", icons::CANCEL)).small(),
        );
        if button.on_hover_text(hint).clicked() {
            action = Some(UiAction::CancelJob { id: job.id });
        }
    }
    action
}

/// Pause, or resume a paused job.
fn pause_button(ui: &mut Ui, status: &JobStatus, enabled: bool) -> Option<UiAction> {
    let id = status.job.id;
    let (text, hint) = if status.paused {
        (
            format!("{} Resume", icons::RUN),
            "Start combinations again",
        )
    } else {
        (format!("{} Pause", icons::PAUSE), "Start no more combinations")
    };
    let button = ui.add_enabled(enabled, egui::Button::new(text).small());
    button.on_hover_text(hint).clicked().then_some(if status.paused {
        UiAction::ResumeJob { id }
    } else {
        UiAction::PauseJob { id }
    })
}

/// The buttons of a job the file declares: it is run, paused, resumed and
/// stopped, but not changed or deleted (the file is where it changes); a copy
/// can be, as a job of the user's.
fn code_buttons(app: &mut PlexureApp, ui: &mut Ui, status: &JobStatus) -> Option<UiAction> {
    let job = &status.job;
    let enabled = app.connected();
    let file = app.snapshot.graph_file.clone().unwrap_or_default();
    let name = std::path::Path::new(&file)
        .file_name()
        .map_or_else(|| file.clone(), |n| n.to_string_lossy().into_owned());
    ui.label(icons::CODE)
        .on_hover_text(format!(
            "Defined in {name} (plexure.job): change it there. It can be run, \
             paused and stopped here, and copied to a job which can be changed"
        ))
        .widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Label, true, "defined in the code")
        });
    let mut action = None;
    let running = !status.idle && !status.finished();
    if !status.broken && running {
        action = pause_button(ui, status, enabled);
    }
    if !status.broken {
        let (text, hint) = if status.idle {
            ("Start", "Run it from its first combination")
        } else if status.finished() {
            ("Run again", "Run it again from its first combination")
        } else {
            ("Restart", "Start over from its first combination")
        };
        let run = egui::Button::new(format!("{} {text}", icons::RUN)).small();
        if ui.add_enabled(enabled, run).on_hover_text(hint).clicked() {
            action = Some(UiAction::RunJob { id: job.id });
        }
        if !status.idle {
            let stop = egui::Button::new(format!("{} Cancel", icons::CANCEL)).small();
            let hint = "Stop it: what is underway finishes. It can be started again";
            if ui.add_enabled(enabled, stop).on_hover_text(hint).clicked() {
                action = Some(UiAction::CancelJob { id: job.id });
            }
        }
    }
    let copy = egui::Button::new(format!("{} Duplicate", icons::DUPLICATE)).small();
    let hint = "Make a job of your own like this one, which can be changed";
    if ui.add_enabled(enabled, copy).on_hover_text(hint).clicked() {
        let main = app.main_scope().map(|s| s.id);
        app.jobs.editor = Some(Editor::copy_of(job, main));
    }
    action
}

/// What a job of the code computes, written out.
fn definition(ui: &mut Ui, job: &Job) {
    ui.weak(format!("computes {}", job.targets.join(", ")));
    for axis in &job.axes {
        let values = match &axis.values {
            JobValues::List { values } => values.join(", "),
            JobValues::Range { start, stop, step } => format!("{start} to {stop} by {step}"),
            JobValues::AllChoices => "all choices".to_owned(),
            JobValues::Recent => "recent values".to_owned(),
        };
        ui.weak(format!("{}: {values}", axis.label));
    }
    for export in &job.exports {
        let path = if export.path.is_empty() {
            "the default path"
        } else {
            &export.path
        };
        ui.weak(format!("writes {} to {path}", export.node));
    }
}

/// The files of a job which exist with other contents and are not overwritten
/// until the user says so: a row for each, with the buttons which confirm
/// (like those of nodes asking to be confirmed) or discard it, and one for
/// all. The action chosen, if one was.
pub(crate) fn pending_rows(
    app: &PlexureApp,
    ui: &mut Ui,
    job: JobId,
    pending: &[PendingFile],
) -> Option<UiAction> {
    if pending.is_empty() {
        return None;
    }
    let enabled = app.connected();
    let mut action = None;
    let warning = ui.visuals().warn_fg_color;
    let count = pending.len();
    let text = match count {
        1 => "1 file exists with other contents and is not overwritten".to_owned(),
        n => format!("{n} files exist with other contents and are not overwritten"),
    };
    ui.label(RichText::new(text).color(warning));
    ui.horizontal(|ui| {
        let all = egui::Button::new(format!("{} Confirm all ({count})", icons::CONFIRM));
        let all = ui.add_enabled(enabled, all);
        all.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, "confirm all files")
        });
        if all.on_hover_text("Overwrite all of them").clicked() {
            action = Some(UiAction::ConfirmExports { job, paths: None });
        }
        let drop = egui::Button::new(format!("{} Discard all", icons::CLEAR)).small();
        let drop = ui.add_enabled(enabled, drop);
        drop.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, "discard all files")
        });
        if drop
            .on_hover_text("Keep the files as they are, and forget the new ones")
            .clicked()
        {
            action = Some(UiAction::DiscardExports { job, paths: None });
        }
    });
    for file in pending {
        ui.horizontal(|ui| {
            let confirm = ui.add_enabled(enabled, egui::Button::new(icons::CONFIRM));
            confirm.widget_info(|| {
                let label = format!("confirm {}", file.path);
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)
            });
            if confirm
                .on_hover_text("Confirm: overwrite this file")
                .clicked()
            {
                let paths = Some(vec![file.path.clone()]);
                action = Some(UiAction::ConfirmExports { job, paths });
            }
            let drop = ui.add_enabled(enabled, egui::Button::new(icons::CLEAR));
            drop.widget_info(|| {
                let label = format!("discard {}", file.path);
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)
            });
            if drop
                .on_hover_text("Keep the file as it is, and forget the new one")
                .clicked()
            {
                let paths = Some(vec![file.path.clone()]);
                action = Some(UiAction::DiscardExports { job, paths });
            }
            ui.label(&file.path);
            ui.weak(&file.combination);
        });
    }
    action
}

/// What the base directory is, as a row: its path (the root, unless one was
/// chosen), a button to choose a folder and one to go back to the root.
/// `goes` says which editor the folder is for.
pub(crate) fn base_row(app: &mut PlexureApp, ui: &mut Ui, base: &mut Option<String>, goes: BaseOf) {
    let root = app.snapshot.root.clone().unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label("Base directory:");
        match base.as_deref() {
            Some(chosen) => {
                let full = std::path::Path::new(&root).join(chosen);
                ui.label(full.display().to_string())
            }
            None => ui.label(RichText::new(format!("the root {root}").trim_end()).weak()),
        }
        .on_hover_text("The paths of the files are relative to it");
        let pick = ui.button("Folder…");
        pick.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "choose base directory")
        });
        if pick
            .on_hover_text("Choose the directory the files go below")
            .clicked()
        {
            let start = match base.as_deref() {
                Some(chosen) => std::path::Path::new(&root).join(chosen),
                None => std::path::PathBuf::from(&root),
            };
            let start = start.display().to_string();
            app.file_picker = Some(crate::file_picker::FilePicker::for_export_folder(
                app.snapshot.graph_version,
                start,
                goes,
            ));
        }
        let back = ui.add_enabled(base.is_some(), egui::Button::new("Root"));
        back.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, base.is_some(), "base directory to root")
        });
        if back.on_hover_text("Use the root again").clicked() {
            *base = None;
        }
    });
}

/// Which editor a folder picked is the base directory of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BaseOf {
    /// The job editor.
    Job,
    /// The window of "Export…" and "Add exporter…" of a tab.
    Export,
}

/// The base a folder is: relative to the root if below it (`None` for the
/// root itself), else the folder as it is.
pub(crate) fn base_of(root: Option<&str>, folder: &str) -> Option<String> {
    let folder = folder.trim_end_matches('/');
    let below = root.and_then(|root| {
        std::path::Path::new(folder)
            .strip_prefix(root.trim_end_matches('/'))
            .ok()
    });
    match below {
        Some(rest) if rest.as_os_str().is_empty() => None,
        Some(rest) => Some(rest.display().to_string()),
        None => Some(folder.to_owned()),
    }
}

/// The folder picked for the base directory of the job editor.
pub(crate) fn base_chosen(app: &mut PlexureApp, folder: &str) {
    let base = base_of(app.snapshot.root.as_deref(), folder);
    if let Some(editor) = &mut app.jobs.editor {
        editor.base = base;
    }
}

/// Says whether `name` is exported (a checkbox) and by which pattern (a
/// field, empty to use `default`, with the `reason` the pattern is refused
/// under it).
fn export_row(
    ui: &mut Ui,
    exports: &mut Vec<Export>,
    name: &str,
    at: Option<usize>,
    default: &str,
    shown: Shown<'_>,
) {
    let mut on = at.is_some();
    let check = ui.checkbox(&mut on, format!("Export {name}"));
    check.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, format!("export {name}"))
    });
    let check = check.on_hover_text("Write its result to a file for every combination");
    if check.changed() {
        match (on, at) {
            (true, None) => exports.push(Export {
                node: name.to_owned(),
                path: String::new(),
                plot: None,
            }),
            (false, Some(i)) => {
                exports.remove(i);
            }
            _ => {}
        }
        return;
    }
    let Some(i) = at else {
        return;
    };
    let id = ui.scope_id().with(("export path", name));
    ui.horizontal(|ui| {
        ui.label("    Pattern:");
        let field = ui.add(
            egui::TextEdit::singleline(&mut exports[i].path)
                .id(id)
                .hint_text(default)
                .desired_width(280.0),
        );
        field.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("path of {name}"))
        });
        field.on_hover_text(
            "Relative to the base directory; directories may have placeholders too. \
             Empty: the pattern shown",
        );
    });
    crate::export_fields::placeholder_buttons(ui, id, &mut exports[i].path, shown.labels);
    crate::export_fields::preview(ui, shown.file.as_deref(), shown.reason);
}

/// What an export row says besides its field: the placeholders there are, the
/// whole path of the first file and why the pattern is refused.
struct Shown<'a> {
    labels: &'a [String],
    file: Option<String>,
    reason: Option<&'a str>,
}

/// The parameter of the graph a draft names.
fn key_of(graph: &Graph, keys: &[ParamKey], draft: &AxisDraft) -> Option<ParamKey> {
    keys.iter().copied().find(|&key| {
        graph.parameter_label(key) == draft.label && graph.parameter_type(key) == draft.ty
    })
}

/// The targets of the editor which are images, plots or tables, whose files it
/// may write.
fn targets_named(editor: &Editor, graph: &Graph) -> Vec<String> {
    let nodes = graph.nodes().iter();
    let wanted = nodes.filter(|n| job::exportable(n) && editor.targets.contains(&n.name));
    wanted.map(|n| n.name.clone()).collect()
}

fn editor(app: &mut PlexureApp, ui: &mut Ui) {
    let Some(mut editor) = app.jobs.editor.take() else {
        return;
    };
    let graph = app.snapshot.graph.clone();
    // What the parameters have where the job runs: in its scope.
    let params = match editor.scope.and_then(|id| app.scope(id)) {
        Some(scope) => scope.params.clone(),
        None => app.snapshot.params.clone(),
    };
    let mut close = false;
    let heading = if editor.editing.is_some() {
        "Change the job"
    } else {
        "New job"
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

    scope_row(app, ui, &mut editor);

    ui.label("Nodes to compute:");
    let candidates = job::candidates(&graph);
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

    // The images, plots and tables among them may be written to files.
    let exportable = targets_named(&editor, &graph);
    // Exports of targets which are not (or no longer) there do not count.
    editor.exports.retain(|e| exportable.contains(&e.node));
    if !exportable.is_empty() {
        let mut base = editor.base.take();
        base_row(app, ui, &mut base, BaseOf::Job);
        editor.base = base;
        let before = editor.job();
        let problems = before.export_problems(&graph, &params);
        let labels = before.labels(&graph, &params);
        let resolved = before.resolve(&graph, &params);
        for name in &exportable {
            let at = editor.exports.iter().position(|e| &e.node == name);
            let default = before.default_pattern(&graph, &params, name);
            let reason = at.and_then(|i| problems.get(i).cloned().flatten());
            let file = at.and_then(|i| {
                let resolved = resolved.as_ref().ok()?;
                crate::export_fields::first_file(app, &graph, &before, resolved, i)
            });
            let shown = Shown {
                labels: &labels,
                file,
                reason: reason.as_deref(),
            };
            export_row(ui, &mut editor.exports, name, at, &default, shown);
        }
    }
    let confirm = job::confirm_nodes(&graph, &targets);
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
                     combination of this job",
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

    let offered = job::offered_parameters(&graph, &targets);
    if !offered.is_empty() {
        ui.label("Parameters: those not given values keep the value of the scope.");
    }
    egui::Grid::new("job axes").num_columns(2).show(ui, |ui| {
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

    let job = editor.job();
    let resolved: Result<ResolvedJob, Vec<String>> = job.resolve(&graph, &params);
    // How many there are also before the nodes to be confirmed are included.
    let mut probe = job.clone();
    let confirm = job::confirm_nodes(&graph, &targets).into_iter();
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
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, "save job")
            });
            if save
                .on_hover_text("Keep it with the file and run it")
                .clicked()
            {
                // The session gives a new job its id.
                let mut job = job.clone();
                job.id = editor.editing.unwrap_or(0);
                action = Some(UiAction::SaveJob { job, freeze: None });
                close = true;
            }
        } else {
            let start = ui.add_enabled(enabled, egui::Button::new(format!("{} Start", icons::RUN)));
            start.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, "start job")
            });
            if start.on_hover_text("Run it once").clicked() {
                // Run once, it is no longer one of the automatic ones.
                if let Some(id) = editor.editing
                    && let Some(backend) = &mut app.backend
                {
                    backend.send(ui.ctx(), UiAction::DeleteJob { id });
                }
                action = Some(UiAction::StartJob {
                    job: job.clone(),
                    freeze: None,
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
        app.jobs.editor = Some(editor);
    }
}

/// The scope the job's combinations are below, chosen from those there are
/// (only said while there are several).
fn scope_row(app: &PlexureApp, ui: &mut Ui, editor: &mut Editor) {
    if !app.several_scopes() {
        return;
    }
    let path = |id: Option<ScopeId>| {
        let found = id.and_then(|id| app.scope(id));
        found.map_or_else(|| "?".to_owned(), |s| s.path.clone())
    };
    ui.horizontal(|ui| {
        ui.label("Scope:");
        let combo = egui::ComboBox::from_id_salt("job scope")
            .selected_text(path(editor.scope))
            .show_ui(ui, |ui| {
                for (scope, _) in app.scope_tree() {
                    let on = editor.scope == Some(scope.id);
                    let entry = ui.selectable_label(on, &scope.path);
                    entry.widget_info(|| {
                        let what = format!("job in scope {}", scope.path);
                        egui::WidgetInfo::selected(egui::Role::Button, true, on, what)
                    });
                    if entry.clicked() {
                        editor.scope = Some(scope.id);
                    }
                }
            });
        combo.response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "scope of the job")
        });
        combo
            .response
            .on_hover_text("The combinations take the values of this scope, and of those above it");
    });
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
                if job::has_choices(graph, key, limits) {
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
        let choices = job::has_choices(graph, key, limits);
        let range = job::has_range(graph, key, limits);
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
