//! Windows showing images, which can be zoomed and panned, with the exact values of
//! the pixel under the pointer in a tooltip. Only the image shown (one of a batch)
//! is fetched (see [`plexure_core::image`]).

use crate::PlexureApp;
use crate::persist::Frame;
use crate::value_view::{Target, target_item};
use egui::{
    Color32, Context, Id, Pos2, Rect, Sense, TextureFilter, TextureHandle, TextureOptions, Ui,
    Vec2,
};
use plexure_core::tree::Path;
use plexure_core::{ImageData, ImageInfo, ImageQuery, Pixels};
use serde::{Deserialize, Serialize};

/// Images larger than this (or than the GPU takes) are split into several textures.
const MAX_TILE: usize = 2048;
/// The most one image pixel is magnified, in points.
const MAX_ZOOM: f32 = 128.0;

/// How the images of one node are viewed. The index, zoom and position are kept
/// across recomputations, reloads and restarts.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ImageView {
    pub open: bool,
    /// Of its window.
    frame: Option<Frame>,
    /// It shows a plot.
    pub figure: bool,
    /// Which image of a batch is wanted.
    index: u64,
    /// The latest answer received.
    #[serde(skip)]
    loaded: Option<Loaded>,
    /// The query that was not answered yet.
    #[serde(skip)]
    pending: Option<ImageQuery>,
    /// `None` fits the image into the window.
    zoom: Option<Zoom>,
    /// Width and height of the image last drawn.
    size: (u32, u32),
    #[serde(skip)]
    shown: Option<ShownImage>,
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
    pixels: Result<Pixels, String>,
    /// Where each part of the image goes (in pixels), made when first drawn.
    textures: Vec<(Rect, TextureHandle)>,
}

/// What an image window showed last frame.
#[derive(Clone, Debug)]
pub struct ShownImage {
    pub node: String,
    /// Which image of a batch.
    pub index: u64,
    /// Width and height in pixels.
    pub size: [u32; 2],
    /// Where the window shows images.
    pub view: Rect,
    /// Where the whole image is, which may extend beyond [`Self::view`].
    pub image_rect: Rect,
    /// The tooltip of the pixel under the pointer.
    pub hover: Option<String>,
}

impl ImageView {
    pub(crate) fn receive(&mut self, data: &ImageData) {
        if self.pending.as_ref() == Some(&data.query) {
            self.pending = None;
            let pixels = data
                .pixels
                .clone()
                .and_then(|p| p.validate().map(|()| p));
            self.loaded = Some(Loaded {
                query: data.query.clone(),
                pixels,
                textures: Vec::new(),
            });
        }
    }

    pub(crate) fn shown(&self) -> Option<&ShownImage> {
        self.shown.as_ref()
    }

    /// Drops the image data, which can be large.
    fn unload(&mut self) {
        self.loaded = None;
        self.pending = None;
    }

    /// The query to send for the wanted image of `run`, unless it is there or one is
    /// on the way (one at a time while stepping through a batch).
    fn missing(&mut self, run: u64, path: &Path) -> Option<ImageQuery> {
        // Images of an earlier result are not shown.
        if self.loaded.as_ref().is_some_and(|l| l.query.run != run) {
            self.loaded = None;
        }
        let query = ImageQuery {
            run,
            path: path.clone(),
            index: self.index,
        };
        let there = self.loaded.as_ref().is_some_and(|l| l.query == query);
        let busy = self.pending.as_ref().is_some_and(|p| p.run == run);
        (!there && !busy).then_some(query)
    }
}

/// The open image windows.
pub(crate) fn show_windows(app: &mut PlexureApp, ctx: &Context) {
    let mut images = std::mem::take(&mut app.images);
    for (target, view) in &mut images {
        view.shown = None;
        if !view.open
            || !app
                .snapshot
                .graph
                .nodes
                .iter()
                .any(|n| n.name == target.node)
        {
            view.unload();
            continue;
        }
        let mut open = true;
        let (what, size) = if view.figure {
            ("Plot", [660.0, 560.0])
        } else {
            ("Image", [520.0, 460.0])
        };
        let file = &app.snapshot.graph_file;
        let window = egui::Window::new(format!("{what}: {}", target.label))
            .id(Id::unique(("image", file, &target.node, &target.path)))
            .open(&mut open);
        let pos = target.window_pos([32.0, 64.0]);
        let shown = Frame::place(view.frame, window, pos, size).show(ctx, |ui| {
                let image = target_item(app, target).and_then(|(run, item)| {
                    let info = item.image.ok_or("this is not an image (any more)")?;
                    Ok((run, *info))
                });
                match image {
                    Ok((run, info)) => contents(app, ui, target, view, run, &info),
                    Err(why) => {
                        ui.weak(why);
                        ui.allocate_space(ui.available_size());
                    }
                }
            });
        if let Some(shown) = shown {
            Frame::note(&mut view.frame, &shown);
        }
        view.open = open;
    }
    app.images = images;
}

/// E.g. `64 × 48 pixels · RGB · uint8 · values 0 to 255`.
fn summary(info: &ImageInfo, pixels: Option<&Pixels>) -> String {
    if info.figure {
        return format!("plot drawn at {} × {} pixels", info.width, info.height);
    }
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

fn contents(
    app: &mut PlexureApp,
    ui: &mut Ui,
    target: &Target,
    view: &mut ImageView,
    run: u64,
    info: &ImageInfo,
) {
    let node = target.label.as_str();
    let count = info.batch.unwrap_or(1);
    view.index = view.index.min(count.saturating_sub(1));
    if info.batch.is_some() {
        batch_controls(ui, node, view, count);
    }
    if let Some(query) = view.missing(run, &target.path)
        && let Some(backend) = &mut app.backend
    {
        view.pending = Some(query.clone());
        backend.request_image(ui.ctx(), query);
    }
    let pixels = view.loaded.as_ref().and_then(|l| l.pixels.as_ref().ok());
    view.figure = info.figure;
    ui.add(egui::Label::new(summary(info, pixels)).truncate());
    ui.horizontal(|ui| {
        let fit = ui.add_enabled(view.zoom.is_some(), egui::Button::new("Fit"));
        if fit.on_hover_text("Also: double click the image").clicked() {
            view.zoom = None;
        }
        ui.weak("scroll to zoom, drag to pan");
        if view.pending.is_some() {
            ui.spinner();
        }
    });
    match &view.loaded {
        Some(Loaded {
            pixels: Err(error), ..
        }) => {
            ui.colored_label(ui.visuals().error_fg_color, error);
            ui.allocate_space(ui.available_size());
        }
        Some(_) => canvas(ui, node, view, info),
        None => {
            ui.weak("loading…");
            ui.allocate_space(ui.available_size());
        }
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

/// The textures of an image, in tiles the GPU takes.
fn textures(
    ctx: &Context,
    pixels: &Pixels,
    range: (f64, f64),
    figure: bool,
) -> Vec<(Rect, TextureHandle)> {
    let tile = ctx.input(|i| i.max_texture_side).clamp(1, MAX_TILE) as u32;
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
    let mut textures = Vec::new();
    for y in (0..pixels.height).step_by(tile as usize) {
        for x in (0..pixels.width).step_by(tile as usize) {
            let width = tile.min(pixels.width - x);
            let height = tile.min(pixels.height - y);
            let rgba = pixels.rgba(x, y, width, height, range);
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [width as usize, height as usize],
                &rgba,
            );
            let rect = Rect::from_min_size(
                egui::pos2(x as f32, y as f32),
                egui::vec2(width as f32, height as f32),
            );
            textures.push((rect, ctx.load_texture("plexure-image", image, options)));
        }
    }
    textures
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
fn canvas(ui: &mut Ui, node: &str, view: &mut ImageView, info: &ImageInfo) {
    let Some(loaded) = &mut view.loaded else {
        return;
    };
    let Ok(pixels) = &loaded.pixels else {
        return;
    };
    let size = ui.available_size().max(Vec2::splat(32.0));
    let (area, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Image, true, format!("image of {node}"))
    });
    if loaded.textures.is_empty() {
        loaded.textures = textures(ui.ctx(), pixels, info.range(pixels.dtype), info.figure);
    }

    if view.size != (pixels.width, pixels.height) {
        view.size = (pixels.width, pixels.height);
        view.zoom = None;
    }
    let full = egui::vec2(pixels.width as f32, pixels.height as f32);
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
    for (rect, texture) in &loaded.textures {
        painter.image(texture.id(), on_screen(*rect), uv, Color32::WHITE);
    }

    let index = loaded.query.index;
    let pixel = response
        .hover_pos()
        .filter(|_| !response.dragged() && !info.figure)
        .map(|p| (p - origin) / zoom.scale)
        .filter(|p| p.x >= 0.0 && p.y >= 0.0 && p.x < full.x && p.y < full.y)
        .map(|p| (p.x as u32, p.y as u32));
    let hover = pixel.and_then(|(x, y)| describe(info, pixels, index, x, y));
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
        size: [pixels.width, pixels.height],
        view: area,
        image_rect: on_screen(Rect::from_min_size(Pos2::ZERO, full)),
        hover,
    });
}
