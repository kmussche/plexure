//! The journal: the "Journal" panel lists the notes of the file, the newest
//! first, and "Add note" on a result makes one in a window. A note keeps its
//! node and the values upstream of it (see [`plexure_core::journal`]);
//! clicking one opens the node with those values ([`PlexureApp::open_note`]).
//! The panel asks for the notes when it is shown and with every change.

use crate::spinner::spinner;
use crate::{PlexureApp, help, icons};
use egui::{Context, Id, Key, Modifiers, RichText, ScrollArea, TextEdit, Ui};
use plexure_core::clock::date_time;
use plexure_core::journal::{JournalChange, JournalQuery, JournalReply, Note, upstream_parameters};
use plexure_core::{ContextId, NodeId, UiQuery};

/// What the panel and the window of a note know.
#[derive(Default)]
pub(crate) struct JournalView {
    /// The latest answer.
    notes: Option<Result<Vec<Note>, String>>,
    /// Why the latest change was not done, if no window says so.
    error: Option<String>,
    /// Whether an answer is awaited.
    asking: bool,
    /// The frame it was last drawn in: if not in the one before, it was hidden.
    drawn: Option<u64>,
    /// The note being written.
    editor: Option<Editor>,
    /// The note the user is asked to confirm the deletion of.
    deleting: Option<Note>,
}

/// The window a note is written in.
struct Editor {
    /// `id` 0 for a new note.
    note: Note,
    /// Whether the session was told to keep it: the window closes once it has.
    saving: bool,
    error: Option<String>,
    /// Whether the text is to take the focus.
    focus: bool,
}

impl JournalView {
    pub(crate) fn receive(&mut self, reply: JournalReply) {
        self.asking = false;
        self.notes = Some(reply.notes);
        let saving = self.editor.as_ref().is_some_and(|e| e.saving);
        match reply.changed {
            Some(Ok(())) => {
                self.error = None;
                if saving {
                    self.editor = None;
                }
            }
            Some(Err(why)) => match self.editor.as_mut().filter(|e| e.saving) {
                Some(editor) => {
                    editor.saving = false;
                    editor.error = Some(why);
                }
                None => self.error = Some(why),
            },
            None => {}
        }
    }

    /// Another file is shown: its notes are others.
    pub(crate) fn other_file(&mut self) {
        *self = Self::default();
    }

    /// No answer will come.
    pub(crate) fn stop_waiting(&mut self) {
        self.asking = false;
        self.deleting = None;
        if let Some(editor) = self.editor.as_mut().filter(|e| e.saving) {
            editor.saving = false;
            editor.error = Some("The session cannot be reached: it may not be saved.".into());
        }
    }

    fn ask(app: &mut PlexureApp, ctx: &Context, change: Option<JournalChange>) {
        if let Some(backend) = &mut app.backend {
            app.journal.asking = true;
            backend.ask(ctx, UiQuery::Journal(JournalQuery { change }));
            ctx.request_repaint();
        }
    }
}

impl PlexureApp {
    /// Opens the window of a new note on the result of node `id` as `context`
    /// has it (`None`: the main scope): it keeps the values the node has there
    /// now.
    pub(crate) fn add_note(&mut self, id: NodeId, context: Option<ContextId>) {
        let graph = &self.snapshot.graph;
        let Some(node) = graph.node(id) else {
            return;
        };
        let params = self.params_in(context);
        let values = (upstream_parameters(graph, id).into_iter())
            .map(|key| {
                let param = params.iter().find(|p| p.key == key);
                let usable = param.filter(|p| p.state.error.is_none() && !p.unused);
                let text = usable.and_then(|p| p.state.text.clone());
                (graph.parameter_identity(key), text)
            })
            .collect();
        let note = Note {
            id: 0,
            node: node.name.clone(),
            created_ms: 0,
            text: String::new(),
            values,
        };
        self.journal.editor = Some(Editor::of(note));
    }
}

impl Editor {
    fn of(note: Note) -> Self {
        Self {
            note,
            saving: false,
            error: None,
            focus: true,
        }
    }
}

/// `label=value` for each value a note keeps.
fn values_text(note: &Note) -> String {
    let each = note.values.iter().map(|((label, _), text)| match text {
        Some(text) => format!("{label}={text}"),
        None => format!("{label} unset"),
    });
    each.collect::<Vec<_>>().join(" · ")
}

/// What the user chose to do with a note.
enum Chosen {
    Open(Note),
    Edit(Note),
    Delete(Note),
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    let frame = ui.ctx().cumulative_frame_nr();
    let shown_again = app.journal.drawn.is_none_or(|drawn| drawn + 1 < frame);
    app.journal.drawn = Some(frame);
    if !app.journal.asking && (shown_again || app.journal.notes.is_none()) {
        JournalView::ask(app, ui.ctx(), None);
    }
    let connected = app.connected();
    let mut refresh = false;
    ui.horizontal(|ui| {
        let button = egui::Button::new(icons::RECOMPUTE).small();
        let button = ui.add_enabled(!app.journal.asking, button);
        button.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "Read the journal again")
        });
        refresh = button.on_hover_text("Read the journal again").clicked();
        if app.journal.asking {
            spinner(ui);
        }
    });
    if let Some(why) = &app.journal.error {
        ui.colored_label(ui.visuals().error_fg_color, why);
    }
    let mut chosen = None;
    match &app.journal.notes {
        None => {}
        Some(Err(why)) => {
            ui.colored_label(ui.visuals().error_fg_color, why);
        }
        Some(Ok(notes)) if notes.is_empty() => {
            ui.weak(format!(
                "No notes yet. Add one with {} on a result.",
                icons::NOTE
            ));
        }
        Some(Ok(notes)) => {
            ScrollArea::vertical()
                .id_salt("journal-scroll")
                .auto_shrink(false)
                .show(ui, |ui| {
                    for note in notes {
                        ui.push_id(note.id, |ui| {
                            ui.group(|ui| {
                                ui.set_width(ui.available_width());
                                let restored = note.restore(&app.snapshot.graph);
                                header(ui, note, &app.zone, restored.node, connected, &mut chosen);
                                if !note.values.is_empty() {
                                    ui.weak(values_text(note));
                                }
                                if !app.snapshot.graph.is_empty() && !restored.problems.is_empty() {
                                    let said = restored.problems.join("; ");
                                    ui.colored_label(
                                        ui.visuals().warn_fg_color,
                                        format!("Cannot restore: {said}"),
                                    );
                                }
                                help::markdown(ui, &mut app.docs.cache, &note.text);
                            });
                        });
                    }
                });
        }
    }
    if refresh {
        JournalView::ask(app, ui.ctx(), None);
    }
    match chosen {
        Some(Chosen::Open(note)) => app.open_note(ui.ctx(), &note),
        Some(Chosen::Edit(note)) => app.journal.editor = Some(Editor::of(note)),
        Some(Chosen::Delete(note)) => app.journal.deleting = Some(note),
        None => {}
    }
}

/// The first row of a note: the node, which opens it, when it was written, and
/// what changes it.
fn header(
    ui: &mut Ui,
    note: &Note,
    zone: &plexure_core::TimeZone,
    node: Option<NodeId>,
    connected: bool,
    chosen: &mut Option<Chosen>,
) {
    let when = date_time(note.created_ms, zone);
    ui.horizontal(|ui| {
        let title = RichText::new(&note.node).strong();
        let open = ui.add_enabled(node.is_some(), egui::Button::new(title));
        let name = format!("open note of {} of {when}", note.node);
        open.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, node.is_some(), name.clone())
        });
        let open = open
            .on_hover_text("Open the node with the values the note was written with")
            .on_disabled_hover_text("The node is not there any more");
        if open.clicked() {
            *chosen = Some(Chosen::Open(note.clone()));
        }
        ui.weak(&when);
        let button = |ui: &mut Ui, icon: &str, what: &str| {
            let button = ui.add_enabled(connected, egui::Button::new(icon).small());
            let name = format!("{what} of {} of {when}", note.node);
            button.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, connected, name.clone())
            });
            button.on_hover_text(what).clicked()
        };
        if button(ui, icons::RENAME, "Edit note") {
            *chosen = Some(Chosen::Edit(note.clone()));
        }
        if button(ui, icons::CLEAR, "Delete note") {
            *chosen = Some(Chosen::Delete(note.clone()));
        }
    });
}

/// The window a note is written in, and the question before one is deleted.
pub(crate) fn dialogs(app: &mut PlexureApp, ctx: &Context) {
    editor(app, ctx);
    delete_dialog(app, ctx);
}

fn editor(app: &mut PlexureApp, ctx: &Context) {
    let connected = app.connected();
    let Some(editor) = &mut app.journal.editor else {
        return;
    };
    let title = match editor.note.id {
        0 => "Add note",
        _ => "Edit note",
    };
    let mut open = true;
    let mut save = false;
    let mut cancel = false;
    egui::Window::new(title)
        .id(Id::unique("journal-editor"))
        .open(&mut open)
        .collapsible(false)
        .default_size([460.0, 320.0])
        .show(ctx, |ui| {
            ui.label(RichText::new(&editor.note.node).strong());
            if !editor.note.values.is_empty() {
                ui.weak(values_text(&editor.note));
            }
            let ready = connected && !editor.saving && !editor.note.text.trim().is_empty();
            let id = Id::unique("journal-text");
            if ready && ui.memory(|m| m.has_focus(id)) {
                save = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
            }
            let field = TextEdit::multiline(&mut editor.note.text)
                .id(id)
                .hint_text("A note, in Markdown")
                .desired_rows(10)
                .desired_width(f32::INFINITY);
            let response = ui.add(field);
            ui.ctx()
                .accesskit_node_builder(id, |node| node.set_label("Text of the note"));
            if std::mem::take(&mut editor.focus) {
                response.request_focus();
            }
            if let Some(why) = &editor.error {
                ui.colored_label(ui.visuals().error_fg_color, why);
            }
            ui.horizontal(|ui| {
                let button = ui.add_enabled(ready, egui::Button::new("Save"));
                save |= button.on_hover_text("Ctrl+Enter").clicked();
                cancel = ui.button("Cancel").clicked();
                if editor.saving {
                    spinner(ui);
                }
            });
        });
    if save {
        editor.saving = true;
        editor.error = None;
        let note = editor.note.clone();
        let change = match note.id {
            0 => JournalChange::Add(note),
            id => JournalChange::Edit {
                id,
                text: note.text,
            },
        };
        JournalView::ask(app, ctx, Some(change));
    } else if cancel || !open {
        app.journal.editor = None;
        ctx.request_repaint();
    }
}

fn delete_dialog(app: &mut PlexureApp, ctx: &Context) {
    let Some(note) = &app.journal.deleting else {
        return;
    };
    let question = format!(
        "Delete the note on `{}` of {}? This cannot be undone.",
        note.node,
        date_time(note.created_ms, &app.zone)
    );
    let id = note.id;
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Delete note")
        .id(Id::unique("journal-delete"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(320.0)
        .show(ctx, |ui| {
            ui.label(question);
            ui.horizontal(|ui| {
                if ui.button("Delete").clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
    if answer.is_some() || !open {
        app.journal.deleting = None;
        ctx.request_repaint();
    }
    if answer == Some(true) {
        JournalView::ask(app, ctx, Some(JournalChange::Delete { id }));
    }
}
