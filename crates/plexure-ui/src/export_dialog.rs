//! The window which writes the image, plot or table of a tab to a file, once
//! ("Export…") or whenever it changes ("Add exporter…"). Either is a job of one
//! combination, which fixes the values the tab shows (see
//! `plexure_core::job::freeze`).

use crate::dock::Tab;
use crate::export_fields::{first_file, placeholder_buttons, preview};
use crate::file_picker::{FilePicker, Purpose};
use crate::jobs_view::{BaseOf, base_of, base_row, pending_rows};
use crate::{PlexureApp, image_view, tab_values};
use egui::{Context, RichText};
use plexure_core::job::{self, Export, Job, ResolvedJob};
use plexure_core::{
    ContextId, Graph, JobId, NodeId, PLOT_SIZES, PlotBackend, PlotRender, PlotResolution,
    ROOT_CONTEXT, RenderSize, UiAction, ViewKind,
};
use std::collections::BTreeSet;

/// How large the pictures of a fixed size are drawn, in percent of the dpi of the
/// figure, as the tabs do.
const FIXED_DPI_PERCENT: u32 = 200;

/// What the window has: the tab it is for and what is being entered.
#[derive(Debug)]
pub(crate) struct ExportDialog {
    graph_version: u64,
    node: String,
    /// The scope the tab shows, which the job is below: not the tab
    /// itself, which is closed at will; `None` is the main scope.
    scope: Option<plexure_core::ScopeId>,
    /// What the exporter is called in the Jobs panel: the title of the tab.
    title: String,
    /// The context of the app whose values are fixed; `None` is the root.
    context: Option<ContextId>,
    /// "Add exporter…", saved with the file, else once.
    exporter: bool,
    /// The template of the path; empty is the default pattern.
    path: String,
    /// What the path is relative to: the root if `None`.
    base: Option<String>,
    /// Once the job was sent: the jobs there were, to tell the one made.
    sent: Option<Sent>,
    /// A plot, which may be drawn at a size.
    plot: bool,
    /// A table, written in the formats of those.
    table: bool,
    fixed_size: bool,
    width: u32,
    height: u32,
    /// The `confirm` nodes the user included.
    confirmed: BTreeSet<String>,
}

/// What the window remembers of the job it started.
#[derive(Debug)]
struct Sent {
    /// The jobs of the session before, by id.
    before: BTreeSet<JobId>,
    /// The revision of the snapshot the job was sent after.
    revision: u64,
}

impl ExportDialog {
    /// The plot's size as the job asks for it.
    fn render(&self) -> Option<PlotRender> {
        (self.plot && self.fixed_size).then_some(PlotRender {
            backend: PlotBackend::Agg,
            size: Some(RenderSize {
                width: self.width,
                height: self.height,
                dpi_percent: FIXED_DPI_PERCENT,
            }),
        })
    }

    /// The job it makes: one combination with the values of the tab, as far as
    /// the graph the UI has tells (the session works it out exactly).
    fn job(&self, graph: &Graph, params: &[plexure_core::Param]) -> Job {
        let targets = vec![self.node.clone()];
        let wide = graph.all_branches();
        let axes = job::freeze_axes(&wide, params, &targets, true).unwrap_or_default();
        Job {
            name: self.title.clone(),
            targets,
            confirmed: self.confirmed.iter().cloned().collect(),
            axes,
            automatic: self.exporter,
            exports: vec![Export {
                node: self.node.clone(),
                path: self.path.trim().to_owned(),
                plot: self.render(),
            }],
            base: self.base.clone(),
            scope: self.scope,
            ..Job::default()
        }
    }
}

impl PlexureApp {
    /// Whether the tab shows an image, plot or table which can be written to a
    /// file: the result of a node itself, not something inside it.
    pub(crate) fn exportable(&self, tab: &Tab) -> bool {
        let view = match tab {
            Tab::Image(_) => [ViewKind::Image, ViewKind::Plot],
            Tab::Table(target) if target.path.is_empty() => [ViewKind::Table; 2],
            _ => return false,
        };
        let Some(node) = tab_values::tab_node(tab) else {
            return false;
        };
        let nodes = self.snapshot.graph.nodes().iter();
        nodes
            .filter(|n| n.name == node)
            .any(|n| n.view.as_ref().is_some_and(|v| view.contains(v)))
    }

    /// Opens the window for what `tab` shows.
    pub(crate) fn open_export(&mut self, tab: &Tab, exporter: bool) {
        if !self.exportable(tab) {
            return;
        }
        let Some(node) = tab_values::tab_node(tab).map(str::to_owned) else {
            return;
        };
        let found = self.snapshot.graph.nodes().iter().find(|n| n.name == node);
        let plot = found.is_some_and(|n| n.view == Some(ViewKind::Plot));
        // As the tab draws plots, unless that follows its size.
        let settings = match tab {
            Tab::Image(target) => self
                .images
                .get(target)
                .and_then(|v| v.plot)
                .unwrap_or_else(|| image_view::default_settings(self, &node)),
            _ => Default::default(),
        };
        let fixed = settings.backend == PlotBackend::Agg
            && settings.resolution == PlotResolution::Fixed;
        let context = self.fixed(tab).and_then(|f| f.context());
        let main = self.main_scope().map(|s| s.id);
        let scope = self
            .fixed(tab)
            .and_then(|f| self.scope_of(f))
            .filter(|scope| Some(*scope) != main);
        self.export_dialog = Some(ExportDialog {
            graph_version: self.snapshot.graph_version,
            title: tab_values::short_title(self, tab).unwrap_or_else(|| node.clone()),
            path: String::new(),
            base: None,
            sent: None,
            node,
            context,
            scope,
            exporter,
            plot,
            table: matches!(tab, Tab::Table(_)),
            fixed_size: fixed,
            width: settings.width,
            height: settings.height,
            confirmed: BTreeSet::new(),
        });
    }
}

/// The folder the user picked for the base directory: relative to the root if it
/// is below it.
pub(crate) fn base_chosen(app: &mut PlexureApp, folder: &str) {
    let base = base_of(app.snapshot.root.as_deref(), folder);
    if let Some(dialog) = &mut app.export_dialog {
        dialog.base = base;
    }
}

pub(crate) fn show(app: &mut PlexureApp, ctx: &Context) {
    let Some(mut dialog) = app.export_dialog.take() else {
        return;
    };
    if dialog.graph_version != app.snapshot.graph_version {
        return;
    }
    let graph = app.snapshot.graph.clone();
    let params = app.params_in(dialog.context).to_vec();
    let node = graph.nodes().iter().find(|n| n.name == dialog.node);
    let Some(node) = node.map(|n| n.id) else {
        return;
    };
    let job = dialog.job(&graph, &params);
    let resolved = job.resolve(&graph, &params);
    let mut open = true;
    let mut send = None;
    let mut action = None;
    let mut finish = false;
    let title = if dialog.exporter {
        format!("Add exporter for {}", dialog.node)
    } else {
        format!("Export {}", dialog.node)
    };
    egui::Window::new(title)
        .collapsible(false)
        .default_width(440.0)
        .default_pos(ctx.content_rect().center() - egui::vec2(220.0, 160.0))
        .open(&mut open)
        .show(ctx, |ui| {
            if let Some(sent) = &dialog.sent {
                let (found, finished) = started(app, sent, &dialog.node, ui, &mut action);
                if !found || finished || ui.button("Close").clicked() {
                    finish = true;
                }
                return;
            }
            body(app, ui, &mut dialog, &graph, node, &resolved, &job, &params);
            let ready = resolved.is_ok() && app.connected();
            ui.horizontal(|ui| {
                let (text, label, hint) = if dialog.exporter {
                    (
                        "Add exporter",
                        "add exporter",
                        "Write it again whenever it changes, with the values it has now",
                    )
                } else {
                    ("Export", "export", "Write it once, with the values it has now")
                };
                let button = ui.add_enabled(ready, egui::Button::new(text));
                button.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, ready, label)
                });
                if button.on_hover_text(hint).clicked() {
                    send = Some(job.clone());
                }
            });
        });
    if finish {
        open = false;
    }
    if let (Some(action), Some(backend)) = (action, &mut app.backend) {
        backend.send(ctx, action);
    }
    if let Some(job) = send {
        let freeze = Some(dialog.context.unwrap_or(ROOT_CONTEXT));
        let action = if dialog.exporter {
            UiAction::SaveJob { job, freeze }
        } else {
            UiAction::StartJob { job, freeze }
        };
        if let Some(backend) = &mut app.backend {
            backend.send(ctx, action);
        }
        // Where it can be watched.
        app.requests
            .push(crate::Request::new(crate::dock::Tab::Jobs, false));
        // The window goes on with the job, for the files which wait for the user.
        dialog.sent = Some(Sent {
            before: app.snapshot.jobs.iter().map(|s| s.job.id).collect(),
            revision: app.snapshot.revision,
        });
    }
    if open {
        app.export_dialog = Some(dialog);
    }
    ctx.request_repaint();
}

/// What the window says once the job is sent: how it stands, and the files
/// which wait for the user. Whether the job is there, and whether it is
/// finished with nothing waiting.
fn started(
    app: &PlexureApp,
    sent: &Sent,
    node: &str,
    ui: &mut egui::Ui,
    action: &mut Option<UiAction>,
) -> (bool, bool) {
    let found = app.snapshot.jobs.iter().find(|status| {
        !sent.before.contains(&status.job.id) && status.job.exports.iter().any(|e| e.node == node)
    });
    let Some(status) = found else {
        // Refused, if the session has answered.
        let answered = app.snapshot.revision > sent.revision;
        ui.label(format!("Exporting {node}…"));
        return (!answered, false);
    };
    let state = if status.finished() { "done" } else { "writing" };
    ui.label(format!("{node}: {state}"));
    for export in &status.exports {
        ui.weak(format!(
            "{}: {} written, {} unchanged, {} failed",
            export.path, export.written, export.unchanged, export.failed
        ));
    }
    let warning = ui.visuals().error_fg_color;
    for failure in &status.export_failures {
        ui.label(RichText::new(format!("{}: {}", failure.values, failure.message)).color(warning));
    }
    *action = pending_rows(app, ui, status.job.id, &status.pending);
    let quiet = status.pending.is_empty() && status.export_failures.is_empty();
    (true, status.finished() && quiet)
}

/// What the window says and asks.
#[allow(clippy::too_many_arguments)]
fn body(
    app: &mut PlexureApp,
    ui: &mut egui::Ui,
    dialog: &mut ExportDialog,
    graph: &Graph,
    node: NodeId,
    resolved: &Result<ResolvedJob, Vec<String>>,
    job: &Job,
    params: &[plexure_core::Param],
) {
    let what = match (dialog.table, dialog.plot) {
        (true, _) => "table",
        (_, true) => "plot",
        _ => "image",
    };
    ui.label(format!(
        "Writes the {what} of {} with the values this tab shows now, which stay as they are.",
        dialog.node
    ));
    let mut base = dialog.base.take();
    base_row(app, ui, &mut base, BaseOf::Export);
    dialog.base = base;
    let default = job.default_pattern(graph, params, &dialog.node);
    let field_id = ui.scope_id().with("export path field");
    ui.horizontal(|ui| {
        ui.label("File:");
        let edit = egui::TextEdit::singleline(&mut dialog.path)
            .id(field_id)
            .hint_text(default)
            .desired_width(240.0);
        let field = ui.add(edit);
        field.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "path of the export")
        });
        let formats = if dialog.table {
            ".csv, .tsv, .parquet, .arrow, .json, .ndjson or .xlsx"
        } else {
            ".png, .tif or .svg for plots"
        };
        field.on_hover_text(format!(
            "Relative to the base directory, with folders if you like; {formats}. Empty: \
             the pattern shown"
        ));
        let browse = ui.button("Browse…");
        browse.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "browse for the file")
        });
        if browse
            .on_hover_text("Choose the folder and the name of the file")
            .clicked()
        {
            browse_file(app, dialog);
        }
    });
    let labels = job.labels(graph, params);
    placeholder_buttons(ui, field_id, &mut dialog.path, &labels);
    if dialog.plot {
        ui.horizontal(|ui| {
            ui.radio_value(&mut dialog.fixed_size, false, "Figure's own size");
            ui.radio_value(&mut dialog.fixed_size, true, "Fixed size");
            if dialog.fixed_size {
                let sizes = PLOT_SIZES;
                ui.add(egui::DragValue::new(&mut dialog.width).range(sizes.clone()))
                    .on_hover_text("Width in pixels");
                ui.label("×");
                ui.add(egui::DragValue::new(&mut dialog.height).range(sizes))
                    .on_hover_text("Height in pixels");
            }
        });
    }
    let confirm = job::confirm_nodes(graph, &[node]);
    if !confirm.is_empty() {
        ui.label("Nodes to be confirmed, which it runs:");
        ui.horizontal_wrapped(|ui| {
            for id in confirm {
                let name = graph.nodes()[id.0].name.clone();
                let mut included = dialog.confirmed.contains(&name);
                let response = ui.checkbox(&mut included, &name);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::CheckBox,
                        true,
                        included,
                        format!("include {name}"),
                    )
                });
                if response.changed() {
                    if included {
                        dialog.confirmed.insert(name);
                    } else {
                        dialog.confirmed.remove(&name);
                    }
                }
            }
        });
    }
    let problem = job.export_problems(graph, params).into_iter().next().flatten();
    match resolved {
        Ok(resolved) => {
            let file = first_file(app, graph, job, resolved, 0);
            preview(ui, file.as_deref(), problem.as_deref());
            for warning in &resolved.warnings {
                ui.label(RichText::new(warning).color(ui.visuals().warn_fg_color));
            }
        }
        Err(problems) => {
            let color = ui.visuals().error_fg_color;
            preview(ui, None, problem.as_deref());
            for other in problems.iter().filter(|p| Some(*p) != problem.as_ref()) {
                ui.label(RichText::new(other).color(color));
            }
        }
    }
}

/// Opens the picker for the file of the export, in save mode, in the base
/// directory.
fn browse_file(app: &mut PlexureApp, dialog: &ExportDialog) {
    let root = app.snapshot.root.clone().unwrap_or_default();
    let start = plexure_core::job::full_path(&root, dialog.base.as_deref(), "");
    let extensions: &[&str] = if dialog.table {
        &[
            ".csv", ".tsv", ".parquet", ".arrow", ".json", ".ndjson", ".xlsx",
        ]
    } else if dialog.plot {
        &[".png", ".tif", ".svg"]
    } else {
        &[".png", ".tif"]
    };
    let mut picker = FilePicker::for_saving(
        Purpose::ExportFile,
        "Choose the file",
        &start,
        extensions,
    );
    picker.graph_version = Some(app.snapshot.graph_version);
    app.file_picker = Some(picker);
}

/// The file the user picked: its folder is the base directory and its name the
/// pattern, which stays relative to the base.
pub(crate) fn file_chosen(app: &mut PlexureApp, folder: &str, name: &str) {
    let base = base_of(app.snapshot.root.as_deref(), folder);
    if let Some(dialog) = &mut app.export_dialog {
        dialog.base = base;
        dialog.path = name.to_owned();
    }
}
