//! Comparisons in the sidebar's *Open* section (step 18): "a.json vs b.json" with the
//! run's state, and the compare button next to "+".

use eframe::egui::{self, Rect, Role, Sense, pos2};

use super::{Item, Look, item_rect, paint_item, trailing_button};
use crate::compare::CompareView;
use crate::format;
use crate::theme::{Platform, Tokens};
use crate::ui::icons::{self, Icon};
use crate::ui::{Action, label_icon};

/// Accessible name of the compare button next to *Open*.
pub const COMPARE_FILES: &str = "Compare two files";

/// Accessible name of a comparison's close button.
pub fn compare_close_label(title: &str) -> String {
    format!("Close comparison {title}")
}

/// The compare button in the *Open* header.
pub(super) fn new_button(ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let r = icons::sized_button(
        ui,
        Icon::Compare,
        COMPARE_FILES,
        COMPARE_FILES,
        false,
        22.0,
        14.0,
    );
    if r.clicked() {
        actions.push(Action::NewCompare(None, None));
    }
}

/// One comparison: click shows it, × closes it.
pub(super) fn item(
    ui: &mut egui::Ui,
    t: &Tokens,
    i: usize,
    view: &CompareView,
    selected: bool,
    actions: &mut Vec<Action>,
) {
    let (rect, _) = item_rect(ui);
    let hovered = ui.rect_contains_pointer(rect);
    let show_close = hovered || selected;
    let title = view.title();
    let click_rect = Rect::from_min_max(rect.min, pos2(rect.right() - 28.0, rect.bottom()));
    let response = ui
        .interact(
            click_rect,
            egui::Id::unique(("sidebar_compare", view.id)),
            Sense::click(),
        )
        .on_hover_text(format!("Comparison: {title}"));
    label_icon(&response, Role::Tab, &title);
    response.widget_info(|| egui::WidgetInfo::selected(Role::Tab, true, selected, &title));
    let status = if let Some(p) = view.progress() {
        Some((format!("{:.0} %", p * 100.0), t.faint))
    } else if view.error.is_some() {
        Some(("!".to_owned(), t.error))
    } else {
        view.outcome
            .as_ref()
            .map(|o| (format::group_digits(o.diff.counts.total()), t.faint))
    };
    let trailing = if show_close { None } else { status.as_ref() };
    paint_item(
        ui,
        t,
        rect,
        Item {
            icon: Icon::Compare,
            name: &title,
            trailing: trailing.map(|(s, c)| (s.as_str(), *c)),
            look: if selected {
                Look::Selected
            } else {
                Look::Normal
            },
            reserve: if show_close { 22.0 } else { 0.0 },
        },
    );
    let mac = Platform::current() == Platform::Mac;
    let close = trailing_button(
        ui,
        rect,
        egui::Id::unique(("sidebar_compare_close", view.id)),
        &compare_close_label(&title),
        show_close,
        (selected && mac).then_some(t.on_accent),
    )
    .on_hover_text("Close (Ctrl/Cmd+W)");
    if close.clicked() || response.middle_clicked() {
        actions.push(Action::CloseCompare(i));
    } else if response.clicked() {
        actions.push(Action::FocusCompare(i));
    }
}
