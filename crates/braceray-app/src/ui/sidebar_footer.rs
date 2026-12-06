//! The sidebar's footer: Settings, and the Help menu (keyboard shortcuts, About).

use eframe::egui::{self, Rect, Role, Sense, Stroke, pos2, vec2};

use super::{HELP, HELP_ABOUT, HELP_SHORTCUTS, ITEM_HEIGHT, Item, Look, paint_item};
use crate::theme::Tokens;
use crate::ui::icons::{self, Icon};
use crate::ui::{Action, label_icon};

/// Paints the footer at the bottom of the sidebar and records its clicks.
pub(super) fn footer(
    ui: &mut egui::Ui,
    t: &Tokens,
    settings_open: bool,
    actions: &mut Vec<Action>,
) {
    let rect = Rect::from_min_max(
        pos2(
            ui.max_rect().left(),
            ui.max_rect().bottom() - ITEM_HEIGHT - 10.0,
        ),
        pos2(ui.max_rect().right(), ui.max_rect().bottom() - 10.0),
    );
    ui.painter()
        .hline(rect.x_range(), rect.top() - 6.0, Stroke::new(1.0, t.line));
    let help_rect = Rect::from_min_size(
        pos2(rect.right() - icons::BUTTON, rect.top() + 1.0),
        vec2(icons::BUTTON, icons::BUTTON),
    );
    let settings_rect = Rect::from_min_max(rect.min, pos2(help_rect.left() - 4.0, rect.bottom()));
    let r = ui
        .interact(
            settings_rect,
            egui::Id::unique("sidebar_settings"),
            Sense::click(),
        )
        .on_hover_text("Settings");
    label_icon(&r, Role::Button, "Settings");
    paint_item(
        ui,
        t,
        settings_rect,
        Item {
            icon: Icon::Gear,
            name: "Settings",
            trailing: None,
            look: if settings_open {
                Look::Selected
            } else {
                Look::Normal
            },
            reserve: 0.0,
        },
    );
    if r.clicked() {
        actions.push(Action::ToggleSettings);
    }
    let help = ui
        .scope_builder(egui::UiBuilder::new().max_rect(help_rect), |ui| {
            icons::button(
                ui,
                Icon::Help,
                HELP,
                "Help: keyboard shortcuts, about Braceray",
                false,
            )
        })
        .inner;
    egui::Popup::menu(&help).show(|ui| {
        if ui.button(HELP_SHORTCUTS).clicked() {
            actions.push(Action::ToggleShortcuts);
            ui.close();
        }
        if ui.button(HELP_ABOUT).clicked() {
            actions.push(Action::ToggleAbout);
            ui.close();
        }
    });
}
