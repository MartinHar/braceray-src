//! The table's header row: click to sort (ascending → descending → none), drag the right
//! edge to resize, drag a header to move the column, right-click for the column list
//! (hide / show), "Scan all rows" and "Reset layout".

use braceray_core::job::Repaint;
use braceray_core::table::SortOrder;
use eframe::egui::{self, Align2, CursorIcon, FontId, Rect, Role, Sense, pos2, vec2};

use crate::table_view::{ColumnLayout, TableView};
use crate::theme;

/// Header context menu: reset the column layout.
pub const RESET_LAYOUT: &str = "Reset layout";
/// Width of the resize grip at a header's right edge.
const GRIP: f32 = 6.0;

/// Accessible name of a header: the column name, plus the sort direction.
pub fn header_label(name: &str, sort: Option<SortOrder>) -> String {
    match sort {
        Some(SortOrder::Ascending) => format!("{name}, sorted ascending"),
        Some(SortOrder::Descending) => format!("{name}, sorted descending"),
        None => name.to_owned(),
    }
}

/// Draws the header in `rect`; `cols_x` = visible (position, id, left x, width).
pub fn show(
    ui: &mut egui::Ui,
    table: &mut TableView,
    rect: Rect,
    num_w: f32,
    cols_x: &[(usize, usize, f32, f32)],
    tab_id: u64,
    repaint: &Repaint,
) {
    let t = theme::tokens(ui);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.panel);
    painter.hline(rect.x_range(), rect.bottom() - 0.5, (1.0, t.line));
    painter.text(
        pos2(rect.left() + num_w - 8.0, rect.center().y),
        Align2::RIGHT_CENTER,
        "#",
        FontId::proportional(12.0),
        t.faint,
    );
    painter.vline(rect.left() + num_w - 0.5, rect.y_range(), (1.0, t.line));
    let Some(columns) = table.level().columns.clone() else {
        return;
    };
    let clip = Rect::from_min_max(pos2(rect.left() + num_w, rect.top()), rect.max);
    let painter = ui.painter_at(clip);
    let drag_id = egui::Id::unique(("table_header_drag", tab_id));
    let dragging: Option<usize> = ui.data(|d| d.get_temp(drag_id));
    let sort = table.level().sort;
    let mut sort_click = None;
    let mut resize: Option<(usize, f32, bool)> = None;
    let mut drop_at: Option<(usize, usize)> = None;
    let mut menu_open = false;
    for &(pos, id, x, w) in cols_x {
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
        let name = columns.get(id).map_or("", |c| c.name.as_str());
        let dir = sort.filter(|(c, _)| *c == id).map(|(_, o)| o);
        let r = ui.interact(
            cell.intersect(clip),
            egui::Id::unique(("table_header", tab_id, id)),
            Sense::click_and_drag(),
        );
        let label = header_label(name, dir);
        r.widget_info(|| egui::WidgetInfo::labeled(Role::ColumnHeader, true, label.clone()));
        if r.hovered() || dragging == Some(pos) {
            painter.rect_filled(cell, 0.0, t.hover);
        }
        let arrow = match dir {
            Some(SortOrder::Ascending) => " ▲",
            Some(SortOrder::Descending) => " ▼",
            None => "",
        };
        let inner = cell.shrink2(vec2(8.0, 0.0));
        ui.painter_at(inner.intersect(clip)).text(
            pos2(inner.left(), cell.center().y),
            Align2::LEFT_CENTER,
            format!("{name}{arrow}"),
            theme::fonts::semibold(12.0),
            if dir.is_some() { t.accent_text } else { t.text },
        );
        painter.vline(cell.right() - 0.5, cell.y_range(), (1.0, t.line));
        let r = r.on_hover_text(match columns.get(id) {
            Some(c) => format!(
                "{} · in {} of {} scanned rows · click to sort",
                c.name,
                crate::format::group_digits(c.count),
                crate::format::group_digits(columns.scanned_rows())
            ),
            None => String::new(),
        });
        // Resize grip.
        let grip = Rect::from_min_max(
            pos2(cell.right() - GRIP, cell.top()),
            pos2(cell.right() + 2.0, cell.bottom()),
        );
        let g = ui.interact(
            grip,
            egui::Id::unique(("table_grip", tab_id, id)),
            Sense::drag(),
        );
        if g.hovered() || g.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if g.dragged() {
            resize = Some((id, w + g.drag_delta().x, false));
        }
        if g.drag_stopped() {
            resize = Some((id, w, true));
        }
        // Click sorts; dragging moves the column.
        if r.clicked() {
            sort_click = Some(id);
        }
        if r.drag_started() && !g.dragged() {
            ui.data_mut(|d| d.insert_temp(drag_id, pos));
        }
        if r.drag_stopped()
            && let Some(from) = dragging
            && let Some(p) = ui.ctx().pointer_interact_pos()
        {
            let to = cols_x
                .iter()
                .find(|(_, _, x, w)| p.x >= *x && p.x < x + w)
                .or_else(|| {
                    if p.x < clip.left() {
                        cols_x.first()
                    } else {
                        cols_x.last()
                    }
                })
                .map_or(from, |c| c.0);
            drop_at = Some((from, to));
        }
        r.context_menu(|ui| {
            menu_open = true;
            column_menu(ui, table, repaint);
        });
    }
    // Drop indicator while dragging a column.
    if let (Some(_), Some(p)) = (dragging, ui.ctx().pointer_interact_pos())
        && ui.input(|i| i.pointer.primary_down())
    {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        if let Some(&(_, _, x, _)) = cols_x.iter().find(|(_, _, x, w)| p.x >= *x && p.x < x + w) {
            painter.vline(x, rect.y_range(), (2.0, t.accent));
        }
    }
    if let Some((from, to)) = drop_at {
        ui.data_mut(|d| d.remove::<usize>(drag_id));
        if from != to {
            table.level_mut().layout.move_visible(from, to);
            table.layout_dirty = true;
        }
    } else if dragging.is_some() && !ui.input(|i| i.pointer.primary_down()) {
        ui.data_mut(|d| d.remove::<usize>(drag_id));
    }
    if let Some((id, w, done)) = resize {
        table.level_mut().layout.set_width(id, w);
        if done {
            table.layout_dirty = true;
        }
    } else if let Some(id) = sort_click {
        table.cycle_sort(id, repaint);
    }
}

/// Right-click menu of the header: show / hide columns, scan all rows, reset.
fn column_menu(ui: &mut egui::Ui, table: &mut TableView, repaint: &Repaint) {
    let Some(columns) = table.level().columns.clone() else {
        return;
    };
    ui.label(egui::RichText::new("Columns").strong());
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            let order: Vec<usize> = table.level().layout.order().to_vec();
            for id in order {
                let Some(c) = columns.get(id) else {
                    continue;
                };
                let mut shown = !table.level().layout.is_hidden(id);
                if ui.checkbox(&mut shown, &c.name).changed() {
                    table.level_mut().layout.set_hidden(id, !shown);
                    table.layout_dirty = true;
                }
            }
        });
    ui.separator();
    let exact = columns.is_exact() || columns.scanned_rows() >= columns.total_rows();
    if ui
        .add_enabled(!exact, egui::Button::new(super::table::SCAN_ALL))
        .clicked()
    {
        table.discover(true, repaint);
        ui.close();
    }
    if ui.button(RESET_LAYOUT).clicked() {
        table.level_mut().layout = ColumnLayout::new(&columns, None);
        table.layout_dirty = true;
        ui.close();
    }
}
