//! Previews of results, next to the nodes of the graph: opened by the eye in a node's
//! header, drawn in the scene so that they move and zoom with the graph.
//!
//! What they show is what the outputs have (see `PlexureApp::panel_context`): the
//! shape of a data frame, the text of a value, a thumbnail of an image or a plot,
//! drawn small. The previous preview stays under a spinner while the node is computed
//! again, and nothing is asked of a run which is gone.

use crate::layout::{Extra, HEADER_HEIGHT, Layout};
use crate::spinner::spinner;
use crate::value_view::{NotThere, not_done_in};
use crate::{PlexureApp, live_view};
use egui::{Pos2, Rect, Sense, TextureHandle, Ui, UiBuilder, Vec2};
use plexure_core::tree::Path;
use plexure_core::{
    ImageContent, ImageData, ImageInfo, ImageQuery, NodeState, PlotBackend, PlotRender, RenderSize,
    UiQuery,
};
use std::collections::BTreeMap;

/// The longest side of a thumbnail, in points.
const THUMBNAIL: f32 = 200.0;
/// How small an image is drawn at most, in points per pixel.
const MOST_ZOOM: f32 = 4.0;
/// The width of the box of a preview, in points.
const WIDTH: f32 = 220.0;
/// How tall a preview is taken to be before it has been drawn.
const HEIGHT: f32 = 120.0;
/// The room kept around a preview when it is put somewhere free.
const MARGIN: f32 = 8.0;
/// Lines of text of a value.
const LINES: usize = 5;
/// Characters of a line of text of a value.
const LINE: usize = 120;

/// The size plots are asked for: small, with the resolution of the figure itself so
/// that its text stays legible when it is drawn at [`THUMBNAIL`].
pub(crate) const PLOT_RENDER: PlotRender = PlotRender {
    backend: PlotBackend::Agg,
    size: Some(RenderSize {
        width: 320,
        height: 240,
        dpi_percent: 100,
    }),
};

/// The previews open, by the names of the nodes.
#[derive(Default)]
pub(crate) struct Previews {
    open: BTreeMap<String, Preview>,
}

struct Preview {
    /// The top left corner: next to its node when opened, then where it was dragged.
    /// Not saved, so a preview is next to its node again when opened again.
    pos: Option<Pos2>,
    /// How big it was when last drawn.
    size: Vec2,
    /// What was shown last, which stays while the node is computed again.
    last: Option<Content>,
    /// A thumbnail asked for.
    pending: Option<(ImageQuery, ImageInfo)>,
    /// A thumbnail which came, and what it is of.
    picture: Option<Picture>,
    /// What was asked in vain.
    failed: Option<ImageQuery>,
}

#[derive(Clone)]
struct Picture {
    query: ImageQuery,
    texture: TextureHandle,
    /// In points.
    size: Vec2,
}

#[derive(Clone)]
enum Content {
    Text(String),
    Picture(Picture),
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            pos: None,
            size: Vec2::new(WIDTH, HEIGHT),
            last: None,
            pending: None,
            picture: None,
            failed: None,
        }
    }
}

/// What a preview draws this frame.
pub(crate) struct Drawn {
    node: plexure_core::NodeId,
    at: Pos2,
    /// How big it was when last drawn, once it was.
    drawn_size: Vec2,
    name: String,
    content: Content,
    /// It is the previous one, the node being computed again.
    updating: bool,
    /// The node is disabled.
    disabled: bool,
}

impl Previews {
    pub(crate) fn is_open(&self, node: &str) -> bool {
        self.open.contains_key(node)
    }

    /// Opens the preview of a node, or closes it.
    pub(crate) fn toggle(&mut self, node: &str) {
        if self.open.remove(node).is_none() {
            self.open.insert(node.to_owned(), Preview::default());
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// The boxes the open previews would have in a layout of the graph, by the names
    /// of their nodes.
    pub(crate) fn extras(&self, graph: &plexure_core::Graph) -> Vec<(String, Extra)> {
        let nodes = graph.nodes().iter();
        let named = |name: &String| nodes.clone().find(|n| n.name == *name);
        let boxes = self.open.iter();
        boxes
            .filter_map(|(name, p)| {
                let node = named(name)?.id;
                Some((name.clone(), Extra { node, size: p.size }))
            })
            .collect()
    }

    /// Where the preview of a node is, once it has a place.
    #[cfg(test)]
    pub(crate) fn rect_of(&self, node: &str) -> Option<Rect> {
        let preview = self.open.get(node)?;
        Some(Rect::from_min_size(preview.pos?, preview.size))
    }

    /// Moves the preview of a node (if it is open and has a place) with its node.
    pub(crate) fn shift(&mut self, node: &str, delta: Vec2) {
        if let Some(at) = self.open.get_mut(node).and_then(|p| p.pos.as_mut()) {
            *at += delta;
        }
    }

    /// Lets the preview of a node be put next to it again.
    pub(crate) fn forget_place(&mut self, node: &str) {
        if let Some(preview) = self.open.get_mut(node) {
            preview.pos = None;
        }
    }

    /// Whether a preview is drawn at the point (graph units).
    pub(crate) fn covers(&self, at: Pos2) -> bool {
        self.open
            .values()
            .any(|p| p.pos.is_some_and(|pos| Rect::from_min_size(pos, p.size).contains(at)))
    }

    /// Puts previews where a layout of the graph put them.
    pub(crate) fn place(&mut self, places: impl IntoIterator<Item = (String, Pos2)>) {
        for (name, at) in places {
            if let Some(preview) = self.open.get_mut(&name) {
                preview.pos = Some(at);
            }
        }
    }

    /// Applies what the drawing found: how big the previews are and how far the user
    /// dragged them.
    pub(crate) fn apply(&mut self, outcome: &Outcome) {
        for (name, size, dragged) in &outcome.moved {
            if let Some(preview) = self.open.get_mut(name) {
                preview.size = *size;
                if let Some(at) = &mut preview.pos {
                    *at += *dragged;
                }
            }
        }
    }

    /// Whether a thumbnail is on its way.
    pub(crate) fn awaits(&self, query: &ImageQuery) -> bool {
        self.open
            .values()
            .any(|p| p.pending.as_ref().is_some_and(|(q, _)| q == query))
    }

    /// Takes the answer to a thumbnail asked for.
    pub(crate) fn receive(&mut self, ctx: &egui::Context, data: &ImageData) {
        for preview in self.open.values_mut() {
            let Some((query, info)) = preview.pending.take_if(|(q, _)| *q == data.query) else {
                continue;
            };
            let made = match &data.content {
                Ok(ImageContent::Raster(pixels)) => {
                    crate::image_view::thumbnail(ctx, pixels, &info)
                }
                Ok(_) => Err("cannot be drawn small".to_owned()),
                Err(error) => Err(error.clone()),
            };
            match made {
                Ok((texture, [width, height])) => {
                    let longest = width.max(height).max(1) as f32;
                    let scale = (THUMBNAIL / longest).min(MOST_ZOOM);
                    preview.picture = Some(Picture {
                        query,
                        texture,
                        size: Vec2::new(width as f32, height as f32) * scale,
                    });
                    preview.last = None;
                }
                Err(error) => {
                    preview.picture = None;
                    preview.failed = Some(query);
                    preview.last = Some(Content::Text(error));
                }
            }
            ctx.request_repaint();
        }
    }
}

/// `1204` as `1 204`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// A value's text cut to a few lines.
fn cut(text: &str) -> String {
    let mut lines: Vec<String> = text
        .lines()
        .take(LINES + 1)
        .map(|line| match line.char_indices().nth(LINE) {
            Some((at, _)) => format!("{}…", &line[..at]),
            None => line.to_owned(),
        })
        .collect();
    if lines.len() > LINES {
        lines.truncate(LINES);
        lines.push("…".into());
    }
    lines.join("\n")
}

impl PlexureApp {
    /// Works out what the open previews draw, and asks for thumbnails. Previews of
    /// nodes which are gone are closed.
    pub(crate) fn update_previews(&mut self, ctx: &egui::Context) -> Vec<Drawn> {
        if self.previews.is_empty() {
            return Vec::new();
        }
        let mut previews = std::mem::take(&mut self.previews);
        let context = self.panel_context();
        let mut drawn = Vec::new();
        previews.open.retain(|name, preview| {
            let Some(id) = self
                .snapshot
                .graph
                .nodes()
                .iter()
                .find(|n| n.name == *name)
                .map(|n| n.id)
            else {
                return false;
            };
            let mut ask = None;
            let mut stale = false;
            let content = match self.state_in(id, context) {
                Some(NodeState::Done { run, output, .. }) => {
                    let run = *run;
                    let image = output.image.as_ref().filter(|i| i.source.is_none());
                    if let Some(info) = image {
                        let query = ImageQuery {
                            run,
                            path: Path::default(),
                            index: 0,
                            plot: info.figure.then_some(PLOT_RENDER),
                            overlay: false,
                            file: None,
                        };
                        let failed = preview.failed.as_ref() == Some(&query);
                        let there =
                            failed || preview.picture.as_ref().is_some_and(|p| p.query == query);
                        let asked = preview.pending.as_ref().is_some_and(|(q, _)| *q == query);
                        if !there && !asked && self.reaches(run) {
                            ask = Some((query, (**info).clone()));
                        }
                        if !there {
                            // The previous stays under a spinner until it comes.
                            stale = true;
                        }
                        let picture = preview.picture.clone().map(Content::Picture);
                        let waiting = || Content::Text("…".into());
                        Some(
                            picture
                                .or_else(|| preview.last.clone())
                                .unwrap_or_else(waiting),
                        )
                    } else {
                        preview.picture = None;
                        preview.failed = None;
                        preview.pending = None;
                        let text = match &output.table {
                            Some(table) => format!(
                                "{} rows × {} columns",
                                grouped(table.rows),
                                table.columns.len()
                            ),
                            None => cut(&live_view::output_text_in(self, id, context)),
                        };
                        let content = Content::Text(text);
                        preview.last = Some(content.clone());
                        Some(content)
                    }
                }
                _ => None,
            };
            if let Some((query, info)) = ask
                && let Some(backend) = &mut self.backend
            {
                preview.pending = Some((query.clone(), info));
                backend.ask(ctx, UiQuery::Image(query));
            }
            let (content, updating) = match content {
                Some(content) => (content, stale),
                None => match not_done_in(self, id, context) {
                    NotThere::Computing(text) => match preview
                        .picture
                        .clone()
                        .map(Content::Picture)
                        .or_else(|| preview.last.clone())
                    {
                        Some(before) => (before, true),
                        None => (Content::Text(cut(&text)), true),
                    },
                    NotThere::Gone(text) => {
                        preview.picture = None;
                        preview.pending = None;
                        preview.failed = None;
                        preview.last = None;
                        (Content::Text(cut(&text)), false)
                    }
                },
            };
            let disabled = self.is_disabled(id, context);
            drawn.push(Drawn {
                disabled,
                node: id,
                at: Pos2::ZERO,
                drawn_size: Vec2::ZERO,
                name: name.clone(),
                content,
                updating: updating && !disabled,
            });
            true
        });
        // Next to its node, where nothing is, once opened.
        let mut taken: Vec<Rect> = previews
            .open
            .values()
            .filter_map(|p| Some(Rect::from_min_size(p.pos?, p.size)))
            .collect();
        for (name, preview) in &mut previews.open {
            if preview.pos.is_some() {
                continue;
            }
            let node = self
                .snapshot
                .graph
                .nodes()
                .iter()
                .find(|n| n.name == *name)
                .and_then(|n| self.layout.nodes.get(n.id.0));
            if let Some(node) = node {
                let at = free_spot(&self.layout, *node, preview.size, &taken);
                taken.push(Rect::from_min_size(at, preview.size));
                preview.pos = Some(at);
            }
        }
        for shown in &mut drawn {
            if let Some(preview) = previews.open.get(&shown.name) {
                shown.at = preview.pos.unwrap_or(shown.at);
                shown.drawn_size = preview.size;
            }
        }
        self.previews = previews;
        drawn
    }
}

/// The place for a preview of the node in `node`: right of it, where no box and
/// nothing in `taken` is, the nearest to its header.
fn free_spot(layout: &Layout, node: Rect, size: Vec2, taken: &[Rect]) -> Pos2 {
    let x = node.right() + 14.0;
    let wanted = node.top() + HEADER_HEIGHT;
    let blockers: Vec<Rect> = layout.boxes().chain(taken).copied().collect();
    let free = |y: f32| {
        let room = Rect::from_min_size(Pos2::new(x, y), size).expand(MARGIN);
        !blockers.iter().any(|r| r.intersects(room))
    };
    let candidates = std::iter::once(wanted).chain(blockers.iter().flat_map(|r| {
        // Just below it, or just above it.
        [r.bottom() + MARGIN + 1.0, r.top() - MARGIN - 1.0 - size.y]
    }));
    let best = candidates
        .filter(|&y| free(y))
        .min_by(|a, b| (a - wanted).abs().total_cmp(&(b - wanted).abs()));
    Pos2::new(x, best.unwrap_or(wanted))
}

/// What came of drawing the previews.
#[derive(Default)]
pub(crate) struct Outcome {
    /// The names of those the user closed.
    pub(crate) closed: Vec<String>,
    /// Each preview, how big it is, and how far the user dragged it.
    moved: Vec<(String, Vec2, Vec2)>,
}

/// Draws the previews where they are, over the graph. The user drags one by any part
/// of it.
pub(crate) fn draw(ui: &mut Ui, layout: &Layout, drawn: &[Drawn]) -> Outcome {
    let mut outcome = Outcome::default();
    for preview in drawn {
        if layout.nodes.get(preview.node.0).is_none() {
            continue;
        }
        let area = Rect::from_min_size(preview.at, Vec2::new(WIDTH, 1000.0));
        // Under what is in the box, as of when it was last drawn.
        let mut dragged = Vec2::ZERO;
        if preview.drawn_size != Vec2::ZERO {
            let id = ui.scope_id().with(("preview-drag", &preview.name));
            let rect = Rect::from_min_size(preview.at, preview.drawn_size);
            let response = ui
                .interact(rect, id, Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::Grab);
            if response.dragged() {
                dragged = response.drag_delta();
            }
        }
        let shown = ui.scope_builder(
            UiBuilder::new()
                .id_salt(("preview", &preview.name))
                .max_rect(area),
            |ui| {
                egui::Frame::popup(ui.style())
                    .show(ui, |ui| {
                        ui.set_max_width(WIDTH - 20.0);
                        if preview.disabled {
                            ui.multiply_opacity(crate::disabled::DISABLED_OPACITY);
                        }
                        ui.horizontal(|ui| {
                            let name = egui::RichText::new(&preview.name).strong();
                            ui.add(egui::Label::new(name).selectable(false));
                            if preview.updating {
                                spinner(ui);
                            }
                            let right = egui::Layout::right_to_left(egui::Align::Center);
                            ui.with_layout(right, |ui| {
                                let close = ui.small_button("✖").on_hover_text("Hide the preview");
                                let label = format!("close the preview of {}", preview.name);
                                close.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::Button, true, &label)
                                });
                                if close.clicked() {
                                    outcome.closed.push(preview.name.clone());
                                }
                            });
                        });
                        match &preview.content {
                            Content::Text(text) => {
                                let text = egui::RichText::new(text).monospace();
                                ui.add(egui::Label::new(text).wrap().selectable(false));
                            }
                            Content::Picture(picture) => {
                                let response = ui.image(egui::load::SizedTexture::new(
                                    picture.texture.id(),
                                    picture.size,
                                ));
                                let label = format!("preview of {}", preview.name);
                                response.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::Image, true, &label)
                                });
                            }
                        }
                    })
                    .response
                    .rect
                    .size()
            },
        );
        outcome
            .moved
            .push((preview.name.clone(), shown.inner, dragged));
    }
    outcome
}
