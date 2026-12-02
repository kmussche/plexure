//! Tabs showing the buffers which pass a pad of a pipeline (a spike): the picture
//! of raw video, and the metadata.
//!
//! Live, the picture is scaled down to the tab and asked for again and again, one
//! question at a time, only while the tab is in view. Freezing gets the same
//! buffer at its full size, whose exact values can then be looked at.

use super::Pipelines;
use crate::model::{MetaSection, Tap, TapQuery, caps_summary};
use egui::{RichText, Ui};
use plexure_core::{PluginQuery, PluginReply};
use plexure_ui::{Host, ImageView, NotThere, pixel_tooltip_toggle};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Which pad of which element of a pipeline.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TapTarget {
    /// The node which returned the pipeline.
    pub node: String,
    /// The path of the element.
    pub element: String,
    pub pad: String,
}

impl TapTarget {
    pub(crate) fn label(&self) -> String {
        format!("{} · {}.{}", self.node, self.element, self.pad)
    }
}

/// The frame rates to choose from for a live picture.
const RATES: [u32; 4] = [1, 5, 15, 30];
const DEFAULT_RATE: u32 = 15;
/// Seconds between questions while no buffers pass.
const IDLE_INTERVAL: f64 = 0.5;

#[derive(Default)]
pub(crate) struct TapView {
    pub open: bool,
    pub image: ImageView,
    /// The last answer, without values.
    tap: Option<Tap>,
    error: Option<String>,
    waiting: Option<TapQuery>,
    asked_at: Option<f64>,
    run: Option<u64>,
    /// The serial and the size limit of the values there are.
    have: Option<(u64, Option<[u32; 2]>)>,
    frozen: bool,
    /// Frozen, but the full picture was not asked for yet.
    full_wanted: bool,
    /// Frames a second; 0 stands for the default.
    rate: u32,
    /// Where the overlay was drawn last, so that the picture knows.
    overlay_at: Option<egui::Rect>,
    /// The caps and metadata over the picture are hidden.
    hide_info: bool,
}

/// What of a tab is kept for the file it is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedTap {
    rate: u32,
    hide_info: bool,
}

impl TapView {
    /// The tab as it is kept, if it is open.
    pub(crate) fn saved(&self) -> Option<SavedTap> {
        self.open.then_some(SavedTap {
            rate: self.rate,
            hide_info: self.hide_info,
        })
    }

    /// Opens the tab again, live.
    pub(crate) fn restored(saved: SavedTap) -> Self {
        Self {
            open: true,
            rate: saved.rate,
            hide_info: saved.hide_info,
            ..Self::default()
        }
    }

    pub(crate) fn unload(&mut self) {
        let (open, rate, hide_info) = (self.open, self.rate, self.hide_info);
        *self = Self {
            open,
            rate,
            hide_info,
            ..Self::default()
        };
    }

    pub(crate) fn stop_waiting(&mut self) {
        self.waiting = None;
        self.asked_at = None;
    }

    /// Whether this is the answer to the question waited for.
    pub(crate) fn awaits(&self, asked: &PluginQuery) -> bool {
        self.waiting
            .as_ref()
            .and_then(|q| serde_json::to_value(q).ok())
            .is_some_and(|q| q == asked.payload)
    }

    pub(crate) fn receive(&mut self, reply: &PluginReply) {
        let Some(query) = self.waiting.take() else {
            return;
        };
        // Asked while live, answered once frozen: the full one is still wanted.
        let stale = self.frozen && !query.hold;
        let content = reply.content.clone().and_then(|json| {
            let mut tap: Tap = serde_json::from_value(json).map_err(|e| e.to_string())?;
            tap.set_data(reply.data.clone())?;
            Ok(tap)
        });
        match content {
            Ok(mut tap) => {
                if let Some(pixels) = tap.take_pixels() {
                    let full = tap.source == Some([pixels.width, pixels.height]);
                    self.have = Some((tap.serial, query.limit));
                    self.image.show_pixels(query.run, pixels, !full);
                } else if tap.picture.is_none() {
                    self.have = None;
                    self.image.unload();
                }
                if !stale {
                    self.tap = Some(tap);
                }
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn rate(&self) -> u32 {
        if self.rate == 0 {
            DEFAULT_RATE
        } else {
            self.rate
        }
    }

    fn interval(&self) -> f64 {
        if self.tap.as_ref().is_some_and(|t| t.flowing) {
            1.0 / f64::from(self.rate())
        } else {
            IDLE_INTERVAL
        }
    }

    /// What to ask now, if anything; `area` is the size of the picture on the
    /// screen, in its pixels.
    fn question(&mut self, target: &TapTarget, now: f64, area: [u32; 2]) -> Option<TapQuery> {
        let run = self.run?;
        if self.waiting.is_some() || self.image.converting() {
            return None;
        }
        let (hold, limit) = if self.frozen {
            if !std::mem::take(&mut self.full_wanted) {
                return None;
            }
            (true, None)
        } else {
            if self
                .asked_at
                .is_some_and(|at| now - at < self.interval() - 0.005)
            {
                return None;
            }
            (false, Some(area))
        };
        let have = match self.have {
            Some((serial, had)) if had == limit => serial,
            _ => 0,
        };
        let query = TapQuery {
            run,
            element: target.element.clone(),
            pad: target.pad.clone(),
            hold,
            limit,
            have,
        };
        self.waiting = Some(query.clone());
        self.asked_at = Some(now);
        Some(query)
    }
}

pub(crate) fn show(pipelines: &mut Pipelines, host: &mut Host, ui: &mut Ui, target: &TapTarget) {
    let Some(mut view) = pipelines.taps.remove(target) else {
        return;
    };
    let result = host.done(&target.node).map(|(run, _)| run);
    if view.run != result && result.is_some() {
        view.run = result;
        view.stop_waiting();
        // A frozen picture is of what was there, and stays.
        view.have = None;
        view.full_wanted = false;
    }
    if result.is_none() {
        view.stop_waiting();
        let id = host
            .snapshot()
            .graph
            .nodes()
            .iter()
            .find(|n| n.name == target.node)
            .map(|n| n.id);
        let text = match id.map(|id| host.not_done(id)) {
            Some(NotThere::Computing(text) | NotThere::Gone(text)) => text,
            None => format!("There is no node {}.", target.node),
        };
        ui.weak(text);
    }
    let reachable = result.is_some_and(|run| host.reaches(run));
    let mut hide_tooltip = *host.hide_pixel_tooltip();
    let area = contents(ui, target, &mut view, reachable, &mut hide_tooltip);
    *host.hide_pixel_tooltip() = hide_tooltip;
    // A minimized or covered window shows nothing, so nothing is asked for.
    let visible = ui.input(|i| i.viewport().visible()) != Some(false);
    if reachable && visible {
        let now = ui.input(|i| i.time);
        if let Some(query) = view.question(target, now, area) {
            super::ask(host, ui.ctx(), "tap", &query);
        }
        if !view.frozen {
            let interval = Duration::from_secs_f64(view.interval());
            ui.ctx().request_repaint_after(interval);
        }
    }
    pipelines.taps.insert(target.clone(), view);
}

/// What is said about the picture.
fn summary(tap: &Tap, frozen: bool) -> String {
    let Some(picture) = &tap.picture else {
        return tap
            .reason
            .clone()
            .unwrap_or_else(|| "no buffer has passed since this tab looks: press play".to_owned());
    };
    let [width, height] = tap.source.unwrap_or([picture.width, picture.height]);
    let mut text = format!("{width} × {height}");
    if let Some(format) = &tap.format {
        text += &format!(" {format}");
        let shown = match (picture.channels, picture.dtype.size()) {
            (1, 1) => "GRAY8",
            (1, _) => "GRAY16_LE",
            (3, _) => "RGB",
            _ => "RGBA",
        };
        if shown != format {
            text += &format!(" shown as {shown}");
        }
    }
    if [picture.width, picture.height] != [width, height] {
        text += &format!(
            " · scaled to {} × {}, freeze for pixel values",
            picture.width, picture.height
        );
    }
    if !frozen && !tap.flowing {
        text += " · no new buffers";
    }
    text
}

/// Draws the tab; returns the size available to the picture, in pixels.
fn contents(
    ui: &mut Ui,
    target: &TapTarget,
    view: &mut TapView,
    reachable: bool,
    hide_tooltip: &mut bool,
) -> [u32; 2] {
    let label = target.label();
    ui.horizontal_wrapped(|ui| {
        let (text, what) = if view.frozen {
            ("Live", "live")
        } else {
            ("Freeze", "freeze")
        };
        let button = ui.add_enabled(reachable, egui::Button::new(text));
        button.widget_info(|| {
            let label = format!("{what} {label}");
            egui::WidgetInfo::labeled(egui::Role::Button, true, label)
        });
        let hint = "Freeze: get this buffer at full size, to see its exact values";
        if button.on_hover_text(hint).clicked() {
            view.frozen = !view.frozen;
            view.full_wanted = view.frozen;
            view.asked_at = None;
            ui.ctx().request_repaint();
        }
        if !view.frozen {
            let mut rate = view.rate();
            egui::ComboBox::from_id_salt(("tap-rate", &label))
                .selected_text(format!("{rate} fps"))
                .show_ui(ui, |ui| {
                    for choice in RATES {
                        ui.selectable_value(&mut rate, choice, format!("{choice} fps"));
                    }
                });
            view.rate = rate;
        }
        if ui.button("Fit").clicked() {
            view.image.fit();
        }
        if view.tap.as_ref().is_some_and(|t| t.picture.is_some()) {
            pixel_tooltip_toggle(ui, hide_tooltip, &label);
        }
        if view
            .tap
            .as_ref()
            .is_some_and(|t| t.serial > 0 && t.picture.is_some())
        {
            let text = if view.hide_info {
                "Show info"
            } else {
                "Hide info"
            };
            let hint = "Caps and metadata, over the picture";
            if ui.button(text).on_hover_text(hint).clicked() {
                view.hide_info = !view.hide_info;
            }
        }
        if view.frozen {
            ui.strong("frozen");
        }
        if let Some(tap) = &view.tap {
            ui.label(summary(tap, view.frozen));
        }
    });
    if let Some(error) = &view.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    ui.separator();
    let size = ui.available_size() * ui.ctx().pixels_per_point();
    // In steps, so that resizing a little asks for the same.
    let step = |n: f32| ((n / 64.0).ceil().max(1.0) * 64.0) as u32;
    match &view.tap {
        // Nothing to see in the picture: the metadata are the contents.
        Some(tap) if tap.serial > 0 && tap.picture.is_none() => {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| metadata(ui, &label, tap));
        }
        Some(tap) if tap.serial > 0 && !view.hide_info => {
            let area = ui.available_rect_before_wrap();
            // Where it was last drawn: the pointer over it is not over the picture.
            view.image.covered = view.overlay_at;
            view.image.draw_pixels(ui, &label, !*hide_tooltip);
            view.overlay_at = overlay(ui, area, &label, tap);
        }
        _ => {
            view.overlay_at = None;
            view.image.covered = None;
            view.image.draw_pixels(ui, &label, !*hide_tooltip);
        }
    }
    [step(size.x), step(size.y)]
}

/// The caps and metadata, on an opaque panel at the right edge of `area`,
/// over the picture.
fn overlay(ui: &mut Ui, area: egui::Rect, label: &str, tap: &Tap) -> Option<egui::Rect> {
    let margin = 8.0;
    let width = (area.width() * 0.45).clamp(0.0, 320.0);
    let rect = egui::Rect::from_min_max(
        egui::pos2(area.right() - margin - width, area.top() + margin),
        egui::pos2(area.right() - margin, area.bottom() - margin),
    );
    if rect.width() < 120.0 || rect.height() < 40.0 {
        return None;
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        let fill = ui.visuals().window_fill;
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        let frame = egui::Frame::new()
            .fill(fill)
            .stroke(stroke)
            .corner_radius(6.0)
            .inner_margin(8.0);
        // Only as tall as its contents, up to the picture.
        let max_height = rect.height() - 16.0;
        frame
            .show(ui, |ui| {
                ui.set_width(rect.width() - 16.0);
                egui::ScrollArea::vertical()
                    .max_height(max_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| metadata(ui, label, tap));
            })
            .response
            .rect
    })
    .inner
    .into()
}

fn metadata(ui: &mut Ui, label: &str, tap: &Tap) {
    if let Some(caps) = &tap.caps {
        egui::CollapsingHeader::new(format!("Caps: {}", caps_summary(caps).join(", ")))
            .id_salt(("tap-caps", label))
            .show(ui, |ui| {
                ui.monospace(caps.replace(", ", "\n"));
            });
    }
    // Several can have the same title, such as regions of interest.
    for (i, MetaSection { title, fields }) in tap.metadata.iter().enumerate() {
        egui::CollapsingHeader::new(title)
            .id_salt(("tap-section", label, i))
            .default_open(true)
            .show(ui, |ui| {
                if fields.is_empty() {
                    ui.label(RichText::new("its fields are not read").weak());
                }
                egui::Grid::new(("tap-fields", label, i))
                    .num_columns(2)
                    .show(ui, |ui| {
                        for (name, value) in fields {
                            ui.weak(name);
                            ui.add(egui::Label::new(value).wrap());
                            ui.end_row();
                        }
                    });
            });
    }
}
