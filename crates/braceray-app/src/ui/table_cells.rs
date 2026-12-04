//! What a table cell shows: text, colour and alignment by value type; `{12}` / `[3]` plus
//! a compact preview for nested values; a size badge for huge ones.

use braceray_core::nav::{Child, Navigator, ValueKind};
use braceray_core::table::{Columns, TableRow, cell_text};
use eframe::egui::Color32;

use super::tree_row::Palette;
use crate::format;

/// Values bigger than this show their size before the (cut) text.
pub const HUGE: u64 = 1 << 20;
/// Bytes read for a tooltip.
pub const TOOLTIP_BYTES: usize = 2_000;

/// Columns measured when a table is first shown (the leftmost visible ones).
pub const FIT_COLUMNS: usize = 64;
/// Narrowest and widest fitted column.
pub const FIT_RANGE: (f32, f32) = (64.0, 320.0);
/// Source bytes read per shown character (an escape like `\u00e9` is 6 bytes).
const BYTES_PER_CHAR: usize = 6;
/// Characters read per cell when fitting.
const FIT_CHARS: usize = 48;

/// Widths that fit the header and the cells of `rows` (monospace, `char_w` per char)
/// for the first [`FIT_COLUMNS`] of `visible`; `pad` is the cell padding on each side.
pub fn fit_widths(
    nav: &Navigator<'_>,
    columns: &Columns,
    visible: &[usize],
    rows: &[TableRow],
    p: &Palette,
    char_w: f32,
    pad: f32,
) -> Vec<(usize, f32)> {
    visible
        .iter()
        .take(FIT_COLUMNS)
        .map(|&id| {
            // Header: proportional semibold text plus room for the sort arrow.
            let name = columns.get(id).map_or(0, |c| c.name.chars().count());
            let header = name as f32 * 7.5 + 2.0 * pad + 16.0;
            let cells = rows
                .iter()
                .filter_map(|r| r.cells.get(id).copied().flatten())
                .map(|c| {
                    let v = view(nav, &c, p, FIT_CHARS);
                    let badge = v.badge.map_or(0, |b| b.chars().count() + 1);
                    (badge + v.text.chars().count()).min(FIT_CHARS)
                })
                .max()
                .unwrap_or(0);
            let w = cells as f32 * char_w + 2.0 * pad + 2.0;
            (id, header.max(w).clamp(FIT_RANGE.0, FIT_RANGE.1))
        })
        .collect()
}

/// A cell, ready to paint.
#[derive(Debug, Clone, PartialEq)]
pub struct CellView {
    /// A dim prefix: `{12}`, `[3]` or a size badge.
    pub badge: Option<String>,
    /// The text.
    pub text: String,
    /// Its colour.
    pub color: Color32,
    /// Numbers are right-aligned.
    pub right: bool,
    /// The text was cut (a tooltip shows more).
    pub truncated: bool,
}

/// The view of `cell` with at most `max_chars` characters (badge included), reading a
/// few bytes per character of its value: laying out only what fits keeps frames cheap
/// when every row on screen is new (a scrollbar drag).
pub fn view(nav: &Navigator<'_>, cell: &Child, p: &Palette, max_chars: usize) -> CellView {
    let bytes = nav.bytes();
    let size = cell.value.end.saturating_sub(cell.value.start);
    let text = cell_text(bytes, cell, max_chars.saturating_mul(BYTES_PER_CHAR));
    let huge = (size > HUGE).then(|| format::bytes(size));
    let (badge, color, right) = match cell.kind {
        ValueKind::String => (huge, p.string, false),
        ValueKind::Number => (huge, p.number, true),
        ValueKind::Bool | ValueKind::Null => (None, p.literal, false),
        ValueKind::Object | ValueKind::Array | ValueKind::Records => {
            let count = nav
                .container_of(cell)
                .and_then(|c| nav.child_count_if_ready(&c))
                .map_or_else(|| "…".to_owned(), format::group_digits);
            let badge = if cell.kind == ValueKind::Object {
                format!("{{{count}}}")
            } else {
                format!("[{count}]")
            };
            let badge = match huge {
                Some(h) => format!("{badge} {h}"),
                None => badge,
            };
            (Some(badge), p.text, false)
        }
    };
    let room = max_chars.saturating_sub(badge.as_ref().map_or(0, |b| b.chars().count() + 1));
    let mut line = one_line(&text.text);
    let mut truncated = text.truncated;
    if let Some((cut, _)) = line.char_indices().nth(room) {
        line.truncate(cut);
        truncated = true;
    }
    CellView {
        badge,
        text: line,
        color,
        right,
        truncated,
    }
}

/// Tooltip text of a cell: more of the value, line breaks kept.
pub fn tooltip(nav: &Navigator<'_>, cell: &Child) -> String {
    let t = cell_text(nav.bytes(), cell, TOOLTIP_BYTES);
    if t.truncated {
        format!("{}…", t.text)
    } else {
        t.text
    }
}

/// `text` on one line: line breaks and tabs as `⏎` / `→`.
fn one_line(text: &str) -> String {
    if !text.contains(['\n', '\r', '\t']) {
        return text.to_owned();
    }
    text.replace("\r\n", "⏎")
        .replace(['\n', '\r'], "⏎")
        .replace('\t', "→")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_breaks_become_symbols() {
        assert_eq!(one_line("a\r\nb\nc\td"), "a⏎b⏎c→d");
        assert_eq!(one_line("plain"), "plain");
    }
}
