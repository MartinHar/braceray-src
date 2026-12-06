//! The results page: headline, counts as filter chips, a proportion bar, Previous / Next,
//! then the table and, below it, the selected difference side by side.

use braceray_core::diff::{DiffKind, ExportFormat};
use braceray_core::job::Repaint;
use eframe::egui::{self, Align, Layout, Rect, RichText, pos2, vec2};

use super::{button, chip, color};
use crate::compare::{CompareView, Filter};
use crate::format;
use crate::theme;
use crate::ui::Action;

/// Label of the Change setup button.
pub const CHANGE_SETUP: &str = "Change setup";
/// Label of the export menu button.
pub const EXPORT: &str = "Export…";
/// Export menu entry: the differences as JSON.
pub const EXPORT_JSON: &str = "Differences as JSON…";
/// Export menu entry: a JSON Patch.
pub const EXPORT_PATCH: &str = "JSON Patch (RFC 6902)…";
/// Label of the Next difference button.
pub const NEXT: &str = "Next difference";
/// Label of the Previous difference button.
pub const PREVIOUS: &str = "Previous";

/// The chip label of a filter ("All differences", "Changed").
pub fn filter_label(filter: Filter) -> String {
    match filter {
        Filter::All => "All differences".to_owned(),
        Filter::Kind(k) => k.label().to_owned(),
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    view: &mut CompareView,
    repaint: &Repaint,
    actions: &mut Vec<Action>,
) -> usize {
    let Some(outcome) = view.outcome.clone() else {
        return 0;
    };
    let t = theme::tokens(ui);
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 24,
            right: 24,
            top: 18,
            bottom: 10,
        })
        .show(ui, |ui| {
            header(ui, view, repaint);
            let counts = outcome.diff.counts;
            if counts.total() == 0 {
                return;
            }
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                let all = filter_label(Filter::All);
                if chip(
                    ui,
                    &all,
                    Some(counts.total()),
                    view.filter == Filter::All,
                    egui::Color32::TRANSPARENT,
                )
                .clicked()
                {
                    view.set_filter(Filter::All);
                }
                for kind in DiffKind::ALL {
                    let n = counts.get(kind);
                    if n == 0 {
                        continue;
                    }
                    let f = Filter::Kind(kind);
                    if chip(
                        ui,
                        &filter_label(f),
                        Some(n),
                        view.filter == f,
                        color(&t, kind),
                    )
                    .clicked()
                    {
                        view.set_filter(f);
                    }
                }
            });
            ui.add_space(10.0);
            proportion_bar(ui, &outcome.diff.counts);
            ui.add_space(10.0);
            nav_row(ui, view);
        });
    if outcome.diff.counts.total() == 0 {
        identical(ui, &outcome.summary);
        return 0;
    }
    let line = ui.max_rect();
    ui.painter().hline(
        line.x_range(),
        ui.cursor().top(),
        egui::Stroke::new(1.0, t.line),
    );
    super::detail::panel(ui, view, actions);
    super::table::show(ui, view)
}

fn header(ui: &mut egui::Ui, view: &mut CompareView, repaint: &Repaint) {
    let t = theme::tokens(ui);
    let Some(outcome) = view.outcome.clone() else {
        return;
    };
    let d = &outcome.diff;
    ui.horizontal(|ui| {
        let total = d.counts.total();
        let title = match total {
            0 => "No differences".to_owned(),
            1 => "1 difference".to_owned(),
            n => format!("{} differences", format::group_digits(n)),
        };
        ui.label(
            RichText::new(title)
                .font(theme::fonts::semibold(22.0))
                .color(t.text),
        );
        ui.add_space(8.0);
        let meta = format!(
            "compared in {} · {}",
            format::duration(d.elapsed),
            outcome.summary
        );
        ui.add(egui::Label::new(RichText::new(meta).color(t.muted)).truncate());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_enabled_ui(total > 0 && !view.export.is_busy(), |ui| {
                let r = button(ui, EXPORT);
                egui::Popup::menu(&r).show(|ui| {
                    if ui.button(EXPORT_JSON).clicked() {
                        view.export.start(&outcome, ExportFormat::Json, repaint);
                    }
                    if ui.button(EXPORT_PATCH).clicked() {
                        view.export.start(&outcome, ExportFormat::Patch, repaint);
                    }
                });
            });
            if button(ui, CHANGE_SETUP).clicked() {
                view.show_results = false;
            }
        });
    });
    let mut notes: Vec<(String, bool)> = Vec::new();
    if d.capped {
        notes.push((
            format!(
                "The list shows the first {} differences; the counts are exact and Export writes all of them.",
                format::group_digits(d.entries.len() as u64)
            ),
            false,
        ));
    }
    if d.lcs_fallbacks > 0 {
        notes.push((
            format!(
                "{} arrays were too long for best match and were compared by position.",
                format::group_digits(d.lcs_fallbacks)
            ),
            false,
        ));
    }
    if let Some(p) = view.export.progress() {
        notes.push((format!("Exporting… {:.0} %", p * 100.0), false));
    }
    if let Some(n) = &view.notice {
        notes.push((n.text.clone(), n.error));
    }
    for (text, error) in notes {
        let color = if error { t.error } else { t.muted };
        ui.label(
            RichText::new(text)
                .size(theme::fonts::SMALL_SIZE)
                .color(color),
        );
    }
}

/// One bar split by kind; small groups get a minimum width so they stay visible.
fn proportion_bar(ui: &mut egui::Ui, counts: &braceray_core::diff::DiffCounts) {
    let t = theme::tokens(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, t.line);
    let total = counts.total().max(1) as f32;
    let kinds: Vec<(DiffKind, u64)> = DiffKind::ALL
        .iter()
        .map(|&k| (k, counts.get(k)))
        .filter(|(_, n)| *n > 0)
        .collect();
    let min = 6.0;
    let spare = (rect.width() - min * kinds.len() as f32).max(0.0);
    let mut x = rect.left();
    for (k, n) in kinds {
        let w = min + spare * n as f32 / total;
        let seg = Rect::from_min_max(
            pos2(x, rect.top()),
            pos2((x + w).min(rect.right()), rect.bottom()),
        );
        p.rect_filled(seg, 3.0, color(&t, k));
        x += w;
    }
}

fn nav_row(ui: &mut egui::Ui, view: &mut CompareView) {
    let t = theme::tokens(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if button(ui, &format!("↑ {PREVIOUS}"))
            .on_hover_text("Previous difference (Shift+F7)")
            .clicked()
        {
            view.step(false);
        }
        let r = button(ui, &format!("↓ {NEXT}")).on_hover_text("Next difference (F7)");
        crate::ui::label_icon(&r, egui::Role::Button, NEXT);
        if r.clicked() {
            view.step(true);
        }
        let shown = view.row_count() as u64;
        ui.label(RichText::new(format!("{} shown", format::group_digits(shown))).color(t.faint));
    });
}

fn identical(ui: &mut egui::Ui, summary: &str) {
    let t = theme::tokens(ui);
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.25).max(24.0));
        crate::ui::icons::show(ui, crate::ui::icons::Icon::Compare, 40.0, t.added);
        ui.add_space(12.0);
        ui.label(
            RichText::new("The files are the same")
                .font(theme::fonts::semibold(17.0))
                .color(t.text),
        );
        ui.add_space(4.0);
        ui.label(RichText::new(format!("Compared with {summary}.")).color(t.muted));
    });
}
