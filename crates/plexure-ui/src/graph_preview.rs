//! Previews of results, next to the nodes of the graph: opened by the eye in a node's
//! header, drawn in the scene so that they move and zoom with the graph.
//!
//! What they show is what the outputs have (see `PlexureApp::panel_context`): the
//! shape of a data frame, the text of a value, a thumbnail of an image or a plot,
//! drawn small. The previous preview stays under a spinner while the node is computed
//! again, and nothing is asked of a run which is gone.

use crate::layout::{HEADER_HEIGHT, Layout};
use crate::spinner::spinner;
use crate::value_view::{NotThere, not_done_in};
use crate::{PlexureApp, live_view};
use egui::{Rect, TextureHandle, Ui, UiBuilder, Vec2};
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

#[derive(Default)]
struct Preview {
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

/// What a preview draws this frame.
pub(crate) struct Drawn {
    node: plexure_core::NodeId,
    name: String,
    content: Content,
    /// It is the previous one, the node being computed again.
    updating: bool,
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
            drawn.push(Drawn {
                node: id,
                name: name.clone(),
                content,
                updating,
            });
            true
        });
        self.previews = previews;
        drawn
    }
}

/// Draws the previews to the right of their nodes, over the graph; the names of
/// those the user closed.
pub(crate) fn draw(ui: &mut Ui, layout: &Layout, drawn: &[Drawn]) -> Vec<String> {
    let mut closed = Vec::new();
    for preview in drawn {
        let Some(node) = layout.nodes.get(preview.node.0) else {
            continue;
        };
        let at = node.right_top() + egui::vec2(14.0, HEADER_HEIGHT);
        let area = Rect::from_min_size(at, Vec2::new(WIDTH, 1000.0));
        ui.scope_builder(
            UiBuilder::new()
                .id_salt(("preview", &preview.name))
                .max_rect(area),
            |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(WIDTH - 20.0);
                    ui.horizontal(|ui| {
                        ui.strong(&preview.name);
                        if preview.updating {
                            spinner(ui);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let close = ui.small_button("✖").on_hover_text("Hide the preview");
                            let label = format!("close the preview of {}", preview.name);
                            close.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, &label)
                            });
                            if close.clicked() {
                                closed.push(preview.name.clone());
                            }
                        });
                    });
                    match &preview.content {
                        Content::Text(text) => {
                            ui.add(egui::Label::new(egui::RichText::new(text).monospace()).wrap());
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
                });
            },
        );
    }
    closed
}
