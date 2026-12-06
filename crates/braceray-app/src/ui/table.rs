//! The table view (step 16b): a strip with the drill-down breadcrumb and job status, a
//! header row, and a grid virtualized in both directions (only the rows and columns on
//! screen are read and drawn). The `#` column stays put while the others scroll.

use braceray_core::job::Repaint;
use braceray_core::nav::{Child, ValueKind};
use eframe::egui::{self, Align2, FontId, Rect, Role, Sense, pos2, vec2};

use super::Action;
use super::table_cells::{self, CellView};
use super::tree_row::Palette;
use super::vlist::SCROLLBAR;
use super::{table_header, table_keys, table_strip};
use crate::format;
use crate::search_view::TabSearch;
use crate::table_view::TableView;
use crate::theme;

/// Height of a row and of the header.
pub const ROW_HEIGHT: f32 = 24.0;
/// Height of the strip above the header.
pub const STRIP_HEIGHT: f32 = 30.0;
/// Accessible name of the vertical scrollbar.
pub const SCROLLBAR_LABEL: &str = "Table scrollbar";
/// The strip's "Scan all rows" button.
pub const SCAN_ALL: &str = "Scan all rows for columns";
/// The strip's filter toggle.
pub const ONLY_MATCHES: &str = "Only rows with matches";
/// The strip's CSV export button (step 17).
pub const EXPORT_CSV: &str = "Export as CSV…";
/// Cell padding left and right.
const PAD: f32 = 8.0;

/// What the table area needs besides the table itself.
pub struct TableContext<'a> {
    /// Stable id of the tab.
    pub tab_id: u64,
    /// Wakes the UI when a job finishes.
    pub repaint: &'a Repaint,
    /// Rows drawn this frame (debug overlay).
    pub rows_drawn: &'a mut usize,
    /// The table has the keyboard.
    pub keys: bool,
    /// The tab's search (match highlights, the filter toggle).
    pub search: &'a TabSearch,
}

/// What happened in the table this frame.
#[derive(Debug, Default)]
pub struct TableOut {
    /// The table was clicked (it takes the keyboard).
    pub focus: bool,
    /// A cell was selected: the tree selects the value starting here.
    pub select: Option<u64>,
}

/// Draws the table into the remaining space of `ui`.
pub fn show(
    ui: &mut egui::Ui,
    table: &mut TableView,
    cx: TableContext<'_>,
    actions: &mut Vec<Action>,
) -> TableOut {
    let mut out = TableOut::default();
    table_strip::strip(ui, table, &cx, actions);
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    if table.level().columns.is_none() {
        let t = theme::tokens(ui);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Reading columns…",
            FontId::proportional(13.0),
            t.muted,
        );
        return out;
    }
    let total = table.row_count().unwrap_or(0);
    let header = Rect::from_min_size(rect.min, vec2(rect.width() - SCROLLBAR, ROW_HEIGHT));
    let grid_w = rect.width() - SCROLLBAR;
    let num_w = number_width(total);
    let content_w: f32 = {
        let level = table.level();
        level
            .layout
            .visible()
            .iter()
            .map(|&id| level.layout.width(id))
            .sum()
    };
    let hbar = content_w > grid_w - num_w;
    let body = Rect::from_min_max(
        pos2(rect.left(), header.bottom()),
        pos2(
            rect.right() - SCROLLBAR,
            rect.bottom() - if hbar { SCROLLBAR } else { 0.0 },
        ),
    );
    let full_rows = ((body.height() / ROW_HEIGHT).floor() as u64).max(1);
    let max_scroll = total.saturating_sub(full_rows) as f64;
    let max_x = (content_w - (grid_w - num_w)).max(0.0);

    let ctx = ui.ctx().clone();
    if cx.keys && !ctx.egui_wants_keyboard_input() && !egui::Popup::is_any_open(&ctx) {
        table_keys::keyboard(&ctx, table, full_rows, total, cx.repaint, &mut out);
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
            actions.push(Action::CopyCells);
        }
    }

    // Scrolling: wheel (Shift or a sideways swipe scrolls horizontally), bring into view.
    if ui.rect_contains_pointer(rect) {
        let (d, shift) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.shift));
        let level = table.level_mut();
        if shift && d.x == 0.0 {
            level.scroll_x -= d.y;
        } else {
            level.scroll -= f64::from(d.y / ROW_HEIGHT);
            level.scroll_x -= d.x;
        }
    }
    table_keys::bring_into_view(table, full_rows, grid_w - num_w);
    let level = table.level_mut();
    super::vlist::scrollbar(
        ui,
        Rect::from_min_max(
            pos2(rect.left(), body.top()),
            pos2(rect.right(), body.bottom()),
        ),
        body,
        &mut level.scroll,
        total,
        full_rows,
        egui::Id::unique(("table_scrollbar", cx.tab_id)),
        SCROLLBAR_LABEL,
    );
    level.scroll = level.scroll.clamp(0.0, max_scroll);
    if hbar {
        table_strip::hscrollbar(ui, body, num_w, content_w, &mut level.scroll_x, cx.tab_id);
    }
    level.scroll_x = level.scroll_x.clamp(0.0, max_x);

    let first = level.scroll.floor() as u64;
    let offset = ((level.scroll - first as f64) as f32) * ROW_HEIGHT;
    let visible = ((body.height() / ROW_HEIGHT).ceil() as u64 + 1).min(total.saturating_sub(first));
    let rows = table.rows(first..first + visible, cx.repaint);
    *cx.rows_drawn = rows.rows.len();
    let font = FontId::monospace(theme::fonts::CODE_SIZE);
    let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0')).max(1.0);
    let palette = Palette::new(&theme::tokens(ui));
    fit_columns(ui, table, &rows, &font, &palette);

    // Visible columns: (position, id, left x, width).
    let cols_x = {
        let level = table.level();
        let mut x = rect.left() + num_w - level.scroll_x;
        let mut v = Vec::new();
        for (pos, &id) in level.layout.visible().iter().enumerate() {
            let w = level.layout.width(id);
            if x + w > rect.left() + num_w && x < rect.left() + grid_w {
                v.push((pos, id, x, w));
            }
            x += w;
            if x >= rect.left() + grid_w {
                break;
            }
        }
        v
    };
    table_header::show(ui, table, header, num_w, &cols_x, cx.tab_id, cx.repaint);

    let t = theme::tokens(ui);
    let doc = std::sync::Arc::clone(table.document());
    let nav = table.nav();
    let painter = ui.painter_at(body);
    let cells_clip = Rect::from_min_max(pos2(body.left() + num_w, body.top()), body.max);
    let cell_painter = ui.painter_at(cells_clip);
    let level = table.level();
    let selection = level.selection();
    let cursor = level.cursor;
    let mut clicked: Option<(u64, usize, bool, bool)> = None;
    let mut dragged_to: Option<(u64, usize)> = None;
    let mut drill: Option<(u64, usize, Child)> = None;
    for k in 0..visible {
        let display = first + k;
        let top = body.top() + k as f32 * ROW_HEIGHT - offset;
        let row_rect = Rect::from_min_size(pos2(body.left(), top), vec2(body.width(), ROW_HEIGHT));
        let element = level.element(display);
        let row = element.and_then(|e| rows.rows.iter().find(|r| r.index == e));
        if k % 2 == 1 {
            painter.rect_filled(row_rect, 0.0, t.hover.gamma_multiply(0.35));
        }
        // `#` column: the element index, or the file line for JSON Lines records.
        let number = match (element, level.array.records) {
            (Some(e), true) => nav
                .record_line(e)
                .map(|l| format!("#{}", format::group_digits(l))),
            (Some(e), false) => Some(format::group_digits(e)),
            (None, _) => None,
        };
        if let Some(n) = number {
            painter.text(
                pos2(body.left() + num_w - PAD, row_rect.center().y),
                Align2::RIGHT_CENTER,
                n,
                font.clone(),
                palette.index,
            );
        }
        let Some(row) = row else {
            painter.text(
                pos2(body.left() + num_w + PAD, row_rect.center().y),
                Align2::LEFT_CENTER,
                "…",
                font.clone(),
                t.faint,
            );
            continue;
        };
        if row.invalid {
            let message = nav
                .records()
                .and_then(|r| r.error_of(row.index))
                .map(|e| e.message(doc.bytes(), nav.index().lines()))
                .unwrap_or_default();
            let r = ui.interact(
                row_rect.intersect(cells_clip),
                egui::Id::unique(("table_bad", cx.tab_id, display)),
                Sense::click(),
            );
            let label = format!("⚠ {message}");
            r.widget_info(|| egui::WidgetInfo::labeled(Role::Row, true, label.clone()));
            let r = r.on_hover_text(&message);
            cell_painter.text(
                pos2(body.left() + num_w + PAD, row_rect.center().y),
                Align2::LEFT_CENTER,
                label,
                font.clone(),
                palette.error,
            );
            if r.clicked() {
                out.select = Some(row.element.value.start);
                out.focus = true;
            }
            continue;
        }
        for &(pos, id, x, w) in &cols_x {
            let cell_rect = Rect::from_min_size(pos2(x, top), vec2(w, ROW_HEIGHT));
            let cell = row.cells.get(id).copied().flatten();
            let in_sel = selection
                .as_ref()
                .is_some_and(|(rs, cs)| rs.contains(&display) && cs.contains(&pos));
            let is_cursor = cursor == Some((display, pos));
            if in_sel {
                cell_painter.rect_filled(cell_rect, 0.0, t.sel);
            }
            if let Some(c) = &cell
                && cx.search.has_stored_in(c.value.start, c.value.end)
            {
                cell_painter.rect_filled(cell_rect.shrink(1.0), 2.0, t.hl.gamma_multiply(0.45));
            }
            // Column separators.
            cell_painter.vline(cell_rect.right() - 0.5, cell_rect.y_range(), (1.0, t.line));
            let id_ = egui::Id::unique(("table_cell", cx.tab_id, display, id));
            let r = ui.interact(
                cell_rect.intersect(cells_clip),
                id_,
                Sense::click_and_drag(),
            );
            let view: Option<CellView> = cell.map(|c| {
                // Characters that fit, plus one so a cut shows at the edge.
                let chars = ((w / char_w) as usize + 1).clamp(4, 1024);
                table_cells::view(&nav, &c, &palette, chars)
            });
            let label = view.as_ref().map(|v| match &v.badge {
                Some(b) if v.text.is_empty() => b.clone(),
                Some(b) => format!("{b} {}", v.text),
                None => v.text.clone(),
            });
            r.widget_info(|| {
                egui::WidgetInfo::selected(
                    Role::Cell,
                    true,
                    is_cursor,
                    label.clone().unwrap_or_default(),
                )
            });
            match (&view, &cell) {
                (Some(v), Some(c)) => {
                    paint_cell(&cell_painter, ui, cell_rect, v, &font, &palette);
                    if v.truncated || v.badge.is_some() {
                        let nav2 = table.nav();
                        let c = *c;
                        r.clone().on_hover_ui(|ui| {
                            ui.set_max_width(420.0);
                            ui.label(table_cells::tooltip(&nav2, &c));
                        });
                    }
                }
                _ => {
                    // Missing key: an empty, dimmed cell (null shows "null").
                    cell_painter.rect_filled(
                        cell_rect.shrink(3.0),
                        2.0,
                        t.field.gamma_multiply(0.5),
                    );
                }
            }
            if is_cursor {
                cell_painter.rect_stroke(
                    cell_rect.shrink(0.5),
                    0.0,
                    (1.5, t.accent),
                    egui::StrokeKind::Inside,
                );
            }
            if r.drag_started() || r.clicked() {
                let shift = ui.input(|i| i.modifiers.shift);
                clicked = Some((display, pos, shift, r.double_clicked()));
            }
            if r.double_clicked()
                && let Some(c) = cell
                && matches!(c.kind, ValueKind::Object | ValueKind::Array)
            {
                drill = Some((display, id, c));
            }
            if r.dragged()
                && let Some(p) = ui.ctx().pointer_interact_pos()
            {
                dragged_to = cell_at(p, body, first, offset, &cols_x, total);
            }
        }
    }
    // The frozen `#` column's edge.
    painter.vline(body.left() + num_w - 0.5, body.y_range(), (1.0, t.line));
    drop(nav);
    if let Some((display, pos, shift, _)) = clicked {
        let level = table.level_mut();
        if shift {
            level.anchor = level.anchor.or(level.cursor);
        } else {
            level.anchor = None;
        }
        level.cursor = Some((display, pos));
        out.focus = true;
        out.select = selected_offset(table, &rows, display, pos);
    }
    if let Some(to) = dragged_to {
        let level = table.level_mut();
        if level.cursor != Some(to) {
            level.anchor = level.anchor.or(level.cursor);
            level.cursor = Some(to);
        }
    }
    if let Some((display, id, cell)) = drill {
        drill_into(table, display, id, cell, cx.repaint);
    }
    out
}

/// Fits the column widths to the first rows shown, once per level (a saved layout keeps
/// its widths).
fn fit_columns(
    ui: &egui::Ui,
    table: &mut TableView,
    rows: &braceray_core::table::TableRows,
    font: &FontId,
    palette: &Palette,
) {
    let level = table.level();
    if level.layout.is_fitted() || !rows.pending.is_empty() || rows.rows.is_empty() {
        return;
    }
    let Some(columns) = level.columns.clone() else {
        return;
    };
    let char_w = ui.fonts_mut(|f| f.glyph_width(font, '0')).max(1.0);
    let nav = table.nav();
    let widths = table_cells::fit_widths(
        &nav,
        &columns,
        level.layout.visible(),
        &rows.rows,
        palette,
        char_w,
        PAD,
    );
    table.level_mut().layout.fit(widths);
}

/// Width of the `#` column for `total` rows.
fn number_width(total: u64) -> f32 {
    let digits = format::group_digits(total.max(1)).chars().count() + 1;
    digits as f32 * 7.5 + 2.0 * PAD
}

fn paint_cell(
    painter: &egui::Painter,
    ui: &egui::Ui,
    rect: Rect,
    v: &CellView,
    font: &FontId,
    p: &Palette,
) {
    let inner = rect.shrink2(vec2(PAD, 0.0));
    let painter = painter.with_clip_rect(inner.intersect(painter.clip_rect()));
    let mut x = inner.left();
    if let Some(b) = &v.badge {
        let g = ui.fonts_mut(|f| f.layout_no_wrap(b.clone(), font.clone(), p.faint));
        let w = g.size().x;
        painter.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, p.faint);
        x += w + 6.0;
    }
    if v.text.is_empty() {
        return;
    }
    let g = ui.fonts_mut(|f| f.layout_no_wrap(v.text.clone(), font.clone(), v.color));
    let w = g.size().x;
    let x = if v.right && w < inner.width() {
        inner.right() - w
    } else {
        x
    };
    painter.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, v.color);
}

/// The cell under `p`: (display row, visible column position).
fn cell_at(
    p: egui::Pos2,
    body: Rect,
    first: u64,
    offset: f32,
    cols_x: &[(usize, usize, f32, f32)],
    total: u64,
) -> Option<(u64, usize)> {
    let k = ((p.y - body.top() + offset) / ROW_HEIGHT).floor().max(0.0) as u64;
    let row = (first + k).min(total.checked_sub(1)?);
    let col = cols_x
        .iter()
        .find(|(_, _, x, w)| p.x >= *x && p.x < x + w)
        .or_else(|| {
            if p.x < body.center().x {
                cols_x.first()
            } else {
                cols_x.last()
            }
        })?
        .0;
    Some((row, col))
}

/// Start of the value at a cell (the element itself for a missing key).
pub(super) fn selected_offset(
    table: &TableView,
    rows: &braceray_core::table::TableRows,
    display: u64,
    pos: usize,
) -> Option<u64> {
    if let Some(c) = table.cell(rows, display, pos) {
        return Some(c.value.start);
    }
    let element = table.level().element(display)?;
    rows.rows
        .iter()
        .find(|r| r.index == element)
        .map(|r| r.element.value.start)
}

/// Opens a nested value (row `display`, column `id`) one level down.
pub fn drill_into(table: &mut TableView, display: u64, id: usize, cell: Child, repaint: &Repaint) {
    let nav = table.nav();
    let Some(container) = nav.container_of(&cell) else {
        return;
    };
    let level = table.level();
    let Some(element) = level.element(display) else {
        return;
    };
    let row_crumb = if level.array.records {
        nav.record_line(element)
            .map_or_else(|| format!("#{element}"), |l| format!("#{l}"))
    } else if level.array.kind == braceray_core::index::ContainerKind::Object {
        String::new()
    } else {
        format!("[{element}]")
    };
    let column = level.columns.as_ref().and_then(|c| c.get(id));
    let (name, step) = match column.map(|c| &c.key) {
        Some(braceray_core::table::ColumnKey::Member(_)) => {
            let name = column.map(|c| c.name.clone()).unwrap_or_default();
            let step = format!("['{}']", name.replace('\\', "\\\\").replace('\'', "\\'"));
            (Some(name), step)
        }
        _ => (None, String::new()),
    };
    let row_step = if level.array.kind == braceray_core::index::ContainerKind::Object {
        ""
    } else {
        "[*]"
    };
    let path = format!("{}{row_step}{step}", level.path);
    let mut crumbs = Vec::new();
    if !row_crumb.is_empty() {
        crumbs.push(row_crumb);
    }
    if let Some(n) = name {
        crumbs.push(n);
    }
    drop(nav);
    table.drill(container, crumbs, path, repaint);
}
