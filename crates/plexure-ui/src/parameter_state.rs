//! What the scope or tab a parameter control writes to says of the parameter:
//! one of a value, no value, or nothing, which takes it from above.

use crate::PlexureApp;
use crate::icons;
use crate::tab_values::{Dest, identity};
use egui::{Context, Response, Ui};
use plexure_core::{Param, ParamKey, ScopeId};

/// How long the value of an entry can be before it is cut off.
const VALUE_LENGTH: usize = 30;

/// What a control has to know beyond the value it shows.
pub(crate) struct Inherited {
    /// Whether what the control writes to sets the parameter itself.
    pub(crate) set: bool,
    /// Where it takes the value from if not: `parent` or `default`.
    pub(crate) from: &'static str,
    /// The value it takes then; `None` is no value.
    pub(crate) value: Option<String>,
}

impl Inherited {
    /// The name of the entry which takes the value from above.
    pub(crate) fn name(&self) -> String {
        format!("use {}", self.from)
    }

    /// What that entry says, with the value it comes to.
    pub(crate) fn entry(&self) -> String {
        let value = match self.value.as_deref() {
            None => "unset".to_owned(),
            Some("") => "\"\"".to_owned(),
            Some(text) => {
                let mut short: String = text.chars().take(VALUE_LENGTH).collect();
                if short.len() < text.len() {
                    short.push('…');
                }
                short.replace('\n', " ")
            }
        };
        format!("Use {}: {value}", self.from)
    }
}

/// Which value a control had, by where it writes to (and for the scope the inputs
/// show, which) and the parameter.
pub(crate) type Remembered = (Dest, Option<ScopeId>, ParamKey);

impl PlexureApp {
    /// What the scope the inputs show has of `param`, and would take from above.
    pub(crate) fn inherited_in_scope(&self, param: &Param) -> Inherited {
        let scope = self.selected_scope();
        let mut above = scope.and_then(|s| s.parent).and_then(|id| self.scope(id));
        // Not forever, if the session were to say a scope is its own parent.
        for _ in 0..self.snapshot.scopes.len() {
            let Some(here) = above else {
                break;
            };
            if let Some((_, value)) = here.values.iter().find(|(k, _)| *k == param.key) {
                return Inherited {
                    set: self.is_set(param),
                    from: "parent",
                    value: value.clone(),
                };
            }
            above = here.parent.and_then(|id| self.scope(id));
        }
        let graph = &self.snapshot.graph;
        Inherited {
            set: self.is_set(param),
            from: "default",
            value: plexure_core::default_text(graph, param.key, param.limits.as_ref()),
        }
    }

    /// Has what `dest` writes to take a parameter from above again.
    pub(crate) fn inherit(&mut self, ctx: &Context, dest: &Dest, key: ParamKey) {
        let Dest::Tab(tab) = dest else {
            return self.unset_parameter(ctx, key);
        };
        if self.offline {
            return;
        }
        let identity = identity(&self.snapshot.graph, key);
        self.drafts.remove(&(dest.clone(), key));
        self.fix(tab, identity, None);
        ctx.request_repaint();
    }

    fn remembered_key(&self, dest: &Dest, key: ParamKey) -> Remembered {
        let scope = match dest {
            Dest::Root => self.selected_scope().map(|s| s.id),
            Dest::Tab(_) => None,
        };
        (dest.clone(), scope, key)
    }
}

/// The id of the text field of a parameter.
pub(crate) fn field_id(dest: &Dest, key: ParamKey) -> egui::Id {
    egui::Id::unique(("parameter-input", key, dest))
}

/// The button beside a field, which says which of the three states the parameter
/// is in and opens a menu of them. Without `available` there is nothing to set,
/// but what is set can be undone. The field is given the focus to type a value
/// into where there is none to begin with.
pub(crate) fn state_button(
    app: &mut PlexureApp,
    ui: &mut Ui,
    dest: &Dest,
    param: &Param,
    name: &str,
    inherited: &Inherited,
    available: bool,
) -> Response {
    let key = param.key;
    let text = param.state.text.as_deref();
    let (icon, state) = match (inherited.set, text) {
        (false, _) => (icons::INHERITED, inherited.name()),
        (true, None) => (icons::NO_VALUE, "unset".to_owned()),
        (true, Some(_)) => (icons::SET, "a value".to_owned()),
    };
    let enabled = (inherited.set || available) && ui.is_enabled();
    let mut set = false;
    let mut unset = false;
    let mut inherit = false;
    let mut entries = Vec::new();
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            let button = egui::Button::new(icon).small();
            let (response, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
                let mut entry = |ui: &mut Ui, what: &str, label: &str, on: bool, enabled: bool| {
                    let response =
                        ui.add_enabled(enabled, egui::Button::selectable(on, label.to_owned()));
                    let name = format!("{name}: {what}");
                    entries.push((name.clone(), response.rect));
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, enabled, on, &name)
                    });
                    response.clicked()
                };
                let valued = inherited.set && text.is_some();
                let none = inherited.set && text.is_none();
                set = entry(ui, "set a value", "Set a value", valued, available);
                unset = entry(ui, "unset", "Unset", none, available);
                let label = inherited.entry();
                inherit = entry(ui, &inherited.name(), &label, !inherited.set, true);
            });
            response
        })
        .inner;
    app.choice_rects.extend(entries);
    response.widget_info(|| {
        let what = format!("state of {name}");
        let mut info = egui::WidgetInfo::labeled(egui::Role::Button, enabled, what);
        info.current_text_value = Some(state.clone());
        info
    });
    let hint = match inherited.set {
        false => format!("Taken from the {}. Click to set it here.", inherited.from),
        true => match text {
            None => "Unset: no value".to_owned(),
            Some(_) => "Set here".to_owned(),
        },
    };
    let response = response.on_hover_text(hint);

    let remembered = app.remembered_key(dest, key);
    // What was entered is there again when the user comes back to it.
    if (unset || inherit)
        && inherited.set
        && let Some(text) = text
    {
        app.remembered.insert(remembered.clone(), text.to_owned());
    }
    if set && (!inherited.set || text.is_none()) {
        // What was entered before, else what is in effect.
        let value = (app.remembered.get(&remembered).cloned()).or_else(|| text.map(str::to_owned));
        if value.is_none() {
            ui.memory_mut(|m| m.request_focus(field_id(dest, key)));
        }
        if value.is_some() || !inherited.set {
            app.enter(ui.ctx(), dest, key, value);
        }
    } else if unset && !(inherited.set && text.is_none()) {
        app.drafts.remove(&(dest.clone(), key));
        app.enter(ui.ctx(), dest, key, None);
    } else if inherit && inherited.set {
        app.inherit(ui.ctx(), dest, key);
    }
    response
}
