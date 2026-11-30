//! The raw view's gutter: line numbers (or offsets in pretty mode), a bookmark ★, and a
//! tooltip with the offset, line and column of the row.

use eframe::egui::{self, Align2, FontId, Rect, Sense, pos2, vec2};

use super::icons;
use super::raw::ROW_HEIGHT;
use super::tree_row::Palette;
use crate::format;
use crate::raw_view::{Gutter as Label, RawRow};
use crate::theme;
use crate::tree_view::TreeView;

/// Characters scanned at most for a gutter tooltip's column.
const COLUMN_SCAN: usize = 4 << 20;
/// Width kept for the bookmark star at the gutter's left edge.
pub const STAR_SPACE: f32 = 12.0;

/// The gutter of one frame.
pub struct Gutter<'a> {
    /// The raw view's area.
    pub rect: Rect,
    /// Gutter width.
    pub width: f32,
    /// Top of the row.
    pub top: f32,
    /// Line-number font.
    pub font: &'a FontId,
    /// Colours.
    pub palette: &'a Palette,
    /// Stable id of the tab.
    pub tab_id: u64,
    /// A bookmarked value starts in this row.
    pub marked: bool,
}

/// Draws the gutter of `row` (the `k`-th row on screen).
pub fn show(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    g: &Gutter<'_>,
    row: &RawRow,
    k: usize,
    tree: &TreeView,
) {
    let text = match row.gutter {
        Label::Line(n) => format::group_digits(n),
        Label::Offset(o) => format::group_digits(o),
        Label::Continuation => "↩".to_owned(),
    };
    let r = Rect::from_min_size(pos2(g.rect.left(), g.top), vec2(g.width, ROW_HEIGHT));
    painter.text(
        pos2(r.right() - 8.0, r.center().y),
        Align2::RIGHT_CENTER,
        text,
        g.font.clone(),
        g.palette.punct.gamma_multiply(0.8),
    );
    if g.marked {
        let accent = theme::tokens(ui).accent;
        icons::star(painter, pos2(r.left() + 7.0, r.center().y), 5.0, accent);
    }
    if !r.intersects(g.rect) {
        return;
    }
    let response = ui.interact(
        r.intersect(g.rect),
        egui::Id::unique(("raw_gutter", g.tab_id, k)),
        Sense::hover(),
    );
    let offset = row.tokens.first().map_or(row.span.start, |t| t.span.start);
    let marked = g.marked;
    response.on_hover_ui(|ui| {
        let nav = tree.nav();
        let p = nav
            .index()
            .lines()
            .position(nav.bytes(), offset, COLUMN_SCAN);
        let col = if p.column_in_bytes {
            "byte column"
        } else {
            "column"
        };
        ui.label(format!(
            "Offset {} · line {}, {col} {}",
            format::group_digits(offset),
            format::group_digits(p.line),
            format::group_digits(p.column)
        ));
        if marked {
            ui.label("★ Bookmarked");
        }
    });
}
