//! What the scope or tab a parameter control writes to says of the parameter:
//! below a parent, one of a value of its own or the parent's; a top-level scope
//! only has values. Nothing takes a value away: a parameter without a default
//! has none until one is entered.

use crate::PlexureApp;
use crate::icons;
use egui::{Context, Response, Ui};
use plexure_core::{Param, ParamKey, ScopeId};

/// How long the value of an entry can be before it is cut off.
const VALUE_LENGTH: usize = 30;

/// What a control has to know beyond the value it shows.
pub(crate) struct Inherited {
    /// Whether what the control writes to sets the parameter itself.
    pub(crate) set: bool,
    /// Whether there is a parent to take the value from: not for a top-level
    /// scope, which starts with the defaults as values of its own.
    pub(crate) parent: bool,
    /// The value it takes from there; `None` while that has none.
    pub(crate) value: Option<String>,
}

impl Inherited {
    /// The name of the entry which takes the value from the parent.
    pub(crate) const NAME: &'static str = "use parent";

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
        format!("Use parent: {value}")
    }
}

/// Which value a control had: of which scope and parameter.
pub(crate) type Remembered = (Option<ScopeId>, ParamKey);

impl PlexureApp {
    /// What the scope the inputs show has of `param`, and would take from its
    /// parent.
    pub(crate) fn inherited_in_scope(&self, param: &Param) -> Inherited {
        let scope = self.selected_scope();
        let mut above = scope.and_then(|s| s.parent).and_then(|id| self.scope(id));
        let parent = above.is_some();
        let mut value = None;
        // Not forever, if the session were to say a scope is its own parent.
        for _ in 0..self.snapshot.scopes.len() {
            let Some(here) = above else {
                break;
            };
            if let Some((_, set)) = here.values.iter().find(|(k, _)| *k == param.key) {
                value.clone_from(set);
                break;
            }
            above = here.parent.and_then(|id| self.scope(id));
        }
        Inherited {
            set: self.is_set(param),
            parent,
            value: value.or_else(|| self.default_of(param)),
        }
    }

    /// The current default of a parameter, if it has one and it is known.
    pub(crate) fn default_of(&self, param: &Param) -> Option<String> {
        // What a node is about to say counts.
        if param.pending {
            return None;
        }
        let graph = &self.snapshot.graph;
        plexure_core::default_text(graph, param.key, param.limits.as_ref())
    }

    /// Gives a parameter a value in the scope the inputs show.
    pub(crate) fn enter(&mut self, ctx: &Context, key: ParamKey, text: Option<String>) {
        // Nothing takes a value away.
        if text.is_some() {
            self.set_parameter(ctx, key, text);
        }
    }

    fn remembered_key(&self, key: ParamKey) -> Remembered {
        (self.selected_scope().map(|s| s.id), key)
    }
}

/// The id of the text field of a parameter.
pub(crate) fn field_id(key: ParamKey) -> egui::Id {
    egui::Id::unique(("parameter-input", key))
}

/// The button beside a field of a parameter with a parent to take it from,
/// which says whether it does and opens a menu of the two. Without `available`
/// there is nothing to set, but the parent's value can be taken again.
pub(crate) fn state_button(
    app: &mut PlexureApp,
    ui: &mut Ui,
    param: &Param,
    name: &str,
    inherited: &Inherited,
    available: bool,
) -> Response {
    let key = param.key;
    let text = param.state.text.as_deref();
    let (icon, state) = match inherited.set {
        false => (icons::INHERITED, Inherited::NAME),
        true => (icons::SET, "a value"),
    };
    let enabled = (inherited.set || available) && ui.is_enabled();
    let mut set = false;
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
                set = entry(ui, "set a value", "Set a value", inherited.set, available);
                let label = inherited.entry();
                inherit = entry(ui, Inherited::NAME, &label, !inherited.set, true);
            });
            response
        })
        .inner;
    app.choice_rects.extend(entries);
    response.widget_info(|| {
        let what = format!("state of {name}");
        let mut info = egui::WidgetInfo::labeled(egui::Role::Button, enabled, what);
        info.current_text_value = Some(state.to_owned());
        info
    });
    let hint = match inherited.set {
        false => "Taken from the parent. Click to set it here.",
        true => "Set here",
    };
    let response = response.on_hover_text(hint);

    let remembered = app.remembered_key(key);
    // What was entered is there again when the user comes back to it.
    if inherit
        && inherited.set
        && let Some(text) = text
    {
        app.remembered.insert(remembered, text.to_owned());
    }
    if set && !inherited.set {
        // What was entered before, else what is in effect.
        let value = (app.remembered.get(&remembered).cloned()).or_else(|| text.map(str::to_owned));
        if value.is_none() {
            ui.memory_mut(|m| m.request_focus(field_id(key)));
        }
        app.enter(ui.ctx(), key, value);
    } else if inherit && inherited.set {
        app.unset_parameter(ui.ctx(), key);
    }
    response
}

/// The button which copies the current default of a parameter again, there
/// while the value set differs from it.
pub(crate) fn default_button(
    app: &mut PlexureApp,
    ui: &mut Ui,
    param: &Param,
    name: &str,
    inherited: &Inherited,
    available: bool,
) {
    // What is taken from the parent is not this one's to reset.
    if inherited.parent && !inherited.set {
        return;
    }
    let Some(default) = app.default_of(param) else {
        return;
    };
    if param.state.text.as_ref() == Some(&default) {
        return;
    }
    let enabled = available && ui.is_enabled();
    let button = egui::Button::new(icons::RESET_VIEW).small();
    let button = ui.add_enabled(enabled, button);
    button.widget_info(|| {
        let what = format!("reset {name} to default");
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, what)
    });
    let shown = match default.as_str() {
        "" => "\"\"",
        text => text,
    };
    if button
        .on_hover_text(format!("Reset to default: {shown}"))
        .clicked()
    {
        app.drafts.remove(&param.key);
        app.enter(ui.ctx(), param.key, Some(default));
    }
}
