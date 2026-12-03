//! The sidebar's *Invalid lines* section for a JSON Lines file (step 16): "37 invalid
//! lines", then one row per invalid line with its line, column and what was expected.
//! Click a row to show that record in the tree and the raw view.
//!
//! The list scrolls on its own and draws only its visible rows, so a file with millions
//! of bad lines costs a few line lookups per frame.

use eframe::egui::{self, Align2, FontId, Role, Sense, pos2, vec2};

use super::Action;
use crate::format;
use crate::tab::OpenDocument;
use crate::theme::{self, Tokens};

/// Height of one row.
pub const ROW_HEIGHT: f32 = 24.0;
/// Rows shown before the list scrolls.
pub const VISIBLE_ROWS: usize = 6;

/// Accessible name of the row of invalid record `record`, e.g. `Invalid line 4`.
pub fn row_label(line: u64) -> String {
    format!("Invalid line {line}")
}

/// The section title: "1 invalid line" / "37 invalid lines".
pub fn title(count: usize) -> String {
    if count == 1 {
        "1 invalid line".to_owned()
    } else {
        format!("{} invalid lines", format::group_digits(count as u64))
    }
}

/// Draws the section for `tab` (nothing unless it is an indexed JSON Lines file with
/// invalid lines).
pub fn show(ui: &mut egui::Ui, t: &Tokens, tab: &OpenDocument, actions: &mut Vec<Action>) {
    let (Some(doc), Some(index)) = (tab.document(), tab.full_index()) else {
        return;
    };
    let Some(records) = index.records() else {
        return;
    };
    let errors = records.errors();
    if errors.is_empty() {
        return;
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.set_height(22.0);
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(title(errors.len()))
                .font(theme::fonts::semibold(11.0))
                .color(t.error),
        );
    });
    let bytes = doc.bytes();
    let lines = index.lines();
    let height = ROW_HEIGHT * errors.len().min(VISIBLE_ROWS) as f32;
    egui::ScrollArea::vertical()
        .id_salt(("record_errors", tab.id))
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, true])
        .show_rows(ui, ROW_HEIGHT, errors.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for e in &errors[range] {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
                let j = e.to_json_error(bytes, lines);
                let message = e.message(bytes, lines);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(Role::Button, true, row_label(j.line))
                });
                if response.hovered() {
                    ui.painter().rect_filled(rect, theme::ROUNDING, t.hover);
                }
                let p = ui.painter_at(rect);
                let at = p.text(
                    pos2(rect.left() + 12.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("{}:{}", format::group_digits(j.line), j.column),
                    FontId::monospace(theme::fonts::SMALL_SIZE),
                    t.error,
                );
                // "expected ',' or ']', found end of line" after the position (a column
                // for short positions, right after long ones like "1,234,567:130").
                let detail = message
                    .split_once(": ")
                    .map_or(message.as_str(), |(_, d)| d);
                p.text(
                    pos2((rect.left() + 76.0).max(at.right() + 8.0), rect.center().y),
                    Align2::LEFT_CENTER,
                    detail,
                    FontId::proportional(theme::fonts::SMALL_SIZE),
                    t.muted,
                );
                let response = response.on_hover_text(&message);
                if response.clicked() {
                    actions.push(Action::GoToRecord(e.record()));
                }
            }
        });
}
