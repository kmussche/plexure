//! The "Database" panel: what the database of results of the file shown has (the
//! tables of `persist` nodes, also of other versions and scripts, those of
//! metadata, archived copies, recent values), with rows, size and use; and the way
//! to clean up: deleting tables of results which are not in use and archived
//! copies, archiving and migrating tables of metadata. It asks when it is shown
//! and after a change, not periodically.

use crate::clear_dialog::rows_text;
use crate::spinner::spinner;
use crate::{PlexureApp, icons};
use egui::{Context, Ui};
use plexure_core::UiQuery;
use plexure_core::database::{
    DatabaseQuery, DatabaseReply, Inventory, TableAction, TableChange, TableEntry, TableKind,
    Usage, size_text,
};

/// What the panel knows and is asked.
#[derive(Default)]
pub(crate) struct DatabaseView {
    /// The latest answer.
    inventory: Option<Result<Inventory, String>>,
    /// What the latest change did, or why it was not done.
    outcome: Option<Result<String, String>>,
    /// Whether an answer is awaited.
    asking: bool,
    /// Whether to ask again when it is shown: the graph changed.
    stale: bool,
    /// The frame it was last drawn in: if not in the one before, it was hidden.
    drawn: Option<u64>,
    /// The change the user is asked to confirm.
    confirming: Option<Confirming>,
}

struct Confirming {
    entry: TableEntry,
    action: TableAction,
}

impl DatabaseView {
    pub(crate) fn receive(&mut self, reply: DatabaseReply) {
        self.asking = false;
        self.inventory = Some(reply.inventory);
        if reply.outcome.is_some() {
            self.outcome = reply.outcome;
        }
    }

    /// The graph changed, so the use of tables may have.
    pub(crate) fn graph_changed(&mut self) {
        self.stale = true;
        self.confirming = None;
    }

    /// No answer will come.
    pub(crate) fn stop_waiting(&mut self) {
        self.asking = false;
        self.confirming = None;
    }

    fn ask(app: &mut PlexureApp, ctx: &Context, change: Option<TableChange>) {
        if let Some(backend) = &mut app.backend {
            app.database.asking = true;
            app.database.stale = false;
            if change.is_none() {
                app.database.outcome = None;
            }
            backend.ask(ctx, UiQuery::Database(DatabaseQuery { change }));
            ctx.request_repaint();
        }
    }
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    let frame = ui.ctx().cumulative_frame_nr();
    let shown_again = app.database.drawn.is_none_or(|drawn| drawn + 1 < frame);
    app.database.drawn = Some(frame);
    let view = &app.database;
    if !view.asking && (shown_again || view.stale || view.inventory.is_none()) {
        DatabaseView::ask(app, ui.ctx(), None);
    }
    let view = &app.database;
    let mut refresh = false;
    let mut chosen = None;
    ui.horizontal(|ui| {
        let button = ui.add_enabled(!view.asking, egui::Button::new(icons::RECOMPUTE).small());
        refresh = button.on_hover_text("Read the database again").clicked();
        if view.asking {
            spinner(ui);
        }
        if let Some(Ok(inventory)) = &view.inventory {
            let size = size_text(inventory.bytes);
            ui.label(format!("{} ({size})", inventory.path))
                .on_hover_text(match &inventory.data {
                    Some(data) => format!("The files of results are in {data}"),
                    None => "There is no data storage for files of results".to_owned(),
                });
        }
    });
    match &view.outcome {
        Some(Ok(said)) => {
            ui.label(said);
        }
        Some(Err(why)) => {
            ui.colored_label(ui.visuals().error_fg_color, why);
        }
        None => {}
    }
    match &view.inventory {
        None => {}
        Some(Err(why)) => {
            ui.colored_label(ui.visuals().error_fg_color, why);
        }
        Some(Ok(inventory)) if inventory.tables.is_empty() => {
            ui.weak("The database has no tables yet.");
        }
        Some(Ok(inventory)) => {
            if !inventory.may_change {
                ui.weak("This server does not let you change the database.");
            }
            chosen = tables(ui, inventory);
        }
    }
    if refresh {
        DatabaseView::ask(app, ui.ctx(), None);
    }
    if let Some((entry, action)) = chosen {
        app.database.confirming = Some(Confirming { entry, action });
    }
}

/// The tables, by kind; what the user chose to do to one.
fn tables(ui: &mut Ui, inventory: &Inventory) -> Option<(TableEntry, TableAction)> {
    let mut chosen = None;
    let mut kinds: Vec<TableKind> = inventory.tables.iter().map(|t| t.kind).collect();
    kinds.dedup();
    for kind in kinds {
        let of_kind: Vec<&TableEntry> =
            inventory.tables.iter().filter(|t| t.kind == kind).collect();
        let open = !matches!(kind, TableKind::Internal | TableKind::Other);
        let title = format!("{} ({})", kind.title(), of_kind.len());
        egui::CollapsingHeader::new(title)
            .id_salt(("database", kind))
            .default_open(open)
            .show(ui, |ui| {
                egui::Grid::new(("database-tables", kind))
                    .num_columns(7)
                    .striped(true)
                    .show(ui, |ui| {
                        let node = match kind {
                            TableKind::Metadata | TableKind::Drafts | TableKind::Archived => {
                                "Model"
                            }
                            _ => "Node",
                        };
                        for title in ["Table", node, "Version", "Rows", "Files", "Use", ""] {
                            ui.strong(title);
                        }
                        ui.end_row();
                        for entry in of_kind {
                            if let Some(action) = row(ui, entry, inventory.may_change) {
                                chosen = Some((entry.clone(), action));
                            }
                        }
                    });
            });
    }
    chosen
}

/// One table; what the user chose to do to it.
fn row(ui: &mut Ui, entry: &TableEntry, may_change: bool) -> Option<TableAction> {
    ui.label(&entry.name);
    ui.label(entry.node.as_deref().unwrap_or(""));
    ui.label(entry.version.as_deref().unwrap_or(""));
    ui.label(entry.rows.to_string());
    ui.label(entry.bytes.map(size_text).unwrap_or_default());
    let usage = ui.label(entry.usage.text());
    if entry.kind == TableKind::Results && entry.usage == Usage::Current {
        usage.on_hover_text("Clear the node in Outputs to delete its stored results");
    }
    let mut chosen = None;
    ui.horizontal(|ui| {
        for action in entry.actions() {
            let (text, hover) = match action {
                TableAction::Drop => (
                    format!("{} Delete", icons::CLEAR),
                    "Delete the table, with the files of its results",
                ),
                TableAction::Prune => (
                    format!("{} Outdated", icons::CLEAR),
                    "Delete the rows of other versions of the code, with their files",
                ),
                TableAction::Archive => (
                    "Archive".to_owned(),
                    "Put the records and drafts aside in tables of their own, which are kept",
                ),
                TableAction::Migrate => (
                    "Migrate".to_owned(),
                    "Make the records fit the fields the model has now",
                ),
            };
            let button = ui.add_enabled(may_change, egui::Button::new(text).small());
            button.widget_info(|| {
                let label = format!("{} {}", format!("{action:?}").to_lowercase(), entry.name);
                egui::WidgetInfo::labeled(egui::Role::Button, may_change, label)
            });
            if button.on_hover_text(hover).clicked() {
                chosen = Some(action);
            }
        }
    });
    ui.end_row();
    chosen
}

/// The window asking to confirm a change, while there is one to.
pub(crate) fn dialog(app: &mut PlexureApp, ctx: &Context) {
    let Some(confirming) = &mut app.database.confirming else {
        return;
    };
    let entry = &confirming.entry;
    let name = &entry.name;
    let (title, question, button) = match confirming.action {
        TableAction::Drop => {
            let mut question = format!(
                "Delete the table `{name}` with its {}",
                rows_text(entry.rows)
            );
            if let Some(bytes) = entry.bytes {
                question += &format!(" and {} of files", size_text(bytes));
            }
            question += "? This cannot be undone.";
            if entry.holds_records() {
                question += " It holds records users entered.";
            }
            ("Delete table", question, "Delete")
        }
        TableAction::Prune => (
            "Delete outdated rows",
            format!(
                "Delete the rows of other versions of the code from `{name}`, with their \
                 files? This cannot be undone."
            ),
            "Delete",
        ),
        TableAction::Archive => (
            "Archive table",
            format!(
                "Put the {} of `{name}` and its drafts aside? They are kept in tables of their \
                 own, and the model starts with none.",
                rows_text(entry.rows)
            ),
            "Archive",
        ),
        TableAction::Migrate => (
            "Migrate table",
            format!(
                "Make the records of `{name}` fit the fields the model has now? New fields get \
                 their defaults; those which are gone stay in the database."
            ),
            "Migrate",
        ),
    };
    let mut open = true;
    let mut answer = None;
    egui::Window::new(title)
        .id(egui::Id::unique("database-change"))
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .default_pos(ctx.content_rect().center() - egui::vec2(190.0, 60.0))
        .open(&mut open)
        .show(ctx, |ui| {
            ui.label(question);
            ui.horizontal(|ui| {
                if ui.button(button).clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
    let change = (answer == Some(true)).then(|| TableChange {
        action: confirming.action,
        table: confirming.entry.name.clone(),
    });
    if change.is_some() {
        DatabaseView::ask(app, ctx, change);
    }
    if answer.is_some() || !open {
        app.database.confirming = None;
        ctx.request_repaint();
    }
}
