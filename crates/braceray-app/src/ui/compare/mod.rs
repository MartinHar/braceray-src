//! The compare page (step 18, ADR 048), after rowray's compare screens: a setup page
//! (files, how arrays pair, options), then the results: headline and counts, a
//! proportion bar, filter chips, the differences table with a difference ruler, and the
//! selected difference side by side.

mod detail;
mod results;
mod setup;
mod table;

use braceray_core::diff::DiffKind;
use braceray_core::job::Repaint;
use eframe::egui::{self, Color32, RichText, Role, Sense, Stroke, vec2};

use super::Action;
use crate::compare::CompareView;
use crate::theme::{self, Tokens};

pub use detail::{SHOW_IN_A, SHOW_IN_B, SideText};
pub use results::{CHANGE_SETUP, EXPORT, EXPORT_JSON, EXPORT_PATCH, NEXT, PREVIOUS, filter_label};
pub use setup::{COMPARE, STOP, SWAP, choose_label};
pub use table::{ROW_HEIGHT, RulerCache};

/// Draws the compare page; returns the table rows drawn.
pub fn show(
    ui: &mut egui::Ui,
    view: &mut CompareView,
    repaint: &Repaint,
    actions: &mut Vec<Action>,
) -> usize {
    if view.show_results
        && let Some(outcome) = view.outcome.clone()
    {
        let drawn = results::show(ui, view, repaint, actions);
        // Start building the rows just asked for (they'd wait a frame otherwise).
        view.rows.poll(&outcome, repaint);
        drawn
    } else {
        setup::show(ui, view, repaint);
        0
    }
}

/// Symbol of a kind: the status is never shown by colour only.
pub fn symbol(kind: DiffKind) -> &'static str {
    match kind {
        DiffKind::Changed => "~",
        DiffKind::Added => "+",
        DiffKind::Removed => "−",
        DiffKind::TypeChanged => "≠",
        DiffKind::Reordered => "↕",
    }
}

/// Text colour of a kind.
pub fn color(t: &Tokens, kind: DiffKind) -> Color32 {
    match kind {
        DiffKind::Added => t.added,
        DiffKind::Removed => t.removed,
        DiffKind::Changed | DiffKind::TypeChanged => t.changed,
        DiffKind::Reordered => t.accent_text,
    }
}

/// A rounded pill: `label` and an optional count; filled when `on`.
fn chip(
    ui: &mut egui::Ui,
    label: &str,
    count: Option<u64>,
    on: bool,
    tint: Color32,
) -> egui::Response {
    let t = theme::tokens(ui);
    let font = egui::FontId::proportional(theme::fonts::UI_SIZE);
    let small = egui::FontId::proportional(theme::fonts::SMALL_SIZE);
    let text_color = if on { t.accent_text } else { t.text };
    let g = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font.clone(), text_color));
    let n = count.map(|n| {
        ui.fonts_mut(|f| f.layout_no_wrap(crate::format::group_digits(n), small.clone(), t.muted))
    });
    let dot = if tint == Color32::TRANSPARENT {
        0.0
    } else {
        14.0
    };
    let w = 24.0 + dot + g.size().x + n.as_ref().map_or(0.0, |n| n.size().x + 14.0);
    let (rect, r) = ui.allocate_exact_size(vec2(w, 28.0), Sense::click());
    super::label_icon(&r, Role::Button, label);
    r.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, on, label));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fill = if on {
            t.accent_soft
        } else if r.hovered() {
            t.hover
        } else {
            t.bg
        };
        let stroke = if on { t.accent } else { t.line };
        p.rect(
            rect,
            14.0,
            fill,
            Stroke::new(1.0, stroke),
            egui::StrokeKind::Inside,
        );
        let mut x = rect.left() + 12.0;
        if tint != Color32::TRANSPARENT {
            // The kind's colour as a small dot in front of the label.
            p.circle_filled(egui::pos2(x + 3.5, rect.center().y), 3.5, tint);
            x += 14.0;
        }
        p.galley(
            egui::pos2(x, rect.center().y - g.size().y / 2.0),
            g.clone(),
            text_color,
        );
        if let Some(n) = n {
            let nx = rect.right() - 12.0 - n.size().x;
            p.galley(
                egui::pos2(nx, rect.center().y - n.size().y / 2.0),
                n,
                t.muted,
            );
        }
    }
    r
}

/// A framed secondary button.
fn button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let t = theme::tokens(ui);
    ui.add(
        egui::Button::new(RichText::new(text).color(t.text))
            .fill(t.bg)
            .stroke(Stroke::new(1.0, t.line))
            .corner_radius(theme::ROUNDING)
            .min_size(vec2(0.0, 28.0)),
    )
}

/// A section title (semibold, faint).
fn section(ui: &mut egui::Ui, title: &str) {
    let t = theme::tokens(ui);
    ui.label(
        RichText::new(title)
            .font(theme::fonts::semibold(12.0))
            .color(t.muted),
    );
}

/// A hint under an option.
fn hint(ui: &mut egui::Ui, text: &str) {
    let t = theme::tokens(ui);
    ui.label(
        RichText::new(text)
            .size(theme::fonts::SMALL_SIZE)
            .color(t.faint),
    );
}
