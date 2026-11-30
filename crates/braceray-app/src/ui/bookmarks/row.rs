//! One bookmark row: star, label (or the rename field), path and line, the ✕ button,
//! and its part of a drag.

use eframe::egui::{self, FontId, Key, Rect, Role, Sense, Stroke, TextStyle, pos2, vec2};

use super::{
    Action, BookmarkAction, Drag, NOT_FOUND, PanelState, RENAME, ROW_HEIGHT, delete_label,
};
use crate::bookmarks::Item;
use crate::format;
use crate::theme::{self, Platform, Tokens};
use crate::ui::icons::{self, Icon};
use crate::ui::label_icon;

#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    t: &Tokens,
    tab_id: u64,
    i: usize,
    item: &Item,
    selected: bool,
    panel: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    let label = item.bookmark.label.as_str();
    let hovered = ui.rect_contains_pointer(rect);
    let show_delete = hovered || selected;
    let click_rect = Rect::from_min_max(rect.min, pos2(rect.right() - 28.0, rect.bottom()));
    let id = egui::Id::unique(("bookmark_row", tab_id, i));
    let response = ui
        .interact(click_rect, id, Sense::click_and_drag())
        .on_hover_text(format!(
            "{}\nClick to show · double-click to rename · drag to reorder",
            item.bookmark.jsonpath
        ));
    response.widget_info(|| egui::WidgetInfo::selected(Role::ListItem, true, selected, label));

    let mac = Platform::current() == Platform::Mac;
    let on_accent = selected && mac;
    let p = ui.painter();
    if ui.is_rect_visible(rect) {
        if on_accent {
            p.rect_filled(rect, theme::ROUNDING, t.accent);
        } else if selected {
            p.rect_filled(rect, 5.0, t.hover);
            let bar = Rect::from_min_size(
                pos2(rect.left(), rect.top() + 10.0),
                vec2(3.0, rect.height() - 20.0),
            );
            p.rect_filled(bar, 2.0, t.accent);
        } else if hovered {
            p.rect_filled(rect, theme::ROUNDING, t.hover);
        }
        let missing = item.at.is_none();
        let star = match (on_accent, missing) {
            (true, _) => t.on_accent,
            (false, true) => t.faint,
            (false, false) => t.accent,
        };
        icons::star(p, pos2(rect.left() + 16.0, rect.top() + 13.0), 6.0, star);
        let left = rect.left() + 32.0;
        let right = rect.right() - 8.0 - if show_delete { 22.0 } else { 0.0 };
        let (fg, sub) = if on_accent {
            (t.on_accent, t.on_accent)
        } else {
            (t.text, t.faint)
        };
        let renaming = panel
            .renaming
            .as_ref()
            .is_some_and(|r| r.tab_id == tab_id && r.index == i);
        // While renaming, the field takes the row's middle instead of the two lines.
        if !renaming {
            let font = ui
                .style()
                .text_styles
                .get(&TextStyle::Body)
                .cloned()
                .unwrap_or_else(|| FontId::proportional(theme::fonts::UI_SIZE));
            line(ui, label, font, fg, left, right, rect.top() + 13.0);
            let detail = match item.at {
                Some(at) => format!(
                    "{} · line {}",
                    item.bookmark.jsonpath,
                    format::group_digits(at.line)
                ),
                None => format!("{NOT_FOUND} · {}", item.bookmark.jsonpath),
            };
            let detail_color = if missing && !on_accent { t.warn } else { sub };
            let small = FontId::proportional(theme::fonts::SMALL_SIZE);
            let y = rect.top() + 29.0;
            line(ui, &detail, small, detail_color, left, right, y);
        }
    }
    rename_field(ui, rect, tab_id, i, panel, actions);

    if response.double_clicked() {
        panel.start_rename(tab_id, i, label);
    } else if response.clicked() {
        actions.push(Action::Bookmark(BookmarkAction::Jump(i)));
    }
    if response.drag_started() {
        panel.drag = Some(Drag {
            tab_id,
            from: i,
            to: i,
        });
    }
    if let Some(d) = &mut panel.drag
        && let Some(pos) = ui.ctx().pointer_hover_pos()
        && rect.y_range().contains(pos.y)
    {
        d.to = if pos.y < rect.center().y { i } else { i + 1 };
    }
    if let Some(d) = panel.drag
        && d.to != d.from
        && d.to != d.from + 1
        && (d.to == i || d.to == i + 1)
    {
        let y = if d.to == i { rect.top() } else { rect.bottom() };
        ui.painter()
            .hline(rect.x_range(), y, Stroke::new(2.0, t.accent));
    }

    let delete = trailing(
        ui,
        rect,
        id.with("delete"),
        &delete_label(label),
        show_delete,
        on_accent,
        t,
    );
    if delete.clicked() {
        actions.push(Action::Bookmark(BookmarkAction::Delete(i)));
    }
}

/// One line of text, truncated between `left` and `right`, centred on `y`.
fn line(
    ui: &egui::Ui,
    text: &str,
    font: FontId,
    color: egui::Color32,
    left: f32,
    right: f32,
    y: f32,
) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(0.0));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter()
        .galley(pos2(left, y - g.size().y / 2.0), g, color);
}

/// The inline name editor of the row being renamed: Enter or leaving the field saves,
/// Esc cancels.
fn rename_field(
    ui: &mut egui::Ui,
    rect: Rect,
    tab_id: u64,
    i: usize,
    panel: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    let Some(r) = panel
        .renaming
        .as_mut()
        .filter(|r| r.tab_id == tab_id && r.index == i)
    else {
        return;
    };
    let field = Rect::from_min_max(
        pos2(rect.left() + 28.0, rect.center().y - 12.0),
        pos2(rect.right() - 30.0, rect.center().y + 12.0),
    );
    let edit = ui
        .scope_builder(egui::UiBuilder::new().max_rect(field), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut r.text)
                    .id(egui::Id::unique(("bookmark_rename", tab_id, i)))
                    .desired_width(field.width())
                    .margin(vec2(4.0, 1.0)),
            )
        })
        .inner;
    label_icon(&edit, Role::TextInput, RENAME);
    if !r.focused {
        r.focused = true;
        edit.request_focus();
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit.id) {
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(r.text.chars().count()),
            );
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), edit.id);
        }
        return;
    }
    if edit.lost_focus() {
        let cancel = ui.input(|inp| inp.key_pressed(Key::Escape));
        if !cancel {
            actions.push(Action::Bookmark(BookmarkAction::Rename(i, r.text.clone())));
        }
        panel.renaming = None;
    }
}

/// The ✕ at the right end of a row. Always registered (keyboard, screen readers, tests),
/// painted only when `visible`.
fn trailing(
    ui: &mut egui::Ui,
    row: Rect,
    id: egui::Id,
    label: &str,
    visible: bool,
    on_accent: bool,
    t: &Tokens,
) -> egui::Response {
    let rect = Rect::from_center_size(pos2(row.right() - 15.0, row.center().y), vec2(20.0, 20.0));
    let r = ui
        .interact(rect, id, Sense::click())
        .on_hover_text("Delete (Del)");
    label_icon(&r, Role::Button, label);
    if visible || r.has_focus() {
        if r.hovered() {
            let fill = if on_accent {
                egui::Color32::from_white_alpha(40)
            } else {
                t.line
            };
            ui.painter().rect_filled(rect, 5.0, fill);
        }
        let color = if on_accent {
            t.on_accent
        } else if r.hovered() {
            t.text
        } else {
            t.muted
        };
        icons::paint(ui.painter(), rect.shrink(4.0), Icon::Close, color);
    }
    r
}
