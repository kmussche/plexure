//! Tabs showing the GStreamer pipeline a node returned: its elements and
//! links with the negotiated caps, buttons for its state, and the properties of
//! the element clicked.
//!
//! The pipeline is in the Python worker and changes on its own, so a tab in view
//! asks about it again and again (see [`plexure_core::pipeline`]), one question at
//! a time.

use super::icons;
use super::tap_view::TapTarget;
use super::{Pipelines, tap_key};
use crate::model::{
    Finding, Link, LinkStatus, Message, PadInfo, PadTemplate, Pipeline, PipelineAction,
    PipelineQuery, PipelineState, Presence, Property, PropertyKind, Severity, caps_lines,
    caps_summary,
};
use egui::text::{LayoutJob, TextWrapping};
use egui::{Align2, Color32, FontId, Id, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use plexure_ui::{Host, NotThere, spinner};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

/// Seconds between questions while it is playing or changing its state.
const BUSY_INTERVAL: f64 = 0.5;
/// And else: as often as the idle UI is drawn anyway.
const IDLE_INTERVAL: f64 = 1.0;

const BOX_WIDTH: f32 = 170.0;
const HEADER_HEIGHT: f32 = 36.0;
const PAD_HEIGHT: f32 = 18.0;
/// Room for the caps between two columns.
const COLUMN_GAP: f32 = 130.0;
const ROW_GAP: f32 = 24.0;

/// A link, found again when the pipeline is asked about anew: the path and pad
/// of each end.
type LinkKey = (String, String, String, String);

fn link_key(pipeline: &Pipeline, link: &Link) -> Option<LinkKey> {
    let from = pipeline.elements.get(link.from)?;
    let to = pipeline.elements.get(link.to)?;
    Some((
        from.path.clone(),
        link.from_pad.clone(),
        to.path.clone(),
        link.to_pad.clone(),
    ))
}

fn find_link<'a>(pipeline: &'a Pipeline, key: &LinkKey) -> Option<(usize, &'a Link)> {
    pipeline
        .links
        .iter()
        .enumerate()
        .find(|(_, l)| link_key(pipeline, l).as_ref() == Some(key))
}

/// How the pipeline of one node is viewed.
#[derive(Debug)]
pub struct PipelineView {
    pub open: bool,
    /// The run whose pipeline this is about.
    run: Option<u64>,
    /// What it was like last.
    pipeline: Option<Pipeline>,
    error: Option<String>,
    /// Why the last action was refused.
    refused: Option<String>,
    /// The question without an answer yet.
    waiting: Option<PipelineQuery>,
    /// What is still to be done with it.
    actions: VecDeque<PipelineAction>,
    /// Egui time of the last question.
    asked_at: Option<f64>,
    /// The element whose properties are shown, by its path.
    selected: Option<String>,
    /// Texts being entered, by property.
    drafts: BTreeMap<String, String>,
    /// The list of outputs showed it since the last frame, so that its data is
    /// kept and asked for.
    pub(crate) listed: bool,
    /// The link whose negotiation is shown, by the elements and pads at its ends.
    selected_link: Option<LinkKey>,
    /// Only the messages of the selected element are listed.
    only_selected: bool,
    /// Visible part of the drawing; a zero rect fits everything.
    scene_rect: Rect,
}

impl Default for PipelineView {
    fn default() -> Self {
        Self {
            open: false,
            run: None,
            pipeline: None,
            error: None,
            refused: None,
            waiting: None,
            actions: VecDeque::new(),
            asked_at: None,
            selected: None,
            drafts: BTreeMap::new(),
            listed: false,
            selected_link: None,
            only_selected: false,
            scene_rect: Rect::ZERO,
        }
    }
}

/// What of a tab is kept for the file it is in: that it was open, and what was
/// looked at.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedPipeline {
    selected: Option<String>,
    selected_link: Option<LinkKey>,
    only_selected: bool,
}

impl PipelineView {
    /// The tab as it is kept, if it is open.
    pub(crate) fn saved(&self) -> Option<SavedPipeline> {
        self.open.then(|| SavedPipeline {
            selected: self.selected.clone(),
            selected_link: self.selected_link.clone(),
            only_selected: self.only_selected,
        })
    }

    /// Opens the tab again as it was.
    pub(crate) fn restored(saved: SavedPipeline) -> Self {
        Self {
            open: true,
            selected: saved.selected,
            selected_link: saved.selected_link,
            only_selected: saved.only_selected,
            ..Self::default()
        }
    }

    pub(crate) fn unload(&mut self) {
        self.run = None;
        self.pipeline = None;
        self.error = None;
        self.refused = None;
        self.stop_waiting();
        self.actions.clear();
        self.drafts.clear();
    }

    /// Turns to the pipeline of `run`: what was asked about another is no use.
    fn follow(&mut self, run: u64) {
        if self.run != Some(run) {
            // The drawing and selection stay until the new one is there.
            self.run = Some(run);
            self.stop_waiting();
            self.actions.clear();
            self.drafts.clear();
        }
    }

    pub(crate) fn stop_waiting(&mut self) {
        self.waiting = None;
        self.asked_at = None;
    }

    /// Takes the answer to `query`, if it is the one waited for.
    pub(crate) fn receive(&mut self, query: &PipelineQuery, content: &Result<Pipeline, String>) {
        if self.waiting.as_ref() != Some(query) {
            return;
        }
        self.waiting = None;
        match content {
            Ok(pipeline) => {
                if query.action.is_some() {
                    self.refused.clone_from(&pipeline.refused);
                }
                let mut pipeline = pipeline.clone();
                // Elements came or went, such as those of `decodebin`: fit anew.
                // Another run of the same may name them otherwise, which does not.
                let shape = |p: &Pipeline| (p.elements.len(), p.links.len());
                if self.pipeline.as_ref().map(shape) != Some(shape(&pipeline)) {
                    self.scene_rect = Rect::ZERO;
                }
                // Those of another element, which was selected meanwhile.
                if query.element != self.selected {
                    pipeline.forget_element();
                    self.asked_at = None;
                }
                self.pipeline = Some(pipeline);
                self.error = None;
            }
            Err(error) => self.error = Some(error.clone()),
        }
    }

    fn select(&mut self, element: String) {
        self.selected_link = None;
        if self.selected.as_ref() == Some(&element) {
            self.selected = None;
        } else {
            self.selected = Some(element);
        }
        self.drafts.clear();
        if let Some(pipeline) = &mut self.pipeline {
            pipeline.forget_element();
        }
        // To be asked about right away.
        self.asked_at = None;
    }

    fn interval(&self) -> f64 {
        let busy = self
            .pipeline
            .as_ref()
            .is_some_and(|p| p.state == PipelineState::Playing || p.pending.is_some());
        if busy { BUSY_INTERVAL } else { IDLE_INTERVAL }
    }

    /// What to ask now, if anything.
    fn question(&mut self, run: u64, now: f64) -> Option<PipelineQuery> {
        if self.waiting.is_some() {
            return None;
        }
        let due = self
            .asked_at
            .is_none_or(|at| now - at >= self.interval() - 0.01);
        if self.actions.is_empty() && !due {
            return None;
        }
        let query = PipelineQuery {
            run,
            element: self.selected.clone(),
            action: self.actions.pop_front(),
        };
        self.waiting = Some(query.clone());
        self.asked_at = Some(now);
        Some(query)
    }
}

pub(crate) fn show(pipelines: &mut Pipelines, host: &mut Host, ui: &mut Ui, name: &str) {
    let Some(mut view) = pipelines.views.remove(name) else {
        return;
    };
    let result = host.done(name).map(|(run, output)| {
        let info = super::info_of(output);
        (run, info.error, info.findings)
    });
    match result {
        Some((_, Some(error), findings)) => {
            view.unload();
            ui.colored_label(ui.visuals().error_fg_color, error);
            findings_list(ui, &findings, &mut None);
        }
        Some((run, None, _)) => {
            view.follow(run);
            let reachable = host.reaches(run);
            let now = ui.input(|i| i.time);
            if let Some((element, pad)) = contents(ui, name, &mut view, reachable) {
                let target = TapTarget {
                    node: name.to_owned(),
                    element,
                    pad,
                };
                host.toggle_tab(crate::NAME, &tap_key(&target));
            }
            if reachable && let Some(query) = view.question(run, now) {
                super::ask(host, ui.ctx(), "pipeline", &query);
            }
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(view.interval()));
        }
        None => {
            view.run = None;
            view.stop_waiting();
            let id = host
                .snapshot()
                .graph
                .nodes()
                .iter()
                .find(|n| n.name == name)
                .map(|n| n.id);
            match id.map(|id| host.not_done(id)) {
                Some(NotThere::Computing(text)) => {
                    let disabled = id.is_some_and(|id| {
                        matches!(
                            host.snapshot().nodes.get(id.0),
                            Some(plexure_core::NodeState::Disabled { .. })
                        )
                    });
                    ui.horizontal(|ui| {
                        if !disabled {
                            spinner(ui);
                        }
                        ui.label(text);
                    });
                }
                Some(NotThere::Gone(text)) => {
                    ui.label(text);
                }
                None => {
                    ui.label(format!("There is no node {name}."));
                }
            }
        }
    }
    pipelines.views.insert(name.to_owned(), view);
}

/// The buttons which play, pause and stop a pipeline.
/// Those which would change nothing are disabled, which shows the state too.
fn transport(
    ui: &mut Ui,
    name: &str,
    place: &str,
    view: &mut PipelineView,
    now: Option<(PipelineState, Option<PipelineState>)>,
    reachable: bool,
) {
    for (icon, label, action) in [
        (icons::PLAY, "Play", PipelineAction::Play),
        (icons::PAUSE, "Pause", PipelineAction::Pause),
        (icons::STOP, "Stop", PipelineAction::Stop),
    ] {
        let changes = now.is_none_or(|(state, pending)| action.changes(state, pending));
        let button = ui.add_enabled(reachable && changes, egui::Button::new(icon));
        button.widget_info(|| {
            let text = format!("{} {name}{place}", label.to_lowercase());
            egui::WidgetInfo::labeled(egui::Role::Button, true, text)
        });
        if button.on_hover_text(label).clicked() {
            view.refused = None;
            view.actions.push_back(action);
            ui.ctx().request_repaint();
        }
    }
}

/// The pipeline of a node in the list of outputs: a collapsible with its buttons
/// and state in the header, and under it the elements, and under each of them
/// its pads. A pad is clicked to look at the buffers there.
pub(crate) fn outline(
    pipelines: &mut Pipelines,
    host: &mut Host,
    ui: &mut Ui,
    name: &str,
    run: u64,
) {
    let mut view = pipelines.views.remove(name).unwrap_or_default();
    view.listed = true;
    view.follow(run);
    let reachable = host.reaches(run);
    let now = ui.input(|i| i.time);
    let mut probe = None;
    let id = ui.make_persistent_id(("pipeline-outline", name));
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let header = ui
        .horizontal(|ui| {
            state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
            let title = ui
                .add(egui::Label::new("pipeline").sense(Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            title.widget_info(|| {
                let label = format!("pipeline outline of {name}");
                egui::WidgetInfo::labeled(egui::Role::Button, true, label)
            });
            if title.clicked() {
                state.toggle(ui);
            }
            let now = view.pipeline.as_ref().map(|p| (p.state, p.pending));
            transport(ui, name, " in outputs", &mut view, now, reachable);
            match &view.pipeline {
                Some(p) => {
                    let mut state = state_name(p.state).to_owned();
                    if let Some(pending) = p.pending {
                        state = format!("{state} to {}", state_name(pending));
                    }
                    ui.weak(state);
                }
                None => match &view.error {
                    Some(error) => {
                        ui.colored_label(ui.visuals().warn_fg_color, "\u{26a0}")
                            .on_hover_text(error);
                        ui.weak("unknown");
                    }
                    None => {
                        spinner(ui);
                    }
                },
            }
        })
        .response;
    state.show_body_indented(&header, ui, |ui| {
        let Some(pipeline) = &view.pipeline else {
            return;
        };
        for element in &pipeline.elements {
            let title = RichText::new(&element.path).strong();
            egui::CollapsingHeader::new(title)
                .id_salt(("outline-element", name, &element.path))
                .show(ui, |ui| {
                    for (pads, kind) in [(&element.sinks, "sink"), (&element.sources, "source")] {
                        for pad in pads {
                            let button = ui.link(format!("{pad} ({kind})"));
                            button.widget_info(|| {
                                let label = format!("probe {}.{pad}", element.path);
                                egui::WidgetInfo::labeled(egui::Role::Button, true, label)
                            });
                            if button.on_hover_text("View the buffers").clicked() {
                                probe = Some((element.path.clone(), pad.clone()));
                            }
                        }
                    }
                });
        }
    });
    state.store(ui.ctx());
    if let Some((element, pad)) = probe {
        let target = TapTarget {
            node: name.to_owned(),
            element,
            pad,
        };
        host.toggle_tab(crate::NAME, &tap_key(&target));
    }
    if reachable && let Some(query) = view.question(run, now) {
        super::ask(host, ui.ctx(), "pipeline", &query);
    }
    ui.ctx()
        .request_repaint_after(Duration::from_secs_f64(view.interval()));
    pipelines.views.insert(name.to_owned(), view);
}

fn state_name(state: PipelineState) -> &'static str {
    match state {
        PipelineState::Null => "stopped",
        PipelineState::Ready => "ready",
        PipelineState::Paused => "paused",
        PipelineState::Playing => "playing",
    }
}

fn seconds(seconds: f64) -> String {
    let tenths = (seconds * 10.0).max(0.0) as u64;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// What was found wrong without running it, with what to do. A finding about an
/// element is a link to it, put in `clicked`.
fn findings_list(ui: &mut Ui, findings: &[Finding], clicked: &mut Option<String>) {
    for finding in findings {
        let color = match finding.severity {
            Severity::Error => ui.visuals().error_fg_color,
            _ => ui.visuals().warn_fg_color,
        };
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(color, finding.severity.name());
            match &finding.element {
                Some(element) if ui.link(RichText::new(element).monospace()).clicked() => {
                    *clicked = Some(element.clone());
                }
                _ => {}
            }
            ui.label(&finding.message);
        });
        if let Some(hint) = &finding.hint {
            ui.indent(("finding", &finding.message), |ui| {
                ui.add(egui::Label::new(RichText::new(hint).weak()).wrap());
            });
        }
    }
}

/// What a change of state which hangs waits for. Returns the element clicked.
fn waiting_for(ui: &mut Ui, pipeline: &Pipeline) -> Option<String> {
    let (Some(pending), true) = (pipeline.pending, pipeline.stuck()) else {
        return None;
    };
    let mut clicked = None;
    ui.colored_label(
        ui.visuals().warn_fg_color,
        format!(
            "Changing to {} takes long: waiting for the elements below to get there.",
            state_name(pending)
        ),
    );
    for lagging in &pipeline.lagging {
        ui.horizontal_wrapped(|ui| {
            if ui
                .link(RichText::new(&lagging.element).monospace())
                .clicked()
            {
                clicked = Some(lagging.element.clone());
            }
            let to = lagging
                .pending
                .map(|p| format!(" to {}", state_name(p)))
                .unwrap_or_default();
            ui.monospace(format!(
                "{}{to}, {}",
                state_name(lagging.state),
                lagging.result
            ));
            if let Some(why) = pipeline.why_lagging(lagging) {
                ui.weak(why);
            }
        });
    }
    clicked
}

/// The color of what a message says.
fn severity_color(ui: &Ui, severity: Severity) -> Color32 {
    match severity {
        Severity::Error => ui.visuals().error_fg_color,
        Severity::Warning => ui.visuals().warn_fg_color,
        Severity::Info | Severity::Eos => ui.visuals().weak_text_color(),
    }
}

/// One message, with its debug text collapsed under it. Returns the path of its
/// element if that was clicked.
fn message_line(ui: &mut Ui, message: &Message) -> Option<String> {
    let color = severity_color(ui, message.severity);
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        ui.monospace(RichText::new(format!("{:>6.1}s", message.at)).weak());
        ui.monospace(RichText::new(message.severity.name()).color(color));
        if message.severity != Severity::Eos {
            if let Some(source) = &message.source {
                let link = ui
                    .link(RichText::new(message.origin()).monospace())
                    .on_hover_text("Select the element");
                if link.clicked() {
                    clicked = Some(source.clone());
                }
            } else {
                ui.monospace(message.origin());
            }
        }
        let mut text = message.text.clone();
        if let Some(kind) = &message.kind {
            text.push_str(&format!(" ({kind})"));
        }
        ui.monospace(text);
    });
    if let Some(debug) = message.debug.as_deref().filter(|d| !d.is_empty()) {
        ui.indent(("debug", message.at.to_bits(), &message.text), |ui| {
            ui.add(egui::Label::new(RichText::new(debug).monospace().weak()).wrap());
        });
    }
    clicked
}

/// Returns the element and pad to be looked at, if one was clicked.
fn contents(
    ui: &mut Ui,
    name: &str,
    view: &mut PipelineView,
    reachable: bool,
) -> Option<(String, String)> {
    if let Some(error) = &view.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    let Some(pipeline) = view.pipeline.take() else {
        if view.error.is_none() {
            spinner(ui);
        }
        return None;
    };
    ui.horizontal(|ui| {
        transport(
            ui,
            name,
            "",
            view,
            Some((pipeline.state, pipeline.pending)),
            reachable,
        );
        ui.separator();
        ui.strong(state_name(pipeline.state));
        if let Some(pending) = pipeline.pending {
            ui.label(format!("to {}", state_name(pending)));
        }
        if let Some(waiting) = pipeline.waiting.filter(|_| pipeline.pending.is_some()) {
            let text = RichText::new(format!("{waiting:.0} s")).monospace();
            ui.label(if pipeline.stuck() {
                text.color(ui.visuals().warn_fg_color)
            } else {
                text
            });
        }
        if let Some(latency) = pipeline.latency {
            let max = latency
                .max
                .map_or("unlimited".to_owned(), |m| format!("{:.0} ms", m * 1000.0));
            let live = if latency.live { "live, " } else { "" };
            ui.weak(format!(
                "{live}latency {:.0} ms to {max}",
                latency.min * 1000.0
            ))
            .on_hover_text(
                "What a latency query of the pipeline says: least and most the elements add",
            );
        }
        if let Some(position) = pipeline.position {
            let duration = pipeline.duration.map(|d| format!(" / {}", seconds(d)));
            ui.monospace(format!(
                "{}{}",
                seconds(position),
                duration.unwrap_or_default()
            ));
        }
    });
    if let Some(refused) = &view.refused {
        ui.colored_label(ui.visuals().error_fg_color, refused);
    }
    let waiting = waiting_for(ui, &pipeline);
    let mut found = None;
    findings_list(ui, &pipeline.findings, &mut found);
    let waiting = waiting.or(found);
    ui.separator();
    let mut from_message = None;
    if !pipeline.messages.is_empty() {
        egui::Panel::bottom(Id::unique(("pipeline-messages", name)))
            .resizable(true)
            .default_size(100.0)
            .show(ui, |ui| {
                let only = view.selected.is_some();
                ui.horizontal(|ui| {
                    ui.strong("Messages");
                    if only {
                        ui.checkbox(&mut view.only_selected, "of the selected element");
                    }
                });
                let wanted = view
                    .selected
                    .as_deref()
                    .filter(|_| only && view.only_selected);
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for message in &pipeline.messages {
                            let here = |s: &str| {
                                message.source.as_deref().is_some_and(|m| {
                                    m == s || m.strip_prefix(s).is_some_and(|r| r.starts_with('/'))
                                })
                            };
                            if wanted.is_some_and(|s| !here(s)) {
                                continue;
                            }
                            if let Some(source) = message_line(ui, message) {
                                from_message = Some(source);
                            }
                        }
                    });
            });
    }
    let mut look = None;
    let failure = pipeline.first_failure();
    let shown_link = view
        .selected_link
        .as_ref()
        .and_then(|key| find_link(&pipeline, key))
        .map(|(i, _)| i);
    if let Some(i) = shown_link {
        egui::Panel::right(Id::unique(("pipeline-link", name)))
            .resizable(true)
            .default_size(340.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| link_panel(ui, &pipeline, i, failure == Some(i)));
            });
    } else if let Some(selected) = view.selected.clone() {
        egui::Panel::right(Id::unique(("pipeline-element", name)))
            .resizable(true)
            .default_size(300.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        if let Some(pad) = element(ui, view, &pipeline, &selected, reachable) {
                            look = Some((selected.clone(), pad));
                        }
                    });
            });
    }
    let mut clicked = None;
    let mut chosen_link = None;
    egui::Scene::new()
        .zoom_range(0.1..=2.0)
        .show(ui, &mut view.scene_rect, |ui| {
            let (element, link) = draw(ui, name, &pipeline, view.selected.as_deref(), failure);
            clicked = element;
            if let Some(link) = link.and_then(|i| pipeline.links.get(i)) {
                if link.status == LinkStatus::Negotiated {
                    let from = pipeline.elements.get(link.from);
                    look = from.map(|e| (e.path.clone(), link.from_pad.clone()));
                } else {
                    chosen_link = link_key(&pipeline, link);
                }
            }
        });
    view.pipeline = Some(pipeline);
    if let Some(key) = chosen_link {
        // A second click closes it.
        view.selected_link = (view.selected_link.as_ref() != Some(&key)).then_some(key);
        ui.ctx().request_repaint();
    }
    // A message names the element, which stays selected if it is.
    let clicked = clicked
        .or(waiting)
        .or(from_message.filter(|p| view.selected.as_ref() != Some(p)));
    if let Some(path) = clicked {
        view.select(path);
        ui.ctx().request_repaint();
    }
    look
}

/// Where the boxes of the elements go, in columns following the links. Within a
/// column they are ordered by what feeds them, so that fewer links cross.
fn layout(pipeline: &Pipeline) -> Vec<Rect> {
    let columns = pipeline.columns();
    let mut rects = vec![Rect::NOTHING; pipeline.elements.len()];
    let count = columns.iter().max().map_or(0, |c| c + 1);
    for column in 0..count {
        let mut here: Vec<(f32, usize)> = (0..rects.len())
            .filter(|&i| columns[i] == column)
            .map(|i| {
                let feeding: Vec<f32> = pipeline
                    .links
                    .iter()
                    .filter(|l| l.to == i && columns.get(l.from).is_some_and(|&c| c < column))
                    .map(|l| {
                        let pads = &pipeline.elements[l.from].sources;
                        let pad = pads.iter().position(|p| *p == l.from_pad).unwrap_or(0);
                        rects[l.from].top() + pad as f32 * PAD_HEIGHT
                    })
                    .collect();
                let total: f32 = feeding.iter().sum();
                (total / feeding.len().max(1) as f32, i)
            })
            .collect();
        here.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut y = 0.0_f32;
        for (wanted, i) in here {
            let element = &pipeline.elements[i];
            let pads = element.sinks.len().max(element.sources.len());
            let height = HEADER_HEIGHT + pads as f32 * PAD_HEIGHT + 4.0;
            // Level with what feeds it, if there is room.
            y = y.max(wanted);
            let min = Pos2::new(column as f32 * (BOX_WIDTH + COLUMN_GAP), y);
            rects[i] = Rect::from_min_size(min, egui::vec2(BOX_WIDTH, height));
            y += height + ROW_GAP;
        }
    }
    rects
}

/// The height of a pad of a box.
fn pad_y(rect: Rect, pads: &[String], pad: &str) -> f32 {
    let i = pads.iter().position(|p| p == pad).unwrap_or(0);
    rect.top() + HEADER_HEIGHT + (i as f32 + 0.5) * PAD_HEIGHT
}

/// What a link without caps says, and where: nothing before the pipeline has
/// been started. Returns the link if its label was clicked.
fn unmet_label(
    ui: &mut Ui,
    name: &str,
    pipeline: &Pipeline,
    n: usize,
    first: bool,
    start: Pos2,
    end: Pos2,
) -> Option<usize> {
    let link = &pipeline.links[n];
    let visuals = ui.visuals().clone();
    let (text, color) = match link.status {
        LinkStatus::Incompatible => {
            let fields: Vec<_> = link.conflicts.iter().map(|c| c.field.as_str()).collect();
            let what = if fields.is_empty() {
                "no common caps".to_owned()
            } else {
                fields.join(", ")
            };
            let color = if first {
                visuals.error_fg_color
            } else {
                visuals.warn_fg_color
            };
            (format!("⚠ {what}"), color)
        }
        _ if pipeline.state == PipelineState::Null => return None,
        _ => ("(none)".to_owned(), visuals.weak_text_color()),
    };
    let center = Pos2::new(end.x - COLUMN_GAP / 2.0, (start.y + end.y) / 2.0);
    let galley = ui.painter().layout(
        text.clone(),
        FontId::proportional(10.0),
        color,
        COLUMN_GAP - 12.0,
    );
    let rect = Align2::CENTER_CENTER.anchor_size(center, galley.size());
    ui.painter()
        .rect_filled(rect.expand(2.0), 3.0, visuals.extreme_bg_color);
    ui.painter().galley(rect.min, galley, color);
    let response = ui
        .interact(rect, Id::unique(("unmet", name, n)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        let from = &pipeline.elements[link.from].path;
        let to = &pipeline.elements[link.to].path;
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            format!("negotiation from {from} to {to}: {text}"),
        )
    });
    let clicked = response.clicked();
    response.on_hover_text("Click to see what the two pads can do");
    clicked.then_some(n)
}

/// Why a link has no caps: what the pads can do, and where they differ.
fn link_panel(ui: &mut Ui, pipeline: &Pipeline, n: usize, first: bool) {
    let link = &pipeline.links[n];
    let (from, to) = (&pipeline.elements[link.from], &pipeline.elements[link.to]);
    ui.heading(format!(
        "{}.{} to {}.{}",
        from.path, link.from_pad, to.path, link.to_pad
    ));
    match link.status {
        LinkStatus::Incompatible => {
            let text = if first {
                "Negotiation fails here: nothing the source pad can produce is accepted by the sink pad."
            } else {
                "The pads have no caps in common, because of what comes before or after (see the red link)."
            };
            ui.colored_label(ui.visuals().error_fg_color, text);
        }
        LinkStatus::Pending if pipeline.state == PipelineState::Null => {
            ui.label(
                "Not negotiated: the pipeline has not been started. The pads can work together.",
            );
        }
        _ => {
            ui.label("Not negotiated yet. The pads can work together.");
        }
    }
    if !link.conflicts.is_empty() {
        ui.add_space(4.0);
        ui.strong("Where they differ");
        egui::Grid::new(("conflicts", n))
            .striped(true)
            .show(ui, |ui| {
                ui.weak("field");
                ui.weak("source pad produces");
                ui.weak("sink pad accepts");
                ui.end_row();
                for conflict in &link.conflicts {
                    ui.label(&conflict.field);
                    ui.add(egui::Label::new(RichText::new(&conflict.upstream).monospace()).wrap());
                    ui.add(
                        egui::Label::new(RichText::new(&conflict.downstream).monospace()).wrap(),
                    );
                    ui.end_row();
                }
            });
    }
    for (title, caps) in [
        (
            format!("Produced by {}.{}", from.path, link.from_pad),
            &link.upstream,
        ),
        (
            format!("Accepted by {}.{}", to.path, link.to_pad),
            &link.downstream,
        ),
        ("In common".to_owned(), &link.common),
    ] {
        let Some(caps) = caps else { continue };
        egui::CollapsingHeader::new(title.clone())
            .id_salt(("link-caps", n, title))
            .default_open(caps.len() < 400)
            .show(ui, |ui| {
                for line in caps_lines(caps) {
                    ui.add(
                        egui::Label::new(RichText::new(line.replace(", ", ",\n")).monospace())
                            .wrap(),
                    );
                    ui.add_space(2.0);
                }
            });
    }
}

/// Draws the elements and links; returns the path of a clicked element, and the
/// number of a link whose caps were clicked.
fn draw(
    ui: &mut Ui,
    name: &str,
    pipeline: &Pipeline,
    selected: Option<&str>,
    failure: Option<usize>,
) -> (Option<String>, Option<usize>) {
    let visuals = ui.visuals().clone();
    let rects = layout(pipeline);
    let edge = Stroke::new(1.5, visuals.text_color().gamma_multiply(0.7));
    let mut clicked = None;
    let mut clicked_link = None;
    for rect in &rects {
        ui.expand_to_include_rect(rect.expand(6.0));
    }
    for (n, link) in pipeline.links.iter().enumerate() {
        let (Some(from), Some(to)) = (pipeline.elements.get(link.from), rects.get(link.to)) else {
            continue;
        };
        let start = Pos2::new(
            rects[link.from].right(),
            pad_y(rects[link.from], &from.sources, &link.from_pad),
        );
        let sinks = &pipeline.elements[link.to].sinks;
        let end = Pos2::new(to.left(), pad_y(*to, sinks, &link.to_pad));
        let dx = ((end.x - start.x).abs() * 0.5).max(30.0);
        let points = [
            start,
            start + egui::vec2(dx, 0.0),
            end - egui::vec2(dx, 0.0),
            end,
        ];
        let stroke = match (link.status, failure == Some(n)) {
            (LinkStatus::Incompatible, true) => Stroke::new(3.0, visuals.error_fg_color),
            (LinkStatus::Incompatible, false) => Stroke::new(2.0, visuals.warn_fg_color),
            _ => edge,
        };
        ui.painter()
            .add(egui::epaint::CubicBezierShape::from_points_stroke(
                points,
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
        ui.painter().circle_filled(end, 3.5, stroke.color);
        let Some(caps) = &link.caps else {
            if let Some(clicked) =
                unmet_label(ui, name, pipeline, n, failure == Some(n), start, end)
            {
                clicked_link = Some(clicked);
            }
            continue;
        };
        // In the gap before the box it leads to, where links have fanned out.
        let center = Pos2::new(end.x - COLUMN_GAP / 2.0, (start.y + end.y) / 2.0);
        let galley = ui.painter().layout(
            caps_summary(caps).join("\n"),
            FontId::proportional(10.0),
            visuals.text_color(),
            COLUMN_GAP - 12.0,
        );
        let rect = Align2::CENTER_CENTER.anchor_size(center, galley.size());
        ui.painter()
            .rect_filled(rect.expand(2.0), 3.0, visuals.extreme_bg_color);
        ui.painter().galley(rect.min, galley, visuals.text_color());
        let response = ui
            .interact(rect, Id::unique(("caps", name, n)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            clicked_link = Some(n);
        }
        response.widget_info(|| {
            let from = &pipeline.elements[link.from].path;
            let to = &pipeline.elements[link.to].path;
            let label = format!("caps from {from} to {to}: {caps}");
            egui::WidgetInfo::labeled(egui::Role::Label, true, label)
        });
        response.on_hover_text(format!(
            "Click to view the buffers\n\n{}",
            caps.replace(", ", "\n")
        ));
    }
    for (element, &rect) in pipeline.elements.iter().zip(&rects) {
        let id = Id::unique(("element", name, &element.path));
        let response = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            let label = format!("element {}", element.path);
            egui::WidgetInfo::labeled(egui::Role::Button, true, label)
        });
        if response.clicked() {
            clicked = Some(element.path.clone());
        }
        let outline = if selected == Some(element.path.as_str()) {
            Stroke::new(2.5, visuals.selection.stroke.color)
        } else if pipeline.is_waited_for(&element.path) && pipeline.worst(&element.path).is_none() {
            Stroke::new(2.0, visuals.warn_fg_color)
        } else if let Some(worst) = pipeline.worst(&element.path) {
            let color = if worst == Severity::Error {
                visuals.error_fg_color
            } else {
                visuals.warn_fg_color
            };
            Stroke::new(2.0, color)
        } else {
            Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color)
        };
        ui.painter().rect(
            rect,
            6.0,
            visuals.extreme_bg_color,
            outline,
            StrokeKind::Inside,
        );
        let text = |at: Pos2, align: Align2, text: &str, size: f32, color, width: f32| {
            let mut job =
                LayoutJob::simple_singleline(text.into(), FontId::proportional(size), color);
            job.wrap = TextWrapping::truncate_at_width(width);
            let galley = ui.painter().layout_job(job);
            let rect = align.anchor_size(at, galley.size());
            ui.painter().galley(rect.min, galley, color);
        };
        let top = rect.center_top();
        let width = rect.width() - 12.0;
        let strong = visuals.strong_text_color();
        let weak = visuals.weak_text_color();
        text(
            top + egui::vec2(0.0, 11.0),
            Align2::CENTER_CENTER,
            &element.path,
            13.0,
            strong,
            width,
        );
        text(
            top + egui::vec2(0.0, 26.0),
            Align2::CENTER_CENTER,
            &element.factory,
            10.5,
            weak,
            width,
        );
        let half = width / 2.0;
        for (pads, x, align) in [
            (&element.sinks, rect.left(), Align2::LEFT_CENTER),
            (&element.sources, rect.right(), Align2::RIGHT_CENTER),
        ] {
            let inward = if align == Align2::LEFT_CENTER {
                7.0
            } else {
                -7.0
            };
            for pad in pads {
                let port = Pos2::new(x, pad_y(rect, pads, pad));
                ui.painter().circle_filled(port, 3.5, edge.color);
                let at = port + egui::vec2(inward, 0.0);
                text(at, align, pad, 11.0, visuals.text_color(), half);
            }
        }
    }
    (clicked, clicked_link)
}

fn view_button(ui: &mut Ui, path: &str, pad: &str) -> bool {
    let button = ui.button("View");
    button.widget_info(|| {
        let label = format!("view {path}.{pad}");
        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
    });
    button.on_hover_text("View the buffers").clicked()
}

/// Caps, a structure to a line, in a collapsed section titled `title`.
fn caps_section(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: impl Into<egui::WidgetText>,
    caps: &str,
) {
    egui::CollapsingHeader::new(title)
        .id_salt(Id::unique(id))
        .default_open(caps.len() < 300)
        .show(ui, |ui| {
            for line in caps_lines(caps) {
                let text = RichText::new(line.replace(", ", ",\n")).monospace();
                ui.add(egui::Label::new(text).wrap());
                ui.add_space(2.0);
            }
        });
}

/// A pad of the selected element: what it was promised, what it answers now and
/// what was negotiated. Returns whether its buffers are to be looked at.
fn pad_row(ui: &mut Ui, path: &str, pad: &PadInfo) -> bool {
    let mut look = false;
    ui.horizontal_top(|ui| {
        look = view_button(ui, path, &pad.name);
        let summary = match &pad.current {
            Some(caps) => caps_summary(caps).join(", "),
            None if pad.linked => "not negotiated".to_owned(),
            None => "not linked".to_owned(),
        };
        ui.vertical(|ui| {
            let mut title = format!("{}: {summary}", pad.name);
            if pad.narrowed() {
                title.push_str(" · narrower than its template");
            }
            egui::CollapsingHeader::new(title)
                .id_salt(("pad", path, &pad.name))
                .show(ui, |ui| {
                    if let Some(peer) = &pad.peer {
                        ui.weak(format!("linked to {peer}"));
                    }
                    if let Some(caps) = &pad.current {
                        caps_section(ui, ("pad-current", path, &pad.name), "Negotiated", caps);
                    }
                    let id = ("pad-answers", path, &pad.name);
                    caps_section(ui, id, "Answers now", &pad.answers);
                    if let Some(caps) = &pad.template_caps {
                        let kind = match pad.presence {
                            Some(Presence::Sometimes) => ", sometimes",
                            Some(Presence::Request) => ", on request",
                            _ => "",
                        };
                        let title = format!(
                            "Template {}{kind}",
                            pad.template.as_deref().unwrap_or_default()
                        );
                        caps_section(ui, ("pad-template", path, &pad.name), &title, caps);
                    }
                });
        });
    });
    look
}

/// The pad templates of the element: which pads there can be, including those
/// which are not there yet.
fn templates_list(ui: &mut Ui, path: &str, templates: &[PadTemplate]) {
    egui::CollapsingHeader::new("Pad templates")
        .id_salt(("pad-templates", path))
        .show(ui, |ui| {
            for template in templates {
                let kind = if template.source { "source" } else { "sink" };
                let when = match template.presence {
                    Presence::Always => "always".to_owned(),
                    Presence::Sometimes if template.pads == 0 => "sometimes: none yet".to_owned(),
                    Presence::Sometimes => format!("sometimes: {} now", template.pads),
                    Presence::Request => format!("on request: {} now", template.pads),
                };
                let title = RichText::new(format!("{kind} {}: {when}", template.name));
                let title = if template.pending() {
                    title.color(ui.visuals().warn_fg_color)
                } else {
                    title
                };
                caps_section(
                    ui,
                    ("template", path, &template.name),
                    title,
                    &template.caps,
                );
            }
        });
}

/// The pads with their caps and the properties of the selected element. Returns
/// the pad whose buffers are to be looked at, if asked for.
fn element(
    ui: &mut Ui,
    view: &mut PipelineView,
    pipeline: &Pipeline,
    path: &str,
    reachable: bool,
) -> Option<String> {
    let Some((index, element)) = pipeline
        .elements
        .iter()
        .enumerate()
        .find(|(_, e)| e.path == path)
    else {
        ui.label(format!("There is no element {path} now."));
        return None;
    };
    ui.heading(&element.path);
    ui.weak(&element.factory);
    let mut look = None;
    if let Some(pads) = &pipeline.pads {
        for pad in pads {
            if pad_row(ui, path, pad) {
                look = Some(pad.name.clone());
            }
        }
        if let Some(templates) = &pipeline.templates {
            templates_list(ui, path, templates);
        }
    } else {
        for pad in element.sinks.iter().chain(&element.sources) {
            let caps = pipeline.links.iter().find_map(|l| {
                let here =
                    (l.from == index && l.from_pad == *pad) || (l.to == index && l.to_pad == *pad);
                here.then_some(l.caps.as_ref()?)
            });
            ui.horizontal_top(|ui| {
                if view_button(ui, path, pad) {
                    look = Some(pad.clone());
                }
                ui.label(match caps {
                    Some(caps) => format!("{pad}: {}", caps_summary(caps).join(", ")),
                    None => pad.clone(),
                });
            });
        }
    }
    ui.separator();
    let Some(properties) = &pipeline.properties else {
        spinner(ui);
        return look;
    };
    egui::Grid::new(("properties", path))
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            for property in properties {
                let name = ui.label(&property.name);
                name.on_hover_text(format!("{}\n\n{}", property.blurb, property.ty));
                if let Some(value) = entry(ui, view, path, property, reachable) {
                    view.refused = None;
                    view.actions.push_back(PipelineAction::Set {
                        element: path.to_owned(),
                        property: property.name.clone(),
                        value,
                    });
                    ui.ctx().request_repaint();
                }
                ui.end_row();
            }
        });
    look
}

/// Shows a property, to be changed if it can be; returns what it is to become.
fn entry(
    ui: &mut Ui,
    view: &mut PipelineView,
    path: &str,
    property: &Property,
    reachable: bool,
) -> Option<String> {
    let value = property.value.clone().unwrap_or_default();
    if let Some(error) = &property.error {
        ui.add(egui::Label::new(RichText::new(format!("\u{26a0} {value}")).weak()).truncate())
            .on_hover_text(error);
        return None;
    }
    if !property.writable {
        ui.add(egui::Label::new(RichText::new(value).weak()).truncate());
        return None;
    }
    let label = format!("{path}.{}", property.name);
    ui.add_enabled_ui(reachable, |ui| match property.kind {
        PropertyKind::Bool => {
            let mut on = value == "true";
            let response = ui.checkbox(&mut on, "");
            response
                .widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &label));
            response.changed().then(|| on.to_string())
        }
        PropertyKind::Choice => {
            let mut chosen = value.clone();
            egui::ComboBox::from_id_salt(&label)
                .selected_text(&chosen)
                .show_ui(ui, |ui| {
                    for choice in &property.choices {
                        ui.selectable_value(&mut chosen, choice.clone(), choice);
                    }
                });
            (chosen != value).then_some(chosen)
        }
        PropertyKind::Text => {
            let mut text = view
                .drafts
                .get(&property.name)
                .cloned()
                .unwrap_or_else(|| value.clone());
            let response = ui.add(egui::TextEdit::singleline(&mut text).desired_width(150.0));
            response.widget_info(|| {
                let mut info = egui::WidgetInfo::text_edit(true, &value, &text, "");
                info.label = Some(format!("value of {label}"));
                info
            });
            if response.lost_focus() {
                // Escape gives up the edit.
                view.drafts.remove(&property.name);
                let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
                return (!escaped && text != value).then_some(text);
            }
            if response.has_focus() {
                view.drafts.insert(property.name.clone(), text);
            }
            None
        }
    })
    .inner
}
