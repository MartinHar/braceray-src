//! Keyboard of the table (arrows, Shift to extend, Page Up / Down, Home / End,
//! Enter to drill down, Backspace to go up) and keeping the cursor in view.

use braceray_core::job::Repaint;
use eframe::egui::{self, Key, Modifiers};

use braceray_core::nav::ValueKind;

use super::table::{TableOut, drill_into, selected_offset};
use crate::table_view::TableView;

pub(super) fn keyboard(
    ctx: &egui::Context,
    table: &mut TableView,
    page: u64,
    total: u64,
    repaint: &Repaint,
    out: &mut TableOut,
) {
    if total == 0 {
        return;
    }
    let cols = table.level().layout.visible().len();
    if cols == 0 {
        return;
    }
    let mut moves: Vec<(i64, i64, bool)> = Vec::new();
    let mut enter = false;
    let mut back = false;
    ctx.input_mut(|i| {
        for shift in [true, false] {
            let m = if shift {
                Modifiers::SHIFT
            } else {
                Modifiers::NONE
            };
            let page = page as i64;
            for (key, dr, dc) in [
                (Key::ArrowUp, -1, 0),
                (Key::ArrowDown, 1, 0),
                (Key::ArrowLeft, 0, -1),
                (Key::ArrowRight, 0, 1),
                (Key::PageUp, -page, 0),
                (Key::PageDown, page, 0),
                (Key::Home, i64::MIN / 2, 0),
                (Key::End, i64::MAX / 2, 0),
            ] {
                while i.consume_key(m, key) {
                    moves.push((dr, dc, shift));
                }
            }
        }
        enter = i.consume_key(Modifiers::NONE, Key::Enter);
        back = i.consume_key(Modifiers::NONE, Key::Backspace);
    });
    if back {
        let depth = table.levels.len();
        if depth > 1 {
            table.pop_to(depth - 2, repaint);
        }
        return;
    }
    for (dr, dc, shift) in moves {
        let level = table.level_mut();
        let (r, c) = level.cursor.unwrap_or((level.scroll.floor() as u64, 0));
        let nr = (r as i64).saturating_add(dr).clamp(0, total as i64 - 1) as u64;
        let nc = (c as i64 + dc).clamp(0, cols as i64 - 1) as usize;
        if shift {
            level.anchor = level.anchor.or(Some((r, c)));
        } else {
            level.anchor = None;
        }
        level.cursor = Some((nr, nc));
        level.scroll_to = Some(nr);
        level.scroll_to_col = Some(nc);
        out.focus = true;
    }
    if enter && let Some((r, c)) = table.level().cursor {
        let first = r;
        let rows = table.rows(first..first + 1, repaint);
        if let Some(cell) = table.cell(&rows, r, c)
            && matches!(cell.kind, ValueKind::Object | ValueKind::Array)
            && let Some(&id) = table.level().layout.visible().get(c)
        {
            drill_into(table, r, id, cell, repaint);
        }
    }
    if let Some((r, c)) = table.level().cursor
        && out.focus
    {
        let rows = table.rows(r..r + 1, repaint);
        out.select = selected_offset(table, &rows, r, c);
    }
}

/// Applies `scroll_to` / `scroll_to_col`.
pub(super) fn bring_into_view(table: &mut TableView, full_rows: u64, width: f32) {
    let level = table.level_mut();
    if let Some(r) = level.scroll_to.take() {
        let r = r as f64;
        if r < level.scroll {
            level.scroll = r;
        } else if r + 1.0 > level.scroll + full_rows as f64 {
            level.scroll = r + 1.0 - full_rows as f64;
        }
    }
    if let Some(c) = level.scroll_to_col.take() {
        let ids = level.layout.visible();
        let left: f32 = ids.iter().take(c).map(|&id| level.layout.width(id)).sum();
        let w = ids.get(c).map_or(0.0, |&id| level.layout.width(id));
        if left < level.scroll_x {
            level.scroll_x = left;
        } else if left + w > level.scroll_x + width {
            level.scroll_x = left + w - width;
        }
    }
}
