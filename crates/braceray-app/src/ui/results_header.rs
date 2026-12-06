//! The results inspector's header: "Results", the count, the cap note and "Copy all
//! paths" (with its progress and outcome).

use braceray_core::job::Repaint;
use eframe::egui::{self, Rect, RichText, Sense, pos2, vec2};

use super::Action;
use super::results::COPY_ALL;
use crate::format;
use crate::search_view::{COPY_TO_FILE_ABOVE, CopyOutcome, TabSearch};
use crate::theme;
use crate::tree_view::TreeView;

/// The results header's export button.
pub const EXPORT: &str = "Export…";

/// Draws the header row (34 px) at the top of `ui`.
pub(super) fn show(
    ui: &mut egui::Ui,
    search: &mut TabSearch,
    tree: Option<&TreeView>,
    repaint: &Repaint,
    actions: &mut Vec<Action>,
) {
    let t = theme::tokens(ui);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    ui.painter().hline(
        row.x_range(),
        row.bottom() - 0.5,
        egui::Stroke::new(1.0, t.line2),
    );
    let inner = Rect::from_min_max(
        pos2(row.left() + 14.0, row.top()),
        pos2(row.right() - 8.0, row.bottom()),
    );
    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut row_ui;
    ui.spacing_mut().interact_size.y = 24.0;
    ui.spacing_mut().button_padding = vec2(8.0, 2.0);
    ui.horizontal_centered(|ui| {
        ui.label(
            RichText::new("Results")
                .font(theme::fonts::semibold(theme::fonts::SMALL_SIZE))
                .color(t.muted),
        );
        if !search.query().text.is_empty() {
            ui.label(
                RichText::new(search.count_text())
                    .size(theme::fonts::SMALL_SIZE)
                    .color(t.faint),
            );
        }
        if search.handle().is_some_and(|h| h.is_capped()) {
            ui.label(
                RichText::new(format!(
                    "· showing first {}",
                    format::group_digits(search.stored() as u64)
                ))
                .weak(),
            )
            .on_hover_text(
                "The count is exact. F3 / Shift+F3 also reach the matches after the stored ones.",
            );
        }
        let preview = tree.is_none_or(TreeView::is_preview);
        if search.copy.is_busy() {
            ui.add(
                egui::ProgressBar::new(search.copy.progress())
                    .desired_width(120.0)
                    .text("Copying paths…"),
            );
            if super::buttons::small(ui, "Cancel").clicked() {
                search.copy.cancel();
            }
        } else {
            let rows = search.stored();
            let hint = if rows > COPY_TO_FILE_ABOVE {
                format!(
                    "Writes {} paths to a text file you can open",
                    format::group_digits(rows as u64)
                )
            } else {
                "Copies the path of every result to the clipboard".to_owned()
            };
            let ready = rows > 0 && search.is_done() && !preview;
            let b = ui
                .add_enabled_ui(ready, |ui| super::buttons::small(ui, COPY_ALL))
                .inner
                .on_hover_text(hint)
                .on_disabled_hover_text(if preview {
                    "Available when indexing finishes"
                } else {
                    "Available when the search finishes"
                });
            if b.clicked()
                && let (Some(nav), Some(tree)) = (search.nav(), tree)
            {
                search.copy.start(nav, rows, tree, repaint);
            }
            let e = ui
                .add_enabled_ui(ready, |ui| super::buttons::small(ui, EXPORT))
                .inner
                .on_hover_text("Saves the matching values or records as a JSON file")
                .on_disabled_hover_text(if preview {
                    "Available when indexing finishes"
                } else {
                    "Available when the search finishes"
                });
            if e.clicked() {
                actions.push(Action::Export(crate::export_dialog::ExportWhat::Results));
            }
        }
        match search.copy.outcome.clone() {
            Some(CopyOutcome::Clipboard { text, rows }) => {
                actions.push(Action::Copy(text));
                search.copy.outcome = None;
                search.toast(&format!(
                    "Copied {} paths",
                    format::group_digits(rows as u64)
                ));
            }
            Some(CopyOutcome::File { path, rows }) => {
                ui.label(format!(
                    "Saved {} paths to {}",
                    format::group_digits(rows as u64),
                    path.display()
                ));
                if super::buttons::small(ui, "Open").clicked() {
                    actions.push(Action::OpenExternal(path.clone()));
                }
                if super::buttons::small(ui, "Copy file path").clicked() {
                    actions.push(Action::Copy(path.display().to_string()));
                }
                if super::buttons::small(ui, "×").clicked() {
                    search.copy.outcome = None;
                }
            }
            Some(CopyOutcome::Failed(e)) => {
                ui.label(RichText::new(e).color(theme::error_color(ui)));
                if super::buttons::small(ui, "×").clicked() {
                    search.copy.outcome = None;
                }
            }
            None => {}
        }
    });
}
