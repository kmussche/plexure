//! An interactive plot in its image tab (see [`plexure_core::interact`]): the
//! mouse and keyboard are sent to matplotlib, one request at a time, and its
//! frames are shown. Until the frame with a pan or zoom arrives, the picture there
//! is gets moved accordingly.
//!
//! The plot is drawn at the pixels of the tab. On screens with more pixels than
//! points, a drag is drawn at one pixel per point, and sharp again after it.

use crate::icons;
use crate::plugin::FrameDrawing;
use std::sync::Arc;
use egui::{
    Color32, ColorImage, Context, CursorIcon, Event, Key, Modifiers, PointerButton, Pos2, Rect,
    Sense, TextureHandle, TextureOptions, Ui, Vec2,
};
use plexure_core::tree::Path;
use plexure_core::{
    AxesArea, Events, Frame, FrameData, InteractQuery, LEFT_BUTTON, PLOT_SIZES, PlotAspect,
    PlotEvent, PlotLayout, ToolMode,
};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

/// Pixels (at one per point) at the edges of an area which a preview leaves, so
/// that the frame of the axes stays.
const FRAME: f32 = 2.0;
/// Points the scroll wheel moves which count as one step.
const SCROLL_STEP: f32 = 50.0;
/// Seconds and points within which a second press makes a double click.
const DOUBLE_CLICK: (f64, f32) = (0.3, 6.0);
/// Seconds without an answer before a spinner says so.
const SLOW: f64 = 0.5;

/// Numbers requests, of all plots, so that no answer is taken for another's.
static SERIAL: AtomicU64 = AtomicU64::new(1);

/// The size a plot is asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Size {
    width: u32,
    height: u32,
    /// Pixels per point.
    scale: f32,
}

impl Size {
    /// For an area of `area` points, with `scale` pixels per point, none of its
    /// sides longer than `max` pixels.
    fn of(area: Vec2, scale: f32, max: u32) -> Self {
        let max = max.clamp(*PLOT_SIZES.start(), *PLOT_SIZES.end());
        let side = |n: f32| ((n * scale).floor() as u32).clamp(*PLOT_SIZES.start(), max);
        Self {
            width: side(area.x),
            height: side(area.y),
            scale,
        }
    }
}

/// What an interactive plot showed last frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownPlot {
    pub mode: ToolMode,
    /// How many pictures arrived.
    pub frames: u64,
    pub message: String,
    pub error: Option<String>,
    /// The picture is being moved ahead of the next one.
    pub preview: bool,
}

/// The state of one interactive plot.
#[derive(Default)]
pub(crate) struct Live {
    /// A plugin draws it: no toolbar, and it keeps what is held while its node
    /// runs again.
    pub(crate) drawn: bool,
    /// The plugin which does, by its name.
    pub(crate) source: Option<String>,
    /// What the plugin draws, instead of a picture.
    pub(crate) drawing: Option<Box<dyn FrameDrawing>>,
    /// The run shown.
    run: u64,
    events: Events,
    /// The request not answered yet, and since when.
    awaiting: Option<(u64, f64)>,
    /// What was asked for last.
    sent: Option<Size>,
    /// The size events are meant for.
    size: Option<Size>,
    /// The latest answer, without its pixels.
    frame: Frame,
    /// Its picture, with the size it was asked for.
    texture: Option<(TextureHandle, Size)>,
    /// The pixels of that, for the clipboard.
    picture: Option<Arc<ColorImage>>,
    /// Pixels not yet made into the picture.
    pixels: Option<(ColorImage, Size)>,
    /// Pictures received.
    frames: u64,
    /// The pictures are of an earlier run.
    stale: bool,
    /// The layout and aspect the tab chose, sent with every request.
    overrides: (PlotLayout, PlotAspect),
    /// The buttons held, which were pressed on the plot.
    held: BTreeSet<u8>,
    /// Where the left one was pressed, in points from the corner of the plot.
    pressed_at: Option<Vec2>,
    /// The pointer, likewise, while it is on the plot.
    pointer: Option<Vec2>,
    /// When and where the last press was.
    last_press: Option<(f64, Pos2)>,
    /// When the last tick was sent.
    ticked: f64,
    /// Why there is no picture.
    failed: Option<String>,
    /// The last callback which failed, until dismissed.
    error: Option<String>,
}

impl Live {
    /// Takes what the tab chose to override; a change draws it again.
    pub(crate) fn set_overrides(&mut self, layout: PlotLayout, aspect: PlotAspect) {
        if self.overrides != (layout, aspect) {
            self.overrides = (layout, aspect);
            self.stale = true;
        }
    }

    /// The picture shown, if one has arrived.
    pub(crate) fn picture(&self) -> Option<&ColorImage> {
        self.picture.as_deref()
    }

    /// The same, to be kept while this is in use.
    pub(crate) fn shared_picture(&self) -> Option<Arc<ColorImage>> {
        self.picture.clone()
    }

    /// Whether the plot lays itself out, so that its layout cannot be chosen.
    pub(crate) fn own_layout(&self) -> bool {
        self.frame.own_layout
    }

    pub(crate) fn awaits(&self, data: &FrameData) -> bool {
        self.awaiting
            .is_some_and(|(serial, _)| serial == data.serial && self.run == data.run)
    }

    /// Takes the answer, if it is [awaited](Self::awaits).
    pub(crate) fn receive(&mut self, data: FrameData) {
        if !self.awaits(&data) {
            return;
        }
        self.awaiting = None;
        self.events.answered();
        let mut frame = match data.content {
            Ok(frame) => frame,
            Err(error) => {
                self.failed = Some(error);
                return;
            }
        };
        self.failed = None;
        let pixels = std::mem::take(&mut frame.data);
        // What a plugin draws is no picture.
        let pixels = if self.drawn {
            if let Some(drawn) = frame.drawn.take() {
                if let Some(drawing) = &mut self.drawing {
                    drawing.receive(drawn.content, pixels);
                }
                self.frames += 1;
            }
            self.stale = false;
            Vec::new()
        } else {
            pixels
        };
        if let Some(size) = self.sent
            && !pixels.is_empty()
        {
            let image = ColorImage::from_rgba_unmultiplied(
                [frame.width as usize, frame.height as usize],
                &pixels,
            );
            self.pixels = Some((image, size));
            self.frames += 1;
            self.stale = false;
        }
        if frame.error.is_some() {
            self.error.clone_from(&frame.error);
        }
        self.frame = frame;
    }

    /// Starts over for another run, keeping the picture until there is a new one.
    fn follow(&mut self, run: u64) {
        if self.run != run {
            if self.drawn && self.size.is_some() {
                // The context in the worker is the same: what was done meanwhile
                // still counts, and what is held is still held.
                self.run = run;
                self.awaiting = None;
                self.sent = None;
                self.stale = true;
                self.failed = None;
                self.events.answered();
                return;
            }
            *self = Self {
                drawn: self.drawn,
                drawing: self.drawing.take(),
                run,
                texture: self.texture.take(),
                picture: self.picture.take(),
                frames: self.frames,
                stale: true,
                size: self.size,
                ..Self::default()
            };
        }
    }

    /// The toolbar, which starts with what `first` adds, and the plot. `run` is that of the result shown, `None` while it
    /// is computed again or cannot be reached, `offline`. Returns the request to send, and where the plot is.
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        node: &str,
        run: Option<u64>,
        offline: bool,
        path: &Path,
        first: impl FnOnce(&mut Ui),
    ) -> (Option<InteractQuery>, Rect, ShownPlot) {
        if let Some(run) = run {
            self.follow(run);
        }
        let now = ui.input(|i| i.time);
        // What was asked for will not be answered.
        if offline {
            self.awaiting = None;
        }
        if self.drawn {
            ui.horizontal(|ui| {
                first(ui);
                if self.awaiting.is_some_and(|(_, since)| now - since > SLOW) {
                    crate::spinner::spinner(ui);
                }
            });
        } else {
            self.toolbar(ui, node, now, offline, first);
        }
        if let Some(error) = self.error.clone() {
            ui.horizontal_top(|ui| {
                let dismiss = ui.small_button("✖").on_hover_text("Dismiss");
                dismiss.widget_info(|| {
                    let label = format!("dismiss the error of {node}");
                    egui::WidgetInfo::labeled(egui::Role::Button, true, label)
                });
                if dismiss.clicked() {
                    self.error = None;
                }
                egui::ScrollArea::vertical()
                    .id_salt("plot-error")
                    .max_height(120.0)
                    .show(ui, |ui| {
                        let text = egui::RichText::new(error).monospace();
                        ui.colored_label(ui.visuals().error_fg_color, text);
                    });
            });
        }
        if let Some(failed) = &self.failed {
            ui.colored_label(ui.visuals().error_fg_color, failed);
        }
        let area_size = ui.available_size().max(Vec2::splat(32.0));
        let (area, response) = ui.allocate_exact_size(area_size, Sense::click_and_drag());
        response.widget_info(|| {
            let label = match self.drawn {
                true => format!("drawn view of {node}"),
                false => format!("interactive plot of {node}"),
            };
            egui::WidgetInfo::labeled(egui::Role::Image, true, label)
        });

        let ppp = ui.ctx().pixels_per_point();
        let max = ui.input(|i| i.max_texture_side) as u32;
        let full = Size::of(area.size(), ppp, max);
        // The size stays while dragging: matplotlib remembers pixels. And it only
        // changes between requests, so that events fit what they are sent with.
        let dragging = !self.held.is_empty() || self.pressed_at.is_some();
        if !dragging && self.events.is_empty() {
            self.size = Some(full);
        }
        // Also while computed again, so that no release gets lost.
        if run.is_some() || (self.drawn && self.size.is_some()) {
            self.input(ui, &response, area, full, max);
        }
        let size = self.size.unwrap_or(full);

        if let Some((image, size)) = self.pixels.take() {
            let image = Arc::new(image);
            self.picture = Some(Arc::clone(&image));
            match &mut self.texture {
                Some((texture, shown)) => {
                    texture.set(image, TextureOptions::LINEAR);
                    *shown = size;
                }
                None => {
                    let texture =
                        ui.ctx()
                            .load_texture("plexure-plot", image, TextureOptions::LINEAR);
                    self.texture = Some((texture, size));
                }
            }
        }
        let preview = self.paint_contents(ui, area, size);

        if self.frame.mode == ToolMode::Pan {
            response.on_hover_and_drag_cursor(CursorIcon::Grab);
        } else if self.frame.mode == ToolMode::Zoom {
            response.on_hover_and_drag_cursor(CursorIcon::Crosshair);
        }

        let query = run.and_then(|run| self.request(ui.ctx(), run, path, size, now));
        let shown = ShownPlot {
            mode: self.frame.mode,
            frames: self.frames,
            message: self.frame.message.clone(),
            error: self.error.clone(),
            preview,
        };
        (query, area, shown)
    }

    fn toolbar(
        &mut self,
        ui: &mut Ui,
        node: &str,
        now: f64,
        offline: bool,
        first: impl FnOnce(&mut Ui),
    ) {
        ui.horizontal(|ui| {
            first(ui);
            ui.separator();
            if offline {
                ui.disable();
            }
            let (mode, back, forward) = (self.frame.mode, self.frame.back, self.frame.forward);
            for (name, icon, hint, event, enabled, chosen) in [
                (
                    "home",
                    icons::HOME,
                    "Home: the view the figure came with",
                    PlotEvent::Home,
                    true,
                    false,
                ),
                (
                    "back",
                    icons::BACK,
                    "Back: the previous view",
                    PlotEvent::Back,
                    back,
                    false,
                ),
                (
                    "forward",
                    icons::FORWARD,
                    "Forward: the next view",
                    PlotEvent::Forward,
                    forward,
                    false,
                ),
                (
                    "pan",
                    icons::PAN,
                    "Pan: drag to pan, drag with the right button to zoom",
                    PlotEvent::Pan,
                    true,
                    mode == ToolMode::Pan,
                ),
                (
                    "zoom",
                    icons::ZOOM,
                    "Zoom: drag a rectangle to zoom to",
                    PlotEvent::Zoom,
                    true,
                    mode == ToolMode::Zoom,
                ),
            ] {
                let button = ui
                    .add_enabled(enabled, egui::Button::new(icon).selected(chosen))
                    .on_hover_text(hint);
                button.widget_info(|| {
                    let label = format!("{name} {node}");
                    let enabled = enabled && !offline;
                    egui::WidgetInfo::selected(egui::Role::Button, enabled, chosen, label)
                });
                if button.clicked() {
                    // Shown right away.
                    if matches!(event, PlotEvent::Pan | PlotEvent::Zoom) {
                        let wanted = if event == PlotEvent::Pan {
                            ToolMode::Pan
                        } else {
                            ToolMode::Zoom
                        };
                        self.frame.mode = if chosen { ToolMode::None } else { wanted };
                    }
                    self.events.push(event);
                }
            }
            if self.awaiting.is_some_and(|(_, since)| now - since > SLOW) {
                crate::spinner::spinner(ui);
            }
            let message = self.frame.message.replace('\n', "  ");
            let text = egui::RichText::new(message).monospace().weak();
            ui.add(egui::Label::new(text).truncate());
        });
    }

    /// Turns what the mouse and keyboard did since the last frame into events.
    fn input(&mut self, ui: &Ui, response: &egui::Response, area: Rect, full: Size, max: u32) {
        let now = ui.input(|i| i.time);
        let layer = response.layer_id;
        let clip = ui.clip_rect().intersect(area);
        // Not through windows and menus on top.
        let on_plot = |ctx: &Context, pos: Pos2| {
            clip.contains(pos) && ctx.layer_id_at(pos).is_none_or(|l| l == layer)
        };
        let events = ui.input(|i| i.events.clone());
        let mut inside = self.pointer.is_some();
        for event in events {
            match event {
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    let button = match button {
                        PointerButton::Primary => LEFT_BUTTON,
                        PointerButton::Middle => 2,
                        PointerButton::Secondary => 3,
                        _ => continue,
                    };
                    let at = pos - area.min;
                    if pressed {
                        if !on_plot(ui.ctx(), pos) {
                            continue;
                        }
                        let double = self.last_press.is_some_and(|(then, place)| {
                            now - then < DOUBLE_CLICK.0 && place.distance(pos) < DOUBLE_CLICK.1
                        });
                        self.last_press = (!double).then_some((now, pos));
                        // Coarser pictures follow the pointer faster.
                        let coarse = !self.drawn
                            && ui.ctx().pixels_per_point() > 1.0
                            && self.frame.timer_ms.is_none()
                            && self.held.is_empty();
                        if coarse {
                            self.size = Some(Size::of(area.size(), 1.0, max));
                        }
                        let scale = self.size.unwrap_or(full).scale;
                        self.held.insert(button);
                        if button == LEFT_BUTTON {
                            self.pressed_at = Some(at);
                        }
                        let [x, y] = [at.x * scale, at.y * scale];
                        self.events.push(PlotEvent::Press {
                            x,
                            y,
                            button,
                            double,
                        });
                    } else if self.held.remove(&button) {
                        let scale = self.size.unwrap_or(full).scale;
                        if button == LEFT_BUTTON {
                            self.pressed_at = None;
                        }
                        let [x, y] = [at.x * scale, at.y * scale];
                        self.events.push(PlotEvent::Release { x, y, button });
                    }
                }
                Event::PointerMoved(pos) => {
                    let over = on_plot(ui.ctx(), pos);
                    if over || !self.held.is_empty() {
                        let at = pos - area.min;
                        let scale = self.size.unwrap_or(full).scale;
                        let [x, y] = [at.x * scale, at.y * scale];
                        self.pointer = Some(at);
                        inside = true;
                        self.events.push(PlotEvent::Motion { x, y });
                    } else if inside {
                        inside = false;
                        self.pointer = None;
                        self.events.push(PlotEvent::Leave);
                    }
                }
                Event::PointerGone if inside && self.held.is_empty() => {
                    inside = false;
                    self.pointer = None;
                    self.events.push(PlotEvent::Leave);
                }
                _ => {}
            }
        }
        // Keys and the wheel are for what is under the pointer.
        if !response.contains_pointer() {
            return;
        }
        let Some(at) = response.hover_pos().map(|p| p - area.min) else {
            return;
        };
        let scale = self.size.unwrap_or(full).scale;
        let [x, y] = [at.x * scale, at.y * scale];
        // Taken, so that nothing else scrolls too.
        let (scroll, pinch) = ui.input_mut(|i| {
            let pinch = i.zoom_delta();
            (std::mem::take(&mut i.smooth_scroll_delta), pinch)
        });
        let step = scroll.y / SCROLL_STEP + pinch.ln() / plexure_core::SCROLL_ZOOM.ln();
        if step != 0.0 {
            self.events.push(PlotEvent::Scroll { x, y, step });
        }
        // Not while something else is being typed into.
        if ui.ctx().text_edit_focused() {
            return;
        }
        for key in ui.input(|i| keys(&i.events)) {
            for down in [true, false] {
                self.events.push(PlotEvent::Key {
                    key: key.clone(),
                    down,
                    x,
                    y,
                });
            }
        }
    }

    /// Paints what the view shows: the picture, or what a Dear ImGui view draws.
    /// Whether the picture is moved ahead of the next one.
    fn paint_contents(&mut self, ui: &Ui, area: Rect, size: Size) -> bool {
        if self.drawn {
            let empty = self.drawing.as_mut().is_none_or(|drawing| {
                drawing.update(ui.ctx());
                drawing.paint(&ui.painter_at(area), area);
                drawing.is_empty()
            });
            if empty && self.frames == 0 {
                ui.painter_at(area).text(
                    area.min,
                    egui::Align2::LEFT_TOP,
                    "loading…",
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().weak_text_color(),
                );
            }
            return false;
        }
        self.paint(ui, area, size)
    }

    /// Paints the picture, moved ahead of the next one; whether it was.
    fn paint(&self, ui: &Ui, area: Rect, size: Size) -> bool {
        let painter = ui.painter_at(area);
        let Some((texture, drawn)) = &self.texture else {
            painter.text(
                area.min,
                egui::Align2::LEFT_TOP,
                "loading…",
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().weak_text_color(),
            );
            return false;
        };
        // Its own size in points, so that it is only stretched while the next one,
        // for another size, is on its way.
        let [width, height] = texture.resolution();
        let points = if drawn.width == size.width && drawn.height == size.height {
            egui::vec2(width as f32, height as f32) / drawn.scale
        } else {
            area.size()
        };
        let whole = Rect::from_min_size(area.min, points);
        let uv = Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0));
        painter.image(texture.id(), whole, uv, Color32::WHITE);

        // The areas in the pixels events are in.
        let ratio = size.scale / drawn.scale;
        let axes: Vec<AxesArea> = self
            .frame
            .axes
            .iter()
            .map(|a| AxesArea {
                rect: a.rect.map(|v| v * ratio),
                ..*a
            })
            .collect();
        let preview = if self.stale {
            Vec::new()
        } else {
            self.events.preview(&axes, self.frame.mode)
        };
        let point = |[x, y]: [f32; 2]| area.min + egui::vec2(x, y) / size.scale;
        for &(i, transform) in &preview {
            let [left, top, right, bottom] = axes[i].rect;
            let edge = FRAME * size.scale;
            let [left, top] = [left + edge, top + edge];
            let [right, bottom] = [right - edge, bottom - edge];
            let inner = Rect::from_min_max(point([left, top]), point([right, bottom]));
            let [r, g, b, a] = axes[i].color;
            let clipped = painter.with_clip_rect(inner.intersect(painter.clip_rect()));
            clipped.rect_filled(inner, 0.0, Color32::from_rgba_unmultiplied(r, g, b, a));
            let part = Rect::from_min_max(
                ((inner.min - whole.min) / whole.size()).to_pos2(),
                ((inner.max - whole.min) / whole.size()).to_pos2(),
            );
            let moved = Rect::from_min_max(
                point(transform.apply([left, top])),
                point(transform.apply([right, bottom])),
            );
            clipped.image(texture.id(), moved, part, Color32::WHITE);
        }
        // Matplotlib does not draw the rectangle of a zoom into its pictures.
        if self.frame.mode == ToolMode::Zoom
            && let (Some(from), Some(to)) = (self.pressed_at, self.pointer)
        {
            let rect = Rect::from_two_pos(area.min + from, area.min + to);
            painter.rect_stroke(
                rect,
                0.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Middle,
            );
        }
        !preview.is_empty()
    }

    /// The next request, if one is due.
    fn request(
        &mut self,
        ctx: &Context,
        run: u64,
        path: &Path,
        size: Size,
        now: f64,
    ) -> Option<InteractQuery> {
        if self.awaiting.is_some() {
            return None;
        }
        if let Some(ms) = self.frame.timer_ms {
            let due = self.ticked + f64::from(ms) / 1000.0;
            if now >= due {
                self.events.push(PlotEvent::Tick);
                self.ticked = now;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(due - now));
            }
        }
        // After an error nothing is asked until something is done or changes.
        let missing = match self.drawn {
            true => self.frames == 0,
            false => self.texture.is_none(),
        };
        let wanted = missing || self.stale;
        let resized = self.sent != Some(size);
        if self.events.is_empty() && !resized && !(wanted && self.failed.is_none()) {
            return None;
        }
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        self.awaiting = Some((serial, now));
        self.sent = Some(size);
        // For the spinner of a slow answer.
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(SLOW * 1.1));
        Some(InteractQuery {
            run,
            path: path.clone(),
            serial,
            width: size.width,
            height: size.height,
            dpi_percent: (size.scale * 100.0).round() as u32,
            full: wanted,
            events: self.events.send(),
            layout: self.overrides.0,
            aspect: self.overrides.1,
            held: self
                .drawing
                .as_ref()
                .map_or(serde_json::Value::Null, |drawing| drawing.held()),
            // Said by the tab.
            context: plexure_core::ROOT_CONTEXT,
        })
    }
}

/// The keys typed, as matplotlib names them.
fn keys(events: &[Event]) -> Vec<String> {
    let named = |key: Key| {
        Some(match key {
            Key::ArrowLeft => "left",
            Key::ArrowRight => "right",
            Key::ArrowUp => "up",
            Key::ArrowDown => "down",
            Key::Escape => "escape",
            Key::Enter => "enter",
            Key::Backspace => "backspace",
            Key::Delete => "delete",
            Key::Home => "home",
            Key::End => "end",
            Key::PageUp => "pageup",
            Key::PageDown => "pagedown",
            Key::Tab => "tab",
            _ => return None,
        })
    };
    let mut keys = Vec::new();
    for event in events {
        match event {
            Event::Text(text) => keys.extend(text.chars().map(|c| c.to_string())),
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let held = |m: &Modifiers| m.ctrl || m.command;
                if let Some(name) = named(*key) {
                    let prefix = if held(modifiers) { "ctrl+" } else { "" };
                    keys.push(format!("{prefix}{name}"));
                } else if held(modifiers) && key.name().len() == 1 {
                    // These come with no text.
                    keys.push(format!("ctrl+{}", key.name().to_lowercase()));
                }
            }
            _ => {}
        }
    }
    keys
}
