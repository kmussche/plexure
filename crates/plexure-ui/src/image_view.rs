//! Tabs showing images, which can be zoomed and panned, with the exact values of
//! the pixel under the pointer in a tooltip. Only the image shown (one of a batch)
//! is fetched (see [`plexure_core::image`]). Large ones are turned into textures
//! over several frames, so that the UI keeps responding; the image shown before
//! stays until then.
//!
//! Plots are images too. How they are drawn can be chosen (see [`PlotSettings`]);
//! those drawn by the SVG backend are rendered here, at the size they are viewed.
//! Interactive ones are another matter, see [`crate::plot_view`].
//! While a result is computed again, the one before stays, with a spinner on top.

use crate::annotation_view::{self, Annotator};
use crate::icons;
use crate::plot_view::{Live, ShownPlot};
use crate::spinner::spinner;
use crate::tab_values::Fixed;
use crate::value_view::{self, NotThere, Target, done_in, not_done_in, target_item};
use crate::{PlexureApp, updating_overlay};
use egui::{
    Color32, ColorImage, Context, Pos2, Rect, Sense, TextureFilter, TextureHandle, TextureOptions, Ui, Vec2,
};
use plexure_core::ItemState;
use plexure_core::tree::Path;
use plexure_core::{
    Edit, ImageContent, ImageData, ImageInfo, ImageQuery, NodeId, PLOT_SIZES, Pixels, PlotAspect,
    PlotBackend, PlotLayout, PlotRender, PlotResolution, PlotSettings, RenderSize, Shape,
};
use plexure_core::{UiAction, UiQuery};
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Images larger than this (or than the GPU takes) are split into several textures.
const MAX_TILE: usize = 1024;
/// How many pixels are turned into textures in a frame, but at least one texture.
const PIXELS_PER_FRAME: usize = MAX_TILE * MAX_TILE;
/// The most one image pixel is magnified, in points.
const MAX_ZOOM: f32 = 128.0;
/// The resolution of plots drawn at a fixed size, in percent of the figure's dpi:
/// that of plots drawn at their own size.
const FIXED_DPI_PERCENT: u32 = 200;

/// How to ask for a plot shown in `area` (in points), with `ppp` pixels per point;
/// `None` for the picture drawn when the node ran.
fn render(settings: PlotSettings, area: Vec2, ppp: f32) -> Option<PlotRender> {
    let clamp = |n: u32| n.clamp(*PLOT_SIZES.start(), *PLOT_SIZES.end());
    let size = match (settings.backend, settings.resolution) {
        (PlotBackend::Svg, _) => None,
        (PlotBackend::Agg, PlotResolution::Figure) => return None,
        (PlotBackend::Agg, PlotResolution::Fixed) => Some(RenderSize {
            width: clamp(settings.width),
            height: clamp(settings.height),
            dpi_percent: FIXED_DPI_PERCENT,
        }),
        (PlotBackend::Agg, PlotResolution::PlotArea) => Some(RenderSize {
            width: clamp((area.x * ppp).round() as u32),
            height: clamp((area.y * ppp).round() as u32),
            dpi_percent: (ppp * 100.0).round() as u32,
        }),
    };
    Some(PlotRender {
        backend: settings.backend,
        size,
    })
}

/// How the plots of node `name` are drawn unless chosen otherwise.
pub(crate) fn default_settings(app: &PlexureApp, name: &str) -> PlotSettings {
    // What a node displayed is drawn once, not interactive.
    if value_view::split_key(name).1 {
        return PlotSettings {
            interactive: false,
            ..PlotSettings::default()
        };
    }
    let node = app.snapshot.graph.nodes().iter().find(|n| n.name == name);
    node.and_then(|n| n.plot).unwrap_or_default()
}

/// How the images of one node are viewed. The index, zoom and position are kept
/// across recomputations, reloads and restarts.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageView {
    pub open: bool,
    /// It shows a plot.
    pub figure: bool,
    /// Which image of a batch is wanted.
    index: u64,
    /// How it is drawn, if it is a plot and that was chosen; else as the node
    /// says.
    pub plot: Option<PlotSettings>,
    /// The latest answer received.
    #[serde(skip)]
    loaded: Option<Loaded>,
    /// A newer answer, whose textures are not all made yet.
    #[serde(skip)]
    next: Option<Loaded>,
    /// The query that was not answered yet, with what it is about.
    #[serde(skip)]
    pending: Option<(ImageQuery, ImageInfo)>,
    /// `None` fits the image into the tab.
    zoom: Option<Zoom>,
    /// Width and height of the image last drawn.
    size: (u32, u32),
    #[serde(skip)]
    shown: Option<ShownImage>,
    /// While it is an interactive plot.
    #[serde(skip)]
    pub(crate) live: Option<Box<Live>>,
    /// What the overlay nodes have to draw, by their names.
    #[serde(skip)]
    overlays: BTreeMap<String, Overlay>,
    #[serde(skip)]
    hide_overlays: bool,
    /// The records of the tables are not drawn on the image, nor edited there.
    #[serde(skip)]
    hide_annotations: bool,
    /// The list and form at the side are not shown.
    #[serde(skip)]
    hide_sidebar: bool,
    /// Something drawn over the image, where there is no tooltip: the picture of
    /// a probe has its metadata there.
    #[serde(skip)]
    pub covered: Option<Rect>,
    /// For a node which can be annotated.
    #[serde(skip)]
    annotator: Annotator,
    /// The scope the tab is pinned to, and its title.
    pub(crate) fixed: Fixed,
}

/// What an overlay node answered: shapes and what `str()` of each says.
type Drawn = (Vec<Shape>, Vec<String>);

/// What one overlay node draws on the image of a tab.
#[derive(Default)]
struct Overlay {
    /// The latest answer.
    got: Option<(ImageQuery, Result<Drawn, String>)>,
    /// The query that was not answered yet.
    pending: Option<ImageQuery>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Zoom {
    /// Points per image pixel.
    scale: f32,
    /// The point of the image (in pixels) in the middle of the view.
    center: [f32; 2],
}

struct Loaded {
    query: ImageQuery,
    info: ImageInfo,
    content: Content,
    /// Of [`ImageView::show_pixels`]: the values are not those of the source, as
    /// it was scaled down.
    inexact: bool,
    /// It came by [`ImageView::show_pixels`].
    streamed: bool,
}

enum Content {
    Raster {
        pixels: Pixels,
        /// Where each part of the image goes (in pixels), made before it is drawn.
        textures: Vec<(Rect, TextureHandle)>,
    },
    Svg(Box<Svg>),
    Error(String),
}

struct Svg {
    tree: usvg::Tree,
    /// The part drawn last, and what it was drawn for.
    drawn: Option<(SvgView, TextureHandle)>,
}

/// Which part of an SVG is drawn, and how.
#[derive(Clone, Copy, PartialEq)]
struct SvgView {
    /// In screen pixels.
    size: [u32; 2],
    /// Screen pixels per unit of the SVG.
    scale: f32,
    /// Where the SVG's origin is, in pixels from the corner of the part.
    offset: [f32; 2],
}

impl Content {
    fn new(content: Result<ImageContent, String>) -> Self {
        let parsed = content.and_then(|content| match content {
            ImageContent::Raster(pixels) => pixels.validate().map(|()| Self::Raster {
                pixels,
                textures: Vec::new(),
            }),
            ImageContent::Svg { svg } => {
                let tree = usvg::Tree::from_str(
                    &svg,
                    &usvg::Options::default(),
                    &usvg::Resolvers::default(),
                )
                    .map_err(|e| format!("cannot read the SVG: {e}"))?;
                Ok(Self::Svg(Box::new(Svg { tree, drawn: None })))
            }
            ImageContent::Shapes { .. } => Err("these are shapes, not an image".into()),
            ImageContent::File { .. } => Err("this is a file, not an image".into()),
        });
        parsed.unwrap_or_else(Self::Error)
    }

    /// The width and height in image coordinates; `None` for an error.
    fn size(&self) -> Option<(u32, u32)> {
        match self {
            Self::Raster { pixels, .. } => Some((pixels.width, pixels.height)),
            Self::Svg(svg) => {
                let size = svg.tree.size();
                Some((size.width().ceil() as u32, size.height().ceil() as u32))
            }
            Self::Error(_) => None,
        }
    }

    /// Makes (some of) the textures still missing; whether all are there.
    fn make_textures(&mut self, ctx: &Context, info: &ImageInfo) -> bool {
        let Self::Raster { pixels, textures } = self else {
            return true;
        };
        let side = ctx.input(|i| i.max_texture_side).clamp(1, MAX_TILE) as u32;
        let columns = pixels.width.div_ceil(side) as usize;
        let count = columns * pixels.height.div_ceil(side) as usize;
        let range = info.range(pixels.dtype);
        let mut done = 0;
        while textures.len() < count && done < PIXELS_PER_FRAME {
            let i = textures.len();
            let x = (i % columns) as u32 * side;
            let y = (i / columns) as u32 * side;
            let size = [side.min(pixels.width - x), side.min(pixels.height - y)];
            textures.push(tile(ctx, pixels, [x, y], size, range, info.figure));
            done += size[0] as usize * size[1] as usize;
        }
        textures.len() == count
    }

    fn pixels(&self) -> Option<&Pixels> {
        match self {
            Self::Raster { pixels, .. } => Some(pixels),
            _ => None,
        }
    }
}

/// What an image tab showed last frame.
#[derive(Clone, Debug)]
pub struct ShownImage {
    pub node: String,
    /// Which image of a batch.
    pub index: u64,
    /// Width and height in pixels, or of an SVG in its own units.
    pub size: [u32; 2],
    /// For an SVG: the size in screen pixels of the part last rendered.
    pub svg: Option<[u32; 2]>,
    /// It is being computed again: this is what it was before.
    pub updating: bool,
    /// Where the tab shows images.
    pub view: Rect,
    /// Where the whole image is, which may extend beyond [`Self::view`].
    pub image_rect: Rect,
    /// The tooltip of the pixel under the pointer.
    pub hover: Option<String>,
    /// The overlays drawn: where each is on the screen, and its label.
    pub shapes: Vec<(Rect, Option<String>)>,
    /// The annotations drawn: the id of each and where it is on the screen.
    pub annotations: Vec<(i64, Rect)>,
    /// For an interactive plot.
    pub plot: Option<ShownPlot>,
}

impl ImageView {
    /// Whether `query` is what it waits for.
    pub(crate) fn awaits(&self, query: &ImageQuery) -> bool {
        self.pending.as_ref().is_some_and(|(q, _)| q == query)
            || self
                .overlays
                .values()
                .any(|o| o.pending.as_ref() == Some(query))
    }

    /// Takes the answer, which can be large, if it is [awaited](Self::awaits).
    pub(crate) fn receive(&mut self, data: ImageData) {
        if data.query.overlay {
            let shapes = data.content.and_then(|content| match content {
                ImageContent::Shapes { overlay, texts } => Ok((overlay, texts)),
                _ => Err("these are not shapes".into()),
            });
            let waiting = self.overlays.values_mut();
            for overlay in waiting.filter(|o| o.pending.as_ref() == Some(&data.query)) {
                overlay.pending = None;
                overlay.got = Some((data.query.clone(), shapes.clone()));
            }
        } else if self.awaits(&data.query)
            && let Some((query, info)) = self.pending.take()
        {
            self.next = Some(Loaded {
                query,
                info,
                content: Content::new(data.content),
                inexact: false,
                streamed: false,
            });
        }
    }

    /// Goes on making the textures of the latest answer, which is shown once they
    /// are all there.
    fn convert(&mut self, ctx: &Context) {
        let Some(next) = &mut self.next else {
            return;
        };
        if next.content.make_textures(ctx, &next.info) {
            // The same picture at another size, as a stream is scaled to the tab
            // and else not: what is in view stays in view.
            if next.streamed
                && let Some((width, height)) = next.content.size()
                && self.size != (width, height)
                && self.size.0 > 0
            {
                if let Some(zoom) = &mut self.zoom {
                    let factor = width as f32 / self.size.0 as f32;
                    zoom.scale /= factor;
                    zoom.center = zoom.center.map(|c| c * factor);
                }
                self.size = (width, height);
            }
            self.loaded = self.next.take();
        } else {
            ctx.request_repaint();
        }
    }

    /// Shows pixels which came otherwise than as the answer to an [`ImageQuery`],
    /// such as a buffer of a pipeline. With `inexact`, their values are not shown.
    pub fn show_pixels(&mut self, run: u64, pixels: Pixels, inexact: bool) {
        let info = ImageInfo {
            dims: None,
            batch: None,
            width: pixels.width,
            height: pixels.height,
            channels: pixels.channels,
            dtype: format!("{:?}", pixels.dtype).to_lowercase(),
            note: None,
            vmin: None,
            vmax: None,
            figure: false,
            source: None,
        };
        self.next = Some(Loaded {
            query: ImageQuery {
                run,
                path: Path::new(),
                index: 0,
                plot: None,
                overlay: false,
                file: None,
            },
            info,
            content: Content::new(Ok(ImageContent::Raster(pixels))),
            inexact,
            streamed: true,
        });
    }

    /// Whether the pixels of the last [`Self::show_pixels`] are still on their way
    /// into textures.
    pub fn converting(&self) -> bool {
        self.next.is_some()
    }

    /// Draws what [`Self::show_pixels`] was given, if anything; zoomed and panned
    /// like every image.
    pub fn draw_pixels(&mut self, ui: &mut Ui, label: &str, tooltip: bool) {
        self.convert(ui.ctx());
        match &self.loaded {
            Some(Loaded {
                content: Content::Error(error),
                ..
            }) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            Some(_) => canvas(ui, label, self, None, false, tooltip),
            None => {}
        }
    }

    /// Fits the picture into the tab again.
    pub fn fit(&mut self) {
        self.zoom = None;
    }

    /// What was asked for will not be answered.
    pub(crate) fn stop_waiting(&mut self) {
        self.pending = None;
        for overlay in self.overlays.values_mut() {
            overlay.pending = None;
        }
    }

    pub fn shown(&self) -> Option<&ShownImage> {
        self.shown.as_ref()
    }

    /// Before drawing a frame, in which it may not be drawn.
    pub fn forget_shown(&mut self) {
        self.shown = None;
    }

    /// Drops the image data, which can be large.
    pub fn unload(&mut self) {
        self.loaded = None;
        self.next = None;
        self.pending = None;
        self.live = None;
        self.overlays.clear();
    }

    /// Whether [`Self::picture`] has something to give.
    pub(crate) fn has_picture(&self) -> bool {
        match (&self.live, &self.loaded) {
            (Some(live), _) => live.picture().is_some(),
            (None, Some(loaded)) => loaded.content.size().is_some(),
            (None, None) => false,
        }
    }

    /// What the tab shows, whole and at its own resolution: not what zooming
    /// and panning leave in view, and without what is drawn over it.
    pub(crate) fn picture(&self) -> Option<ColorImage> {
        if let Some(live) = &self.live {
            return live.picture().cloned();
        }
        let loaded = self.loaded.as_ref()?;
        match &loaded.content {
            Content::Raster { pixels, .. } => {
                let range = loaded.info.range(pixels.dtype);
                let size = [pixels.width, pixels.height];
                let colors = pixels.rgba(0, 0, size[0], size[1], range, clipboard_color);
                Some(ColorImage::new(size.map(|n| n as usize), colors))
            }
            Content::Svg(svg) => rasterize(&svg.tree),
            Content::Error(_) => None,
        }
    }

    /// The query to send for the wanted image of `run`, unless it is there or one is
    /// on the way (one at a time while stepping through a batch or resizing).
    fn missing(&self, run: u64, path: &Path, plot: Option<PlotRender>) -> Option<ImageQuery> {
        let query = ImageQuery {
            run,
            path: path.clone(),
            index: self.index,
            plot,
            overlay: false,
            file: None,
        };
        let latest = self.next.as_ref().or(self.loaded.as_ref());
        let there = latest.is_some_and(|l| l.query == query);
        // Also while converting: else stepping fast would never show anything.
        let busy = self.pending.as_ref().is_some_and(|(p, _)| p.run == run)
            || self.next.as_ref().is_some_and(|l| l.query.run == run);
        (!there && !busy).then_some(query)
    }
}

/// A pixel as `egui` is to be given it, so that the clipboard gets it as it is.
fn clipboard_color([r, g, b, a]: [u8; 4]) -> Color32 {
    // The web backend of eframe writes the bytes as they are, the native one
    // takes the premultiplication out.
    if cfg!(target_arch = "wasm32") {
        Color32::from_rgba_premultiplied(r, g, b, a)
    } else {
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }
}

/// An SVG as pixels, larger than its own size so that it stays sharp where it is
/// pasted.
fn rasterize(tree: &usvg::Tree) -> Option<ColorImage> {
    let size = tree.size();
    let longest = size.width().max(size.height());
    let scale = SVG_COPY_SCALE.min(SVG_COPY_MAX / longest);
    let side = |n: f32| (n * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(side(size.width()), side(size.height()))?;
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(tree, transform, &mut pixmap.as_mut());
    let colors = pixmap.pixels().iter().map(|p| {
        let c = p.demultiply();
        clipboard_color([c.red(), c.green(), c.blue(), c.alpha()])
    });
    let size = [pixmap.width() as usize, pixmap.height() as usize];
    Some(ColorImage::new(size, colors.collect()))
}

/// The button which puts the picture on the clipboard; whether it was clicked.
fn copy_button(app: &mut PlexureApp, ui: &mut Ui, node: &str, enabled: bool) -> bool {
    let button = ui.add_enabled(enabled, egui::Button::new("Copy"));
    let label = format!("copy image of {node}");
    app.setting_rects.push((label.clone(), button.rect));
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
    let button = button.on_hover_text("Copy the whole picture to the clipboard");
    button.clicked()
}

/// The tab of an image.
pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui, target: &Target) {
    let Some(mut view) = app.images.remove(target) else {
        return;
    };
    let context = view.fixed.context();
    let image = target_item(app, target, context).and_then(|(run, item)| {
        let info = item
            .image
            .ok_or_else(|| NotThere::Gone("this is not an image (any more)".into()))?;
        Ok((run, *info))
    });
    match image {
        Ok(current) => contents(app, ui, target, &mut view, Some(current)),
        // What there was stays while it is computed again.
        Err(NotThere::Computing(_)) if view.loaded.is_some() || view.live.is_some() => {
            view.pending = None;
            contents(app, ui, target, &mut view, None);
        }
        Err(NotThere::Computing(why) | NotThere::Gone(why)) => {
            view.unload();
            ui.weak(why);
        }
    }
    app.images.insert(target.clone(), view);
}

/// E.g. `64 × 48 pixels · RGB · uint8 · values 0 to 255`.
fn summary(info: &ImageInfo, content: Option<&Content>) -> String {
    let pixels = content.and_then(Content::pixels);
    let channels = match info.channels {
        1 => "gray",
        2 => "gray + alpha",
        3 => "RGB",
        _ => "RGBA",
    };
    let mut text = format!(
        "{} × {} pixels · {channels} · {}",
        info.width, info.height, info.dtype
    );
    if let Some(pixels) = pixels {
        let (min, max) = info.range(pixels.dtype);
        text += &format!(" · values {min} to {max}");
    }
    if let Some(note) = &info.note {
        text += &format!(" · {note}");
    }
    text
}

/// `current` is the run and its image; `None` while there is none, when what was
/// loaded before is shown.
fn contents(
    app: &mut PlexureApp,
    ui: &mut Ui,
    target: &Target,
    view: &mut ImageView,
    current: Option<(u64, ImageInfo)>,
) {
    view.convert(ui.ctx());
    let node = target.label.as_str();
    // A Dear ImGui view stays, and takes input, while its node runs again.
    if current.is_none() && view.live.as_ref().is_some_and(|live| live.drawn) {
        interactive(
            app,
            ui,
            target,
            view,
            None,
            view.live.as_ref().and_then(|l| l.source.clone()),
        );
        return;
    }
    let info = current.as_ref().map(|(_, info)| info);
    let Some(info) = info.or(view.loaded.as_ref().map(|l| &l.info)).cloned() else {
        return;
    };
    // Whether another picture of it can be had.
    let fetches = match &current {
        Some((run, _)) => app.reaches(*run),
        None => app.connected(),
    };
    let connected = app.connected();
    let count = info.batch.unwrap_or(1);
    view.index = view.index.min(count.saturating_sub(1));
    if info.batch.is_some() {
        ui.add_enabled_ui(fetches, |ui| batch_controls(ui, node, view, count));
    }
    view.figure = info.figure;
    let defaults = default_settings(app, &target.node);
    let settings = view.plot.unwrap_or(defaults);
    let source = info.source.clone();
    if source.is_some() || (info.figure && settings.interactive) {
        let run = current.map(|(run, _)| run);
        interactive(app, ui, target, view, run, source);
        return;
    }
    view.live = None;
    let (has_overlays, mut problems) = match info.figure {
        true => (false, Vec::new()),
        false => fetch_overlays(app, ui.ctx(), target, view),
    };
    let has_shapes = has_overlays
        || view
            .loaded
            .as_ref()
            .and_then(|l| l.content.pixels())
            .is_some_and(|p| !p.shapes.is_empty());
    let annotatable = app
        .snapshot
        .graph
        .nodes()
        .iter()
        .find(|n| n.name == target.node)
        // Of the result of the node itself, not of images inside it.
        .filter(|_| !info.figure && target.path.is_empty())
        .filter(|n| n.annotate.is_some());
    // Metadata is edited with the values of the tab: the records of its key
    // values.
    let annotated = annotatable
        .and_then(|n| {
            let tables = &n.annotate.as_ref()?.tables;
            let graph = &app.snapshot.graph;
            let tables: Vec<_> = tables
                .iter()
                .filter_map(|&t| graph.table(t).cloned())
                .collect();
            Some((n.id, tables))
        })
        .map(|(id, layers)| {
            let found = app.annotations_in(view.fixed.context()).get(&id).cloned();
            (id, layers, found.unwrap_or_default())
        });
    if annotated.is_some() {
        view.annotator.expire(ui.ctx());
    }
    // The size a plot happens to be drawn at is of no interest.
    if !info.figure {
        let text = match &view.loaded {
            Some(loaded) => summary(&loaded.info, Some(&loaded.content)),
            None => summary(&info, None),
        };
        ui.add(egui::Label::new(text).truncate());
    }
    let mut switched = false;
    ui.horizontal_wrapped(|ui| {
        if info.figure {
            if fetches {
                switched = plot_controls(app, ui, node, view, defaults, false);
            } else {
                ui.add_enabled_ui(false, |ui| {
                    ui.horizontal(|ui| plot_controls(app, ui, node, view, defaults, false));
                });
            }
            ui.separator();
        }
        let fit = ui.add_enabled(view.zoom.is_some(), egui::Button::new("Fit"));
        let hint = "Show the whole image. Also: double click it. Scroll to zoom, drag to pan";
        if fit
            .on_hover_text(hint)
            .on_disabled_hover_text(hint)
            .clicked()
        {
            view.zoom = None;
        }
        if copy_button(app, ui, node, view.has_picture())
            && let Some(picture) = view.picture()
        {
            ui.ctx().copy_image(picture);
        }
        if has_shapes {
            let mut show = !view.hide_overlays;
            let checkbox = ui.checkbox(&mut show, "Overlays");
            checkbox.widget_info(|| {
                let label = format!("overlays of {node}");
                egui::WidgetInfo::selected(egui::Role::CheckBox, true, show, label)
            });
            view.hide_overlays = !show;
        }
        if annotated.is_some() {
            for (what, hidden, hint) in [
                (
                    "Annotations",
                    &mut view.hide_annotations,
                    "Draw the records on the image, and edit them there",
                ),
                (
                    "Sidebar",
                    &mut view.hide_sidebar,
                    "The lists of overlays and records, and the form",
                ),
            ] {
                let mut show = !*hidden;
                let checkbox = ui.checkbox(&mut show, what).on_hover_text(hint);
                checkbox.widget_info(|| {
                    let label = format!("{} of {node}", what.to_lowercase());
                    egui::WidgetInfo::selected(egui::Role::CheckBox, true, show, label)
                });
                *hidden = !show;
            }
        }
        if !info.figure {
            // For all images, and kept: it is a setting of the app. The color of
            // a pixel of a drawn figure says nothing, so plots have no tooltip.
            pixel_tooltip_toggle(ui, &mut app.hide_pixel_tooltip, node);
            let hint = egui::RichText::new("scroll to zoom, drag to pan").weak();
            ui.add(egui::Label::new(hint).truncate());
        }
        if view.pending.is_some() || view.next.is_some() {
            spinner(ui);
        } else if !fetches && view.loaded.is_none() {
            ui.weak("offline");
        }
    });
    // Interactive from the next frame on.
    if switched {
        return;
    }
    if let Some((_, layers, annotations)) = &annotated {
        // Also without values for the parameters: what is there can be saved. Why
        // a table cannot be edited is said in the bar.
        ui.add_enabled_ui(connected, |ui| {
            ui.horizontal_wrapped(|ui| view.annotator.toolbar(ui, node, layers, annotations));
        });
    }
    for problem in problems.drain(..) {
        ui.colored_label(ui.visuals().error_fg_color, problem);
    }
    // Also while the image is computed again: what is changed is saved or not
    // by the user, and the previous one is the one which is seen.
    let editing = annotated.as_ref().and_then(|(_, declared, annotations)| {
        annotations.at.as_ref()?;
        let loaded = view.loaded.as_ref()?;
        let (width, height) = loaded.content.size()?;
        let index = loaded.query.index;
        // The layer chosen, if the list of the one before was left for another.
        view.annotator.follow(annotations, index);
        let layers = declared
            .iter()
            .enumerate()
            .map(|(number, table)| {
                // The tables which cannot be used are not edited.
                let usable = annotations.unusable.get(number).is_none_or(Option::is_none);
                let items = annotations.layers.get(number).into_iter().flatten();
                let items = items.filter(|i| i.index.is_none_or(|i| i == index));
                annotation_view::Layer {
                    number,
                    name: table.name.clone(),
                    shape: table.region.as_ref().map(|r| r.shape),
                    many: table.many,
                    usable,
                    items: if usable {
                        items.cloned().collect()
                    } else {
                        Vec::new()
                    },
                    index,
                    size: egui::vec2(width as f32, height as f32),
                    fields: table.fields.clone(),
                }
            })
            .collect();
        // What is drawn on the image by other things.
        let overlays = match view.hide_overlays {
            true => Vec::new(),
            false => shapes_of(&view.overlays, loaded.content.pixels(), index)
                .into_iter()
                .map(|(shape, text)| annotation_view::OverlayItem { shape, text })
                .collect(),
        };
        let layers = annotation_view::Layers {
            layers,
            overlays,
            // Without the session they can only be looked at.
            editable: connected,
            hidden: view.hide_annotations,
        };
        view.annotator.settle(&layers);
        Some(layers)
    });
    if let Some(layers) = editing
        .as_ref()
        .filter(|l| l.editable && !view.hide_sidebar)
    {
        egui::Panel::right(egui::Id::unique(("annotations", node)))
            .default_size(290.0)
            .show(ui, |ui| view.annotator.list(ui, node, layers));
    }
    let area = ui.available_size().max(Vec2::splat(32.0));
    if let Some((run, info)) = &current
        && fetches
    {
        let plot = info
            .figure
            .then(|| render(settings, area, ui.ctx().pixels_per_point()))
            .flatten();
        if let Some(query) = view.missing(*run, &target.path, plot)
            && let Some(backend) = &mut app.backend
        {
            view.pending = Some((query.clone(), info.clone()));
            backend.ask(ui.ctx(), UiQuery::Image(query));
        }
    }
    let updating = view
        .loaded
        .as_ref()
        .is_some_and(|l| current.as_ref().is_none_or(|(run, _)| *run != l.query.run));
    let shown_at = ui.available_rect_before_wrap();
    match &view.loaded {
        Some(Loaded {
            content: Content::Error(error),
            ..
        }) => {
            ui.colored_label(ui.visuals().error_fg_color, error);
            ui.allocate_space(ui.available_size());
        }
        Some(_) => canvas(
            ui,
            node,
            view,
            editing.as_ref(),
            updating,
            !app.hide_pixel_tooltip,
        ),
        None => {
            ui.weak(if fetches { "loading…" } else { "offline" });
            ui.allocate_space(ui.available_size());
        }
    }
    if updating {
        updating_overlay(ui, shown_at, node);
    }
    let changes = view.annotator.take_changes();
    if let Some((id, _, annotations)) = annotated
        && let Some(backend) = &mut app.backend
    {
        // Without values nothing can be changed, but what was can be saved.
        let at = annotations.at.unwrap_or_default();
        for change in changes {
            let edit = Edit {
                node: id,
                at: at.clone(),
                change,
            };
            let context = view.fixed.context().unwrap_or(plexure_core::ROOT_CONTEXT);
            backend.send(ui.ctx(), UiAction::Annotate { edit, context });
        }
    }
}

/// Asks for what the overlay nodes of the image have to draw on it. Returns
/// whether it has any, and why some cannot be drawn.
fn fetch_overlays(
    app: &mut PlexureApp,
    ctx: &Context,
    target: &Target,
    view: &mut ImageView,
) -> (bool, Vec<String>) {
    let graph = &app.snapshot.graph;
    let node = graph.nodes().iter().find(|n| n.name == target.node);
    let overlays: Vec<(NodeId, String)> = node
        .into_iter()
        .flat_map(|n| &n.overlays)
        .filter_map(|&id| Some((id, graph.node(id)?.name.clone())))
        .collect();
    view.overlays
        .retain(|name, _| overlays.iter().any(|(_, n)| n == name));
    let mut problems = Vec::new();
    // Those of the values of the tab.
    let context = view.fixed.context();
    for (id, name) in &overlays {
        let overlay = view.overlays.entry(name.clone()).or_default();
        let Some((run, _)) = done_in(app, name, context) else {
            overlay.pending = None;
            // What there was stays while it is computed again.
            if let NotThere::Gone(why) = not_done_in(app, *id, context) {
                overlay.got = None;
                problems.push(format!("overlay `{name}`: {why}"));
            }
            continue;
        };
        let query = ImageQuery {
            run,
            path: Path::default(),
            index: view.index,
            plot: None,
            overlay: true,
            file: None,
        };
        let there = overlay.got.as_ref().is_some_and(|(q, _)| *q == query);
        // One at a time while stepping through a batch.
        let busy = overlay.pending.as_ref().is_some_and(|p| p.run == run);
        let fetches = app.reaches(run);
        if !there
            && !busy
            && fetches
            && let Some(backend) = &mut app.backend
        {
            overlay.pending = Some(query.clone());
            backend.ask(ctx, UiQuery::Image(query));
        }
        if let Some((_, Err(error))) = &overlay.got {
            problems.push(format!("overlay `{name}`: {error}"));
        }
    }
    (!overlays.is_empty(), problems)
}

/// How a shape is told apart from the others: what draws it, and what is to
/// happen to a record which is not saved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Style {
    /// Drawn by something else: dashed, and not to be edited.
    Overlay { selected: bool },
    /// A saved record: solid.
    Saved,
    /// A record to be added: solid and filled, marked `+`.
    New,
    /// A record to be updated: solid and lightly filled, marked `~`.
    Changed,
    /// Where a changed record was saved: faint and dotted.
    Was,
    /// A record to be deleted: dotted and crossed out, marked `×`.
    Deleted,
}

/// Draws `shapes`, whose image pixels `on_screen` puts on the screen, and
/// returns where each is.
fn draw_shapes(
    painter: &egui::Painter,
    shapes: &[(Shape, Style)],
    on_screen: impl Fn(Pos2) -> Pos2,
) -> Vec<(Rect, Option<String>)> {
    shapes
        .iter()
        .map(|(shape, style)| {
            let [r, g, b, a] = shape.rgba();
            let base = Color32::from_rgba_unmultiplied(r, g, b, a);
            let tint = |alpha: u8| Color32::from_rgba_unmultiplied(r, g, b, alpha);
            // Color, width, dash and gap if dashed, fill, and what the label starts with.
            let (color, width, dashes, fill, prefix) = match style {
                Style::Overlay { .. } => (base, 1.5, Some((6.0, 4.0)), None, ""),
                Style::Saved => (base, 2.0, None, None, ""),
                Style::New => (base, 2.0, None, Some(tint(45)), "+ "),
                Style::Changed => (base, 2.0, None, Some(tint(22)), "~ "),
                Style::Was => (base.gamma_multiply(0.55), 1.0, Some((2.0, 3.0)), None, ""),
                Style::Deleted => (base.gamma_multiply(0.6), 2.0, Some((2.0, 4.0)), None, "× "),
            };
            let stroke = egui::Stroke::new(width, color);
            let halo = egui::Stroke::new(width + 3.0, Color32::WHITE);
            let selected = matches!(style, Style::Overlay { selected: true });
            let bounds = annotation_view::bounds(shape);
            let mut rect = Rect::from_min_max(on_screen(bounds.min), on_screen(bounds.max));
            // Closed, along the edge.
            let outline =
                |painter: &egui::Painter, mut corners: Vec<Pos2>, stroke: egui::Stroke, dashes| {
                    match dashes {
                        Some((dash, gap)) => {
                            corners.push(corners[0]);
                            painter.extend(egui::Shape::dashed_line(&corners, stroke, dash, gap));
                        }
                        None => {
                            painter.add(egui::Shape::closed_line(corners, stroke));
                        }
                    }
                };
            match shape {
                Shape::Rectangle { .. } => {
                    let corners = vec![
                        rect.left_top(),
                        rect.right_top(),
                        rect.right_bottom(),
                        rect.left_bottom(),
                    ];
                    if let Some(fill) = fill {
                        painter.rect_filled(rect, 0.0, fill);
                    }
                    if selected {
                        outline(painter, corners.clone(), halo, None);
                    }
                    outline(painter, corners, stroke, dashes);
                }
                // The same size at any zoom.
                Shape::Point { .. } => {
                    let center = rect.center();
                    match style {
                        Style::Saved | Style::New | Style::Changed => {
                            painter.circle(
                                center,
                                4.5,
                                color,
                                egui::Stroke::new(1.0, Color32::BLACK),
                            );
                        }
                        _ => {
                            if selected {
                                painter.circle_stroke(center, 4.5, halo);
                            }
                            painter.circle_stroke(center, 4.5, stroke);
                        }
                    }
                    rect = Rect::from_center_size(center, Vec2::splat(9.0));
                }
                Shape::Polygon { points, .. } => {
                    let corners: Vec<Pos2> = points
                        .iter()
                        .map(|&[x, y]| on_screen(egui::pos2(x as f32, y as f32)))
                        .collect();
                    if selected {
                        outline(painter, corners.clone(), halo, None);
                    }
                    outline(painter, corners, stroke, dashes);
                }
            }
            if *style == Style::Deleted && !matches!(shape, Shape::Point { .. }) {
                let cross = egui::Stroke::new(1.5, Color32::from_rgb(220, 60, 60));
                painter.line_segment([rect.left_top(), rect.right_bottom()], cross);
                painter.line_segment([rect.right_top(), rect.left_bottom()], cross);
            }
            let text = format!("{prefix}{}", shape.label().unwrap_or_default());
            if !text.is_empty() && *style != Style::Was {
                let font = egui::FontId::proportional(12.0);
                let galley = painter.layout_no_wrap(text, font, Color32::BLACK);
                let size = galley.size() + egui::vec2(6.0, 2.0);
                // Above the shape, its left edges lined up; inside it where
                // that would be out of view.
                let mut corner = rect.left_top() - egui::vec2(1.0, size.y);
                if corner.y < painter.clip_rect().top() {
                    corner.y = rect.top();
                }
                let background = Rect::from_min_size(corner, size);
                painter.rect_filled(background, 2.0, color);
                painter.galley(corner + egui::vec2(3.0, 1.0), galley, Color32::BLACK);
            }
            (rect, shape.label().map(str::to_owned))
        })
        .collect()
}

/// The shapes to draw on image `index`, with what each is as text: those it
/// carries, then those of its overlay nodes.
fn shapes_of(
    view_overlays: &BTreeMap<String, Overlay>,
    pixels: Option<&Pixels>,
    index: u64,
) -> Vec<(Shape, Option<String>)> {
    let with_texts = |shapes: &[Shape], texts: &[String]| -> Vec<(Shape, Option<String>)> {
        let text = |i: usize| texts.get(i).filter(|t| !t.is_empty()).cloned();
        shapes
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), text(i)))
            .collect()
    };
    let mut all = pixels.map_or_else(Vec::new, |p| with_texts(&p.shapes, &p.texts));
    let overlaid = view_overlays
        .values()
        .filter_map(|o| o.got.as_ref())
        .filter(|(query, _)| query.index == index);
    for (_, got) in overlaid {
        if let Ok((shapes, texts)) = got {
            all.extend(with_texts(shapes, texts));
        }
    }
    all
}

/// How a plot is shown, in the bar of its tab: whether it is interactive, and if
/// not, how its picture is drawn. Returns whether that switched between the two.
fn plot_controls(
    app: &mut PlexureApp,
    ui: &mut Ui,
    node: &str,
    view: &mut ImageView,
    defaults: PlotSettings,
    own_layout: bool,
) -> bool {
    let before = view.plot.unwrap_or(defaults);
    let mut settings = before;
    // Where they are, to be found by the browser tests.
    let mut rects = Vec::new();
    let mut named = |response: &egui::Response, name: &str, selected: bool| {
        let label = format!("{name} {node}");
        rects.push((label.clone(), response.rect));
        let role = egui::Role::Button;
        response.widget_info(|| egui::WidgetInfo::selected(role, true, selected, &label));
    };

    let checkbox = ui
        .checkbox(&mut settings.interactive, "Interactive")
        .on_hover_text("The mouse and keyboard go to matplotlib");
    named(&checkbox, "interactive", settings.interactive);

    let reset = ui
        .add_enabled(view.plot.is_some(), egui::Button::new(icons::RESET_VIEW))
        .on_hover_text("Use the defaults: as the node says, with its `@plot` if it has one");
    named(&reset, "defaults", false);

    if settings.interactive {
        ui.separator();
        ui.add_enabled_ui(!own_layout, |ui| {
            let hint = if own_layout {
                "plotnine lays out its plots itself"
            } else {
                "The layout engine, whatever the code set up; only here"
            };
            ui.menu_button(format!("Layout: {}", settings.layout.label()), |ui| {
                for layout in PlotLayout::ALL {
                    let chosen = settings.layout == layout;
                    let item = ui.selectable_label(chosen, layout.label());
                    named(&item, &format!("layout {:?}", layout), chosen);
                    if item.clicked() {
                        settings.layout = layout;
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text(hint);
        });
        ui.menu_button(format!("Aspect: {}", settings.aspect.label()), |ui| {
            for aspect in PlotAspect::ALL {
                let chosen = settings.aspect == aspect;
                let item = ui.selectable_label(chosen, aspect.label());
                named(&item, &format!("aspect {:?}", aspect), chosen);
                if item.clicked() {
                    settings.aspect = aspect;
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("The aspect of the axes, whatever the code set up; only here");
    }
    if !settings.interactive {
        ui.separator();
        for (backend, name, text, hint) in [
            (
                PlotBackend::Agg,
                "agg",
                "Agg",
                "Pixels, drawn by matplotlib",
            ),
            (
                PlotBackend::Svg,
                "svg",
                "SVG",
                "Vector graphics, sharp at any zoom, at the figure's own size",
            ),
        ] {
            let chosen = settings.backend == backend;
            let button = ui.selectable_label(chosen, text).on_hover_text(hint);
            named(&button, &format!("backend {name}"), chosen);
            if button.clicked() {
                settings.backend = backend;
            }
        }
    }
    if !settings.interactive && settings.backend == PlotBackend::Agg {
        ui.separator();
        for (resolution, name, text, hint) in [
            (
                PlotResolution::Figure,
                "figure",
                "Figure size",
                "The figure's size, at twice its dpi",
            ),
            (
                PlotResolution::PlotArea,
                "area",
                "Plot area",
                "The size of the plot area, laid out again when resized",
            ),
            (
                PlotResolution::Fixed,
                "fixed",
                "Fixed",
                "A size in pixels, at twice the figure's dpi",
            ),
        ] {
            let chosen = settings.resolution == resolution;
            let button = ui.selectable_label(chosen, text).on_hover_text(hint);
            named(&button, &format!("resolution {name}"), chosen);
            if button.clicked() {
                settings.resolution = resolution;
            }
        }
        if settings.resolution == PlotResolution::Fixed {
            let side = |ui: &mut Ui, value: &mut u32, name: &str| {
                let drag = egui::DragValue::new(value)
                    .range(PLOT_SIZES)
                    .update_while_editing(false);
                let response = ui.add(drag);
                response.widget_info(|| {
                    let label = format!("{name} {node}");
                    egui::WidgetInfo::labeled(egui::Role::SpinButton, true, label)
                });
            };
            side(ui, &mut settings.width, "plot width");
            ui.label("×");
            side(ui, &mut settings.height, "plot height");
        }
    }

    app.setting_rects.extend(rects);
    if reset.clicked() {
        view.plot = None;
    } else if settings != before {
        view.plot = Some(settings);
    }
    let after = view.plot.unwrap_or(defaults);
    if after != before {
        // The new drawing may be another size, to be fitted.
        view.zoom = None;
        ui.ctx().request_repaint();
    }
    after.interactive != before.interactive
}

/// The tab of an interactive plot. `run` is `None` while it is computed again.
fn interactive(
    app: &mut PlexureApp,
    ui: &mut Ui,
    target: &Target,
    view: &mut ImageView,
    run: Option<u64>,
    source: Option<String>,
) {
    let node = target.label.as_str();
    // A picture drawn before is of no use.
    view.loaded = None;
    view.next = None;
    view.pending = None;
    let defaults = default_settings(app, &target.node);
    // Taken out, so that the controls can have the view.
    let mut live = view.live.take().unwrap_or_default();
    live.drawn = source.is_some();
    if let Some(name) = &source
        && live.drawing.is_none()
    {
        live.drawing = app.plugin(name).and_then(|plugin| plugin.drawing());
    }
    live.source = source.clone();
    let chosen = view.plot.unwrap_or(defaults);
    live.set_overrides(chosen.layout, chosen.aspect);
    let own_layout = live.own_layout();
    let drawn = source.is_some();
    let shown_at = ui.available_rect_before_wrap();
    let mut switched = false;
    let offline = !run.map_or_else(|| app.connected(), |run| app.reaches(run));
    // Without a way to the figure it is only a picture, as while computed again.
    let reached = run.filter(|_| !offline);
    // Of the frame before: the plot has `live` while its bar is drawn.
    let picture = live.shared_picture();
    let (query, area, plot) = live.show(ui, node, reached, offline, &target.path, |ui| {
        // Plot settings are of matplotlib.
        if drawn {
            return;
        }
        if copy_button(app, ui, node, picture.is_some())
            && let Some(picture) = &picture
        {
            ui.ctx().copy_image(ColorImage::clone(picture));
        }
        if offline {
            ui.add_enabled_ui(false, |ui| {
                ui.horizontal(|ui| plot_controls(app, ui, node, view, defaults, own_layout));
            });
        } else {
            switched = plot_controls(app, ui, node, view, defaults, own_layout);
        }
    });
    if switched {
        return;
    }
    view.live = Some(live);
    let setters = app.setter_context(app.scope_of(&view.fixed));
    if let Some(mut query) = query
        && let Some(backend) = &mut app.backend
    {
        // What its callbacks set is of the scope the tab is in, so that it acts on
        // more than the one tab.
        query.context = setters;
        backend.ask(ui.ctx(), UiQuery::Frame(query));
    }
    if run.is_none() {
        updating_overlay(ui, shown_at, node);
    }
    view.shown = Some(ShownImage {
        node: node.to_owned(),
        index: view.index,
        size: [area.width() as u32, area.height() as u32],
        svg: None,
        updating: run.is_none(),
        view: area,
        image_rect: area,
        hover: None,
        shapes: Vec::new(),
        annotations: Vec::new(),
        plot: Some(plot),
    });
}

/// Previous and next buttons and the index of the image shown (from 0).
fn batch_controls(ui: &mut Ui, node: &str, view: &mut ImageView, count: u64) {
    let last = count.saturating_sub(1);
    ui.horizontal(|ui| {
        let button = |ui: &mut Ui, enabled: bool, text: &str, label: String| {
            let response = ui.add_enabled(enabled, egui::Button::new(text));
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
            response.clicked()
        };
        if button(
            ui,
            view.index > 0,
            "< Prev",
            format!("previous image of {node}"),
        ) {
            view.index -= 1;
        }
        let index = ui.add(
            egui::DragValue::new(&mut view.index)
                .range(0..=last)
                .speed(0.1)
                // Typing 12 does not fetch image 1 on the way.
                .update_while_editing(false),
        );
        index
            .on_hover_text("Index in the batch: click to type, or drag")
            .widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::SpinButton,
                    true,
                    format!("image index of {node}"),
                )
            });
        if button(
            ui,
            view.index < last,
            "Next >",
            format!("next image of {node}"),
        ) {
            view.index += 1;
        }
        ui.label(format!("of 0 to {last}"));
    });
}

/// The texture of the part of an image at `x`, `y`, and where it goes.
fn tile(
    ctx: &Context,
    pixels: &Pixels,
    [x, y]: [u32; 2],
    [width, height]: [u32; 2],
    range: (f64, f64),
    figure: bool,
) -> (Rect, TextureHandle) {
    let options = if figure {
        // A drawing: smooth, also the thin lines when shrunk.
        TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear))
    } else {
        TextureOptions {
            // Zoomed in, pixels are squares.
            magnification: TextureFilter::Nearest,
            minification: TextureFilter::Linear,
            ..TextureOptions::default()
        }
    };
    let colors = pixels.rgba(x, y, width, height, range, |[r, g, b, a]| {
        Color32::from_rgba_unmultiplied(r, g, b, a)
    });
    let image = egui::ColorImage::new([width as usize, height as usize], colors);
    let rect = Rect::from_min_size(
        egui::pos2(x as f32, y as f32),
        egui::vec2(width as f32, height as f32),
    );
    (rect, ctx.load_texture("plexure-image", image, options))
}

/// How much larger than its own size an SVG is copied, and the most pixels along a
/// side of the copy.
const SVG_COPY_SCALE: f32 = 2.0;
const SVG_COPY_MAX: f32 = 8192.0;

/// The most pixels along a side that a thumbnail is made of.
const THUMBNAIL_PIXELS: u32 = 512;

/// A texture of the whole image, from every `n`th pixel only if it is large, and its
/// size in pixels.
pub(crate) fn thumbnail(
    ctx: &Context,
    pixels: &Pixels,
    info: &ImageInfo,
) -> Result<(TextureHandle, [u32; 2]), String> {
    pixels.validate()?;
    let range = info.range(pixels.dtype);
    let step = pixels
        .width
        .max(pixels.height)
        .div_ceil(THUMBNAIL_PIXELS)
        .max(1);
    let (width, height) = (pixels.width.div_ceil(step), pixels.height.div_ceil(step));
    let small;
    let pixels = if step == 1 {
        pixels
    } else {
        let size = pixels.dtype.size() * pixels.channels as usize;
        let mut data = Vec::with_capacity(size * (width * height) as usize);
        for y in (0..pixels.height).step_by(step as usize) {
            for x in (0..pixels.width).step_by(step as usize) {
                let at = size * (y as usize * pixels.width as usize + x as usize);
                data.extend_from_slice(&pixels.data[at..at + size]);
            }
        }
        small = Pixels {
            dtype: pixels.dtype,
            width,
            height,
            channels: pixels.channels,
            data,
            shapes: Vec::new(),
            texts: Vec::new(),
        };
        &small
    };
    let (_, texture) = tile(ctx, pixels, [0, 0], [width, height], range, info.figure);
    Ok((texture, [width, height]))
}

/// The checkbox which turns the tooltip of the pixel under the pointer on or off,
/// wherever the pointer is over pixels.
pub fn pixel_tooltip_toggle(ui: &mut Ui, hidden: &mut bool, node: &str) {
    let mut show = !*hidden;
    let checkbox = ui
        .checkbox(&mut show, "Tooltip")
        .on_hover_text("The pixel under the pointer, in a tooltip (for all images)");
    checkbox.widget_info(|| {
        let label = format!("pixel tooltip of {node}");
        egui::WidgetInfo::selected(egui::Role::CheckBox, true, show, label)
    });
    *hidden = !show;
}

/// The tooltip of the pixel at `x`, `y` of image `index`.
fn describe(info: &ImageInfo, pixels: &Pixels, index: u64, x: u32, y: u32) -> Option<String> {
    let values = pixels.values(x, y)?;
    let mut text = format!("x {x}, y {y}");
    if let Some(index) = info.array_index(index, x, y) {
        text += &format!(" · index {index}");
    }
    text.push('\n');
    let values: Vec<String> = pixels
        .channel_names()
        .iter()
        .zip(values)
        .map(|(name, value)| format!("{name}: {value}"))
        .collect();
    text += &values.join("   ");
    Some(text)
}

/// The image itself: scrolling or pinching zooms around the pointer, dragging pans.
fn canvas(
    ui: &mut Ui,
    node: &str,
    view: &mut ImageView,
    editing: Option<&annotation_view::Layers>,
    updating: bool,
    tooltip: bool,
) {
    let Some(loaded) = &mut view.loaded else {
        return;
    };
    let Some((width, height)) = loaded.content.size() else {
        return;
    };
    let info = &loaded.info;
    let size = ui.available_size().max(Vec2::splat(32.0));
    let (area, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Image, true, format!("image of {node}"))
    });
    if view.size != (width, height) {
        view.size = (width, height);
        view.zoom = None;
    }
    let full = match &loaded.content {
        Content::Svg(svg) => egui::vec2(svg.tree.size().width(), svg.tree.size().height()),
        _ => egui::vec2(width as f32, height as f32),
    };
    let fit = (area.width() / full.x).min(area.height() / full.y);
    let mut zoom = view.zoom.unwrap_or(Zoom {
        scale: fit,
        center: (full / 2.0).into(),
    });
    let mut center = Pos2::from(zoom.center);
    let mut changed = false;
    // Without a shape to draw, dragging pans.
    let drawing = editing.is_some_and(|layers| {
        let layer = layers.layers.get(view.annotator.layer);
        layers.editable && !layers.hidden && layer.is_some_and(|l| l.usable && l.shape.is_some())
    }) && view.annotator.tool != annotation_view::Tool::Pan;
    if response.dragged() && !(drawing && response.dragged_by(egui::PointerButton::Primary)) {
        center -= response.drag_delta() / zoom.scale;
        changed = true;
    }
    if let Some(pointer) = response.hover_pos() {
        // Taken, so that nothing else scrolls too.
        let (scroll, pinch) = ui.input_mut(|i| {
            let pinch = i.zoom_delta();
            (std::mem::take(&mut i.smooth_scroll_delta), pinch)
        });
        let factor = pinch * (scroll.y * 0.005).exp();
        if factor != 1.0 {
            // The point under the pointer stays there.
            let offset = pointer - area.center();
            let point = center + offset / zoom.scale;
            let min = fit.min(1.0) / 4.0;
            zoom.scale = (zoom.scale * factor).clamp(min, MAX_ZOOM.max(fit * 4.0));
            center = point - offset / zoom.scale;
            changed = true;
        }
    }
    if changed {
        // The image cannot get lost.
        center = center.clamp(Pos2::ZERO, full.to_pos2());
        zoom.center = center.into();
        view.zoom = Some(zoom);
    }
    let origin = area.center() - center.to_vec2() * zoom.scale;
    let on_annotation = editing.filter(|l| l.editable).is_some_and(|layers| {
        let annotator = &mut view.annotator;
        annotator.interact(ui, &response, layers, origin, zoom.scale)
    });
    if response.double_clicked() && !on_annotation {
        view.zoom = None;
        ui.ctx().request_repaint();
    }
    let on_screen = |r: Rect| {
        Rect::from_min_max(
            origin + r.min.to_vec2() * zoom.scale,
            origin + r.max.to_vec2() * zoom.scale,
        )
    };
    let painter = ui.painter_at(area);
    // Gray, so that black and white edges of images stand out.
    painter.rect_filled(
        area,
        0.0,
        ui.visuals().widgets.noninteractive.bg_stroke.color,
    );
    let uv = Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0));
    let image_rect = on_screen(Rect::from_min_size(Pos2::ZERO, full));
    let mut svg_pixels = None;
    match &mut loaded.content {
        Content::Raster { textures, .. } => {
            for (rect, texture) in textures {
                painter.image(texture.id(), on_screen(*rect), uv, Color32::WHITE);
            }
        }
        Content::Svg(svg) => {
            let visible = image_rect.intersect(area);
            svg_pixels = draw_svg(ui.ctx(), &painter, svg, visible, origin, zoom.scale);
        }
        Content::Error(_) => {}
    }

    let index = loaded.query.index;
    let point_on_screen = |p: Pos2| origin + p.to_vec2() * zoom.scale;
    // What other things draw: dashed, and under the records.
    let overlays: Vec<(Shape, Option<String>)> = match editing {
        Some(layers) => layers
            .overlays
            .iter()
            .map(|o| (o.shape.clone(), o.text.clone()))
            .collect(),
        None if view.hide_overlays || info.figure => Vec::new(),
        None => shapes_of(&view.overlays, loaded.content.pixels(), index),
    };
    let chosen = view.annotator.selected_overlay();
    let styled: Vec<(Shape, Style)> = overlays
        .iter()
        .enumerate()
        .map(|(i, (shape, _))| {
            (
                shape.clone(),
                Style::Overlay {
                    selected: chosen == Some(i),
                },
            )
        })
        .collect();
    let drawn = draw_shapes(&painter, &styled, point_on_screen);
    // The records: those of the layers which are not edited first, then those
    // which are, on top.
    let mut others = Vec::new();
    let mut rects = Vec::new();
    let mut annotations: Vec<(i64, Rect)> = Vec::new();
    let mut selected_shape = None;
    if let Some(layers) = editing.filter(|l| !l.hidden) {
        let active = view.annotator.layer;
        let order = layers
            .layers
            .iter()
            .filter(|l| l.number != active)
            .chain(layers.layers.iter().filter(|l| l.number == active));
        for layer in order {
            let editable = layers.editable && layer.number == active;
            let items = match editable {
                true => view.annotator.preview(ui, layer, origin, zoom.scale),
                false => layer.items.clone(),
            };
            // Records without a shape are not on the image.
            let items: Vec<_> = items.into_iter().filter(|i| i.shape.is_some()).collect();
            let style_of = |item: &plexure_core::annotations::Item| match item.state {
                ItemState::Saved => Style::Saved,
                ItemState::New => Style::New,
                ItemState::Changed => Style::Changed,
                ItemState::Deleted => Style::Deleted,
            };
            let was: Vec<_> = items
                .iter()
                .filter_map(|i| i.was.clone().map(|w| (w, Style::Was)))
                .collect();
            draw_shapes(&painter, &was, point_on_screen);
            let shapes: Vec<(Shape, Style)> = items
                .iter()
                .filter_map(|i| Some((annotation_view::drawn(i, &layer.fields)?, style_of(i))))
                .collect();
            let drawn_here = draw_shapes(&painter, &shapes, point_on_screen);
            if layer.number == active {
                let selected = view.annotator.selected_record(active);
                let found = items.iter().position(|i| Some(i.id) == selected);
                selected_shape = found
                    .filter(|&i| items[i].state != ItemState::Deleted)
                    .and_then(|i| shapes.get(i).map(|(shape, _)| shape.clone()));
                annotations = items
                    .iter()
                    .zip(&drawn_here)
                    .map(|(i, (rect, _))| (i.id, *rect))
                    .collect();
                rects = drawn_here;
            } else {
                others.extend(drawn_here);
            }
        }
    }
    if let Some(shape) = &selected_shape {
        annotation_view::draw_selection(&painter, shape, point_on_screen);
    }
    let mut outline: Vec<Pos2> = view.annotator.outline();
    if !outline.is_empty() {
        outline = outline.into_iter().map(point_on_screen).collect();
        for &corner in &outline {
            painter.circle(
                corner,
                3.0,
                Color32::WHITE,
                egui::Stroke::new(1.0, Color32::BLACK),
            );
        }
        outline.extend(response.hover_pos());
        let stroke = egui::Stroke::new(1.5, ui.visuals().selection.stroke.color);
        painter.add(egui::Shape::line(outline, stroke));
    }
    let pixel = response
        .hover_pos()
        .filter(|_| !response.dragged() && !info.figure && !loaded.inexact)
        .map(|p| (p - origin) / zoom.scale)
        .filter(|p| p.x >= 0.0 && p.y >= 0.0 && p.x < full.x && p.y < full.y)
        .map(|p| (p.x as u32, p.y as u32));
    let pixels = loaded.content.pixels();
    let mut hover = pixel
        .zip(pixels)
        .and_then(|((x, y), pixels)| describe(info, pixels, index, x, y));
    if let (Some(text), Some(pointer)) = (&mut hover, response.hover_pos()) {
        let under = drawn
            .iter()
            .chain(&others)
            .chain(&rects)
            .filter(|(rect, _)| rect.contains(pointer));
        for label in under.filter_map(|(_, label)| label.as_deref()) {
            *text += &format!("\n{} {label}", icons::RECTANGLE);
        }
    }
    if let Some((x, y)) = pixel
        && zoom.scale >= 4.0
    {
        // Which one the tooltip is about.
        let rect = Rect::from_min_size(egui::pos2(x as f32, y as f32), Vec2::splat(1.0));
        painter.rect_stroke(
            on_screen(rect),
            0.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Outside,
        );
    }
    let under_cover = view
        .covered
        .zip(response.hover_pos())
        .is_some_and(|(rect, pointer)| rect.contains(pointer));
    if let Some(text) = hover.as_ref().filter(|_| tooltip && !under_cover) {
        egui::Tooltip::always_open(
            ui.ctx().clone(),
            ui.layer_id(),
            response.id,
            egui::PopupAnchor::Pointer,
        )
        .gap(12.0)
        .show(|ui| {
            ui.add(egui::Label::new(egui::RichText::new(text).monospace()).extend());
        });
    }
    view.shown = Some(ShownImage {
        node: node.to_owned(),
        index,
        size: [width, height],
        svg: svg_pixels,
        updating,
        view: area,
        image_rect,
        hover,
        shapes: drawn,
        annotations,
        plot: None,
    });
}

/// Paints the part of an SVG in `visible`, where its origin is at `origin` and one
/// unit is `scale` points. It is rendered anew whenever that changes, so that it is
/// sharp at any zoom. Returns the size rendered, in pixels.
fn draw_svg(
    ctx: &Context,
    painter: &egui::Painter,
    svg: &mut Svg,
    visible: Rect,
    origin: Pos2,
    scale: f32,
) -> Option<[u32; 2]> {
    if !visible.is_positive() {
        return None;
    }
    let ppp = ctx.pixels_per_point();
    let max = ctx.input(|i| i.max_texture_side) as f32;
    // Whole pixels, so that nothing is resampled.
    let min = (visible.min.to_vec2() * ppp).floor();
    let size = ((visible.max.to_vec2() * ppp).ceil() - min).min(Vec2::splat(max));
    let offset = origin.to_vec2() * ppp - min;
    let view = SvgView {
        size: [size.x as u32, size.y as u32],
        scale: scale * ppp,
        offset: offset.into(),
    };
    if svg.drawn.as_ref().is_none_or(|(drawn, _)| *drawn != view) {
        let mut pixmap = tiny_skia::Pixmap::new(view.size[0], view.size[1])?;
        let transform =
            tiny_skia::Transform::from_row(view.scale, 0.0, 0.0, view.scale, offset.x, offset.y);
        resvg::render(&svg.tree, transform, &mut pixmap.as_mut());
        let image = egui::ColorImage::from_rgba_premultiplied(
            [view.size[0] as usize, view.size[1] as usize],
            pixmap.data(),
        );
        let texture = ctx.load_texture("plexure-svg", image, TextureOptions::LINEAR);
        svg.drawn = Some((view, texture));
    }
    let (_, texture) = svg.drawn.as_ref()?;
    let rect = Rect::from_min_size((min / ppp).to_pos2(), size / ppp);
    let uv = Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0));
    painter.image(texture.id(), rect, uv, Color32::WHITE);
    Some(view.size)
}
