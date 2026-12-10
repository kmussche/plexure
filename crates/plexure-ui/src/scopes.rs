//! Scopes in the UI: the tree of the session, the scope the inputs show, and
//! tabs as leaves below a scope.
//!
//! The scopes are the session's (see "Scopes" in the specification): every UI of
//! it sees the same ones, in [`plexure_core::Snapshot::scopes`], and what is done
//! to them is told the session with actions ([`UiAction::CreateScope`] and the
//! like), so that nothing of them is kept here but which one the inputs show
//! ([`Scopes::selected`], kept with the file) and the one just asked for.
//!
//! A tab with a result is a leaf scope, a context of the session below the scope
//! it was opened from ([`crate::tab_values`]); it stays there whatever is
//! selected later, until the user moves it ("Move to scope…" in its menu).
//!
//! A scope is addressed as the session has the client name it: the main scope
//! (`/Default` unless the user changed that) is [`ROOT_CONTEXT`], as it is of
//! everything which says "the inputs"; any other by the id of its context.

use crate::PlexureApp;
use crate::dock::Tab;
use crate::icons;
use crate::tab_values::{Fixed, FixedValues};
use crate::value_view::Target;
use egui::containers::menu::{MenuButton, MenuConfig, SubMenuButton};
use egui::{PopupCloseBehavior, RichText, Ui};
use plexure_core::{ContextId, ParamKey, ROOT_CONTEXT, ScopeSnapshot, UiAction};
use serde::{Deserialize, Serialize};

pub(crate) use plexure_core::ScopeId;

/// How long a scope the user just made is waited for, in seconds, to be shown
/// when it is there.
const AWAIT_SECONDS: f64 = 10.0;

/// What the UI keeps of scopes, which the session owns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Scopes {
    /// The scope the inputs show, outputs and new tabs are of; `None` is the
    /// main scope. One which is not there (any more) is that as well.
    pub selected: Option<ScopeId>,
    /// A scope just asked for, by its parent and name, and until when (in
    /// seconds of the clock of the UI): the inputs show it once it is there.
    #[serde(skip)]
    pub awaited: Option<(Option<ScopeId>, String, f64)>,
}

/// The colour of a scope's tabs: a hue from its id, spread around the colour
/// circle by the golden angle, so that it is stable and scopes next to each
/// other differ.
pub(crate) fn color(id: ScopeId) -> egui::Color32 {
    let hue = (f64::from(id) * 0.618_033_988_75).fract() as f32;
    egui::ecolor::Hsva::new(hue, 0.55, 0.85, 1.0).into()
}

/// How a scope is addressed in actions: the main scope is the root.
pub(crate) fn address(scope: &ScopeSnapshot) -> ContextId {
    match scope.main {
        true => ROOT_CONTEXT,
        false => scope.context,
    }
}

/// Where the value of a parameter in a scope comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// The scope sets it.
    Here,
    /// A scope above it does, with this name.
    Above(String),
    /// None does: the default of the parameter, or what its node returned.
    Default,
}

impl PlexureApp {
    /// The scopes there are, each after its parent, with how deep they are.
    pub(crate) fn scope_tree(&self) -> Vec<(&ScopeSnapshot, usize)> {
        let depth = |s: &ScopeSnapshot| s.path.matches('/').count().saturating_sub(1);
        self.snapshot.scopes.iter().map(|s| (s, depth(s))).collect()
    }

    pub(crate) fn scope(&self, id: ScopeId) -> Option<&ScopeSnapshot> {
        self.snapshot.scopes.iter().find(|s| s.id == id)
    }

    /// The scope the session computes everything not on demand in.
    pub(crate) fn main_scope(&self) -> Option<&ScopeSnapshot> {
        self.snapshot.scopes.iter().find(|s| s.main)
    }

    /// The scope the inputs show: the one chosen, else the main one, else the
    /// first (the user may have deleted the main one).
    pub(crate) fn selected_scope(&self) -> Option<&ScopeSnapshot> {
        let chosen = self.scopes.selected.and_then(|id| self.scope(id));
        chosen
            .or_else(|| self.main_scope())
            .or_else(|| self.snapshot.scopes.first())
    }

    /// The name of a scope, as the tabs say it.
    pub(crate) fn scope_name(&self, id: Option<ScopeId>) -> String {
        match id.and_then(|id| self.scope(id)) {
            Some(scope) => scope.name.clone(),
            None => "?".to_owned(),
        }
    }

    /// The titles of the jobs which use scope `id`: those with it, and those
    /// with none while it is the main scope.
    pub(crate) fn jobs_in(&self, id: ScopeId) -> Vec<String> {
        let main = self.main_scope().map(|s| s.id);
        let uses = |s: &&plexure_core::JobStatus| s.job.scope.or(main) == Some(id);
        let jobs = self.snapshot.jobs.iter().filter(uses);
        jobs.map(|s| s.job.title()).collect()
    }

    /// Whether there are several scopes, so that tabs say theirs.
    pub(crate) fn several_scopes(&self) -> bool {
        self.snapshot.scopes.len() > 1
    }

    /// The context the inputs and outputs show, `None` for the main scope
    /// (which the fields of the snapshot are).
    pub(crate) fn panel_context(&self) -> Option<ContextId> {
        self.selected_scope().filter(|s| !s.main).map(|s| s.context)
    }

    /// What actions of the inputs and outputs name as their context.
    pub(crate) fn panel_address(&self) -> ContextId {
        self.selected_scope().map_or(ROOT_CONTEXT, address)
    }

    /// The context what a plot in a tab of `scope` sets is of: the scope, so
    /// that it acts on more than the one tab.
    pub(crate) fn setter_context(&self, scope: Option<ScopeId>) -> ContextId {
        let scope = scope.and_then(|id| self.scope(id));
        scope.map_or(ROOT_CONTEXT, address)
    }

    /// Shows scope `id` in the inputs.
    pub(crate) fn select_scope(&mut self, id: ScopeId) {
        if self.selected_scope().map(|s| s.id) != Some(id) {
            // What was being typed was for the other.
            self.drafts.clear();
        }
        self.scopes.selected = Some(id);
    }

    /// Where the value of parameter `key` in scope `scope` comes from.
    pub(crate) fn source_of(&self, scope: &ScopeSnapshot, key: ParamKey) -> Source {
        let mut at = Some(scope);
        // Not forever, if the session were to say a scope is its own parent.
        for _ in 0..=self.snapshot.scopes.len() {
            let Some(here) = at else {
                break;
            };
            if here.values.iter().any(|(k, _)| *k == key) {
                return match here.id == scope.id {
                    true => Source::Here,
                    false => Source::Above(here.name.clone()),
                };
            }
            at = here.parent.and_then(|id| self.scope(id));
        }
        Source::Default
    }

    /// Shows a scope which was asked for as soon as it is there.
    pub(crate) fn show_awaited_scope(&mut self, now: f64) {
        let Some((parent, name, until)) = self.scopes.awaited.clone() else {
            return;
        };
        let found = self
            .snapshot
            .scopes
            .iter()
            .find(|s| s.parent == parent && s.name == name)
            .map(|s| s.id);
        match found {
            Some(id) => {
                self.select_scope(id);
                self.scopes.awaited = None;
            }
            None if now > until => self.scopes.awaited = None,
            None => {}
        }
    }

    /// Sends an action about scopes.
    fn send_scope_action(&mut self, ctx: &egui::Context, action: UiAction) {
        if self.offline {
            return;
        }
        if let Some(backend) = &mut self.backend {
            backend.send(ctx, action);
        }
        ctx.request_repaint();
    }

    /// Asks the session for a scope named `name` below `parent`, to be shown.
    fn create_scope(&mut self, ctx: &egui::Context, parent: Option<ScopeId>, name: String) {
        let until = ctx.input(|i| i.time) + AWAIT_SECONDS;
        self.scopes.awaited = Some((parent, name.clone(), until));
        self.send_scope_action(ctx, UiAction::CreateScope { parent, name });
    }

    /// Asks the session to delete a scope; what was below it moves up, and the
    /// inputs show the scope above it.
    fn delete_scope(&mut self, ctx: &egui::Context, id: ScopeId) {
        let parent = self.scope(id).and_then(|s| s.parent);
        if self.scopes.selected == Some(id) || self.selected_scope().map(|s| s.id) == Some(id) {
            self.scopes.selected = parent;
        }
        self.send_scope_action(ctx, UiAction::DeleteScope { id });
    }

    /// Whether a scope can be named `name` below `parent`, except `except`: why
    /// not, if it cannot.
    fn name_problem(
        &self,
        parent: Option<ScopeId>,
        name: &str,
        except: Option<ScopeId>,
    ) -> Option<String> {
        if name.trim().is_empty() {
            return Some("A scope has a name".to_owned());
        }
        if name.contains('/') {
            return Some("A name of a scope has no `/`".to_owned());
        }
        let name = name.trim();
        let taken = self
            .snapshot
            .scopes
            .iter()
            .any(|s| s.parent == parent && s.name == name && Some(s.id) != except);
        taken.then(|| format!("There is a scope {name} already"))
    }

    /// A name for a new scope below `parent` which none of its children has,
    /// `scope N`.
    fn free_name(&self, parent: Option<ScopeId>) -> String {
        let mut n = self.snapshot.scopes.len() + 1;
        while self.name_problem(parent, &format!("scope {n}"), None).is_some() {
            n += 1;
        }
        format!("scope {n}")
    }

    /// Sets the scope a tab is in (and so makes the session move its context).
    pub(crate) fn move_tab_to(&mut self, tab: &Tab, scope: ScopeId) {
        if let Some(fixed) = self.fixed_mut(tab) {
            fixed.scope = Some(scope);
        }
    }

    /// The tab of what `tab` shows in the scope the inputs show: the first one
    /// opened there, else a closed one of that, else a new one; with the [`Fixed`] it is to start with (it is only used if the
    /// tab is not open).
    pub(crate) fn in_scope(&self, tab: Tab) -> (Tab, Option<Fixed>) {
        let scope = self.selected_scope().map(|s| s.id);
        let same = |a: &Target, b: &Target| {
            (&a.node, &a.path, &a.label, a.stored) == (&b.node, &b.path, &b.label, b.stored)
        };
        // Instance, whether open, and the scope of the views of that thing.
        let taken: Vec<(u32, bool, Option<ScopeId>)> = match &tab {
            Tab::Table(target) => (self.tables.iter())
                .filter(|(t, _)| same(t, target))
                .map(|(t, v)| (t.instance, v.open, v.fixed.scope))
                .collect(),
            Tab::Image(target) => (self.images.iter())
                .filter(|(t, _)| same(t, target))
                .map(|(t, v)| (t.instance, v.open, v.fixed.scope))
                .collect(),
            Tab::Value((node, _)) => (self.trees.iter())
                .filter(|((n, _), _)| n == node)
                .map(|((_, i), v)| (*i, v.open, v.fixed.scope))
                .collect(),
            _ => return (tab, None),
        };
        let open_here = taken
            .iter()
            .filter(|(_, open, s)| *open && *s == scope)
            .map(|(i, ..)| *i)
            .min();
        let closed = taken
            .iter()
            .filter(|(_, open, ..)| !*open)
            .map(|(i, ..)| *i)
            .min();
        let instance = open_here.or(closed).unwrap_or_else(|| {
            match taken.iter().any(|(i, ..)| *i == 0) {
                false => 0,
                true => taken.iter().map(|(i, ..)| *i).max().unwrap_or(0) + 1,
            }
        });
        let tab = match tab {
            Tab::Table(target) => Tab::Table(Target { instance, ..target }),
            Tab::Image(target) => Tab::Image(Target { instance, ..target }),
            Tab::Value((node, _)) => Tab::Value((node, instance)),
            other => other,
        };
        let fixed = Fixed::with(FixedValues::new(), scope);
        (tab, Some(fixed))
    }
}

/// The menu of scopes in the heading of the inputs: which one they show, a new
/// one below it, its name, moving it, deleting it.
pub(crate) fn menu(app: &mut PlexureApp, ui: &mut Ui) {
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let button = egui::Button::new(format!("{} Scopes", icons::SCOPE)).small();
    let (response, open) = MenuButton::from_button(button)
        .config(config)
        .ui(ui, |ui| menu_entries(app, ui));
    if open.is_none() {
        // A name being entered goes with the menu.
        ui.data_mut(|d| {
            d.remove::<Naming>(naming_id());
            d.remove::<String>(rename_id());
        });
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "scopes"));
    response.on_hover_text(
        "Scopes: named sets of parameter values in a tree, each taking the values it does \
         not set from the scope above it. Tabs are below the scope they were opened from",
    );
}

/// The name of a scope to be made, while the menu asks for it.
#[derive(Clone, Default)]
struct Naming {
    name: String,
    /// Whether the field is yet to take the focus.
    focus: bool,
}

fn naming_id() -> egui::Id {
    egui::Id::unique("new scope name")
}

fn rename_id() -> egui::Id {
    egui::Id::unique("scope name being changed")
}

fn menu_entries(app: &mut PlexureApp, ui: &mut Ui) {
    let current = app.selected_scope().map(|s| s.id);
    let mut switch = None;
    let entries: Vec<(ScopeId, String, String, usize)> = (app.scope_tree().into_iter())
        .map(|(s, depth)| (s.id, s.name.clone(), s.path.clone(), depth))
        .collect();
    if entries.is_empty() {
        ui.weak("No scopes");
    }
    for (id, name, path, depth) in entries {
        ui.horizontal(|ui| {
            ui.add_space(12.0 * depth as f32);
            let on = current == Some(id);
            let entry = ui.selectable_label(on, &name);
            entry.widget_info(|| {
                let what = format!("switch to {path}");
                egui::WidgetInfo::selected(egui::Role::Button, true, on, what)
            });
            if entry.clicked() {
                switch = Some(id);
            }
        });
    }
    ui.separator();
    let naming: Option<Naming> = ui.data(|d| d.get_temp(naming_id()));
    if let Some(naming) = naming {
        if let Some(name) = new_scope_entry(app, ui, naming, current) {
            app.create_scope(ui.ctx(), current, name);
            ui.close();
        }
    } else {
        let new = ui.button(format!(
            "+ New scope below {}",
            app.scope_name(current)
        ));
        new.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "new scope"));
        let hint = "A scope below the one shown: it takes all values from there, until \
                    you set some in it";
        if new.on_hover_text(hint).clicked() {
            let naming = Naming {
                name: String::new(),
                focus: true,
            };
            ui.data_mut(|d| d.insert_temp(naming_id(), naming));
        }
        if let Some(id) = current {
            rename_entry(app, ui, id);
            move_entry(app, ui, id);
            let used = app.jobs_in(id);
            let button = egui::Button::new(format!("{} Delete scope", icons::CLEAR));
            let delete = ui.add_enabled(used.is_empty(), button);
            delete.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, used.is_empty(), "delete scope")
            });
            let hint = if used.is_empty() {
                "Delete this scope: the scopes below it, and tabs opened from it, \
                 move to the scope above it"
                    .to_owned()
            } else {
                format!(
                    "Jobs use this scope: {}. Delete them or give them another scope first",
                    used.join(", ")
                )
            };
            if delete.on_hover_text(hint).clicked() {
                app.delete_scope(ui.ctx(), id);
                ui.close();
            }
        }
    }
    if let Some(id) = switch {
        app.select_scope(id);
        ui.data_mut(|d| d.remove::<Naming>(naming_id()));
        ui.close();
        ui.ctx().request_repaint();
    }
}

/// The field with the name of scope `id`, which renames it when left.
fn rename_entry(app: &mut PlexureApp, ui: &mut Ui, id: ScopeId) {
    let Some(scope) = app.scope(id) else {
        return;
    };
    let (parent, name) = (scope.parent, scope.name.clone());
    let mut text: String = ui
        .data(|d| d.get_temp(rename_id()))
        .unwrap_or_else(|| name.clone());
    let mut done = false;
    ui.horizontal(|ui| {
        ui.label("Name");
        let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(140.0));
        field.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "name of scope")
        });
        done = field.lost_focus();
    });
    let changed = text != name;
    let problem = changed
        .then(|| app.name_problem(parent, &text, Some(id)))
        .flatten();
    if let Some(problem) = &problem {
        ui.weak(problem);
    }
    if done {
        ui.data_mut(|d| d.remove::<String>(rename_id()));
        if changed && problem.is_none() {
            let name = text.trim().to_owned();
            app.send_scope_action(ui.ctx(), UiAction::RenameScope { id, name });
        }
    } else if changed {
        ui.data_mut(|d| d.insert_temp(rename_id(), text));
    } else {
        ui.data_mut(|d| d.remove::<String>(rename_id()));
    }
}

/// A submenu to move scope `id` below another scope or to the top.
fn move_entry(app: &mut PlexureApp, ui: &mut Ui, id: ScopeId) {
    let button = egui::Button::new(format!("{} Move scope…", icons::FORWARD))
        .right_text(SubMenuButton::arrow_atom(None));
    let (response, inner) = SubMenuButton::from_button(button).ui(ui, |ui| {
        let current = app.scope(id).and_then(|s| s.parent);
        let name = app.scope(id).map(|s| s.name.clone()).unwrap_or_default();
        let mut parent = None;
        let top = app.name_problem(None, &name, Some(id));
        let entry = ui.add_enabled(current.is_some() && top.is_none(), egui::Button::new("Top level"));
        entry.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "move scope to the top")
        });
        if entry.clicked() {
            parent = Some(None);
            ui.close();
        }
        for (s, depth) in app.scope_tree() {
            // Not below itself, nor where it is, nor next to a scope named so.
            let below = s.path.starts_with(&format!("{}/", app.scope(id).map_or("", |m| &m.path)))
                || s.id == id;
            let here = current == Some(s.id);
            let clash = app.name_problem(Some(s.id), &name, Some(id));
            let enabled = !below && !here && clash.is_none();
            let path = s.path.clone();
            ui.horizontal(|ui| {
                ui.add_space(12.0 * depth as f32);
                let entry = ui.add_enabled(enabled, egui::Button::new(&s.name));
                entry.widget_info(|| {
                    let what = format!("move scope below {path}");
                    egui::WidgetInfo::labeled(egui::Role::Button, enabled, what)
                });
                if entry.clicked() {
                    parent = Some(Some(s.id));
                    ui.close();
                }
            });
        }
        parent
    });
    response
        .on_hover_text("Move this scope, with what is below it, below another scope");
    if let Some(Some(parent)) = inner.map(|i| i.inner) {
        app.send_scope_action(ui.ctx(), UiAction::MoveScope { id, parent });
        ui.close();
    }
}

/// Asks for the name of a new scope below `parent`; returns it once the user
/// chose "Create" or pressed Enter.
fn new_scope_entry(
    app: &mut PlexureApp,
    ui: &mut Ui,
    mut naming: Naming,
    parent: Option<ScopeId>,
) -> Option<String> {
    ui.label(format!("New scope below {}", app.scope_name(parent)));
    let free = app.free_name(parent);
    let mut cancel = false;
    let mut create = false;
    ui.horizontal(|ui| {
        ui.label("Name");
        let edit = egui::TextEdit::singleline(&mut naming.name)
            .hint_text(&free)
            .desired_width(140.0);
        let field = ui.add(edit);
        field.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "name of new scope")
        });
        if std::mem::take(&mut naming.focus) {
            field.request_focus();
        }
        if field.lost_focus() {
            let (enter, escape) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Enter),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            create = enter;
            cancel = escape;
        }
    });
    let name = match naming.name.trim() {
        "" => free,
        name => name.to_owned(),
    };
    let problem = app.name_problem(parent, &name, None);
    ui.horizontal(|ui| {
        let ok = problem.is_none();
        let button = ui.add_enabled(ok, egui::Button::new("Create"));
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ok, "create scope"));
        let button = button.on_disabled_hover_text(problem.clone().unwrap_or_default());
        create |= button.clicked();
        let button = ui.button("Cancel");
        button.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "cancel new scope")
        });
        cancel |= button.clicked();
    });
    if let Some(problem) = &problem {
        ui.weak(problem);
    }
    if cancel || (create && problem.is_none()) {
        ui.data_mut(|d| d.remove::<Naming>(naming_id()));
        return (!cancel).then_some(name);
    }
    // Enter with a name taken: on with the name.
    naming.focus |= create;
    ui.data_mut(|d| d.insert_temp(naming_id(), naming));
    None
}

/// Above the parameters, while there are several scopes: the scope shown and
/// those above it, `Default › tuning › fine`, each a button showing it.
pub(crate) fn breadcrumb(app: &mut PlexureApp, ui: &mut Ui) {
    if !app.several_scopes() {
        return;
    }
    let Some(current) = app.selected_scope() else {
        return;
    };
    // `/a/b` as the scopes `a` and `a/b`.
    let mut path = Vec::new();
    let mut at = Some(current);
    while let Some(scope) = at {
        if path.len() > app.snapshot.scopes.len() {
            break;
        }
        path.push((scope.id, scope.name.clone()));
        at = scope.parent.and_then(|id| app.scope(id));
    }
    path.reverse();
    let current = current.id;
    let mut switch = None;
    ui.horizontal_wrapped(|ui| {
        for (i, (id, name)) in path.into_iter().enumerate() {
            if i > 0 {
                ui.weak("›");
            }
            // The colour of the tabs of the scope.
            let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 4.0, color(id));
            let on = id == current;
            let text = if on {
                RichText::new(&name).strong()
            } else {
                RichText::new(&name)
            };
            let button = ui.add(egui::Button::selectable(on, text).small());
            button.widget_info(|| {
                let what = format!("go to {name}");
                egui::WidgetInfo::selected(egui::Role::Button, true, on, what)
            });
            if button.on_hover_text(format!("Show {name}")).clicked() {
                switch = Some(id);
            }
        }
    });
    if let Some(id) = switch {
        app.select_scope(id);
        ui.ctx().request_repaint();
    }
}

/// In the menu of a result tab: a submenu to move it to another scope.
pub(crate) fn move_tab_entry(app: &mut PlexureApp, ui: &mut Ui, tab: &Tab) {
    let Some(here) = app.fixed(tab).and_then(|f| f.scope) else {
        return;
    };
    let button = egui::Button::new(format!("{} Move to scope…", icons::FORWARD))
        .right_text(SubMenuButton::arrow_atom(None));
    let (response, inner) = SubMenuButton::from_button(button).ui(ui, |ui| {
        let mut chosen = None;
        for (scope, depth) in app.scope_tree() {
            let on = scope.id == here;
            let path = scope.path.clone();
            ui.horizontal(|ui| {
                ui.add_space(12.0 * depth as f32);
                let entry = ui.selectable_label(on, &scope.name);
                entry.widget_info(|| {
                    let what = format!("move tab to {path}");
                    egui::WidgetInfo::selected(egui::Role::Button, true, on, what)
                });
                if entry.clicked() {
                    chosen = Some(scope.id);
                    ui.close();
                }
            });
        }
        chosen
    });
    response
        .on_hover_text("Show this tab with the values of another scope");
    if let Some(Some(scope)) = inner.map(|i| i.inner) {
        app.move_tab_to(tab, scope);
        ui.close();
    }
}
