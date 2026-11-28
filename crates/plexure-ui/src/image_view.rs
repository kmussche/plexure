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

use crate::plot_view::{Live, ShownPlot};
use crate::spinner::spinner;
use crate::value_view::{NotThere, Target, target_item};
use crate::{PlexureApp, updating_overlay};
use egui::{
    Color32, Context, Pos2, Rect, Sense, TextureFilter, TextureHandle, TextureOptions, Ui,
    Vec2,
};
use plexure_core::tree::Path;
use plexure_core::{
    ImageContent, ImageData, ImageInfo, ImageQuery, PLOT_SIZES, Pixels, PlotBackend, PlotRender,
    PlotResolution, PlotSettings, RenderSize,
};
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};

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
fn default_settings(app: &PlexureApp, name: &str) -> PlotSettings {
    let node = app.snapshot.graph.nodes.iter().find(|n| n.name == name);
    node.and_then(|n| n.plot).unwrap_or_default()
}

/// How the images of one node are viewed. The index, zoom and position are kept
/// across recomputations, reloads and restarts.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ImageView {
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
    pub live: Option<Box<Live>>,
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
                let tree = usvg::Tree::from_str(&svg, &usvg::Options::default())
                    .map_err(|e| format!("cannot read the SVG: {e}"))?;
                Ok(Self::Svg(Box::new(Svg { tree, drawn: None })))
            }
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
    /// For an interactive plot.
    pub plot: Option<ShownPlot>,
}

impl ImageView {
    /// Whether `query` is what it waits for.
    pub(crate) fn awaits(&self, query: &ImageQuery) -> bool {
        self.pending.as_ref().is_some_and(|(q, _)| q == query)
    }

    /// Takes the answer, which can be large, if it is [awaited](Self::awaits).
    pub(crate) fn receive(&mut self, data: ImageData) {
        if self.awaits(&data.query)
            && let Some((query, info)) = self.pending.take()
        {
            self.next = Some(Loaded {
                query,
                info,
                content: Content::new(data.content),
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
            self.loaded = self.next.take();
        } else {
            ctx.request_repaint();
        }
    }

    pub(crate) fn shown(&self) -> Option<&ShownImage> {
        self.shown.as_ref()
    }

    /// Before drawing a frame, in which it may not be drawn.
    pub(crate) fn forget_shown(&mut self) {
        self.shown = None;
    }

    /// Drops the image data, which can be large.
    pub(crate) fn unload(&mut self) {
        self.loaded = None;
        self.next = None;
        self.pending = None;
        self.live = None;
    }

    /// The query to send for the wanted image of `run`, unless it is there or one is
    /// on the way (one at a time while stepping through a batch or resizing).
    fn missing(&self, run: u64, path: &Path, plot: Option<PlotRender>) -> Option<ImageQuery> {
        let query = ImageQuery {
            run,
            path: path.clone(),
            index: self.index,
            plot,
        };
        let latest = self.next.as_ref().or(self.loaded.as_ref());
        let there = latest.is_some_and(|l| l.query == query);
        // Also while converting: else stepping fast would never show anything.
        let busy = self.pending.as_ref().is_some_and(|(p, _)| p.run == run)
            || self.next.as_ref().is_some_and(|l| l.query.run == run);
        (!there && !busy).then_some(query)
    }
}

/// The tab of an image.
pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui, target: &Target) {
    let Some(mut view) = app.images.remove(target) else {
        return;
    };
    let image = target_item(app, target).and_then(|(run, item)| {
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
    let info = current.as_ref().map(|(_, info)| info);
    let Some(info) = info.or(view.loaded.as_ref().map(|l| &l.info)).cloned() else {
        return;
    };
    let count = info.batch.unwrap_or(1);
    view.index = view.index.min(count.saturating_sub(1));
    if info.batch.is_some() {
        batch_controls(ui, node, view, count);
    }
    view.figure = info.figure;
    let settings = view
        .plot
        .unwrap_or_else(|| default_settings(app, &target.node));
    if info.figure && settings.interactive {
        interactive(app, ui, target, view, current.map(|(run, _)| run));
        return;
    }
    view.live = None;
    // The size a plot happens to be drawn at is of no interest.
    if !info.figure {
        let text = match &view.loaded {
            Some(loaded) => summary(&loaded.info, Some(&loaded.content)),
            None => summary(&info, None),
        };
        ui.add(egui::Label::new(text).truncate());
    }
    ui.horizontal(|ui| {
        if info.figure {
            interactive_toggle(app, ui, node, view, settings);
            ui.separator();
        }
        let fit = ui.add_enabled(view.zoom.is_some(), egui::Button::new("Fit"));
        if fit.on_hover_text("Also: double click the image").clicked() {
            view.zoom = None;
        }
        let hint = if info.figure {
            "scroll to zoom, drag to pan, right-click the tab for settings"
        } else {
            "scroll to zoom, drag to pan"
        };
        ui.add(egui::Label::new(egui::RichText::new(hint).weak()).truncate());
        if view.pending.is_some() || view.next.is_some() {
            spinner(ui);
        }
    });
    let area = ui.available_size().max(Vec2::splat(32.0));
    if let Some((run, info)) = &current {
        let plot = info
            .figure
            .then(|| render(settings, area, ui.ctx().pixels_per_point()))
            .flatten();
        if let Some(query) = view.missing(*run, &target.path, plot)
            && let Some(backend) = &mut app.backend
        {
            view.pending = Some((query.clone(), info.clone()));
            backend.request_image(ui.ctx(), query);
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
        Some(_) => canvas(ui, node, view, updating),
        None => {
            ui.weak("loading…");
            ui.allocate_space(ui.available_size());
        }
    }
    if updating {
        updating_overlay(ui, shown_at, node);
    }
}

/// Chooses whether the plot is interactive.
fn interactive_toggle(
    app: &mut PlexureApp,
    ui: &mut Ui,
    node: &str,
    view: &mut ImageView,
    mut settings: PlotSettings,
) -> bool {
    let response = ui
        .checkbox(&mut settings.interactive, "Interactive")
        .on_hover_text("The mouse and keyboard go to matplotlib");
    let checked = settings.interactive;
    response.widget_info(|| {
        let label = format!("interactive {node}");
        egui::WidgetInfo::selected(egui::Role::CheckBox, true, checked, label)
    });
    app.setting_rects
        .push((format!("Interactive {node}"), response.rect));
    if response.changed() {
        view.plot = Some(settings);
        view.zoom = None;
        ui.ctx().request_repaint();
    }
    response.changed()
}

/// The tab of an interactive plot. `run` is `None` while it is computed again.
fn interactive(
    app: &mut PlexureApp,
    ui: &mut Ui,
    target: &Target,
    view: &mut ImageView,
    run: Option<u64>,
) {
    let node = target.label.as_str();
    // A picture drawn before is of no use.
    view.loaded = None;
    view.next = None;
    view.pending = None;
    let settings = view
        .plot
        .unwrap_or_else(|| default_settings(app, &target.node));
    // Taken out, so that the toggle can have the view.
    let mut live = view.live.take().unwrap_or_default();
    let shown_at = ui.available_rect_before_wrap();
    let mut toggled = false;
    let (query, area, plot) = live.show(ui, node, run, &target.path, |ui| {
        toggled = interactive_toggle(app, ui, node, view, settings);
    });
    if toggled {
        return;
    }
    view.live = Some(live);
    if let Some(query) = query
        && let Some(backend) = &mut app.backend
    {
        backend.request_frame(ui.ctx(), query);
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
        plot: Some(plot),
    });
}

/// The window choosing how a plot is drawn, while it is open.
pub(crate) fn settings_window(app: &mut PlexureApp, ctx: &Context) {
    let Some(target) = app.plot_settings.clone() else {
        return;
    };
    let defaults = default_settings(app, &target.node);
    let Some(view) = app.images.get_mut(&target).filter(|v| v.open) else {
        app.plot_settings = None;
        return;
    };
    let chosen = view.plot.is_some();
    let before = view.plot.unwrap_or(defaults);
    let mut edited = before;
    let settings = &mut edited;
    let mut reset = false;
    let mut open = true;
    // Where the choices are, to be found by the browser tests.
    let mut rects = Vec::new();
    egui::Window::new(format!("Plot settings: {}", target.label))
        .id(egui::Id::unique("plot-settings"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center() - egui::vec2(150.0, 120.0))
        .show(ctx, |ui| {
            let text = "Use the defaults";
            let button = ui
                .add_enabled(chosen, egui::Button::new(text))
                .on_hover_text("Draw it as the node says, with its `@plot` if it has one");
            rects.push((text.to_owned(), button.rect));
            reset = button.clicked();
            ui.separator();
            let text = "Interactive";
            let checkbox = ui
                .checkbox(&mut settings.interactive, text)
                .on_hover_text("The mouse and keyboard go to matplotlib");
            rects.push((text.to_owned(), checkbox.rect));
            if settings.interactive {
                ui.label("Drawn by Agg at the size of the plot area.");
                return;
            }
            ui.separator();
            ui.strong("Matplotlib backend");
            for (backend, text) in [
                (PlotBackend::Agg, "Agg (pixels)"),
                (PlotBackend::Svg, "SVG (vector graphics)"),
            ] {
                let radio = ui.radio_value(&mut settings.backend, backend, text);
                rects.push((text.to_owned(), radio.rect));
            }
            ui.separator();
            ui.strong("Resolution");
            if settings.backend == PlotBackend::Svg {
                ui.label("SVG is sharp at any zoom, at the figure's own size.");
                return;
            }
            for (resolution, text) in [
                (PlotResolution::Figure, "Figure size, at twice its dpi"),
                (PlotResolution::PlotArea, "Size of the plot area"),
                (PlotResolution::Fixed, "Fixed size in pixels"),
            ] {
                let radio = ui.radio_value(&mut settings.resolution, resolution, text);
                rects.push((text.to_owned(), radio.rect));
            }
            let fixed = settings.resolution == PlotResolution::Fixed;
            ui.add_enabled_ui(fixed, |ui| {
                ui.horizontal(|ui| {
                    let side = |ui: &mut Ui, value: &mut u32, name: &str| {
                        let drag = egui::DragValue::new(value)
                            .range(PLOT_SIZES)
                            .update_while_editing(false);
                        ui.add(drag).widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::SpinButton, fixed, name)
                        });
                    };
                    side(ui, &mut settings.width, "plot width");
                    ui.label("×");
                    side(ui, &mut settings.height, "plot height");
                });
            });
        });
    if reset {
        view.plot = None;
    } else if edited != before {
        view.plot = Some(edited);
    }
    if view.plot.unwrap_or(defaults) != before || reset {
        // The new drawing is another size, to be fitted.
        view.zoom = None;
        ctx.request_repaint();
    }
    app.setting_rects.extend(rects);
    if !open {
        app.plot_settings = None;
        ctx.request_repaint();
    }
}

/// Previous and next buttons and the index of the image shown (from 0).
fn batch_controls(ui: &mut Ui, node: &str, view: &mut ImageView, count: u64) {
    let last = count.saturating_sub(1);
    ui.horizontal(|ui| {
        let button = |ui: &mut Ui, enabled: bool, text: &str, label: String| {
            let response = ui.add_enabled(enabled, egui::Button::new(text));
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label)
            });
            response.clicked()
        };
        if button(ui, view.index > 0, "< Prev", format!("previous image of {node}")) {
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
        if button(ui, view.index < last, "Next >", format!("next image of {node}")) {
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
fn canvas(ui: &mut Ui, node: &str, view: &mut ImageView, updating: bool) {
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
    if response.dragged() {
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
    if response.double_clicked() {
        view.zoom = None;
        ui.ctx().request_repaint();
    }

    let origin = area.center() - center.to_vec2() * zoom.scale;
    let on_screen = |r: Rect| {
        Rect::from_min_max(
            origin + r.min.to_vec2() * zoom.scale,
            origin + r.max.to_vec2() * zoom.scale,
        )
    };
    let painter = ui.painter_at(area);
    // Gray, so that black and white edges of images stand out.
    painter.rect_filled(area, 0.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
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
    let pixel = response
        .hover_pos()
        .filter(|_| !response.dragged() && !info.figure)
        .map(|p| (p - origin) / zoom.scale)
        .filter(|p| p.x >= 0.0 && p.y >= 0.0 && p.x < full.x && p.y < full.y)
        .map(|p| (p.x as u32, p.y as u32));
    let pixels = loaded.content.pixels();
    let hover = pixel
        .zip(pixels)
        .and_then(|((x, y), pixels)| describe(info, pixels, index, x, y));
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
    if let Some(text) = &hover {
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
        let transform = tiny_skia::Transform::from_row(
            view.scale,
            0.0,
            0.0,
            view.scale,
            offset.x,
            offset.y,
        );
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
