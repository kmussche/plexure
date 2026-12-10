//! The bar below the graph and the tables, which turns highlighting what is
//! related to the selection on and off, and says what that includes.

use crate::highlight::{DOWNSTREAM_COLOR, UPSTREAM_COLOR};
use crate::{Directions, PlexureApp, icons};
use egui::{Rect, Ui};
use plexure_core::EdgeGroup;

/// A bar at the bottom of a panel. `place` names the panel; all bars share their
/// state.
pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui, place: &'static str) {
    egui::Panel::bottom(("highlight-bar", place))
        .resizable(false)
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 2)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let highlight = toggle(app, ui);
                let settings = settings(app, ui);
                app.highlight_buttons.extend([
                    (format!("{place} highlight"), highlight),
                    (format!("{place} settings"), settings),
                ]);
                // Panning and zooming are only of the graph.
                if place == "graph" {
                    ui.separator();
                    reset_view_button(app, ui);
                    reset_layout_button(app, ui);
                    lock_button(app, ui);
                }
            });
        });
}

/// The button which stays pressed while highlighting is on.
fn toggle(app: &mut PlexureApp, ui: &mut Ui) -> Rect {
    let on = app.highlighting;
    let mut button = egui::Button::new(icons::HIGHLIGHT).selected(on);
    // The fill alone is hard to see.
    if on {
        button = button.stroke(egui::Stroke::new(1.5, ui.visuals().selection.stroke.color));
    }
    let response = ui.add(button);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, on, "Highlight related")
    });
    let rect = response.rect;
    let hint = "Highlight related: also highlight what is related to the selection";
    if response.on_hover_text(hint).clicked() {
        app.highlighting = !on;
        ui.ctx().request_repaint();
    }
    rect
}

/// The button opening the settings, and those while open.
fn settings(app: &mut PlexureApp, ui: &mut Ui) -> Rect {
    let response = ui.button(icons::SETTINGS);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Highlight settings"));
    let response = response.on_hover_text("Highlight settings: what is highlighted");
    egui::Popup::from_toggle_button_response(&response)
        .align(egui::RectAlign::TOP_START)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let before = app.highlight_settings.clone();
            let settings = &mut app.highlight_settings;
            ui.label("Direction");
            let directions = [
                (
                    Directions::Upstream,
                    "Upstream",
                    Some(UPSTREAM_COLOR),
                    "what the selection depends on",
                ),
                (
                    Directions::Downstream,
                    "Downstream",
                    Some(DOWNSTREAM_COLOR),
                    "what depends on the selection",
                ),
                (Directions::Both, "Both", None, "both of these"),
            ];
            for (directions, name, color, hint) in directions {
                let mut text = egui::RichText::new(name);
                if let Some(color) = color {
                    text = text.color(color);
                }
                ui.radio_value(&mut settings.directions, directions, text)
                    .on_hover_text(hint);
            }
            ui.separator();
            ui.label("Edges followed");
            for group in EdgeGroup::ALL {
                let (name, hint) = describe(group);
                let mut chosen = settings.edges.contains(&group);
                if ui.checkbox(&mut chosen, name).on_hover_text(hint).changed() {
                    if chosen {
                        settings.edges.insert(group);
                    } else {
                        settings.edges.remove(&group);
                    }
                }
            }
            // The other panel was maybe already drawn with the old ones.
            if app.highlight_settings != before {
                ui.ctx().request_repaint();
            }
        });
    response.rect
}

/// The name of a type of edge, and what it is.
fn describe(group: EdgeGroup) -> (&'static str, &'static str) {
    match group {
        EdgeGroup::Data => ("Data", "from a node to those bound to its result"),
        EdgeGroup::Parameter => (
            "Parameters",
            "from a parameter to the nodes it is an input of",
        ),
        EdgeGroup::Definition => (
            "Parameter definitions",
            "from a node to the parameter it defines",
        ),
        EdgeGroup::History => (
            "History queries",
            "from a node to those querying its history",
        ),
        EdgeGroup::Annotations => (
            "Metadata queries",
            "from a node which edits a table of metadata to those querying it",
        ),
        EdgeGroup::Overlay => (
            "Overlays",
            "from an overlay node to the images it is drawn on, and no further",
        ),
        EdgeGroup::Setter => ("Setters", "from a node to the parameters it sets"),
        EdgeGroup::Select => (
            "Row selections",
            "from a node to the parameters selecting a row of its result sets",
        ),
    }
}

/// Shows every box of the graph again.
fn reset_view_button(app: &mut PlexureApp, ui: &mut Ui) {
    let response = ui.button(icons::RESET_VIEW);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Reset view"));
    if response
        .on_hover_text("Reset view: show the whole graph")
        .clicked()
    {
        app.scene_rect = Rect::ZERO;
        ui.ctx().request_repaint();
    }
}

/// Lays the graph out again, forgetting where boxes were placed or moved to; with
/// two or more boxes selected, only those.
fn reset_layout_button(app: &mut PlexureApp, ui: &mut Ui) {
    let selected = app.selection.len() >= 2;
    let (label, hint) = if selected {
        (
            "Reset layout of selected",
            "Reset layout of selected: lay the selected boxes out again, \
             the others staying where they are",
        )
    } else {
        (
            "Reset graph layout",
            "Reset graph layout: lay the whole graph out again, wherever boxes were moved to",
        )
    };
    let response = ui.button(icons::RESET_LAYOUT);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if response.on_hover_text(hint).clicked() {
        if selected {
            app.reset_selected_layout();
        } else {
            app.reset_graph_layout();
        }
        ui.ctx().request_repaint();
    }
}

/// Stops dragging from moving boxes: a drag on a box pans the view.
fn lock_button(app: &mut PlexureApp, ui: &mut Ui) {
    let locked = app.graph_locked;
    let (icon, label) = if locked {
        (icons::LOCKED, "Unlock layout")
    } else {
        (icons::UNLOCKED, "Lock layout")
    };
    let response = ui.add(egui::Button::new(icon).selected(locked));
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, locked, label));
    let hint = if locked {
        "Unlock layout: boxes can be moved again by dragging them"
    } else {
        "Lock layout: dragging a box pans the view instead of moving the box. \
         Selecting and resetting the layout still work"
    };
    if response.on_hover_text(hint).clicked() {
        app.graph_locked = !locked;
        ui.ctx().request_repaint();
    }
}
