//! Top bar: open button, one tab per file, settings and help.

use eframe::egui::{self, RichText, Role};

use super::{Action, PaneMode, label_icon, pane_key};
use crate::tab::{OpenDocument, TabState};
use crate::theme;

/// Help menu entry that opens the keyboard shortcuts.
pub const HELP_SHORTCUTS: &str = "Keyboard shortcuts";
/// Help menu entry that opens the About dialog.
pub const HELP_ABOUT: &str = "About Braceray";

/// Draws the toolbar and the tab strip.
pub fn show(
    ui: &mut egui::Ui,
    tabs: &[OpenDocument],
    active: usize,
    mode: PaneMode,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        if ui
            .button("Open file…")
            .on_hover_text(format!("Open a JSON file ({})", shortcut(ui, "O")))
            .clicked()
        {
            actions.push(Action::OpenDialog);
        }
        ui.separator();

        egui::ScrollArea::horizontal()
            .id_salt("tab_strip")
            .max_width(ui.available_width() - 210.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, tab) in tabs.iter().enumerate() {
                        tab_button(ui, i, tab, i == active, actions);
                    }
                });
            });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let help = ui
                .menu_button("?", |ui| {
                    if ui.button(HELP_SHORTCUTS).clicked() {
                        actions.push(Action::ToggleShortcuts);
                    }
                    if ui.button(HELP_ABOUT).clicked() {
                        actions.push(Action::ToggleAbout);
                    }
                })
                .response
                .on_hover_text("Help: keyboard shortcuts (?), about Braceray");
            label_icon(&help, Role::Button, "Help");
            let gear = ui.button("Settings").on_hover_text("Settings");
            if gear.clicked() {
                actions.push(Action::ToggleSettings);
            }
            ui.separator();
            // Right to left: Raw is drawn first so the order reads "Tree Split Raw".
            for m in PaneMode::ALL.into_iter().rev() {
                let key = match pane_key(m) {
                    egui::Key::Num1 => "1",
                    egui::Key::Num2 => "2",
                    _ => "3",
                };
                let b = ui
                    .add(egui::Button::selectable(m == mode, m.label()))
                    .on_hover_text(format!("{} ({})", m.label(), shortcut(ui, key)));
                label_icon(&b, Role::RadioButton, &mode_label(m));
                if b.clicked() {
                    actions.push(Action::SetPaneMode(m));
                }
            }
        });
    });
}

fn tab_button(
    ui: &mut egui::Ui,
    i: usize,
    tab: &OpenDocument,
    selected: bool,
    actions: &mut Vec<Action>,
) {
    let marker = match tab.state {
        TabState::Opening | TabState::Indexing { .. } => "… ",
        TabState::Failed { .. } => "! ",
        _ if tab.banner.is_some() => "! ",
        _ => "",
    };
    let frame = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 2))
        .corner_radius(theme::ROUNDING)
        .fill(if selected {
            ui.visuals().selection.bg_fill
        } else {
            ui.visuals().faint_bg_color
        });
    frame.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let text = RichText::new(format!("{marker}{}", tab.name));
            let label = ui
                .add(egui::Button::selectable(selected, text).frame(false))
                .on_hover_text(tab.path.display().to_string());
            if label.clicked() {
                actions.push(Action::Focus(i));
            }
            if label.middle_clicked() {
                actions.push(Action::Close(i));
            }
            let close = ui
                .add(egui::Button::new("×").frame(false).small())
                .on_hover_text("Close tab");
            label_icon(&close, Role::Button, &format!("Close {}", tab.name));
            if close.clicked() {
                actions.push(Action::Close(i));
            }
        });
    });
}

/// Accessible name of a pane mode button: "Tree view", "Split view", "Raw view".
pub fn mode_label(mode: PaneMode) -> String {
    format!("{} view", mode.label())
}

/// `"⌘O"` on macOS, `"Ctrl+O"` elsewhere.
pub fn shortcut(ui: &egui::Ui, key: &str) -> String {
    if ui.ctx().os() == egui::os::OperatingSystem::Mac {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}
