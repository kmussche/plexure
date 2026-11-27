//! A spinner which does not need every frame. [`egui::Spinner`] asks for the next
//! one right away, so the whole UI would be drawn as fast as the screen refreshes
//! for as long as something is computed, taking time from the computation.

use egui::{Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, lerp};
use std::time::Duration;

/// How long until a spinner is drawn again. egui counts the time of a frame as part
/// of this, so it is some 30 times a second.
const INTERVAL: Duration = Duration::from_millis(50);

/// A spinner of the height of buttons and the like.
pub(crate) fn spinner(ui: &mut Ui) -> Response {
    let size = Vec2::splat(ui.spacing().interact_size.y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| egui::WidgetInfo::new(egui::Role::ProgressIndicator));
    paint_at(ui, rect);
    response
}

/// Paints a spinner in `rect`, drawn like [`egui::Spinner`].
pub(crate) fn paint_at(ui: &Ui, rect: Rect) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    ui.request_repaint_after(INTERVAL);
    let radius = rect.height().min(rect.width()) * 0.5 - 2.0;
    let count = (radius.round() as u32).clamp(8, 128);
    let time = ui.input(|i| i.time);
    let start = time * core::f64::consts::TAU;
    let end = start + 240f64.to_radians() * time.sin();
    let points: Vec<Pos2> = (0..count)
        .map(|i| {
            let angle = lerp(start..=end, f64::from(i) / f64::from(count));
            let (sin, cos) = angle.sin_cos();
            rect.center() + radius * egui::vec2(cos as f32, sin as f32)
        })
        .collect();
    let stroke = Stroke::new(3.0, ui.visuals().strong_text_color());
    ui.painter().add(Shape::line(points, stroke));
}
