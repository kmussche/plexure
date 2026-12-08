//! Parameter scopes: named sets of parameter values in a tree under the root,
//! the values everyone sees. A scope sets some parameters itself and takes the
//! others from the scope above it, so that "tuning" can try another `method`
//! and "fine", below it, also another `step`. The inputs show one scope at a
//! time, chosen above the parameters; outputs and tabs opened from there show
//! its values.
//!
//! A scope is a context of the session (see "Contexts" in the specification)
//! whose values are only those it sets itself: the tree of scopes is that of
//! contexts, so nothing is merged here. Tabs with values of their own
//! ([`crate::tab_values`]) are unnamed children of the scope they were opened
//! from. Only scopes with something open, and those above them, are told the
//! session ([`PlexureApp::sync_contexts`]); the others are only kept, with the
//! file, by parameter identity.

use crate::PlexureApp;
use crate::dock::Tab;
use crate::icons;
use crate::live_view::warning_symbol;
use crate::persist::pairs;
use crate::tab_values::{Fixed, FixedValues, Identity};
use crate::value_view::Target;
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{PopupCloseBehavior, RichText, Ui};
use plexure_core::{ContextId, Param, ParamState};
use serde::{Deserialize, Serialize};

/// What the app calls a scope, kept across restarts.
pub(crate) type ScopeId = u32;

/// What the root is called where scopes are listed.
pub(crate) const ROOT_NAME: &str = "root";

/// A named set of parameter values.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Scope {
    pub id: ScopeId,
    pub name: String,
    /// The scope above it, `None` for the root.
    pub parent: Option<ScopeId>,
    /// What it sets itself, by parameter identity; the others it inherits.
    #[serde(with = "pairs")]
    pub values: FixedValues,
    /// Its context, while it needs one.
    #[serde(skip)]
    pub context: Option<ContextId>,
    /// Why values were dropped, said above the inputs.
    #[serde(skip)]
    pub dropped: Vec<String>,
}

/// The scopes of a file, and the one the inputs show.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Scopes {
    pub list: Vec<Scope>,
    /// `None` is the root.
    pub current: Option<ScopeId>,
}

impl Scopes {
    pub fn get(&self, id: ScopeId) -> Option<&Scope> {
        self.list.iter().find(|s| s.id == id)
    }

    fn get_mut(&mut self, id: ScopeId) -> Option<&mut Scope> {
        self.list.iter_mut().find(|s| s.id == id)
    }

    /// The colour of a scope's tabs: a hue from its id, spread around the
    /// colour circle by the golden angle, so that it is stable and scopes
    /// next to each other differ.
    pub fn color(id: ScopeId) -> egui::Color32 {
        let hue = (f64::from(id) * 0.618_033_988_75).fract() as f32;
        egui::ecolor::Hsva::new(hue, 0.55, 0.85, 1.0).into()
    }

    /// The name of a scope, or of the root.
    pub fn name(&self, id: Option<ScopeId>) -> &str {
        match id.and_then(|id| self.get(id)) {
            Some(scope) if scope.name.trim().is_empty() => "unnamed",
            Some(scope) => &scope.name,
            None => ROOT_NAME,
        }
    }

    /// A name for a new scope which no scope has, `scope N`.
    pub fn free_name(&self) -> String {
        let mut n = self.list.len() + 1;
        while self.taken(&format!("scope {n}")) {
            n += 1;
        }
        format!("scope {n}")
    }

    /// Whether a scope has that name.
    pub fn taken(&self, name: &str) -> bool {
        self.list.iter().any(|s| s.name == name)
    }

    /// A new scope below `parent`.
    pub fn add(&mut self, parent: Option<ScopeId>, name: String) -> ScopeId {
        let id = self.list.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        self.list.push(Scope {
            id,
            name,
            parent,
            ..Scope::default()
        });
        id
    }

    /// Deletes a scope; what was below it moves up to the scope above it, which
    /// is returned. The inputs show that one if they showed the deleted one.
    pub fn remove(&mut self, id: ScopeId) -> Option<ScopeId> {
        let at = self.list.iter().position(|s| s.id == id)?;
        let parent = self.list.remove(at).parent;
        for scope in &mut self.list {
            if scope.parent == Some(id) {
                scope.parent = parent;
            }
        }
        if self.current == Some(id) {
            self.current = parent;
        }
        parent
    }

    /// `id` and the scopes above it, the nearest first; nothing for a scope
    /// which is not there.
    pub fn ancestors(&self, id: ScopeId) -> Vec<ScopeId> {
        let mut found = Vec::new();
        let mut next = Some(id);
        while let Some(id) = next {
            // As saved by hand, with a loop.
            if found.contains(&id) || self.get(id).is_none() {
                break;
            }
            found.push(id);
            next = self.get(id).and_then(|s| s.parent);
        }
        found
    }

    /// The scopes from the top down to `id`.
    pub fn path(&self, id: Option<ScopeId>) -> Vec<ScopeId> {
        let mut path = id.map(|id| self.ancestors(id)).unwrap_or_default();
        path.reverse();
        path
    }

    /// The scope which sets the value `scope` has of a parameter, itself or one
    /// above it, with the value; `None` if it is that of the root.
    pub fn inherited(
        &self,
        scope: ScopeId,
        identity: &Identity,
    ) -> Option<(ScopeId, Option<String>)> {
        self.ancestors(scope).into_iter().find_map(|id| {
            let text = self.get(id)?.values.get(identity)?;
            Some((id, text.clone()))
        })
    }

    /// Gives a parameter a value in a scope, or with `None` inherits it again.
    pub fn set(&mut self, id: ScopeId, identity: Identity, text: Option<Option<String>>) {
        let Some(scope) = self.get_mut(id) else {
            return;
        };
        scope.dropped.clear();
        match text {
            Some(text) => scope.values.insert(identity, text),
            None => scope.values.remove(&identity),
        };
    }

    /// The scopes as a tree, each after its parent, with its depth.
    pub fn tree(&self) -> Vec<(ScopeId, usize)> {
        let top = self.list.iter().filter(|s| s.parent.is_none());
        let mut order: Vec<(ScopeId, usize)> = top.map(|s| (s.id, 0)).collect();
        // Each one's children right after it.
        let mut i = 0;
        while i < order.len() {
            let (id, depth) = order[i];
            let children: Vec<_> = self.list.iter().filter(|s| s.parent == Some(id)).collect();
            let at = i + 1;
            order.splice(at..at, children.into_iter().map(|s| (s.id, depth + 1)));
            i += 1;
        }
        // Those in a loop, as saved by hand, are left out.
        order
    }
}

impl PlexureApp {
    /// The context the inputs and outputs show: that of the scope chosen,
    /// `None` for the root.
    pub(crate) fn panel_context(&self) -> Option<ContextId> {
        let scope = self.scopes.current?;
        // About to be made.
        Some(self.scopes.get(scope)?.context.unwrap_or(ContextId::MAX))
    }

    /// Deletes a scope: what was below it, scopes and tabs, moves up.
    pub(crate) fn delete_scope(&mut self, id: ScopeId) {
        let parent = self.scopes.remove(id);
        let tables = self.tables.values_mut().map(|v| &mut v.fixed);
        let images = self.images.values_mut().map(|v| &mut v.fixed);
        let trees = self.trees.values_mut().map(|v| &mut v.fixed);
        for fixed in tables.chain(images).chain(trees) {
            if fixed.scope == Some(id) {
                fixed.scope = parent;
            }
        }
    }

    /// The tab of what `tab` shows as the inputs' scope has it: the first one
    /// opened from there, else a new one, with the [`Fixed`] it is to start
    /// with. Of the root, that is the tab as it was before scopes.
    pub(crate) fn in_scope(&self, tab: Tab) -> (Tab, Option<Fixed>) {
        let scope = self.scopes.current;
        let same = |a: &Target, b: &Target| {
            (&a.node, &a.path, &a.label, a.stored) == (&b.node, &b.path, &b.label, b.stored)
        };
        let taken: Vec<(u32, Option<ScopeId>)> = match &tab {
            Tab::Table(target) => (self.tables.iter())
                .filter(|(t, _)| same(t, target))
                .map(|(t, v)| (t.instance, v.fixed.scope))
                .collect(),
            Tab::Image(target) => (self.images.iter())
                .filter(|(t, _)| same(t, target))
                .map(|(t, v)| (t.instance, v.fixed.scope))
                .collect(),
            Tab::Value((node, _)) => (self.trees.iter())
                .filter(|((n, _), _)| n == node)
                .map(|((_, i), v)| (*i, v.fixed.scope))
                .collect(),
            _ => return (tab, None),
        };
        let found = taken
            .iter()
            .filter(|(_, s)| *s == scope)
            .map(|(i, _)| *i)
            .min();
        let instance = found.unwrap_or_else(|| match taken.iter().any(|(i, _)| *i == 0) {
            false => 0,
            true => taken.iter().map(|(i, _)| *i).max().unwrap_or(0) + 1,
        });
        let tab = match tab {
            Tab::Table(target) => Tab::Table(Target { instance, ..target }),
            Tab::Image(target) => Tab::Image(Target { instance, ..target }),
            Tab::Value((node, _)) => Tab::Value((node, instance)),
            other => other,
        };
        let new = found.is_none();
        let fixed = scope
            .filter(|_| new)
            .map(|scope| Fixed::with(FixedValues::new(), Some(scope)));
        (tab, fixed)
    }

    /// A parameter as the inputs show it in scope `scope`: the value which is
    /// in effect there, and where it comes from (`None` if the scope sets it).
    pub(crate) fn param_in_scope(&self, scope: ScopeId, root: &Param) -> (Param, Option<String>) {
        let identity = crate::tab_values::identity(&self.snapshot.graph, root.key);
        let context = self.scopes.get(scope).and_then(|s| s.context);
        let there = context.and_then(|c| self.snapshot.contexts.iter().find(|s| s.id == c));
        let there = there.and_then(|c| c.params.iter().find(|p| p.key == root.key));
        let base = there.unwrap_or(root).clone();
        let (text, from) = match self.scopes.inherited(scope, &identity) {
            Some((id, text)) if id == scope => (text, None),
            Some((id, text)) => (text, Some(self.scopes.name(Some(id)).to_owned())),
            // What the engine makes of it there, once it says.
            None => (base.state.text.clone(), Some(ROOT_NAME.to_owned())),
        };
        // Why the context does not take it, once it says.
        let error = (base.state.text == text)
            .then(|| base.state.error.clone())
            .flatten();
        let param = Param {
            state: ParamState {
                text,
                error,
                entered: true,
            },
            ..base
        };
        (param, from)
    }
}

/// The menu of scopes in the heading of the inputs: which one they show, a new
/// one below it, its name, deleting it.
pub(crate) fn menu(app: &mut PlexureApp, ui: &mut Ui) {
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let button = egui::Button::new(format!("{} Scopes", icons::SCOPE)).small();
    let (response, open) = MenuButton::from_button(button)
        .config(config)
        .ui(ui, |ui| menu_entries(app, ui));
    if open.is_none() {
        // A name being entered goes with the menu.
        ui.data_mut(|d| d.remove::<Naming>(naming_id()));
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "scopes"));
    response.on_hover_text(
        "Scopes: named sets of parameter values, each taking the values it does not set \
         from the scope above it",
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

fn menu_entries(app: &mut PlexureApp, ui: &mut Ui) {
    let current = app.scopes.current;
    let mut switch = None;
    let entries = std::iter::once((None, 0))
        .chain((app.scopes.tree().into_iter()).map(|(id, depth)| (Some(id), depth + 1)));
    for (id, depth) in entries.collect::<Vec<_>>() {
        let name = app.scopes.name(id).to_owned();
        ui.horizontal(|ui| {
            ui.add_space(12.0 * depth as f32);
            let on = current == id;
            let entry = ui.selectable_label(on, &name);
            entry.widget_info(|| {
                let what = format!("switch to {name}");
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
        if let Some(id) = new_scope_entry(app, ui, naming) {
            switch = Some(Some(id));
        }
    } else {
        let new = ui.button(format!("+ New scope below {}", app.scopes.name(current)));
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
        if let Some(id) = current
            && let Some(scope) = app.scopes.get_mut(id)
        {
            ui.horizontal(|ui| {
                ui.label("Name");
                let field =
                    ui.add(egui::TextEdit::singleline(&mut scope.name).desired_width(140.0));
                field.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "name of scope")
                });
            });
            let delete = ui.button(format!("{} Delete scope", icons::CLEAR));
            delete.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, "delete scope")
            });
            let hint = "Delete this scope: the scopes below it, and tabs opened from it, \
                        move to the scope above it";
            if delete.on_hover_text(hint).clicked() {
                app.delete_scope(id);
                ui.close();
            }
        }
    }
    if let Some(id) = switch {
        app.scopes.current = id;
        ui.data_mut(|d| d.remove::<Naming>(naming_id()));
        ui.close();
        ui.ctx().request_repaint();
    }
}

/// Asks for the name of a new scope below the one shown; the scope is made
/// with "Create" or Enter, and its id returned.
fn new_scope_entry(app: &mut PlexureApp, ui: &mut Ui, mut naming: Naming) -> Option<ScopeId> {
    let current = app.scopes.current;
    ui.label(format!("New scope below {}", app.scopes.name(current)));
    let free = app.scopes.free_name();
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
    let taken = app.scopes.taken(&name);
    ui.horizontal(|ui| {
        let button = ui.add_enabled(!taken, egui::Button::new("Create"));
        button
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !taken, "create scope"));
        let button = button.on_disabled_hover_text(format!("There is a scope {name} already"));
        create |= button.clicked();
        let button = ui.button("Cancel");
        button.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "cancel new scope")
        });
        cancel |= button.clicked();
    });
    if taken {
        ui.weak(format!("There is a scope {name} already"));
    }
    if cancel || (create && !taken) {
        ui.data_mut(|d| d.remove::<Naming>(naming_id()));
        return (!cancel).then(|| app.scopes.add(current, name));
    }
    // Enter with a name taken: on with the name.
    naming.focus |= create;
    ui.data_mut(|d| d.insert_temp(naming_id(), naming));
    None
}

/// Above the parameters, while there are scopes: the scope shown and those
/// above it, `root › tuning › fine`, each a button showing it.
pub(crate) fn breadcrumb(app: &mut PlexureApp, ui: &mut Ui) {
    if app.scopes.list.is_empty() {
        return;
    }
    let current = app.scopes.current;
    let path = std::iter::once(None).chain(app.scopes.path(current).into_iter().map(Some));
    let mut switch = None;
    ui.horizontal_wrapped(|ui| {
        for (i, id) in path.enumerate() {
            if i > 0 {
                ui.weak("›");
            }
            if let Some(id) = id {
                // The colour of the tabs of the scope.
                let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 4.0, Scopes::color(id));
            }
            let name = app.scopes.name(id).to_owned();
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
        let dropped = current
            .and_then(|id| app.scopes.get(id))
            .map(|s| &s.dropped);
        if let Some(dropped) = dropped.filter(|d| !d.is_empty()) {
            warning_symbol(ui).on_hover_text(dropped.join("\n"));
        }
    });
    if let Some(id) = switch {
        app.scopes.current = id;
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(label: &str) -> Identity {
        (label.to_owned(), "int".to_owned())
    }

    /// `tuning` setting `p`, `fine` below it setting `q`, `other` at the top.
    fn three() -> Scopes {
        let mut scopes = Scopes::default();
        let tuning = scopes.add(None, scopes.free_name());
        let fine = scopes.add(Some(tuning), scopes.free_name());
        scopes.add(None, scopes.free_name());
        scopes.set(tuning, identity("p"), Some(Some("1".into())));
        scopes.set(fine, identity("q"), Some(Some("2".into())));
        scopes
    }

    #[test]
    fn a_scope_inherits_what_it_does_not_set() {
        let scopes = three();
        assert_eq!(
            scopes.inherited(2, &identity("p")),
            Some((1, Some("1".into())))
        );
        assert_eq!(
            scopes.inherited(2, &identity("q")),
            Some((2, Some("2".into())))
        );
        assert_eq!(scopes.inherited(3, &identity("p")), None);
        // Only its own values are its.
        assert_eq!(scopes.get(2).unwrap().values.len(), 1);
        assert_eq!(scopes.path(Some(2)), [1, 2]);
        assert_eq!(scopes.tree(), [(1, 0), (2, 1), (3, 0)]);
        assert_eq!(scopes.name(Some(2)), "scope 2");
        assert_eq!(scopes.name(None), ROOT_NAME);
    }

    #[test]
    fn deleting_a_scope_moves_what_is_below_it_up() {
        let mut scopes = three();
        scopes.current = Some(1);
        let fine = scopes.get(2).unwrap().clone();
        assert_eq!(scopes.remove(1), None);
        let moved = scopes.get(2).unwrap();
        assert_eq!(moved.parent, None);
        assert_eq!(moved.values, fine.values);
        assert_eq!(scopes.current, None);
        assert_eq!(scopes.inherited(2, &identity("p")), None);
        // A new one gets a name not taken.
        assert_eq!(scopes.free_name(), "scope 4");
        assert!(scopes.taken("scope 2"));
    }

    #[test]
    fn loops_saved_by_hand_end() {
        let mut scopes = three();
        scopes.list[0].parent = Some(2);
        assert_eq!(scopes.ancestors(2), [2, 1]);
    }
}
