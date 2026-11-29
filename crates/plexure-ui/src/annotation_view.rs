//! Annotating the images of a node with `@image(annotate=...)` in their tab:
//! drawing, moving, resizing and removing rectangles with the mouse and keyboard,
//! and a list of them to edit at the side. What the user does is sent as
//! [`Change`]s; the annotations themselves are in the snapshot.

use crate::icons;
use egui::{Color32, CursorIcon, Key, Modifiers, PointerButton, Pos2, Rect, Response, Ui, Vec2};
use plexure_core::annotations::Item;
use plexure_core::{Change, NodeAnnotations, Shape};

/// How near to an edge, in points, the pointer takes hold of it.
const REACH: f32 = 6.0;

/// For how long, in seconds, a change is shown which the annotations do not
/// have: one which was refused is to disappear again.
const EXPECTED: f64 = 3.0;

/// What dragging does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Tool {
    /// Draws rectangles, and moves and resizes those there are.
    #[default]
    Rectangle,
    /// Pans the image, as without annotations.
    Pan,
}

/// Which part of a rectangle is dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    Move,
    /// The edges which follow the pointer: -1 the left or top one, 1 the right
    /// or bottom one, 0 neither.
    Edges(i8, i8),
    /// A new one, from where the drag started.
    New,
}

#[derive(Clone, Debug)]
struct Drag {
    handle: Handle,
    /// Where it started, in image pixels.
    start: Pos2,
    /// What is dragged, unless it is new.
    id: Option<i64>,
    original: Shape,
}

/// The state of annotating in one tab.
#[derive(Default)]
pub(crate) struct Annotator {
    pub tool: Tool,
    /// The label of rectangles to be drawn.
    pub label: String,
    selected: Option<i64>,
    drag: Option<Drag>,
    /// A change which was sent, shown until the annotations change: what it is
    /// of (`None` for a new one), and what they were.
    sent: Option<(Option<i64>, Shape, Vec<Item>)>,
    /// When it is given up on; set when it is first shown.
    until: Option<f64>,
    /// An item being edited in the list.
    editing: Option<(i64, Shape)>,
    /// What the user did, to be sent.
    changes: Vec<Change>,
    /// [`NodeAnnotations::at`] and the image of the batch this is about.
    about: (String, u64),
}

/// The annotations shown on an image.
pub(crate) struct Layer {
    pub items: Vec<Item>,
    /// The image of the batch.
    pub index: u64,
    /// Width and height of the image.
    pub size: Vec2,
}

fn geometry(shape: &Shape) -> [f64; 4] {
    let &Shape::Rectangle { x, y, w, h, .. } = shape;
    [x, y, w, h]
}

fn with_geometry(shape: &Shape, [x, y, w, h]: [f64; 4]) -> Shape {
    let Shape::Rectangle { label, color, .. } = shape;
    Shape::Rectangle {
        x,
        y,
        w,
        h,
        label: label.clone(),
        color: color.clone(),
    }
}

fn rect_of(shape: &Shape) -> Rect {
    let [x, y, w, h] = geometry(shape).map(|v| v as f32);
    Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
}

/// The geometry after dragging `handle` of `original` from `start` to `to`, all
/// in image pixels, which have `size`. It stays within the image.
fn dragged(original: [f64; 4], handle: Handle, start: Pos2, to: Pos2, size: Vec2) -> [f64; 4] {
    let (width, height) = (f64::from(size.x), f64::from(size.y));
    let [x, y, w, h] = original;
    let (dx, dy) = (f64::from(to.x - start.x), f64::from(to.y - start.y));
    // Whole pixels, which is what is meant when zoomed in on them.
    let (dx, dy) = (dx.round(), dy.round());
    let between = |a: f64, b: f64, most: f64| {
        let (a, b) = (a.clamp(0.0, most), b.clamp(0.0, most));
        (a.min(b), (a - b).abs())
    };
    match handle {
        Handle::Move => [
            (x + dx).clamp(0.0, (width - w).max(0.0)),
            (y + dy).clamp(0.0, (height - h).max(0.0)),
            w,
            h,
        ],
        Handle::Edges(horizontal, vertical) => {
            let moved = |edge: i8, wanted: i8, by: f64| if edge == wanted { by } else { 0.0 };
            let (x, w) = between(
                x + moved(horizontal, -1, dx),
                x + w + moved(horizontal, 1, dx),
                width,
            );
            let (y, h) = between(
                y + moved(vertical, -1, dy),
                y + h + moved(vertical, 1, dy),
                height,
            );
            [x, y, w, h]
        }
        Handle::New => {
            let (x, w) = between(f64::from(start.x).round(), f64::from(to.x).round(), width);
            let (y, h) = between(f64::from(start.y).round(), f64::from(to.y).round(), height);
            [x, y, w, h]
        }
    }
}

impl Annotator {
    /// Forgets what was about other annotations.
    pub(crate) fn follow(&mut self, view: &NodeAnnotations, index: u64) {
        let about = (view.at.clone().unwrap_or_default(), index);
        if self.about != about {
            self.about = about;
            self.selected = None;
            self.drag = None;
            self.sent = None;
            self.editing = None;
        }
    }

    /// Gives up on a change which did not arrive in time.
    pub(crate) fn expire(&mut self, ctx: &egui::Context) {
        if self.sent.is_none() {
            self.until = None;
            return;
        }
        let now = ctx.input(|i| i.time);
        let until = *self.until.get_or_insert(now + EXPECTED);
        if now >= until {
            self.sent = None;
            self.until = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
        }
    }

    pub(crate) fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// The annotations as they are to be shown, with what is underway.
    pub(crate) fn shown(&mut self, layer: &Layer) -> Vec<Item> {
        if let Some((id, _, before)) = &self.sent
            && *before != layer.items
        {
            // A new one is selected, to be corrected or removed.
            if id.is_none() {
                let new = layer.items.iter().find(|i| !before.iter().any(|b| b.id == i.id));
                self.selected = new.map(|i| i.id).or(self.selected);
            }
            self.sent = None;
        }
        if self.selected.is_some_and(|id| !layer.items.iter().any(|i| i.id == id)) {
            self.selected = None;
        }
        let mut items = layer.items.clone();
        let sent = self.sent.iter().map(|(id, shape, _)| (*id, shape));
        let editing = self.editing.iter().map(|(id, shape)| (Some(*id), shape));
        for (id, shape) in sent.chain(editing) {
            match items.iter_mut().find(|i| Some(i.id) == id) {
                Some(item) => item.shape = shape.clone(),
                None => items.push(Item {
                    // Not one of the database.
                    id: 0,
                    index: None,
                    shape: shape.clone(),
                }),
            }
        }
        items
    }

    pub(crate) fn selected(&self) -> Option<i64> {
        self.selected
    }

    fn send(&mut self, layer: &Layer, id: Option<i64>, shape: Shape) {
        self.changes.push(match id {
            Some(id) => Change::Update {
                layer: 0,
                id,
                shape: shape.clone(),
            },
            None => Change::Add {
                layer: 0,
                index: Some(layer.index),
                shape: shape.clone(),
            },
        });
        self.sent = Some((id, shape, layer.items.clone()));
        self.until = None;
    }

    fn remove(&mut self, id: i64) {
        self.changes.push(Change::Remove { layer: 0, id });
        if self.selected == Some(id) {
            self.selected = None;
        }
    }

    /// What taking hold at `pointer` (in image pixels, `scale` points each) would
    /// drag.
    fn grab(&self, items: &[Item], pointer: Pos2, scale: f32) -> Option<(i64, Handle)> {
        let reach = REACH / scale;
        // The selected one first, then the smallest, which the others would hide.
        let mut candidates: Vec<(&Item, Rect)> = items
            .iter()
            .map(|item| (item, rect_of(&item.shape)))
            .filter(|(_, rect)| rect.expand(reach).contains(pointer))
            .collect();
        candidates.sort_by(|(a, a_rect), (b, b_rect)| {
            let selected = |i: &Item| Some(i.id) != self.selected;
            selected(a)
                .cmp(&selected(b))
                .then(a_rect.area().total_cmp(&b_rect.area()))
        });
        let (item, rect) = *candidates.first()?;
        // The nearer edge, if both are in reach.
        let edge = |at: f32, low: f32, high: f32| {
            let (to_low, to_high) = ((at - low).abs(), (at - high).abs());
            match to_low.min(to_high) {
                near if near > reach => 0,
                _ if to_low < to_high => -1,
                _ => 1,
            }
        };
        let horizontal = edge(pointer.x, rect.left(), rect.right());
        let vertical = edge(pointer.y, rect.top(), rect.bottom());
        let handle = match (horizontal, vertical) {
            (0, 0) => Handle::Move,
            edges => Handle::Edges(edges.0, edges.1),
        };
        Some((item.id, handle))
    }

    /// Deals with the mouse and keyboard on the image, whose pixel (0, 0) is at
    /// `origin` on the screen, `scale` points each. Returns whether the pointer
    /// is over an annotation or drags one.
    pub(crate) fn interact(
        &mut self,
        ui: &mut Ui,
        response: &Response,
        layer: &Layer,
        origin: Pos2,
        scale: f32,
    ) -> bool {
        if self.tool == Tool::Pan {
            return false;
        }
        let image = |p: Pos2| ((p - origin) / scale).to_pos2();
        let shown = self.shown(layer);
        let pointer = response.hover_pos().map(image);
        let grabbed = pointer.and_then(|p| self.grab(&shown, p, scale));
        let handle = self.drag.as_ref().map(|d| d.handle).or(grabbed.map(|g| g.1));
        if response.hovered() || self.drag.is_some() {
            ui.ctx().set_cursor_icon(match handle {
                Some(Handle::Move) => CursorIcon::Move,
                Some(Handle::Edges(0, _)) => CursorIcon::ResizeVertical,
                Some(Handle::Edges(_, 0)) => CursorIcon::ResizeHorizontal,
                Some(Handle::Edges(x, y)) if x == y => CursorIcon::ResizeNwSe,
                Some(Handle::Edges(..)) => CursorIcon::ResizeNeSw,
                Some(Handle::New) | None => CursorIcon::Crosshair,
            });
        }
        // Where the drag started, not where the pointer is once it counts as one.
        let pressed = ui.input(|i| i.pointer.press_origin()).map(image);
        if response.drag_started_by(PointerButton::Primary)
            && let Some(start) = pressed
        {
            response.request_focus();
            let held = self.grab(&shown, start, scale);
            let found = held.and_then(|(id, handle)| {
                let item = shown.iter().find(|i| i.id == id)?;
                Some(Drag {
                    handle,
                    start,
                    id: Some(id),
                    original: item.shape.clone(),
                })
            });
            self.selected = found.as_ref().and_then(|d| d.id);
            let within = Rect::from_min_size(Pos2::ZERO, layer.size).contains(start);
            self.drag = found.or_else(|| {
                within.then(|| Drag {
                    handle: Handle::New,
                    start,
                    id: None,
                    original: Shape::Rectangle {
                        x: 0.0,
                        y: 0.0,
                        w: 0.0,
                        h: 0.0,
                        label: Some(self.label.clone()).filter(|l| !l.is_empty()),
                        color: None,
                    },
                })
            });
        }
        if response.clicked_by(PointerButton::Primary) {
            response.request_focus();
            self.selected = grabbed.map(|g| g.0);
        }
        if let Some(drag) = &self.drag
            && response.drag_stopped_by(PointerButton::Primary)
        {
            let to = ui.input(|i| i.pointer.interact_pos()).map(image);
            let shape = dragged(
                geometry(&drag.original),
                drag.handle,
                drag.start,
                to.unwrap_or(drag.start),
                layer.size,
            );
            let shape = with_geometry(&drag.original, shape);
            let id = drag.id;
            let empty = geometry(&shape)[2] < 1.0 || geometry(&shape)[3] < 1.0;
            self.drag = None;
            // A rectangle without an area is a slip of the hand.
            if !(id.is_none() && empty) && !shown.iter().any(|i| Some(i.id) == id && i.shape == shape)
            {
                self.send(layer, id, shape);
            }
        }
        self.keys(ui, response, layer);
        self.drag.is_some() || grabbed.is_some()
    }

    /// The keyboard, while the pointer is over the image or it has the focus.
    fn keys(&mut self, ui: &mut Ui, response: &Response, layer: &Layer) {
        let focused = ui.memory(|m| m.focused());
        if focused.is_some_and(|id| id != response.id) || !(response.hovered() || focused.is_some())
        {
            return;
        }
        if focused.is_some() {
            let filter = egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
                ..Default::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
        }
        let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || pressed(Modifiers::COMMAND, Key::Y)
        {
            self.changes.push(Change::Redo);
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            self.changes.push(Change::Undo);
        }
        if pressed(Modifiers::NONE, Key::Escape) && self.drag.take().is_none() {
            self.selected = None;
        }
        let Some(id) = self.selected else { return };
        if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
            self.remove(id);
            return;
        }
        let mut by = Vec2::ZERO;
        for (key, direction) in [
            (Key::ArrowLeft, egui::vec2(-1.0, 0.0)),
            (Key::ArrowRight, egui::vec2(1.0, 0.0)),
            (Key::ArrowUp, egui::vec2(0.0, -1.0)),
            (Key::ArrowDown, egui::vec2(0.0, 1.0)),
        ] {
            // By ten pixels with shift.
            if pressed(Modifiers::SHIFT, key) {
                by += direction * 10.0;
            } else if pressed(Modifiers::NONE, key) {
                by += direction;
            }
        }
        if by != Vec2::ZERO
            && let Some(item) = self.shown(layer).into_iter().find(|i| i.id == id)
        {
            let from = Pos2::ZERO;
            let moved = dragged(geometry(&item.shape), Handle::Move, from, from + by, layer.size);
            self.send(layer, Some(id), with_geometry(&item.shape, moved));
        }
    }

    /// The annotations as they are being dragged, the new one among them.
    pub(crate) fn preview(&mut self, ui: &Ui, layer: &Layer, origin: Pos2, scale: f32) -> Vec<Item> {
        let mut items = self.shown(layer);
        let to = ui.input(|i| i.pointer.interact_pos());
        let (Some(drag), Some(to)) = (&self.drag, to) else {
            return items;
        };
        let to = ((to - origin) / scale).to_pos2();
        let shape = dragged(
            geometry(&drag.original),
            drag.handle,
            drag.start,
            to,
            layer.size,
        );
        let shape = with_geometry(&drag.original, shape);
        match items.iter_mut().find(|i| Some(i.id) == drag.id) {
            Some(item) => item.shape = shape,
            None => items.push(Item {
                id: 0,
                index: None,
                shape,
            }),
        }
        items
    }

    /// The tools, in the bar of the tab.
    pub(crate) fn toolbar(&mut self, ui: &mut Ui, node: &str, view: &NodeAnnotations) {
        let named = |response: &Response, name: &str, selected: bool| {
            let label = format!("{name} of {node}");
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, selected, &label)
            });
        };
        for (tool, name, text, hint) in [
            (
                Tool::Rectangle,
                "rectangle tool",
                format!("{} Rectangle", icons::RECTANGLE),
                "Drag to draw a rectangle, or to move or resize one. Delete removes the \
                 selected one, arrows move it. Drag with another button to pan",
            ),
            (Tool::Pan, "pan tool", format!("{} Pan", icons::PAN), "Drag to pan"),
        ] {
            let chosen = self.tool == tool;
            let button = ui.selectable_label(chosen, text).on_hover_text(hint);
            named(&button, name, chosen);
            if button.clicked() {
                self.tool = tool;
                self.drag = None;
            }
        }
        for (enabled, change, name, text, hint) in [
            (view.undo, Change::Undo, "undo", icons::UNDO, "Undo (Ctrl+Z)"),
            (view.redo, Change::Redo, "redo", icons::REDO, "Redo (Ctrl+Shift+Z)"),
        ] {
            let button = ui
                .add_enabled(enabled, egui::Button::new(text))
                .on_hover_text(hint);
            named(&button, name, false);
            if button.clicked() {
                self.changes.push(change);
            }
        }
        ui.label("Label:");
        let field = egui::TextEdit::singleline(&mut self.label)
            .desired_width(100.0)
            .hint_text("none");
        ui.add(field)
            .on_hover_text("The label of rectangles you draw")
            .widget_info(|| {
                let label = format!("new label of {node}");
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, label)
            });
    }

    /// All annotations of the image, to select, edit and remove them.
    pub(crate) fn list(&mut self, ui: &mut Ui, node: &str, layer: &Layer) {
        let items = self.shown(layer);
        ui.strong(format!("Rectangles ({})", layer.items.len()));
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // New ones which the database has not given an id yet are left out.
                for (number, item) in items.iter().filter(|i| i.id != 0).enumerate() {
                    ui.separator();
                    self.row(ui, node, layer, number + 1, item);
                }
            });
    }

    fn row(&mut self, ui: &mut Ui, node: &str, layer: &Layer, number: usize, item: &Item) {
        let id = item.id;
        let named = |response: &Response, role, what: &str| {
            let label = format!("{what} of annotation {number} of {node}");
            response.widget_info(|| egui::WidgetInfo::labeled(role, true, &label));
        };
        let mut shape = item.shape.clone();
        let Shape::Rectangle {
            x,
            y,
            w,
            h,
            label,
            color,
        } = &mut shape;
        // Whether a field is done with.
        let mut commit = false;
        let mut changed = false;
        let mut watch = |response: &Response| {
            changed |= response.changed();
            commit |= response.lost_focus() || response.drag_stopped();
        };
        let mut select = false;
        let mut remove = false;
        ui.horizontal(|ui| {
            let chosen = self.selected == Some(id);
            let button = ui.selectable_label(chosen, format!("{number}"));
            named(&button, egui::Role::Button, "selection");
            select = button.clicked();
            let mut text = label.clone().unwrap_or_default();
            let field = egui::TextEdit::singleline(&mut text)
                .desired_width(110.0)
                .hint_text("label");
            let response = ui.add(field);
            named(&response, egui::Role::TextInput, "label");
            watch(&response);
            *label = Some(text).filter(|t| !t.is_empty());
            let mut text = color.clone().unwrap_or_default();
            let valid = text.is_empty() || plexure_core::parse_color(&text).is_some();
            let field = egui::TextEdit::singleline(&mut text)
                .desired_width(64.0)
                .text_color_opt((!valid).then_some(ui.visuals().error_fg_color))
                .hint_text("color");
            let response = ui.add(field).on_hover_text("#rrggbb or a name such as red");
            named(&response, egui::Role::TextInput, "color");
            watch(&response);
            *color = Some(text).filter(|t| !t.is_empty());
            let button = ui.button(icons::CLEAR).on_hover_text("Remove");
            named(&button, egui::Role::Button, "removal");
            remove = button.clicked();
        });
        let size = layer.size;
        ui.horizontal(|ui| {
            for (name, value, most) in [
                ("x", x, size.x),
                ("y", y, size.y),
                ("w", w, size.x),
                ("h", h, size.y),
            ] {
                ui.label(name);
                let drag = egui::DragValue::new(value)
                    .range(0.0..=f64::from(most))
                    .max_decimals(1)
                    .update_while_editing(false);
                let response = ui.add(drag);
                named(&response, egui::Role::SpinButton, name);
                watch(&response);
            }
        });
        if remove {
            self.editing = None;
            self.remove(id);
            return;
        }
        if select {
            self.selected = Some(id);
        }
        if changed {
            self.editing = Some((id, shape));
            self.selected = Some(id);
        }
        if commit
            && let Some((editing, shape)) = self.editing.clone()
            && editing == id
        {
            self.editing = None;
            let before = layer.items.iter().find(|i| i.id == id);
            if before.is_some_and(|i| i.shape != shape) && shape.validate().is_ok() {
                self.send(layer, Some(id), shape);
            }
        }
    }
}

/// Draws the handles of the selected rectangle, which is at `rect`.
pub(crate) fn draw_selection(painter: &egui::Painter, rect: Rect) {
    for x in [rect.left(), rect.center().x, rect.right()] {
        for y in [rect.top(), rect.center().y, rect.bottom()] {
            if (x, y) == (rect.center().x, rect.center().y) {
                continue;
            }
            let handle = Rect::from_center_size(egui::pos2(x, y), Vec2::splat(7.0));
            painter.rect(
                handle,
                1.0,
                Color32::WHITE,
                egui::Stroke::new(1.0, Color32::BLACK),
                egui::StrokeKind::Middle,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_keeps_rectangles_whole_and_within_the_image() {
        let size = egui::vec2(100.0, 50.0);
        let p = egui::pos2;
        let rect = [10.0, 10.0, 20.0, 10.0];
        let drag = |handle, from, to| dragged(rect, handle, from, to, size);
        assert_eq!(
            drag(Handle::Move, p(15.0, 15.0), p(215.0, -15.0)),
            [80.0, 0.0, 20.0, 10.0]
        );
        // The right edge beyond the left one.
        assert_eq!(
            drag(Handle::Edges(1, 0), p(30.0, 15.0), p(5.0, 40.0)),
            [5.0, 10.0, 5.0, 10.0]
        );
        assert_eq!(
            drag(Handle::Edges(-1, -1), p(10.0, 10.0), p(-10.0, 12.0)),
            [0.0, 12.0, 30.0, 8.0]
        );
        assert_eq!(
            drag(Handle::New, p(40.4, 30.0), p(20.0, 80.0)),
            [20.0, 30.0, 20.0, 20.0]
        );
    }
}
