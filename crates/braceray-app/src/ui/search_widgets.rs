//! Small widgets of the search field: the text toggles (`Aa`, `ab`, `.*`, `$`), the scope
//! chip, the error box under the field (with a caret for JSONPath) and the JSONPath
//! examples.

use eframe::egui::{self, RichText, Role};

use super::icons::{self, Icon};
use crate::settings::ScopeChoice;
use crate::theme;

use super::search::{SCOPE, SCOPE_TIP};

/// A small text toggle inside the field (`Aa`, `ab`, `.*`): faint, accent when on.
pub(super) fn tiny_toggle(
    ui: &mut egui::Ui,
    value: &mut bool,
    text: &str,
    name: &str,
    tip: &str,
) -> egui::Response {
    let t = theme::tokens(ui);
    let font = egui::FontId::new(11.0, egui::FontFamily::Monospace);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, t.faint);
    let size = egui::vec2(galley.size().x + 10.0, 20.0);
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
    let r = r.on_hover_text(tip);
    r.widget_info(|| egui::WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *value, name));
    if r.clicked() {
        *value = !*value;
    }
    if ui.is_rect_visible(rect) {
        let (fill, color) = if *value {
            (t.accent_soft, t.accent_text)
        } else if r.hovered() && ui.is_enabled() {
            (t.hover, t.text)
        } else if ui.is_enabled() {
            (egui::Color32::TRANSPARENT, t.muted)
        } else {
            (egui::Color32::TRANSPARENT, t.faint.gamma_multiply(0.55))
        };
        ui.painter().rect_filled(rect, 5.0, fill);
        let pos = rect.center() - galley.size() / 2.0;
        ui.painter().galley(pos, galley, color);
    }
    r
}

/// Menu labels of the scope choices.
fn scope_menu_label(s: ScopeChoice) -> &'static str {
    match s {
        ScopeChoice::All => "Keys and values",
        ScopeChoice::Keys => "Keys only",
        ScopeChoice::Values => "Values only",
    }
}

/// The scope chip (`All ▾`, accent when not All) and its menu. `compact`: only the
/// chevron (`K ▾` / `V ▾` when a scope is chosen).
pub(super) fn scope_chip(ui: &mut egui::Ui, scope: &mut ScopeChoice, compact: bool) {
    let t = theme::tokens(ui);
    let font = egui::FontId::proportional(11.5);
    let text = match (compact, *scope) {
        (false, s) => s.label(),
        (true, ScopeChoice::All) => "",
        (true, ScopeChoice::Keys) => "K",
        (true, ScopeChoice::Values) => "V",
    };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, t.muted);
    let pad = if text.is_empty() { 16.0 } else { 22.0 };
    let size = egui::vec2(galley.size().x + pad, 20.0);
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
    let r = if compact {
        r.on_hover_text(format!(
            "{SCOPE}: {}. {SCOPE_TIP}",
            scope_menu_label(*scope)
        ))
    } else {
        r.on_hover_text(SCOPE_TIP)
    };
    let value = scope.label();
    r.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(Role::ComboBox, true, SCOPE);
        info.current_text_value = Some(value.to_owned());
        info
    });
    let popup_id = egui::Popup::default_response_id(&r);
    if r.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }
    if ui.is_rect_visible(rect) {
        let on = *scope != ScopeChoice::All;
        let (fill, color) = if on {
            (t.accent_soft, t.accent_text)
        } else if r.hovered() {
            (t.hover, t.text)
        } else {
            (egui::Color32::TRANSPARENT, t.muted)
        };
        ui.painter().rect_filled(rect, 5.0, fill);
        let pos = egui::pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(pos, galley, color);
        let chevron = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            egui::vec2(10.0, 10.0),
        );
        icons::paint(ui.painter(), chevron, Icon::ChevronDown, color);
    }
    egui::Popup::new(popup_id, ui.ctx().clone(), rect, ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .open_memory(None)
        .show(|ui| {
            ui.set_min_width(150.0);
            for choice in ScopeChoice::ALL {
                if ui
                    .selectable_label(*scope == choice, scope_menu_label(choice))
                    .clicked()
                {
                    *scope = choice;
                    ui.close();
                }
            }
        });
}

/// JSONPath examples: (query, what it selects).
pub const EXAMPLES: &[(&str, &str)] = &[
    ("$..price", "every \"price\", at any depth"),
    ("$.items[*].email", "the email of every item"),
    ("$.items[0]", "the first item (-1: the last)"),
    ("$.items[0:10]", "items 0 to 9 (slices: [::2], [-5:])"),
    ("$['a key', 'b']", "members by name"),
    ("$.items[?@.price > 10]", "items whose price is above 10"),
    (
        "$.items[?@.tags[0] == 'vip']",
        "comparisons: == != < <= > >=",
    ),
    (
        "$.items[?@.email && !@.closed]",
        "has an email and isn't closed",
    ),
    (
        "$[?length(@.tags) > 2]",
        "functions: length count match search value",
    ),
    (
        "$[?match(@.email, '.*@example\\.com')]",
        "whole-string regex (search: anywhere)",
    ),
];

/// Note above the examples in a JSON Lines file.
pub const RECORDS_NOTE: &str =
    "JSON Lines: $ is each record, so $.level gives the level of every line.";

/// Accessible name of the examples box.
pub const EXAMPLES_NAME: &str = "JSONPath examples";

/// The JSONPath examples popup under the search field (`field`: the field's response).
/// It opens when `open` turns true and closes on a click outside, on a pick (which puts
/// the example in the field) or when `allowed` turns false (the text changed). Losing
/// the field's focus doesn't close it: the click on an example takes the focus.
/// `records`: the file is JSON Lines, where `$` is each record (said above the list).
pub fn show_examples(
    ui: &egui::Ui,
    field: &egui::Response,
    rect: egui::Rect,
    (open, allowed): (bool, bool),
    records: bool,
    actions: &mut Vec<super::Action>,
) {
    let id = field.id.with("jsonpath_examples");
    let ctx = ui.ctx();
    let was = ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    if open && !was {
        egui::Popup::open_id(ctx, id);
    } else if !allowed && egui::Popup::is_id_open(ctx, id) {
        egui::Popup::close_id(ctx, id);
    }
    ctx.data_mut(|d| d.insert_temp(id, open));
    egui::Popup::new(id, ctx.clone(), rect, ui.layer_id())
        .kind(egui::PopupKind::Popup)
        .open_memory(None)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let t = theme::tokens(ui);
            ui.set_width(rect.width().max(320.0));
            ui.label(RichText::new("JSONPath examples").size(12.0).color(t.muted))
                .widget_info(|| egui::WidgetInfo::labeled(Role::Label, true, EXAMPLES_NAME));
            if records {
                ui.label(RichText::new(RECORDS_NOTE).size(11.5).color(t.accent_text));
            }
            for (q, what) in EXAMPLES {
                ui.horizontal(|ui| {
                    let b = ui.add(
                        egui::Button::new(RichText::new(*q).monospace().size(12.0)).frame(false),
                    );
                    if b.clicked() {
                        actions.push(super::Action::SearchHistory((*q).to_owned()));
                        ui.close();
                    }
                    ui.label(RichText::new(*what).size(11.5).color(t.faint));
                });
            }
        });
}

/// The message of an invalid query right under the search field at `field`. With a
/// `caret` (the query text and the character position of the problem) the query is shown
/// above the message with a `^` under that character.
pub fn show_error(
    ctx: &egui::Context,
    field: egui::Rect,
    message: &str,
    caret: Option<(&str, usize)>,
) {
    egui::Area::new(egui::Id::unique("search_error"))
        .order(egui::Order::Foreground)
        .fixed_pos(field.left_bottom() + egui::vec2(0.0, 4.0))
        .interactable(false)
        .show(ctx, |ui| {
            let t = theme::tokens(ui);
            egui::Frame::new()
                .fill(t.bg)
                .stroke(egui::Stroke::new(1.0, t.error))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_max_width(field.width().max(240.0));
                    if let Some((text, pos)) = caret {
                        let (line, under) = caret_lines(text, pos);
                        let mono = |s: String, c| RichText::new(s).monospace().size(12.0).color(c);
                        ui.add(egui::Label::new(mono(line, t.text)).extend());
                        ui.add(egui::Label::new(mono(under, t.error)).extend());
                    }
                    ui.add(egui::Label::new(
                        RichText::new(message).size(12.0).color(t.error),
                    ));
                });
        });
}

/// Characters of a long query shown around the caret.
const CARET_WINDOW: usize = 48;

/// The query (cut to a window around `pos` when long, with `…`) and a line with `^` under
/// character `pos` (one past the end for "end of the query").
pub fn caret_lines(text: &str, pos: usize) -> (String, String) {
    let chars: Vec<char> = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let pos = pos.min(chars.len());
    let start = pos.saturating_sub(CARET_WINDOW * 2 / 3);
    let end = (start + CARET_WINDOW).min(chars.len());
    let mut line: String = chars[start..end].iter().collect();
    let mut col = pos - start;
    if start > 0 {
        line.insert(0, '…');
        col += 1;
    }
    if end < chars.len() {
        line.push('…');
    }
    (line, format!("{}^", " ".repeat(col)))
}

#[cfg(test)]
mod tests {
    use super::caret_lines;

    #[test]
    fn caret_under_the_character() {
        assert_eq!(
            caret_lines("$.a[1", 5),
            ("$.a[1".to_owned(), "     ^".to_owned())
        );
        assert_eq!(caret_lines("$['é'", 5).1, "     ^");
        let long = format!("$.{}x", "a".repeat(100));
        let (line, under) = caret_lines(&long, 102);
        assert!(line.starts_with('…') && !line.ends_with('…'));
        assert_eq!(line.chars().nth(under.len() - 1), Some('x'));
    }
}
