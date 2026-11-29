//! Pane headers (30 px): a title on the left, controls on the right, a light line below.

use eframe::egui::{self, Align, Layout, RichText, Sense, Stroke, vec2};

use crate::theme;

/// Height of a pane header.
pub const HEADER_HEIGHT: f32 = 30.0;

/// Draws a header across `ui`'s width: `title`, then `left` (after the title), and
/// `right` (right to left from the right edge).
pub fn header(
    ui: &mut egui::Ui,
    title: &str,
    left: impl FnOnce(&mut egui::Ui),
    right: impl FnOnce(&mut egui::Ui),
) {
    let t = theme::tokens(ui);
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEADER_HEIGHT), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, t.line2),
    );
    let inner = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 14.0, rect.top()),
        egui::pos2(rect.right() - 8.0, rect.bottom() - 1.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::right_to_left(Align::Center)),
    );
    child.spacing_mut().interact_size.y = 22.0;
    child.spacing_mut().item_spacing.x = 6.0;
    right(&mut child);
    child.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.add(
            egui::Label::new(
                RichText::new(title)
                    .font(theme::fonts::semibold(theme::fonts::SMALL_SIZE))
                    .color(t.muted),
            )
            .truncate(),
        );
        // Extras only where they fit (never under the controls on the right).
        if ui.available_width() > 60.0 {
            left(ui);
        }
    });
}

/// A small two-or-more option segmented control (Pretty | Original). Returns the clicked
/// option.
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    options: &[(T, &str)],
    current: T,
) -> Option<T> {
    let t = theme::tokens(ui);
    let font = egui::FontId::proportional(11.5);
    let pad = 8.0;
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, l)| {
            ui.painter()
                .layout_no_wrap((*l).to_owned(), font.clone(), t.text)
                .size()
                .x
                + 2.0 * pad
        })
        .collect();
    let total = widths.iter().sum::<f32>() + 2.0 * (options.len() as f32 + 1.0);
    let (track, _) = ui.allocate_exact_size(vec2(total, 22.0), Sense::hover());
    ui.painter().rect_filled(track, 6.0, t.field);
    let mut x = track.left() + 2.0;
    let mut clicked = None;
    for ((value, label), w) in options.iter().zip(widths) {
        let rect = egui::Rect::from_min_size(egui::pos2(x, track.top() + 2.0), vec2(w, 18.0));
        x += w + 2.0;
        let r = ui.interact(rect, ui.make_persistent_id(("seg", *label)), Sense::click());
        let on = *value == current;
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *label));
        if on {
            ui.painter().rect_filled(rect, 5.0, t.seg_on);
        } else if r.hovered() {
            ui.painter().rect_filled(rect, 5.0, t.hover);
        }
        let (font, color) = if on {
            (theme::fonts::semibold(11.5), t.text)
        } else {
            (font.clone(), t.muted)
        };
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            *label,
            font,
            color,
        );
        if r.clicked() {
            clicked = Some(*value);
        }
    }
    clicked
}
