//! The setup page: the two files, how arrays pair, the options, what blocks the run, and
//! the Compare button (progress and Stop while it runs).

use braceray_core::diff::LCS_LIMIT;
use braceray_core::job::Repaint;
use eframe::egui::{self, Align, Layout, RichText, Stroke, vec2};

use super::{button, hint, section};
use crate::compare::{ArrayChoice, CompareView};
use crate::format;
use crate::tab::TabState;
use crate::theme;
use crate::ui::icons::{self, Icon};

/// Label of the Compare button.
pub const COMPARE: &str = "Compare";
/// Label of the Stop button.
pub const STOP: &str = "Stop";
/// Accessible name of the swap button.
pub const SWAP: &str = "Swap A and B";

/// Accessible name of a side's Choose button.
pub fn choose_label(side: usize) -> String {
    format!("Choose file {}", ["A", "B"][side])
}

/// Widest the page content gets.
const MAX_WIDTH: f32 = 980.0;

pub(super) fn show(ui: &mut egui::Ui, view: &mut CompareView, repaint: &Repaint) {
    let t = theme::tokens(ui);
    egui::Panel::bottom(egui::Id::unique(("compare_setup_bar", view.id)))
        .exact_size(56.0)
        .frame(
            egui::Frame::new()
                .fill(t.toolbar)
                .inner_margin(egui::Margin::symmetric(24, 0)),
        )
        .show(ui, |ui| bottom_bar(ui, view, repaint));
    egui::ScrollArea::vertical()
        .id_salt(("compare_setup", view.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // At least 24 px on both sides, centred beyond MAX_WIDTH. (A margin is an
            // `i8`, so the centring pad is added as space instead.)
            let (content, pad) = centred(ui.available_width());
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(0, 28))
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.add_space(pad);
                        ui.vertical(|ui| {
                            ui.set_width(content);
                            page(ui, view, repaint);
                        });
                    });
                });
        });
}

/// Width of the page's content and the space left of it for a pane `avail` wide.
fn centred(avail: f32) -> (f32, f32) {
    let content = (avail - 48.0).clamp(0.0, MAX_WIDTH);
    (content, ((avail - content) / 2.0).floor())
}

fn page(ui: &mut egui::Ui, view: &mut CompareView, repaint: &Repaint) {
    let t = theme::tokens(ui);
    ui.label(
        RichText::new("Compare two files")
            .font(theme::fonts::semibold(22.0))
            .color(t.text),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new(
            "Finds what was added, removed and changed, structurally: whitespace never \
             counts. Neither file is loaded into memory.",
        )
        .color(t.muted),
    );
    ui.add_space(20.0);

    let col = ((ui.available_width() - 40.0) / 2.0).max(220.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        file_card(ui, view, 0, col, repaint);
        ui.vertical(|ui| {
            ui.add_space(42.0);
            let r = icons::sized_button(ui, Icon::Swap, SWAP, "Swap A and B", false, 24.0, 14.0);
            if r.clicked() {
                view.swap();
            }
        });
        file_card(ui, view, 1, col, repaint);
    });
    ui.add_space(24.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 40.0;
        // Full column width, so "Options" lines up with file B above.
        ui.allocate_ui_with_layout(vec2(col, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(col);
            arrays(ui, view);
        });
        ui.allocate_ui_with_layout(vec2(col, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(col);
            options(ui, view);
        });
    });
    ui.add_space(20.0);

    let blocker = view.blocker();
    if blocker.is_some() || view.error.is_some() {
        section(ui, "Before you start");
        ui.add_space(6.0);
        if let Some(b) = blocker {
            notice(ui, &b, false);
        }
        if let Some(e) = view.error.clone() {
            notice(ui, &e, true);
        }
    }
}

/// A tinted box with a message.
fn notice(ui: &mut egui::Ui, text: &str, error: bool) {
    let t = theme::tokens(ui);
    let (fg, bg) = if error {
        (t.error, t.removed_bg)
    } else {
        (t.changed, t.changed_bg)
    };
    egui::Frame::new()
        .fill(bg)
        .corner_radius(theme::ROUNDING)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(fg));
        });
    ui.add_space(6.0);
}

fn file_card(
    ui: &mut egui::Ui,
    view: &mut CompareView,
    side: usize,
    width: f32,
    repaint: &Repaint,
) {
    let t = theme::tokens(ui);
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        section(ui, ["File A (before)", "File B (after)"][side]);
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(t.panel2)
            .stroke(Stroke::new(1.0, t.line))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // The button first (right end), so the text only gets the room left of it.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let r = button(ui, "Choose…");
                    crate::ui::label_icon(&r, egui::Role::Button, &choose_label(side));
                    if r.clicked() {
                        view.choose(side, repaint);
                    }
                    ui.add_space(4.0);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        icons::show(ui, Icon::Braces, 16.0, t.accent);
                        let (name, status, bad) = describe(view, side);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(
                                egui::Label::new(
                                    RichText::new(name)
                                        .font(theme::fonts::semibold(13.0))
                                        .color(t.text),
                                )
                                .truncate(),
                            );
                            let color = if bad { t.error } else { t.faint };
                            let text = RichText::new(status)
                                .size(theme::fonts::SMALL_SIZE)
                                .color(color);
                            // A problem wraps so it can be read in full; a status is one line.
                            let label = if bad {
                                egui::Label::new(text).wrap()
                            } else {
                                egui::Label::new(text).truncate()
                            };
                            ui.add(label);
                        });
                    });
                });
            });
    });
}

/// `(name, status line, status is an error)` of side `side`.
fn describe(view: &CompareView, side: usize) -> (String, String, bool) {
    let Some(tab) = &view.sides[side] else {
        return (
            "No file chosen".to_owned(),
            "JSON or JSON Lines, any size".to_owned(),
            false,
        );
    };
    let name = tab.name.clone();
    let (status, bad) = match &tab.state {
        TabState::Opening => ("Opening…".to_owned(), false),
        TabState::Indexing { .. } => {
            let pct = tab.index_progress().map_or(0.0, |p| p.fraction * 100.0);
            (format!("Indexing… {pct:.0} %"), false)
        }
        TabState::Ready { doc, loaded } => {
            let size = format::bytes(doc.len());
            if !loaded.index.is_valid() {
                (format!("{size} · not valid JSON"), true)
            } else if let Some(r) = loaded.index.records() {
                (
                    format!("{size} · {} records", format::group_digits(r.len())),
                    false,
                )
            } else {
                (format!("{size} · ready"), false)
            }
        }
        TabState::Failed { message, .. } => (message.clone(), true),
        TabState::Cancelled => ("Indexing stopped".to_owned(), true),
    };
    (name, status, bad)
}

fn arrays(ui: &mut egui::Ui, view: &mut CompareView) {
    let t = theme::tokens(ui);
    section(ui, "Match array elements");
    ui.add_space(6.0);
    let s = &mut view.setup;
    ui.radio_value(&mut s.arrays, ArrayChoice::Index, "By position");
    indent_hint(
        ui,
        "Element 1 with element 1, and so on. An inserted element shifts the rest.",
    );
    ui.radio_value(&mut s.arrays, ArrayChoice::Key, "By key field");
    ui.horizontal(|ui| {
        ui.add_space(24.0);
        let field = ui.add_enabled(
            s.arrays == ArrayChoice::Key,
            egui::TextEdit::singleline(&mut s.key_field)
                .hint_text("id")
                .desired_width(140.0),
        );
        crate::ui::label_icon(&field, egui::Role::TextInput, "Key field");
        if field.gained_focus() {
            s.arrays = ArrayChoice::Key;
        }
    });
    if !view.suggestions.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_space(24.0);
            ui.label(
                RichText::new("Suggested:")
                    .size(theme::fonts::SMALL_SIZE)
                    .color(t.faint),
            );
            for k in view.suggestions.iter().take(6) {
                let on = s.arrays == ArrayChoice::Key && s.key_field == *k;
                let r = ui.selectable_label(on, RichText::new(k).size(theme::fonts::SMALL_SIZE));
                if r.clicked() {
                    s.key_field = k.clone();
                    s.arrays = ArrayChoice::Key;
                }
            }
        });
    }
    indent_hint(
        ui,
        "Objects with the same value of this field are compared, wherever they are in the array.",
    );
    ui.radio_value(&mut s.arrays, ArrayChoice::Lcs, "Best match");
    indent_hint(
        ui,
        &format!(
            "Finds elements inserted or removed in the middle. Arrays up to {} elements; \
             longer ones are compared by position.",
            format::group_digits(LCS_LIMIT)
        ),
    );
}

fn indent_hint(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 24,
            ..Default::default()
        })
        .show(ui, |ui| hint(ui, text));
    ui.add_space(6.0);
}

fn options(ui: &mut egui::Ui, view: &mut CompareView) {
    section(ui, "Options");
    ui.add_space(6.0);
    let s = &mut view.setup;
    ui.checkbox(&mut s.ignore_key_order, "Ignore key order");
    indent_hint(
        ui,
        "{\"a\":1,\"b\":2} and {\"b\":2,\"a\":1} count as the same. Off: shown as reordered.",
    );
    ui.checkbox(&mut s.numbers_by_value, "Compare numbers by value");
    indent_hint(
        ui,
        "1.50, 1.5 and 15e-1 count as the same (exact, no rounding).",
    );
}

fn bottom_bar(ui: &mut egui::Ui, view: &mut CompareView, repaint: &Repaint) {
    let t = theme::tokens(ui);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        if let Some(p) = view.progress() {
            if button(ui, STOP).clicked() {
                view.stop();
            }
            ui.add(
                egui::ProgressBar::new(p)
                    .desired_width(220.0)
                    .desired_height(6.0)
                    .fill(t.accent),
            );
            ui.label(RichText::new(format!("Comparing… {:.0} %", p * 100.0)).color(t.muted));
            return;
        }
        let blocked = view.blocker();
        let r = ui
            .add_enabled_ui(blocked.is_none(), |ui| {
                crate::ui::empty::primary_button(ui, &format!("  {COMPARE}  "))
            })
            .inner;
        crate::ui::label_icon(&r, egui::Role::Button, COMPARE);
        let r = match &blocked {
            Some(b) => r.on_disabled_hover_text(b),
            None => r,
        };
        if r.clicked() {
            view.run(repaint);
        }
        if view.outcome.is_some() && button(ui, "Back to results").clicked() {
            view.show_results = true;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_is_centred_with_equal_margins() {
        // Narrow: 24 px each side.
        assert_eq!(centred(800.0), (752.0, 24.0));
        // Wide: MAX_WIDTH, centred (more than an i8 margin could hold).
        let (content, pad) = centred(1800.0);
        assert_eq!(content, MAX_WIDTH);
        assert_eq!(pad, ((1800.0 - MAX_WIDTH) / 2.0).floor());
        assert!(pad > 127.0);
        // Never negative.
        assert_eq!(centred(10.0), (0.0, 5.0));
    }
}
