//! The strip above the table's header (breadcrumb, counts, job status, "Scan all rows",
//! the matches filter) and the horizontal scrollbar under the grid.

use eframe::egui::{self, Rect, Role, Sense, pos2, vec2};

use super::Action;
use super::table::{EXPORT_CSV, ONLY_MATCHES, SCAN_ALL, STRIP_HEIGHT, TableContext};
use super::vlist::SCROLLBAR;
use crate::format;
use crate::table_view::TableView;
use crate::theme;

/// A horizontal scrollbar under the grid.
pub(super) fn hscrollbar(
    ui: &mut egui::Ui,
    body: Rect,
    num_w: f32,
    content: f32,
    scroll_x: &mut f32,
    tab_id: u64,
) {
    let track = Rect::from_min_max(
        pos2(body.left() + num_w, body.bottom()),
        pos2(body.right(), body.bottom() + SCROLLBAR),
    );
    let view = track.width();
    let max = (content - view).max(1.0);
    let thumb_w = (view * view / content).clamp(24.0, view);
    let free = (view - thumb_w).max(1.0);
    let r = ui.interact(
        track,
        egui::Id::unique(("table_hscroll", tab_id)),
        Sense::click_and_drag(),
    );
    super::label_icon(&r, Role::ScrollBar, "Table horizontal scrollbar");
    if let Some(p) = r.interact_pointer_pos()
        && (r.dragged() || r.clicked() || r.is_pointer_button_down_on())
    {
        let t = ((p.x - track.left() - thumb_w / 2.0) / free).clamp(0.0, 1.0);
        *scroll_x = t * max;
    }
    let t = (*scroll_x / max).clamp(0.0, 1.0);
    let thumb = Rect::from_min_size(
        pos2(track.left() + t * free, track.top() + 2.0),
        vec2(thumb_w, SCROLLBAR - 4.0),
    );
    let color = if r.hovered() || r.dragged() {
        ui.visuals()
            .widgets
            .hovered
            .fg_stroke
            .color
            .gamma_multiply(0.6)
    } else {
        ui.visuals()
            .widgets
            .inactive
            .fg_stroke
            .color
            .gamma_multiply(0.35)
    };
    ui.painter().rect_filled(thumb, 4.0, color);
}

/// Breadcrumb pieces shown at the end of a deep drill-down (the first one is always shown).
const CRUMBS_SHOWN: usize = 6;

/// The strip above the header: breadcrumb (click to go back), the row and column count
/// or the running job (with Cancel), "Scan all rows" and the matches filter.
pub(super) fn strip(
    ui: &mut egui::Ui,
    table: &mut TableView,
    cx: &TableContext<'_>,
    actions: &mut Vec<Action>,
) {
    let t = theme::tokens(ui);
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), STRIP_HEIGHT), Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(10.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 4.0;
    let mut back_to = None;
    // (level, text) of every crumb; deep drill-downs keep the first and the last few.
    let crumbs: Vec<(usize, &str)> = table
        .levels
        .iter()
        .enumerate()
        .flat_map(|(k, level)| level.crumbs.iter().map(move |c| (k, c.as_str())))
        .collect();
    let n = crumbs.len();
    let cut = n > CRUMBS_SHOWN + 1;
    for (i, &(k, crumb)) in crumbs.iter().enumerate() {
        if cut && i > 0 && i < n - CRUMBS_SHOWN {
            if i == 1 {
                ui.label(egui::RichText::new("›").color(t.faint));
                ui.label(egui::RichText::new("…").color(t.muted))
                    .on_hover_text(&table.level().path);
            }
            continue;
        }
        if i > 0 {
            ui.label(egui::RichText::new("›").color(t.faint));
        }
        let current = i + 1 == n;
        let text =
            egui::RichText::new(crumb)
                .size(12.0)
                .color(if current { t.text } else { t.muted });
        let r = ui.add(egui::Button::new(text).frame(false));
        if r.clicked() && !current {
            back_to = Some(k);
        }
    }
    if let Some(k) = back_to {
        table.pop_to(k, cx.repaint);
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let stored = cx.search.stored() > 0 && cx.search.is_done();
        let mut on = table.level().only_matches;
        let toggle = ui.add_enabled(stored || on, egui::Checkbox::new(&mut on, ONLY_MATCHES));
        let toggle = if stored || on {
            toggle
        } else {
            toggle.on_disabled_hover_text("Search first: shows only the rows that hold a match")
        };
        if toggle.changed() {
            actions.push(Action::TableOnlyMatches(on));
        }
        if let Some((busy, fraction)) = table.busy() {
            if super::buttons::small(ui, "Cancel").clicked() {
                table.cancel_busy();
            }
            ui.label(
                egui::RichText::new(format!("{} {:.0} %", busy.label(), fraction * 100.0))
                    .size(12.0)
                    .color(t.muted),
            );
            ui.add(egui::Spinner::new().size(12.0).color(t.accent));
        } else if let Some(cols) = table.level().columns.clone() {
            let b = super::buttons::small(ui, EXPORT_CSV).on_hover_text(
                "Saves this table as CSV: its visible columns, in its order and sort",
            );
            if b.clicked() {
                actions.push(Action::Export(crate::export_dialog::ExportWhat::TableCsv));
            }
            if !cols.is_exact()
                && cols.scanned_rows() < cols.total_rows()
                && super::buttons::small(ui, SCAN_ALL).clicked()
            {
                table.discover(true, cx.repaint);
            }
            let rows = table.row_count().unwrap_or(0);
            let shown = if table.level().view.is_some() && table.level().only_matches {
                format!(
                    "{} of {}",
                    format::group_digits(rows),
                    count(cols.total_rows(), "row", "rows")
                )
            } else {
                count(rows, "row", "rows")
            };
            let note = if cols.is_exact() || cols.scanned_rows() >= cols.total_rows() {
                String::new()
            } else {
                format!(" (from {} rows)", format::group_digits(cols.scanned_rows()))
            };
            ui.label(
                egui::RichText::new(format!(
                    "{shown} · {}{note}",
                    count(cols.len() as u64, "column", "columns")
                ))
                .size(12.0)
                .color(t.muted),
            );
        }
        if let Some(n) = table.notice.clone() {
            let r = ui.label(egui::RichText::new(n).size(12.0).color(t.error));
            if r.clicked() {
                table.notice = None;
            }
        }
    });
}

/// `n` with its noun: "1 row", "12,010 rows".
fn count(n: u64, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        format::group_digits(n),
        if n == 1 { one } else { many }
    )
}
