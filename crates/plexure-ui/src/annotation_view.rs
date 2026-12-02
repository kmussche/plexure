//! Editing the tables of metadata of a node with `@image(annotate=...)` in the
//! tab of its images: drawing, moving, reshaping and removing rectangles,
//! points and polygons with the mouse and keyboard, and a list of the records
//! to edit at the side, with forms for the fields of the model. What the user
//! does is sent as [`Change`]s; the records themselves are in the snapshot.
//! Nothing is kept before the user saves: Save and Revert are in the bar.

use crate::icons;
use std::collections::BTreeMap;
use egui::{Color32, CursorIcon, Key, Modifiers, PointerButton, Pos2, Rect, Response, Ui, Vec2};
use plexure_core::annotations::Item;
use plexure_core::graph::{LayerField, Metadata as Declared, ShapeKind};
use plexure_core::value::{Kind, ValueType};
use plexure_core::{Change, NodeAnnotations, Shape};

/// How near to an edge, in points, the pointer takes hold of it.
const REACH: f32 = 6.0;

/// For how long, in seconds, a change is shown which the annotations do not
/// have: one which was refused is to disappear again.
const EXPECTED: f64 = 3.0;

/// What the mouse does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Tool {
    /// Draws shapes of the layer, and moves and reshapes those there are.
    #[default]
    Draw,
    /// Pans the image, as without annotations.
    Pan,
}

/// Which part of a shape is dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    Move,
    /// The edges of a rectangle which follow the pointer: -1 the left or top
    /// one, 1 the right or bottom one, 0 neither.
    Edges(i8, i8),
    /// A corner of a polygon.
    Corner(usize),
    /// A new corner of a polygon, after this one.
    NewCorner(usize),
    /// A new shape, from where the drag started.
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
    /// The layer which is drawn and edited.
    pub layer: usize,
    /// The label of shapes to be drawn.
    pub label: String,
    /// What the fields of new ones of each layer have, as entered.
    drafts: BTreeMap<usize, Vec<String>>,
    selected: Option<i64>,
    drag: Option<Drag>,
    /// The corners of a polygon being drawn.
    corners: Vec<[f64; 2]>,
    /// A change which was sent, shown until the annotations change: what it is
    /// of (`None` for a new one), and what they were.
    sent: Option<(Option<i64>, Item, Vec<Item>)>,
    /// When it is given up on; set when it is first shown.
    until: Option<f64>,
    /// An item being edited in the list.
    editing: Option<Item>,
    /// What the user did, to be sent.
    changes: Vec<Change>,
    /// [`NodeAnnotations::at`], the image of the batch and the layer this is
    /// about.
    about: (String, u64, usize),
}

/// The annotations of one layer shown on an image.
pub(crate) struct Layer {
    /// Its place among the layers of the node.
    pub number: usize,
    /// What its records have on the image, if anything.
    pub shape: Option<ShapeKind>,
    /// More than one record for the same image.
    pub many: bool,
    pub items: Vec<Item>,
    /// The image of the batch.
    pub index: u64,
    /// Width and height of the image.
    pub size: Vec2,
    /// Those of a custom model.
    pub fields: Vec<LayerField>,
    /// What other things draw on the image which the user can take over: shapes
    /// of the kind the table has, which it has no record of.
    pub proposals: Vec<Shape>,
}

/// What an annotation is drawn as: with the first chosen value of its model as
/// label, if the shape has none, which also gives it a color.
pub(crate) fn drawn(item: &Item, fields: &[LayerField]) -> Option<Shape> {
    let mut shape = item.shape.clone()?;
    if shape.label().is_none() {
        let chosen = fields.iter().position(|f| f.choices.is_some());
        let value = chosen.and_then(|i| item.values.get(i));
        *shape.texts_mut().0 = value.filter(|v| !v.is_empty()).cloned();
    }
    Some(shape)
}

/// A widget for the value of a field; returns whether it was changed and
/// whether that is done with.
fn field_widget(ui: &mut Ui, field: &LayerField, text: &mut String, label: &str) -> (bool, bool) {
    let named = |response: &Response, role| {
        response.widget_info(|| egui::WidgetInfo::labeled(role, true, label));
    };
    match field.kind() {
        Some(Kind::Choice(choices)) => {
            let mut changed = false;
            let combo = egui::ComboBox::from_id_salt(label)
                .selected_text(if text.is_empty() { "none".to_owned() } else { text.clone() })
                .close_behavior(match choices.multiple {
                    true => egui::PopupCloseBehavior::CloseOnClickOutside,
                    false => egui::PopupCloseBehavior::CloseOnClick,
                })
                .show_ui(ui, |ui| {
                    let mut chosen = choices.indices(text).unwrap_or_default();
                    for (i, option) in (0_u32..).zip(&choices.options) {
                        let mut on = chosen.contains(&i);
                        if choices.multiple {
                            if ui.checkbox(&mut on, option).changed() {
                                chosen.retain(|&c| c != i);
                                if on {
                                    chosen.push(i);
                                    chosen.sort_unstable();
                                }
                                *text = choices.text(&chosen);
                                changed = true;
                            }
                        } else if ui.selectable_label(on, option).clicked() && !on {
                            *text = option.clone();
                            changed = true;
                        }
                    }
                });
            named(&combo.response, egui::Role::ComboBox);
            (changed, changed)
        }
        Some(Kind::Value(ValueType::Bool)) => {
            let mut on = text == "true";
            let response = ui.checkbox(&mut on, "");
            named(&response, egui::Role::CheckBox);
            if response.changed() {
                *text = on.to_string();
            }
            (response.changed(), response.changed())
        }
        kind => {
            let valid = kind.is_some_and(|k| k.parse(text).is_ok());
            let number = !matches!(kind, Some(Kind::Value(ValueType::Str)));
            let field = egui::TextEdit::singleline(text)
                .desired_width(if number { 56.0 } else { 150.0 })
                .text_color_opt((!valid).then_some(ui.visuals().error_fg_color));
            let response = ui.add(field);
            named(&response, egui::Role::TextInput);
            (response.changed(), response.lost_focus())
        }
    }
}

/// A shape without a size at (0, 0), to be dragged into one.
fn new_shape(kind: ShapeKind, label: Option<String>) -> Shape {
    let color = None;
    match kind {
        ShapeKind::Rectangle => Shape::Rectangle {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            label,
            color,
        },
        ShapeKind::Point => Shape::Point {
            x: 0.0,
            y: 0.0,
            label,
            color,
        },
        ShapeKind::Polygon => Shape::Polygon {
            points: Vec::new(),
            label,
            color,
        },
    }
}

/// Whether two shapes are in the same place, whatever their labels and colors.
pub(crate) fn same_place(a: &Shape, b: &Shape) -> bool {
    match (a, b) {
        (Shape::Rectangle { x, y, w, h, .. }, Shape::Rectangle { x: x2, y: y2, w: w2, h: h2, .. }) => {
            (x, y, w, h) == (x2, y2, w2, h2)
        }
        (Shape::Point { x, y, .. }, Shape::Point { x: x2, y: y2, .. }) => (x, y) == (x2, y2),
        (Shape::Polygon { points, .. }, Shape::Polygon { points: other, .. }) => points == other,
        _ => false,
    }
}

/// The smallest rectangle around a shape, in image pixels.
pub(crate) fn bounds(shape: &Shape) -> Rect {
    let p = |x: f64, y: f64| egui::pos2(x as f32, y as f32);
    match shape {
        &Shape::Rectangle { x, y, w, h, .. } => Rect::from_min_max(p(x, y), p(x + w, y + h)),
        &Shape::Point { x, y, .. } => Rect::from_min_max(p(x, y), p(x, y)),
        Shape::Polygon { points, .. } => {
            let mut bounds = Rect::NOTHING;
            for &[x, y] in points {
                bounds.extend_with(p(x, y));
            }
            bounds
        }
    }
}

/// The nearest whole pixel within an image of `size`.
fn pixel(at: Pos2, size: Vec2) -> [f64; 2] {
    [
        f64::from(at.x.round().clamp(0.0, size.x)),
        f64::from(at.y.round().clamp(0.0, size.y)),
    ]
}

/// `shape` moved by whole pixels, as far as it stays within the image.
fn moved(shape: &Shape, by: Vec2, size: Vec2) -> Shape {
    let bounds = bounds(shape);
    // Not at all where it is larger than the image.
    let within = |by: f32, low: f32, high: f32| {
        let (least, most) = (-low, high);
        f64::from(by.round().clamp(least.min(0.0), most.max(0.0)))
    };
    let dx = within(by.x, bounds.left(), size.x - bounds.right());
    let dy = within(by.y, bounds.top(), size.y - bounds.bottom());
    let mut shape = shape.clone();
    match &mut shape {
        Shape::Rectangle { x, y, .. } | Shape::Point { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
        Shape::Polygon { points, .. } => {
            for point in points {
                point[0] += dx;
                point[1] += dy;
            }
        }
    }
    shape
}

/// The shape after dragging `handle` of `original` from `start` to `to`, all in
/// image pixels, which have `size`. It stays within the image.
fn dragged(original: &Shape, handle: Handle, start: Pos2, to: Pos2, size: Vec2) -> Shape {
    // Whole pixels, which is what is meant when zoomed in on them.
    let by = (to - start).round();
    let between = |a: f64, b: f64, most: f32| {
        let most = f64::from(most);
        let (a, b) = (a.clamp(0.0, most), b.clamp(0.0, most));
        (a.min(b), (a - b).abs())
    };
    let mut shape = original.clone();
    match (&mut shape, handle) {
        (Shape::Polygon { points, .. }, Handle::Corner(i)) => {
            if let Some(corner) = points.get_mut(i) {
                *corner = pixel(to, size);
            }
        }
        (Shape::Polygon { points, .. }, Handle::NewCorner(i)) => {
            points.insert((i + 1).min(points.len()), pixel(to, size));
        }
        (Shape::Rectangle { x, y, w, h, .. }, Handle::Edges(horizontal, vertical)) => {
            let moved = |edge: i8, wanted: i8, by: f32| match edge == wanted {
                true => f64::from(by),
                false => 0.0,
            };
            (*x, *w) = between(
                *x + moved(horizontal, -1, by.x),
                *x + *w + moved(horizontal, 1, by.x),
                size.x,
            );
            (*y, *h) = between(
                *y + moved(vertical, -1, by.y),
                *y + *h + moved(vertical, 1, by.y),
                size.y,
            );
        }
        (Shape::Rectangle { x, y, w, h, .. }, Handle::New) => {
            let (start, to) = (pixel(start, size), pixel(to, size));
            (*x, *w) = between(start[0], to[0], size.x);
            (*y, *h) = between(start[1], to[1], size.y);
        }
        (Shape::Point { x, y, .. }, Handle::New) => [*x, *y] = pixel(to, size),
        _ => return moved(original, by, size),
    }
    shape
}

/// Whether `at` is within the polygon.
fn inside(points: &[[f64; 2]], at: Pos2) -> bool {
    let (x, y) = (f64::from(at.x), f64::from(at.y));
    let edges = points.iter().zip(points.iter().cycle().skip(1));
    let crossed = edges.filter(|&(&[x0, y0], &[x1, y1])| {
        (y0 > y) != (y1 > y) && x < x0 + (y - y0) / (y1 - y0) * (x1 - x0)
    });
    crossed.count() % 2 == 1
}

fn corner(point: [f64; 2]) -> Pos2 {
    egui::pos2(point[0] as f32, point[1] as f32)
}

/// The middle of the edge after corner `i`.
fn middle(points: &[[f64; 2]], i: usize) -> Pos2 {
    let (a, b) = (points[i], points[(i + 1) % points.len()]);
    corner(a).lerp(corner(b), 0.5)
}

/// What taking hold of `shape` at `at` would drag, with `reach` in image pixels.
fn hold(shape: &Shape, at: Pos2, reach: f32, selected: bool) -> Option<Handle> {
    match shape {
        Shape::Rectangle { .. } => {
            let rect = bounds(shape);
            if !rect.expand(reach).contains(at) {
                return None;
            }
            // The nearer edge, if both are in reach.
            let edge = |at: f32, low: f32, high: f32| {
                let (to_low, to_high) = ((at - low).abs(), (at - high).abs());
                match to_low.min(to_high) {
                    near if near > reach => 0,
                    _ if to_low < to_high => -1,
                    _ => 1,
                }
            };
            let horizontal = edge(at.x, rect.left(), rect.right());
            let vertical = edge(at.y, rect.top(), rect.bottom());
            Some(match (horizontal, vertical) {
                (0, 0) => Handle::Move,
                edges => Handle::Edges(edges.0, edges.1),
            })
        }
        Shape::Point { .. } => {
            let near = bounds(shape).center().distance(at) <= reach * 1.5;
            near.then_some(Handle::Move)
        }
        Shape::Polygon { points, .. } => {
            let near = |p: Pos2| p.distance(at) <= reach;
            if let Some(i) = points.iter().position(|&p| near(corner(p))) {
                return Some(Handle::Corner(i));
            }
            // Only of the selected one are the middles shown.
            let middle = (0..points.len()).find(|&i| near(middle(points, i)));
            if let Some(i) = middle.filter(|_| selected) {
                return Some(Handle::NewCorner(i));
            }
            inside(points, at).then_some(Handle::Move)
        }
    }
}

impl Annotator {
    /// Forgets what was about other annotations.
    pub(crate) fn follow(&mut self, view: &NodeAnnotations, index: u64) {
        self.layer = self.layer.min(view.layers.len().saturating_sub(1));
        let about = (view.at.clone().unwrap_or_default(), index, self.layer);
        if self.about != about {
            self.about = about;
            self.selected = None;
            self.drag = None;
            self.corners.clear();
            self.sent = None;
            self.editing = None;
        }
    }

    /// The corners of the polygon being drawn, in image pixels.
    pub(crate) fn outline(&self) -> Vec<Pos2> {
        self.corners.iter().map(|&p| corner(p)).collect()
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
        let sent = self.sent.iter().map(|(id, item, _)| (*id, item));
        let editing = self.editing.iter().map(|item| (Some(item.id), item));
        for (id, changed) in sent.chain(editing) {
            match items.iter_mut().find(|i| Some(i.id) == id) {
                Some(item) => item.clone_from(changed),
                // Not one of the database.
                None => items.push(changed.clone()),
            }
        }
        items
    }

    pub(crate) fn selected(&self) -> Option<i64> {
        self.selected
    }

    /// What the fields of a new annotation of `layer` are to have.
    fn draft(&mut self, number: usize, fields: &[LayerField]) -> &mut Vec<String> {
        let draft = self.drafts.entry(number).or_default();
        // Another model after a reload.
        if draft.len() != fields.len() {
            *draft = fields.iter().map(|f| f.default.clone()).collect();
        }
        draft
    }

    /// Sends a new annotation, or what `id` has become: `shape` with `values`,
    /// or those it has.
    fn send(&mut self, layer: &Layer, id: Option<i64>, shape: Shape, values: Option<Vec<String>>) {
        self.send_record(layer, id, Some(shape), values);
    }

    /// Sends a new record, or what `id` has become: `shape` with `values`, or
    /// those it has. Where a table has one record per image, what is made is
    /// the new state of that one.
    fn send_record(
        &mut self,
        layer: &Layer,
        id: Option<i64>,
        shape: Option<Shape>,
        values: Option<Vec<String>>,
    ) {
        let id = id.or_else(|| {
            let first = layer.items.first();
            first.filter(|_| !layer.many).map(|i| i.id)
        });
        let values = values.unwrap_or_else(|| {
            let found = id.and_then(|id| layer.items.iter().find(|i| i.id == id));
            match found {
                Some(item) => item.values.clone(),
                None => self.draft(layer.number, &layer.fields).clone(),
            }
        });
        self.changes.push(match id {
            Some(id) => Change::Update {
                layer: layer.number,
                id,
                shape: shape.clone(),
                values: values.clone(),
            },
            None => Change::Add {
                layer: layer.number,
                index: Some(layer.index),
                shape: shape.clone(),
                values: values.clone(),
            },
        });
        let item = Item {
            id: id.unwrap_or(0),
            index: None,
            shape,
            values,
            unsaved: true,
        };
        self.sent = Some((id, item, layer.items.clone()));
        self.until = None;
    }

    fn remove(&mut self, layer: &Layer, id: i64) {
        self.changes.push(Change::Remove {
            layer: layer.number,
            id,
        });
        if self.selected == Some(id) {
            self.selected = None;
        }
    }

    /// What taking hold at `pointer` (in image pixels, `scale` points each) would
    /// drag.
    fn grab(&self, items: &[Item], pointer: Pos2, scale: f32) -> Option<(i64, Handle)> {
        let reach = REACH / scale;
        let held = items.iter().filter_map(|item| {
            let shape = item.shape.as_ref()?;
            let selected = Some(item.id) == self.selected;
            let handle = hold(shape, pointer, reach, selected)?;
            Some((item, shape, handle, selected))
        });
        // The selected one first, then the smallest, which the others would hide.
        let first = held.min_by(|(_, a, _, a_selected), (_, b, _, b_selected)| {
            b_selected
                .cmp(a_selected)
                .then(bounds(a).area().total_cmp(&bounds(b).area()))
        })?;
        Some((first.0.id, first.2))
    }

    /// Makes a polygon of the corners drawn, if there are enough.
    fn close(&mut self, layer: &Layer) {
        if self.corners.len() < 3 {
            return;
        }
        let mut shape = new_shape(ShapeKind::Polygon, self.new_label());
        if let Shape::Polygon { points, .. } = &mut shape {
            *points = std::mem::take(&mut self.corners);
        }
        self.send(layer, None, shape, None);
    }

    fn new_label(&self) -> Option<String> {
        Some(self.label.clone()).filter(|l| !l.is_empty())
    }

    /// Deals with the mouse and keyboard on the image, whose pixel (0, 0) is at
    /// `origin` on the screen, `scale` points each. Returns whether the pointer
    /// is over an annotation or is making one.
    pub(crate) fn interact(
        &mut self,
        ui: &mut Ui,
        response: &Response,
        layer: &Layer,
        origin: Pos2,
        scale: f32,
    ) -> bool {
        let Some(kind) = layer.shape else {
            return false;
        };
        if self.tool == Tool::Pan {
            return false;
        }
        let image = |p: Pos2| ((p - origin) / scale).to_pos2();
        let whole = Rect::from_min_size(Pos2::ZERO, layer.size);
        let shown = self.shown(layer);
        let pointer = response.hover_pos().map(image);
        // With Ctrl a new one is made, also within another.
        let modifiers = ui.input(|i| i.modifiers);
        let fresh = modifiers.command || !self.corners.is_empty();
        let grabbed = pointer
            .filter(|_| !fresh)
            .and_then(|p| self.grab(&shown, p, scale));
        let handle = self.drag.as_ref().map(|d| d.handle).or(grabbed.map(|g| g.1));
        if response.hovered() || self.drag.is_some() {
            ui.ctx().set_cursor_icon(match handle {
                Some(Handle::Move) => CursorIcon::Move,
                Some(Handle::Edges(0, _)) => CursorIcon::ResizeVertical,
                Some(Handle::Edges(_, 0)) => CursorIcon::ResizeHorizontal,
                Some(Handle::Edges(x, y)) if x == y => CursorIcon::ResizeNwSe,
                Some(Handle::Edges(..)) => CursorIcon::ResizeNeSw,
                Some(Handle::Corner(_) | Handle::NewCorner(_)) => CursorIcon::PointingHand,
                Some(Handle::New) | None => CursorIcon::Crosshair,
            });
        }
        // Where the drag started, not where the pointer is once it counts as one.
        let pressed = ui.input(|i| i.pointer.press_origin()).map(image);
        if response.drag_started_by(PointerButton::Primary)
            && self.corners.is_empty()
            && let Some(start) = pressed
        {
            response.request_focus();
            let held = self
                .grab(&shown, start, scale)
                .filter(|_| !modifiers.command);
            let found = held.and_then(|(id, handle)| {
                let item = shown.iter().find(|i| i.id == id)?;
                Some(Drag {
                    handle,
                    start,
                    id: Some(id),
                    original: item.shape.clone()?,
                })
            });
            self.selected = found.as_ref().and_then(|d| d.id);
            // Polygons are drawn by clicking.
            let draws = kind != ShapeKind::Polygon && whole.contains(start);
            self.drag = found.or_else(|| {
                draws.then(|| Drag {
                    handle: Handle::New,
                    start,
                    id: None,
                    original: new_shape(kind, self.new_label()),
                })
            });
        }
        if response.clicked_by(PointerButton::Primary)
            && let Some(at) = response.interact_pointer_pos().map(image)
        {
            response.request_focus();
            self.click(layer, kind, &shown, at, grabbed, modifiers, scale);
        }
        if response.double_clicked() {
            self.close(layer);
        }
        if let Some(drag) = &self.drag
            && response.drag_stopped_by(PointerButton::Primary)
        {
            let to = ui.input(|i| i.pointer.interact_pos()).map(image);
            let to = to.unwrap_or(drag.start);
            let shape = dragged(&drag.original, drag.handle, drag.start, to, layer.size);
            let id = drag.id;
            self.drag = None;
            // A rectangle without an area is a slip of the hand.
            let slip = match &shape {
                Shape::Rectangle { w, h, .. } => id.is_none() && (*w < 1.0 || *h < 1.0),
                _ => false,
            };
            let same = |i: &Item| Some(i.id) == id && i.shape.as_ref() == Some(&shape);
            if !slip && !shown.iter().any(same) {
                self.send(layer, id, shape, None);
            }
        }
        self.keys(ui, response, layer);
        self.drag.is_some() || grabbed.is_some() || !self.corners.is_empty()
    }

    /// A click at `at`, in image pixels.
    #[allow(clippy::too_many_arguments)]
    fn click(
        &mut self,
        layer: &Layer,
        kind: ShapeKind,
        shown: &[Item],
        at: Pos2,
        grabbed: Option<(i64, Handle)>,
        modifiers: Modifiers,
        scale: f32,
    ) {
        let within = Rect::from_min_size(Pos2::ZERO, layer.size).contains(at);
        let near = |point: [f64; 2]| corner(point).distance(at) <= REACH / scale;
        if let Some((id, handle)) = grabbed {
            self.selected = Some(id);
            // Shift removes a corner, while three are left.
            if modifiers.shift
                && let Handle::Corner(i) = handle
                && let Some(item) = shown.iter().find(|item| item.id == id)
                && let Some(mut shape) = item.shape.clone()
            {
                if let Shape::Polygon { points, .. } = &mut shape
                    && points.len() > 3
                    && i < points.len()
                {
                    points.remove(i);
                    self.send(layer, Some(id), shape, None);
                }
            }
            return;
        }
        self.selected = None;
        match kind {
            ShapeKind::Rectangle => {}
            ShapeKind::Point if within => {
                let shape = new_shape(ShapeKind::Point, self.new_label());
                let shape = dragged(&shape, Handle::New, at, at, layer.size);
                self.send(layer, None, shape, None);
            }
            ShapeKind::Polygon => {
                if self.corners.len() >= 3 && near(self.corners[0]) {
                    self.close(layer);
                } else if (within || !self.corners.is_empty())
                    // The second click of a double click.
                    && !self.corners.last().is_some_and(|&last| near(last))
                {
                    self.corners.push(pixel(at, layer.size));
                }
            }
            ShapeKind::Point => {}
        }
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
        if pressed(Modifiers::COMMAND, Key::S) {
            self.changes.push(Change::Save);
        }
        // Of the polygon being drawn.
        if !self.corners.is_empty() {
            if pressed(Modifiers::NONE, Key::Enter) {
                self.close(layer);
            } else if pressed(Modifiers::NONE, Key::Escape) {
                self.corners.clear();
            } else if pressed(Modifiers::NONE, Key::Backspace) {
                self.corners.pop();
            }
            return;
        }
        if pressed(Modifiers::NONE, Key::Escape) && self.drag.take().is_none() {
            self.selected = None;
        }
        let Some(id) = self.selected else { return };
        if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
            self.remove(layer, id);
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
            && let Some(shape) = &item.shape
        {
            let shape = moved(shape, by, layer.size);
            self.send(layer, Some(id), shape, None);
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
        let shape = dragged(&drag.original, drag.handle, drag.start, to, layer.size);
        match items.iter_mut().find(|i| Some(i.id) == drag.id) {
            Some(item) => item.shape = Some(shape),
            None => items.push(Item {
                id: 0,
                index: None,
                shape: Some(shape),
                values: self
                    .drafts
                    .get(&layer.number)
                    .cloned()
                    .unwrap_or_default(),
                unsaved: true,
            }),
        }
        items
    }

    /// The tools, in the bar of the tab: one to draw each layer which has
    /// shapes, panning, undo and redo, and saving what was changed.
    pub(crate) fn toolbar(
        &mut self,
        ui: &mut Ui,
        node: &str,
        layers: &[Declared],
        view: &NodeAnnotations,
    ) {
        let named = |response: &Response, name: &str, selected: bool| {
            let label = format!("{name} of {node}");
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, selected, &label)
            });
        };
        let mut shapes = false;
        for (number, layer) in layers.iter().enumerate() {
            let Some(region) = &layer.region else {
                continue;
            };
            shapes = true;
            let (icon, hint) = match region.shape {
                ShapeKind::Rectangle => (
                    icons::RECTANGLE,
                    "Drag to draw a rectangle, or to move or resize one",
                ),
                ShapeKind::Point => (icons::POINT, "Click to add a point, or drag one"),
                ShapeKind::Polygon => (
                    icons::POLYGON,
                    "Click the corners; Enter, a double click or the first corner closes \
                     it. Drag corners, or the middle of an edge for a new one; Shift+click \
                     removes a corner",
                ),
            };
            let chosen = self.tool == Tool::Draw && self.layer == number;
            let button = ui
                .selectable_label(chosen, format!("{icon} {}", layer.name))
                .on_hover_text(format!(
                    "{hint}. Delete removes the selected one, arrows move it, Ctrl makes \
                     a new one within another. Drag with another button to pan"
                ));
            named(&button, &format!("{} tool", layer.name.to_lowercase()), chosen);
            if button.clicked() {
                self.tool = Tool::Draw;
                self.layer = number;
                self.drag = None;
            }
        }
        if shapes {
            let panning = self.tool == Tool::Pan;
            let pan = ui
                .selectable_label(panning, format!("{} Pan", icons::PAN))
                .on_hover_text("Drag to pan");
            named(&pan, "pan tool", panning);
            if pan.clicked() {
                self.tool = Tool::Pan;
                self.drag = None;
                self.corners.clear();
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
        let unsaved: usize = view.unsaved.iter().sum();
        let save = ui
            .add_enabled(unsaved > 0, egui::Button::new(format!("{} Save", icons::STORED)))
            .on_hover_text("Save the changes of all values of the parameters (Ctrl+S)");
        named(&save, "save", false);
        if save.clicked() {
            self.changes.push(Change::Save);
        }
        let revert = ui
            .add_enabled(unsaved > 0, egui::Button::new(format!("{} Revert", icons::RESET_VIEW)))
            .on_hover_text("Drop all changes which are not saved");
        named(&revert, "revert", false);
        if revert.clicked() {
            self.changes.push(Change::Revert);
        }
        if unsaved > 0 {
            let text = egui::RichText::new(format!("{unsaved} not saved")).color(ui.visuals().warn_fg_color);
            ui.label(text).widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Label, true, format!("unsaved of {node}"))
            });
        }
        for (layer, why) in layers.iter().zip(&view.unusable) {
            if let Some(why) = why {
                let text = format!("{}: cannot be used: {why}", layer.name);
                ui.colored_label(ui.visuals().error_fg_color, text);
            }
        }
        if let Some(declared) = layers.get(self.layer).filter(|l| l.region.is_some()) {
            for (i, field) in declared.fields.iter().enumerate() {
                ui.label(format!("{}:", field.name));
                let label = format!("new {} of {node}", field.name);
                let number = self.layer;
                let draft = self.draft(number, &declared.fields);
                if let Some(text) = draft.get_mut(i) {
                    field_widget(ui, field, text, &label);
                }
            }
        }
        if shapes {
            ui.label("Label:");
            let field = egui::TextEdit::singleline(&mut self.label)
                .desired_width(100.0)
                .hint_text("none");
            ui.add(field)
                .on_hover_text("The label of what you draw")
                .widget_info(|| {
                    let label = format!("new label of {node}");
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, label)
                });
        }
    }

    /// All records of the image of the layer, to select, edit and remove them,
    /// with a tab per layer.
    pub(crate) fn list(
        &mut self,
        ui: &mut Ui,
        node: &str,
        layers: &[Declared],
        counts: &[usize],
        layer: &Layer,
    ) {
        let items = self.shown(layer);
        if layers.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                for (number, (declared, count)) in layers.iter().zip(counts).enumerate() {
                    let chosen = layer.number == number;
                    let text = format!("{} ({count})", declared.name);
                    let tab = ui.selectable_label(chosen, text);
                    tab.widget_info(|| {
                        let label = format!("{} list of {node}", declared.name.to_lowercase());
                        egui::WidgetInfo::selected(egui::Role::Button, true, chosen, &label)
                    });
                    if tab.clicked() {
                        self.layer = number;
                    }
                }
            });
        } else if let Some(declared) = layers.first() {
            ui.strong(format!("{} ({})", declared.name, layer.items.len()));
        }
        // A table without shapes has its records made here.
        let name = layers.get(layer.number).map_or("", |l| l.name.as_str());
        let addable = layer.shape.is_none() && (layer.many || items.is_empty());
        if addable {
            let button = ui.button("Add").on_hover_text(format!("Add a {name} for this image"));
            button.widget_info(|| {
                let label = format!("add {} of {node}", name.to_lowercase());
                egui::WidgetInfo::labeled(egui::Role::Button, true, label)
            });
            if button.clicked() {
                self.send_record(layer, None, None, None);
            }
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.proposals(ui, node, layer);
                // New ones which the database has not given an id yet are left out.
                for (number, item) in items.iter().filter(|i| i.id != 0).enumerate() {
                    ui.separator();
                    self.row(ui, node, layer, number + 1, item);
                }
            });
    }

    /// A proposal as a record has it: without the color which sets it apart, and
    /// with the label of new ones unless it has one.
    fn taken(&self, proposal: &Shape) -> Shape {
        let mut shape = proposal.clone();
        let (label, color) = shape.texts_mut();
        *color = None;
        if label.is_none() {
            *label = self.new_label();
        }
        shape
    }

    /// What is drawn on the image which has no record, to take over as it is.
    fn proposals(&mut self, ui: &mut Ui, node: &str, layer: &Layer) {
        if layer.proposals.is_empty() {
            return;
        }
        let name = |shape: &Shape| {
            let bounds = bounds(shape);
            let place = format!("{:.0}, {:.0}", bounds.left(), bounds.top());
            match shape.label() {
                Some(label) => format!("{label} at {place}"),
                None => format!("at {place}"),
            }
        };
        let header = format!("Proposals ({})", layer.proposals.len());
        egui::CollapsingHeader::new(header)
            .id_salt(("proposals", layer.number))
            .default_open(true)
            .show(ui, |ui| {
                let all = ui
                    .button("Accept all")
                    .on_hover_text("Make records of all of them, with the fields of new ones");
                all.widget_info(|| {
                    let label = format!("accept all proposals of {node}");
                    egui::WidgetInfo::labeled(egui::Role::Button, true, label)
                });
                if all.clicked() {
                    for shape in &layer.proposals {
                        let shape = self.taken(shape);
                        self.send(layer, None, shape, None);
                    }
                }
                for (number, shape) in layer.proposals.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let button = ui.button("Accept");
                        button.widget_info(|| {
                            let label = format!("accept proposal {} of {node}", number + 1);
                            egui::WidgetInfo::labeled(egui::Role::Button, true, label)
                        });
                        if button.clicked() {
                            let shape = self.taken(shape);
                            self.send(layer, None, shape, None);
                        }
                        ui.label(name(shape));
                    });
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
        let mut values = item.values.clone();
        let (mut label, mut color) = match &mut shape {
            Some(shape) => {
                let (label, color) = shape.texts_mut();
                (label.clone(), color.clone())
            }
            None => (None, None),
        };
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
            let mark = if item.unsaved { "*" } else { "" };
            let button = ui.selectable_label(chosen, format!("{mark}{number}"));
            named(&button, egui::Role::Button, "selection");
            select = button.clicked();
            if item.unsaved {
                button.on_hover_text("Not saved");
            }
            if shape.is_some() {
                let mut text = label.clone().unwrap_or_default();
                let field = egui::TextEdit::singleline(&mut text)
                    .desired_width(110.0)
                    .hint_text("label");
                let response = ui.add(field);
                named(&response, egui::Role::TextInput, "label");
                watch(&response);
                label = Some(text).filter(|t| !t.is_empty());
                let mut text = color.clone().unwrap_or_default();
                let valid = text.is_empty() || plexure_core::parse_color(&text).is_some();
                let field = egui::TextEdit::singleline(&mut text)
                    .desired_width(64.0)
                    .text_color_opt((!valid).then_some(ui.visuals().error_fg_color))
                    .hint_text("color");
                let response = ui.add(field).on_hover_text("#rrggbb or a name such as red");
                named(&response, egui::Role::TextInput, "color");
                watch(&response);
                color = Some(text).filter(|t| !t.is_empty());
            }
            let button = ui.button(icons::CLEAR).on_hover_text("Remove");
            named(&button, egui::Role::Button, "removal");
            remove = button.clicked();
        });
        let size = layer.size;
        if let Some(shape) = &mut shape {
            ui.horizontal(|ui| {
                let fields = match shape {
                    Shape::Rectangle { x, y, w, h, .. } => vec![
                        ("x", x, size.x),
                        ("y", y, size.y),
                        ("w", w, size.x),
                        ("h", h, size.y),
                    ],
                    Shape::Point { x, y, .. } => vec![("x", x, size.x), ("y", y, size.y)],
                    Shape::Polygon { points, .. } => {
                        ui.weak(format!("{} corners", points.len()));
                        Vec::new()
                    }
                };
                for (name, value, most) in fields {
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
            let texts = shape.texts_mut();
            *texts.0 = label;
            *texts.1 = color;
        }
        for (field, text) in layer.fields.iter().zip(&mut values) {
            ui.horizontal(|ui| {
                ui.label(&field.name);
                let label = format!("{} of annotation {number} of {node}", field.name);
                let (edited, done) = field_widget(ui, field, text, &label);
                changed |= edited;
                commit |= done;
            });
        }
        if remove {
            self.editing = None;
            self.remove(layer, id);
            return;
        }
        if select {
            self.selected = Some(id);
        }
        if changed {
            self.editing = Some(Item {
                shape,
                values,
                ..item.clone()
            });
            self.selected = Some(id);
        }
        if commit
            && let Some(edited) = self.editing.clone()
            && edited.id == id
        {
            self.editing = None;
            let before = layer.items.iter().find(|i| i.id == id);
            let valid = edited.shape.as_ref().is_none_or(|s| s.validate().is_ok())
                && layer
                    .fields
                    .iter()
                    .zip(&edited.values)
                    .all(|(f, text)| f.kind().is_some_and(|k| k.parse(text).is_ok()));
            if before.is_some_and(|i| i.shape != edited.shape || i.values != edited.values)
                && valid
            {
                self.send_record(layer, Some(id), edited.shape, Some(edited.values));
            }
        }
    }
}

/// Draws the handles of the selected shape, whose image pixels `on_screen` puts
/// on the screen.
pub(crate) fn draw_selection(
    painter: &egui::Painter,
    shape: &Shape,
    on_screen: impl Fn(Pos2) -> Pos2,
) {
    let outline = egui::Stroke::new(1.0, Color32::BLACK);
    let square = |at: Pos2| {
        let handle = Rect::from_center_size(on_screen(at), Vec2::splat(7.0));
        painter.rect(
            handle,
            1.0,
            Color32::WHITE,
            outline,
            egui::StrokeKind::Middle,
        );
    };
    match shape {
        Shape::Rectangle { .. } => {
            let rect = bounds(shape);
            for x in [rect.left(), rect.center().x, rect.right()] {
                for y in [rect.top(), rect.center().y, rect.bottom()] {
                    if (x, y) != (rect.center().x, rect.center().y) {
                        square(egui::pos2(x, y));
                    }
                }
            }
        }
        Shape::Point { .. } => {
            let at = on_screen(bounds(shape).center());
            painter.circle_stroke(at, 9.0, egui::Stroke::new(3.0, Color32::BLACK));
            painter.circle_stroke(at, 9.0, egui::Stroke::new(1.5, Color32::WHITE));
        }
        Shape::Polygon { points, .. } => {
            for i in 0..points.len() {
                let at = on_screen(middle(points, i));
                painter.circle(at, 3.0, Color32::WHITE, outline);
            }
            for &point in points {
                square(corner(point));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle([x, y, w, h]: [f64; 4]) -> Shape {
        Shape::Rectangle {
            x,
            y,
            w,
            h,
            label: None,
            color: None,
        }
    }

    #[test]
    fn dragging_keeps_shapes_whole_and_within_the_image() {
        let size = egui::vec2(100.0, 50.0);
        let p = egui::pos2;
        let original = rectangle([10.0, 10.0, 20.0, 10.0]);
        let drag = |handle, from, to| dragged(&original, handle, from, to, size);
        assert_eq!(
            drag(Handle::Move, p(15.0, 15.0), p(215.0, -15.0)),
            rectangle([80.0, 0.0, 20.0, 10.0])
        );
        // The right edge beyond the left one.
        assert_eq!(
            drag(Handle::Edges(1, 0), p(30.0, 15.0), p(5.0, 40.0)),
            rectangle([5.0, 10.0, 5.0, 10.0])
        );
        assert_eq!(
            drag(Handle::Edges(-1, -1), p(10.0, 10.0), p(-10.0, 12.0)),
            rectangle([0.0, 12.0, 30.0, 8.0])
        );
        assert_eq!(
            drag(Handle::New, p(40.4, 30.0), p(20.0, 80.0)),
            rectangle([20.0, 30.0, 20.0, 20.0])
        );
    }

    #[test]
    fn polygons_are_taken_by_corners_middles_and_inside() {
        let points = vec![[0.0, 0.0], [20.0, 0.0], [0.0, 20.0]];
        let shape = Shape::Polygon {
            points,
            label: None,
            color: None,
        };
        let at = |x, y, selected| hold(&shape, egui::pos2(x, y), 2.0, selected);
        assert_eq!(at(19.0, 1.0, false), Some(Handle::Corner(1)));
        assert_eq!(at(10.0, 10.0, true), Some(Handle::NewCorner(1)));
        assert_eq!(at(5.0, 5.0, false), Some(Handle::Move));
        assert_eq!(at(15.0, 15.0, true), None);
        let size = egui::vec2(30.0, 30.0);
        let from = egui::pos2(10.0, 10.0);
        let more = dragged(&shape, Handle::NewCorner(1), from, egui::pos2(40.0, 25.0), size);
        let Shape::Polygon { points, .. } = more else {
            panic!();
        };
        assert_eq!(
            points,
            [[0.0, 0.0], [20.0, 0.0], [30.0, 25.0], [0.0, 20.0]]
        );
    }
}
