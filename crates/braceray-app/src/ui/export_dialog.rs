//! The export options dialog (step 17b): results → JSON, a value → JSON, an array → CSV.

use braceray_core::export::csv::Nested;
use braceray_core::export::json::{Layout, Unit};
use braceray_core::job::Repaint;
use eframe::egui::{self, RichText};

use super::buttons;
use crate::export_dialog::{ExportDialog, STYLES, Subject};
use crate::format;
use crate::theme;

/// The dialog's confirm button.
pub const EXPORT: &str = "Export…";
/// The dialog's cancel button.
pub const CANCEL: &str = "Cancel";
/// The CSV dialog's "find columns in every element" option.
pub const SCAN_ALL: &str = "Scan all elements for columns";

/// What the user did this frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    /// "Export…": ask for the file and write it.
    pub export: bool,
    /// Closed without exporting.
    pub close: bool,
}

/// Draws the dialog of tab `tab_id`.
pub fn show(ctx: &egui::Context, tab_id: u64, d: &mut ExportDialog, repaint: &Repaint) -> Outcome {
    d.poll();
    let mut out = Outcome::default();
    let modal = egui::Modal::new(egui::Id::unique(("export_dialog", tab_id))).show(ctx, |ui| {
        ui.set_width(440.0);
        ui.heading(d.title());
        ui.add_space(2.0);
        if let Some(sub) = subtitle(d) {
            hint(ui, &sub);
        }
        ui.add_space(8.0);
        match d.subject {
            Subject::Results { .. } => results_options(ui, d),
            Subject::Value(_) => style_options(ui, d, false),
            Subject::Csv { .. } => csv_options(ui, d, repaint),
        }
        if let Some(e) = &d.error {
            ui.add_space(6.0);
            ui.label(RichText::new(e).color(theme::error_color(ui)));
        }
        ui.add_space(12.0);
        buttons::row(ui, egui::Align::Max, |ui| {
            if buttons::quiet(ui, CANCEL).clicked() {
                out.close = true;
            }
            let blocked = d.blocked();
            let b = ui.add_enabled_ui(blocked.is_none(), |ui| buttons::primary(ui, EXPORT));
            let b = match blocked {
                Some(why) => b.inner.on_disabled_hover_text(why),
                None => b.inner,
            };
            if b.clicked() {
                out.export = true;
            }
        });
    });
    if modal.should_close() && !out.export {
        out.close = true;
    }
    out
}

fn subtitle(d: &ExportDialog) -> Option<String> {
    match &d.subject {
        Subject::Results { count, .. } => Some(format!(
            "{} {}",
            format::group_digits(*count),
            if *count == 1 { "match" } else { "matches" }
        )),
        Subject::Csv {
            rows: Some(rows), ..
        } => Some(format!(
            "{} rows in the table's order",
            format::group_digits(rows.len() as u64)
        )),
        _ => None,
    }
}

fn results_options(ui: &mut egui::Ui, d: &mut ExportDialog) {
    section(ui, "Export for each match");
    let j = &mut d.json;
    ui.radio_value(&mut j.unit, Unit::Record, "The record holding it")
        .on_hover_text("The element of the top-level array, or the JSON Lines record");
    ui.radio_value(&mut j.unit, Unit::Object, "The nearest object around it");
    ui.radio_value(&mut j.unit, Unit::Value, "The matched value");
    hint(ui, "Several matches in the same item export it once.");
    ui.add_space(8.0);
    section(ui, "File");
    ui.horizontal(|ui| {
        ui.radio_value(&mut j.layout, Layout::Array, "JSON array");
        ui.radio_value(&mut j.layout, Layout::Lines, "JSON Lines (one per line)");
    });
    ui.add_space(8.0);
    style_options(ui, d, true);
    ui.add_space(4.0);
    ui.checkbox(&mut d.json.with_path, "Include each item's path")
        .on_hover_text(r#"Writes {"path": "$['a'][0]", "value": …} for every item"#);
}

fn style_options(ui: &mut egui::Ui, d: &mut ExportDialog, results: bool) {
    section(ui, "Formatting");
    let lines = results && d.json.layout == Layout::Lines;
    ui.horizontal(|ui| {
        for (style, label) in STYLES {
            let pretty = matches!(style, braceray_core::copy::CopyStyle::Pretty { .. });
            let r = ui.add_enabled(
                !(lines && pretty),
                egui::RadioButton::new(d.json.style == style, label),
            );
            if r.clicked() {
                d.json.style = style;
            }
            if lines && pretty {
                r.on_disabled_hover_text("JSON Lines keeps each item on one line");
            }
        }
    });
    if lines && matches!(d.json.style, braceray_core::copy::CopyStyle::Pretty { .. }) {
        d.json.style = braceray_core::copy::CopyStyle::Raw;
    }
}

fn csv_options(ui: &mut egui::Ui, d: &mut ExportDialog, repaint: &Repaint) {
    section(ui, "Columns");
    if let Some(f) = d.discovering() {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(14.0));
            hint(ui, &format!("Finding columns… {:.0} %", f * 100.0));
        });
    } else {
        columns_list(ui, d);
    }
    if d.can_scan_all() {
        let was = d.scan_all;
        ui.checkbox(&mut d.scan_all, SCAN_ALL)
            .on_hover_text("Exact, slower: reads every element instead of a sample");
        if d.scan_all != was {
            d.discover(repaint);
        }
    }
    ui.add_space(8.0);
    section(ui, "Nested objects and arrays");
    ui.horizontal(|ui| {
        ui.radio_value(&mut d.nested, Nested::Json, "As JSON text");
        ui.radio_value(&mut d.nested, Nested::Flatten, "Flatten one level")
            .on_hover_text("customer: {email} becomes a column customer.email");
    });
    ui.add_space(8.0);
    section(ui, "Format");
    let o = &mut d.csv;
    egui::Grid::new("csv_format")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Separator");
            ui.horizontal(|ui| {
                ui.radio_value(&mut o.delimiter, b',', "Comma");
                ui.radio_value(&mut o.delimiter, b';', "Semicolon");
                ui.radio_value(&mut o.delimiter, b'\t', "Tab");
            });
            ui.end_row();
            ui.label("Line endings");
            ui.horizontal(|ui| {
                ui.radio_value(&mut o.crlf, true, "CRLF (Excel)");
                ui.radio_value(&mut o.crlf, false, "LF");
            });
            ui.end_row();
            ui.label("null as");
            ui.add(
                egui::TextEdit::singleline(&mut o.null_text)
                    .hint_text("empty cell")
                    .desired_width(140.0),
            );
            ui.end_row();
        });
    ui.checkbox(
        &mut o.bom,
        "UTF-8 byte-order mark (Excel reads Unicode correctly)",
    );
    ui.checkbox(&mut o.protect_formulas, "Protect against formulas")
        .on_hover_text("Text starting with = + - @ gets a leading ' so spreadsheets don't run it");
}

fn columns_list(ui: &mut egui::Ui, d: &mut ExportDialog) {
    let n = d.columns.len();
    let mut moved: Option<(usize, isize)> = None;
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, theme::tokens(ui).line))
        .corner_radius(theme::ROUNDING)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(180.0)
                .auto_shrink([false, true])
                .show_rows(ui, 24.0, n, |ui, range| {
                    for i in range {
                        ui.horizontal(|ui| {
                            ui.set_height(24.0);
                            let c = &mut d.columns[i];
                            ui.checkbox(&mut c.on, &c.column.name);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_enabled_ui(i + 1 < n, |ui| {
                                        if buttons::small(ui, "↓")
                                            .on_hover_text("Move down")
                                            .clicked()
                                        {
                                            moved = Some((i, 1));
                                        }
                                    });
                                    ui.add_enabled_ui(i > 0, |ui| {
                                        if buttons::small(ui, "↑")
                                            .on_hover_text("Move up")
                                            .clicked()
                                        {
                                            moved = Some((i, -1));
                                        }
                                    });
                                },
                            );
                        });
                    }
                });
        });
    if let Some((i, by)) = moved {
        d.move_column(i, by);
    }
    let on = d.columns.iter().filter(|c| c.on).count();
    ui.horizontal(|ui| {
        hint(ui, &format!("{on} of {n} columns"));
        if buttons::small(ui, "All").clicked() {
            d.columns.iter_mut().for_each(|c| c.on = true);
        }
        if buttons::small(ui, "None").clicked() {
            d.columns.iter_mut().for_each(|c| c.on = false);
        }
    });
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .font(theme::fonts::semibold(12.0))
            .color(theme::tokens(ui).muted),
    );
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(theme::fonts::SMALL_SIZE)
            .color(theme::tokens(ui).faint),
    );
}
