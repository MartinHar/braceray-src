//! Message strip with a coloured bar, copyable details and actions (one primary button,
//! the others as text buttons).

use eframe::egui::{self, RichText};

use super::Action;
use super::empty::{primary_button, text_button};
use crate::tab::{Banner, BannerKind};
use crate::theme;

/// Draws `banner` of tab `tab`. `browse_invalid` hides "Open anyway" once chosen.
pub fn show(
    ui: &mut egui::Ui,
    tab: usize,
    banner: &Banner,
    browse_invalid: bool,
    actions: &mut Vec<Action>,
) {
    let t = theme::tokens(ui);
    let color = match banner.kind {
        BannerKind::InvalidJson => t.error,
        BannerKind::FileChanged => t.warn,
        BannerKind::LooksLikeJsonLines => t.accent,
    };
    // A quiet strip across the content: no tint (text keeps its contrast), a coloured bar
    // on the left, a line below.
    let r = egui::Frame::new()
        .fill(t.panel)
        .inner_margin(egui::Margin {
            left: 17,
            right: 14,
            top: 8,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&banner.message).color(t.text));
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                match banner.kind {
                    BannerKind::InvalidJson if !browse_invalid => {
                        if primary_button(ui, "Open anyway").clicked() {
                            actions.push(Action::OpenAnyway(tab));
                        }
                    }
                    BannerKind::InvalidJson => {}
                    BannerKind::FileChanged => {
                        if primary_button(ui, "Reload").clicked() {
                            actions.push(Action::Reload(tab));
                        }
                    }
                    BannerKind::LooksLikeJsonLines => {
                        if primary_button(ui, "View as records").clicked() {
                            actions.push(Action::SetJsonLines(tab, true));
                        }
                        if text_button(ui, "No, treat as JSON").clicked() {
                            actions.push(Action::SetJsonLines(tab, false));
                        }
                    }
                }
                if text_button(ui, "Copy details").clicked() {
                    actions.push(Action::Copy(banner.details.clone()));
                }
                if text_button(ui, "Dismiss").clicked() {
                    actions.push(Action::DismissBanner(tab));
                }
            });
            details(ui, ("banner_details", tab), &banner.details);
        })
        .response
        .rect;
    let bar = egui::Rect::from_min_size(r.min, egui::vec2(3.0, r.height()));
    ui.painter().rect_filled(bar, 0.0, color);
    ui.painter().hline(
        r.x_range(),
        r.bottom() - 0.5,
        egui::Stroke::new(1.0, t.line),
    );
}

/// A collapsible, selectable "Details" block.
pub fn details(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, text: &str) {
    egui::CollapsingHeader::new("Details")
        .id_salt(id)
        .default_open(false)
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).monospace()).selectable(true));
        });
}
