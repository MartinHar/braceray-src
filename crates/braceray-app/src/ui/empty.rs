//! The window with no open file: a centred drop hint with one primary button. Recent
//! files are in the sidebar.

use eframe::egui::{self, RichText};

use super::Action;
use super::icons::{self, Icon};
use crate::theme;

/// Text of the drop zone.
pub const DROP_HINT: &str = "Drop a JSON file here";
/// Label of the primary button.
pub const OPEN: &str = "Open file…";
/// Label of the compare link.
pub const COMPARE: &str = "Compare two files…";

/// Draws the empty state.
pub fn show(ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let t = theme::tokens(ui);
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.3 - 60.0).max(16.0));
        icons::show(ui, Icon::Braces, 40.0, t.accent);
        ui.add_space(14.0);
        ui.label(
            RichText::new(DROP_HINT)
                .font(theme::fonts::semibold(17.0))
                .color(t.text),
        );
        ui.add_space(4.0);
        ui.label(RichText::new("Any size. The file is never loaded into memory.").color(t.muted));
        ui.add_space(16.0);
        if primary_button(ui, OPEN).clicked() {
            actions.push(Action::OpenDialog);
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!("or press {}", super::toolbar::shortcut(ui, "O")))
                .size(theme::fonts::SMALL_SIZE)
                .color(t.faint),
        );
        ui.add_space(14.0);
        if text_button(ui, COMPARE).clicked() {
            actions.push(Action::NewCompare(None, None));
        }
    });
}

/// The one accent-filled button of a screen.
pub fn primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let t = theme::tokens(ui);
    ui.add(
        egui::Button::new(RichText::new(text).color(t.on_accent).strong())
            .fill(t.accent)
            .stroke(egui::Stroke::NONE)
            .corner_radius(theme::ROUNDING)
            .min_size(egui::vec2(0.0, 32.0)),
    )
}

/// A secondary action drawn as accent-coloured text (no frame until hovered).
pub fn text_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let t = theme::tokens(ui);
    ui.add(
        egui::Button::new(RichText::new(text).color(t.accent_text))
            .frame_when_inactive(false)
            .min_size(egui::vec2(0.0, 28.0)),
    )
}
