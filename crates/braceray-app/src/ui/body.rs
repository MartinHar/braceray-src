//! The content area of a tab: opening, indexing progress (or the preview tree), the tree,
//! or an error.

use braceray_core::job::Repaint;
use eframe::egui::{self, RichText};

use super::empty::{primary_button, text_button};
use super::{Action, banner, raw, tree};
use crate::format;
use crate::panes::Pane;
use crate::tab::{OpenDocument, TabState};
use crate::theme;

/// Label of the cancel button while indexing.
pub const CANCEL: &str = "Cancel";
/// The encoding error's "Convert to UTF-8…" button.
pub const CONVERT: &str = "Convert to UTF-8…";
/// Stops a running conversion.
pub const STOP_CONVERT: &str = "Stop converting";

/// How long a raw view notice (e.g. the copy limit) stays.
const NOTICE: std::time::Duration = std::time::Duration::from_secs(4);

/// Prefix of the preview strip text ("Preview: indexing… 37 %").
pub const PREVIEW_LABEL: &str = "Preview: indexing…";

/// Draws tab `i` with the panes of `mode`; returns
/// the number of rows drawn (debug overlay).
pub fn show(
    ui: &mut egui::Ui,
    i: usize,
    tab: &mut OpenDocument,
    mode: super::PaneMode,
    repaint: &Repaint,
    actions: &mut Vec<Action>,
) -> usize {
    let (show_tree, show_raw) = (mode.shows_tree(), mode.shows_raw());
    if let Some(b) = &tab.banner {
        banner::show(ui, i, b, tab.browse_invalid, actions);
        ui.add_space(8.0);
    }
    let mut rows_drawn = 0;
    let indexing = matches!(tab.state, TabState::Indexing { .. });
    let blocked = matches!(&tab.state, TabState::Ready { loaded, .. } if !loaded.index.is_valid() && !tab.browse_invalid);
    if (indexing || matches!(tab.state, TabState::Ready { .. })) && !blocked {
        let fraction = tab.index_progress().map(|p| p.fraction);
        let tab_id = tab.id;
        if let Some(view) = tab.tree.as_mut() {
            if indexing {
                let t = theme::tokens(ui);
                egui::Frame::new()
                    .fill(t.panel)
                    .inner_margin(egui::Margin::symmetric(14, 2))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(12.0).color(t.accent));
                            let pct = fraction.unwrap_or(0.0) * 100.0;
                            ui.label(
                                RichText::new(format!("{PREVIEW_LABEL} {pct:.0} %"))
                                    .size(theme::fonts::SMALL_SIZE)
                                    .color(t.muted),
                            );
                            if text_button(ui, CANCEL).clicked() {
                                actions.push(Action::Cancel(i));
                            }
                        });
                    });
            }
            let focus = tab.panes.focus;
            if let Some(table) = tab.table.as_mut().filter(|t| t.on) {
                let keys = !matches!(focus, Pane::Results | Pane::Bookmarks);
                let cx = super::table::TableContext {
                    tab_id,
                    repaint,
                    rows_drawn: &mut rows_drawn,
                    keys,
                    search: &tab.search,
                };
                let out = super::table::show(ui, table, cx, actions);
                if out.focus {
                    tab.panes.focus = Pane::Table;
                }
                if let Some(offset) = out.select {
                    table.selected_in_table(offset);
                    tab.panes.locate(view, offset, repaint);
                }
                return rows_drawn;
            }
            let full_width = ui.available_width();
            let mut draw_tree = |ui: &mut egui::Ui, rows_drawn: &mut usize| {
                super::pane::header(ui, "Tree", |_| {}, |_| {});
                let cx = tree::TreeContext {
                    tab_id,
                    repaint,
                    rows_drawn,
                    keys: focus == Pane::Tree || !show_raw,
                    search: Some(&mut tab.search),
                    marks: tab.bookmarks.marks(),
                };
                tree::show(ui, view, cx, actions);
            };
            let tree_rect = if !show_tree {
                None
            } else if show_raw {
                let panel = egui::Panel::left(("tree_pane", tab_id))
                    .resizable(true)
                    .default_size((full_width * 0.45).max(260.0))
                    // The raw pane keeps room for its header (Source · Pretty | Original · Go to).
                    .size_range(200.0..=(full_width - 340.0).max(200.0))
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| draw_tree(ui, &mut rows_drawn));
                Some(panel.response.rect)
            } else {
                // Raw pane hidden: the tree takes the whole area.
                let rect = ui.available_rect_before_wrap();
                draw_tree(ui, &mut rows_drawn);
                Some(rect)
            };
            let pressed =
                ui.input(|i| i.pointer.primary_pressed() || i.pointer.secondary_pressed());
            if pressed && tree_rect.is_some_and(|r| ui.rect_contains_pointer(r)) {
                tab.panes.focus = Pane::Tree;
            }
            let raw_view = if show_raw {
                tab.panes.raw.as_mut()
            } else {
                None
            };
            if let Some(raw_view) = raw_view {
                let cx = raw::RawContext {
                    tab_id,
                    repaint,
                    focused: focus == Pane::Raw || !show_tree,
                    search: Some(&tab.search),
                    marks: tab.bookmarks.marks(),
                };
                let out = raw::show(ui, raw_view, view, cx);
                rows_drawn += out.rows_drawn;
                if out.focus {
                    tab.panes.focus = Pane::Raw;
                }
                if out.go_to {
                    actions.push(Action::GoTo);
                }
                if out.copy {
                    match raw_view.copy_text(view.nav().bytes()) {
                        Some(Ok(text)) => actions.push(Action::Copy(text)),
                        Some(Err(message)) => {
                            raw_view.notice = Some((message, std::time::Instant::now() + NOTICE));
                        }
                        None => {}
                    }
                }
                if let Some(off) = out.clicked {
                    tab.panes.locate(view, off, repaint);
                }
            }
            if rows_drawn > 0 && tab.first_rows.is_none() {
                let took = tab.opened.elapsed();
                tracing::info!("{}: first tree rows {took:?} after opening", tab.name);
                tab.first_rows = Some(took);
            }
            return rows_drawn;
        }
    }
    match &tab.state {
        TabState::Opening => centered(ui, |ui| {
            ui.spinner();
            ui.label(format!("Opening {}…", tab.name));
        }),
        TabState::Indexing { doc, .. } => centered(ui, |ui| {
            let t = theme::tokens(ui);
            ui.label(
                RichText::new(&tab.name)
                    .font(theme::fonts::semibold(17.0))
                    .color(t.text),
            );
            ui.label(RichText::new(format::bytes(doc.len())).color(t.muted));
            ui.add_space(14.0);
            let p = tab.index_progress();
            let fraction = p.map_or(0.0, |p| p.fraction);
            ui.label(RichText::new(format!("Indexing… {:.0} %", fraction * 100.0)).color(t.text));
            ui.add_space(4.0);
            progress_bar(ui, fraction, &t);
            if let Some(p) = p {
                let eta = p
                    .eta
                    .map(|e| format!(" · about {} left", format::duration(e)))
                    .unwrap_or_default();
                ui.label(
                    RichText::new(format!(
                        "{:.0} % · {}{eta}",
                        p.fraction * 100.0,
                        format::rate(p.bytes_per_sec)
                    ))
                    .weak(),
                );
            }
            ui.add_space(8.0);
            if text_button(ui, CANCEL).clicked() {
                actions.push(Action::Cancel(i));
            }
        }),
        TabState::Ready { loaded, .. } => {
            let invalid = !loaded.index.is_valid();
            centered(ui, |ui| {
                if let Some(summary) = tab.summary() {
                    ui.label(RichText::new(summary).size(16.0));
                }
                ui.add_space(6.0);
                let hint = if invalid && !tab.browse_invalid {
                    "This file isn't valid JSON. Choose “Open anyway” to browse the part before the error."
                } else {
                    "Nothing to show."
                };
                ui.label(RichText::new(hint).weak());
            });
        }
        TabState::Failed {
            message,
            details,
            convertible,
        } => {
            let color = theme::error_color(ui);
            let t = theme::tokens(ui);
            centered(ui, |ui| {
                ui.label(RichText::new(message).color(color).size(15.0));
                ui.add_space(12.0);
                if let Some(fraction) = tab.convert.progress() {
                    ui.label(
                        RichText::new(format!("Converting to UTF-8… {:.0} %", fraction * 100.0))
                            .color(t.text),
                    );
                    ui.add_space(4.0);
                    progress_bar(ui, fraction, &t);
                    ui.add_space(8.0);
                    if text_button(ui, STOP_CONVERT).clicked() {
                        actions.push(Action::CancelConvert(i));
                    }
                } else {
                    buttons_row(ui, |ui| {
                        if *convertible {
                            if primary_button(ui, CONVERT).clicked() {
                                actions.push(Action::ConvertUtf8(i));
                            }
                            if text_button(ui, "Retry").clicked() {
                                actions.push(Action::Reload(i));
                            }
                        } else if primary_button(ui, "Retry").clicked() {
                            actions.push(Action::Reload(i));
                        }
                        if text_button(ui, "Copy details").clicked() {
                            actions.push(Action::Copy(details.clone()));
                        }
                        if text_button(ui, "Close tab").clicked() {
                            actions.push(Action::Close(i));
                        }
                    });
                }
                if let Some((text, error)) = &tab.convert.message {
                    ui.add_space(8.0);
                    ui.label(RichText::new(text).color(if *error { color } else { t.muted }));
                }
                if *convertible {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Convert writes a UTF-8 copy next to the file and opens it. \
                             The original isn't changed.",
                        )
                        .size(theme::fonts::SMALL_SIZE)
                        .color(t.faint),
                    );
                }
                banner::details(ui, ("failed_details", tab.id), details);
            });
        }
        TabState::Cancelled => centered(ui, |ui| {
            ui.label(RichText::new("Indexing cancelled.").color(theme::tokens(ui).text));
            ui.add_space(12.0);
            if primary_button(ui, "Retry").clicked() {
                actions.push(Action::Reload(i));
            }
        }),
    }
    rows_drawn
}

/// A thin accent progress bar (6 px), at most 420 wide.
fn progress_bar(ui: &mut egui::Ui, fraction: f32, t: &theme::Tokens) {
    let w = ui.available_width().min(420.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 6.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, t.field);
    let mut done = rect;
    done.set_width(rect.width() * fraction.clamp(0.0, 1.0));
    ui.painter().rect_filled(done, 3.0, t.accent);
}

/// Buttons side by side, centred as a group.
fn buttons_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    super::buttons::row(ui, egui::Align::Center, add);
}

fn centered(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.25).min(200.0));
        ui.set_max_width(640.0);
        add(ui);
    });
}
