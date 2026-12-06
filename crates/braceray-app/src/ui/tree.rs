//! The tree view: a virtualized list of rows with its own scroll position (in rows, as
//! `f64`, so millions of rows keep pixel precision), keyboard navigation and a context
//! menu. Work per frame is proportional to the rows on screen.

use braceray_core::copy::CopyStyle;
use braceray_core::job::Repaint;
use braceray_core::nav::ValueKind;
use braceray_core::path::PathFormat;
use braceray_core::tree::{Row, RowItem};
use eframe::egui::{self, Align2, Color32, FontId, Key, Modifiers, Rect, Role, Sense, pos2, vec2};

use super::Action;
use super::icons::{self, Icon};
use super::tree_row::{self, Palette};
use crate::copy_job::PRETTY;
use crate::export_dialog::ExportWhat;
use crate::format;
use crate::theme;
use crate::tree_view::{TreeKey, TreeView};

/// Height of one row in points.
pub const ROW_HEIGHT: f32 = 24.0;
/// Indentation per level.
const INDENT: f32 = 16.0;
use super::vlist::SCROLLBAR;
/// Context menu: the "Copy path" submenu.
pub const COPY_PATH: &str = "Copy path";
/// Context menu: copy the value as in the file.
pub const COPY_VALUE: &str = "Copy value";
/// Context menu: copy the value pretty-printed.
pub const COPY_FORMATTED: &str = "Copy formatted";
/// Context menu: copy the value minified.
pub const COPY_MINIFIED: &str = "Copy minified";
/// Context menu: copy the key.
pub const COPY_KEY: &str = "Copy key";
/// Context menu: copy a string's decoded text.
pub const COPY_STRING: &str = "Copy string contents";
/// Accessible name of the scrollbar.
pub const SCROLLBAR_LABEL: &str = "Tree scrollbar";
/// Context menu item that scrolls the raw view to the row.
pub const SHOW_IN_RAW: &str = "Show in raw view";
/// Context menu: show an array as a table (step 16b).
pub const OPEN_AS_TABLE: &str = "Open as table";
/// Context menu item: write the value to a JSON file (step 17).
pub const EXPORT_VALUE: &str = "Export value…";
/// Context menu item: write an array of objects to a CSV file (step 17).
pub const EXPORT_CSV: &str = "Export as CSV…";
/// Context menu: bookmark the row.
pub const ADD_BOOKMARK: &str = "Add bookmark";
/// Context menu: remove the row's bookmark.
pub const REMOVE_BOOKMARK: &str = "Remove bookmark";
/// Left edge of depth-0 rows' content (the bookmark star sits before it).
const LEFT_PAD: f32 = 14.0;

/// What the tree area needs besides the tree itself.
pub struct TreeContext<'a> {
    /// Stable id of the tab.
    pub tab_id: u64,
    /// Wakes the UI when a prepare job finishes.
    pub repaint: &'a Repaint,
    /// Rows drawn this frame (debug overlay).
    pub rows_drawn: &'a mut usize,
    /// The tree has the keyboard focus.
    pub keys: bool,
    /// The tab's search, for match markers.
    pub search: Option<&'a mut crate::search_view::TabSearch>,
    /// Sorted value starts of the tab's bookmarks (★ in the gutter).
    pub marks: &'a [u64],
}

/// Draws the tree into the remaining space of `ui`.
pub fn show(
    ui: &mut egui::Ui,
    tree: &mut TreeView,
    mut cx: TreeContext<'_>,
    actions: &mut Vec<Action>,
) {
    if let Some(ask) = tree.ask_continue {
        ui.horizontal(|ui| {
            ui.label(format!(
                "Expanded {} rows. Expand more?",
                format::group_digits(ask.added)
            ));
            if super::buttons::secondary(ui, "Continue").clicked() {
                tree.expand_all(ask.row, ask.levels, cx.repaint);
            }
            if super::buttons::quiet(ui, "Stop").clicked() {
                tree.ask_continue = None;
            }
        });
    }

    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let list = Rect::from_min_max(rect.min, pos2(rect.right() - SCROLLBAR, rect.bottom()));
    let total = tree.model.row_count();
    let full_rows = ((list.height() / ROW_HEIGHT).floor() as u64).max(1);
    let max_scroll = total.saturating_sub(full_rows) as f64;

    // Keyboard (only when nothing else wants it).
    let ctx = ui.ctx().clone();
    if cx.keys && !ctx.egui_wants_keyboard_input() && !egui::Popup::is_any_open(&ctx) {
        keyboard(&ctx, tree, full_rows, cx.repaint);
        // Ctrl/Cmd+C arrives as a copy event, not as a key.
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
            actions.push(Action::CopyValue(CopyStyle::Raw));
        }
    }

    // Scrolling: wheel, then "bring into view", then clamp.
    if ui.rect_contains_pointer(rect) {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        tree.scroll -= f64::from(dy / ROW_HEIGHT);
    }
    if let Some(r) = tree.scroll_to.take() {
        let r = r as f64;
        if r < tree.scroll {
            tree.scroll = r;
        } else if r + 1.0 > tree.scroll + full_rows as f64 {
            tree.scroll = r + 1.0 - full_rows as f64;
        }
    }
    super::vlist::scrollbar(
        ui,
        rect,
        list,
        &mut tree.scroll,
        total,
        full_rows,
        egui::Id::unique(("tree_scrollbar", cx.tab_id)),
        SCROLLBAR_LABEL,
    );
    tree.scroll = tree.scroll.clamp(0.0, max_scroll);

    let first = tree.scroll.floor() as u64;
    let offset = ((tree.scroll - first as f64) as f32) * ROW_HEIGHT;
    let visible = (list.height() / ROW_HEIGHT).ceil() as u64 + 1;
    let rows = tree.rows(first..first + visible).clone();
    for c in &rows.pending {
        tree.request_prepare(*c, cx.repaint);
    }
    *cx.rows_drawn = rows.rows.len();

    let t = theme::tokens(ui);
    let palette = Palette::new(&t);
    let font = FontId::monospace(theme::fonts::CODE_SIZE);
    let cut_at = (tree.is_preview() && tree.browsed_len() < tree.document().len())
        .then(|| tree.browsed_len());
    let painter = ui.painter_at(list);
    let doc = std::sync::Arc::clone(tree.document());
    let bytes = doc.bytes();
    // JSON Lines: `#line` labels and errors of record rows (read before the loop, which
    // borrows the tree mutably).
    let records: Vec<Option<tree_row::RecordLabel>> = {
        let nav = tree.nav();
        if nav.records().is_some() {
            rows.rows
                .iter()
                .map(|r| tree_row::record_label(&nav, r))
                .collect()
        } else {
            Vec::new()
        }
    };
    let mut clicked = None;
    for (k, row) in rows.rows.iter().enumerate() {
        let record = records.get(k).and_then(Option::as_ref);
        let index = first + k as u64;
        let top = list.top() + k as f32 * ROW_HEIGHT - offset;
        let row_rect = Rect::from_min_size(pos2(list.left(), top), vec2(list.width(), ROW_HEIGHT));
        let id = egui::Id::unique(("tree_row", cx.tab_id, index));
        let response = ui.interact(row_rect.intersect(list), id, Sense::CLICK);
        let selected = tree.selected == Some(index);
        let (job, label) =
            tree_row::row_text_with(bytes, row, &palette, font.clone(), cut_at, record);
        response
            .widget_info(|| egui::WidgetInfo::selected(Role::Row, true, selected, label.clone()));

        let response = match (
            record.and_then(|r| r.error.as_deref()),
            tree_row::type_name(row),
        ) {
            (Some(error), _) => response.on_hover_text(error),
            (None, Some(name)) => response.on_hover_text(name),
            (None, None) => response,
        };
        if selected {
            painter.rect_filled(row_rect, 0.0, t.sel);
            let bar = Rect::from_min_size(row_rect.min, vec2(2.0, ROW_HEIGHT));
            painter.rect_filled(bar, 0.0, t.accent);
        } else if response.hovered() {
            painter.rect_filled(row_rect, 0.0, t.hover);
        }
        // Deep rows stop indenting at 40 % of the width and show their depth instead.
        let max_levels = ((list.width() * 0.4) / INDENT).max(1.0) as u32;
        let x = list.left() + LEFT_PAD + row.depth.min(max_levels) as f32 * INDENT;
        let marked = matches!(&row.item, RowItem::Value(v) if cx.marks.binary_search(&v.child.value.start).is_ok());
        if marked {
            let c = pos2(list.left() + 7.0, row_rect.center().y);
            icons::star(&painter, c, 5.0, t.accent);
        }
        if row.depth > max_levels {
            painter.text(
                pos2(x - 4.0, row_rect.center().y),
                Align2::RIGHT_CENTER,
                format!("depth {}", format::group_digits(u64::from(row.depth))),
                FontId::proportional(10.0),
                palette.faint,
            );
        }
        let arrow = Rect::from_center_size(pos2(x + 6.0, row_rect.center().y), vec2(12.0, 12.0));
        if row.expandable() {
            disclosure(&painter, arrow, row.expanded, t.faint);
        }
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        // Text stops before the match marker column at the right edge.
        let text_clip = Rect::from_min_max(list.min, pos2(list.right() - 22.0, list.bottom()));
        ui.painter_at(text_clip).galley(
            pos2(x + 16.0, row_rect.center().y - galley.size().y / 2.0),
            galley,
            palette.text,
        );
        if let (Some(search), RowItem::Value(v)) = (cx.search.as_deref_mut(), &row.item) {
            let start = v.child.key.map_or(v.child.value.start, |k| k.start);
            if search.marker(start, v.child.value.end) {
                let current = search
                    .current
                    .is_some_and(|c| c.m.offset >= start && c.m.offset < v.child.value.end);
                // A small accent dot at the right edge; the current match's is solid
                // with a soft ring.
                let c = pos2(row_rect.right() - 12.0, row_rect.center().y);
                if current {
                    painter.circle_filled(c, 6.0, t.accent_soft);
                    painter.circle_filled(c, 3.0, t.accent);
                } else {
                    painter.circle_filled(c, 3.0, t.accent.gamma_multiply(0.55));
                }
            }
        }

        if response.clicked() {
            let on_arrow = response
                .interact_pointer_pos()
                .is_some_and(|p| p.x < arrow.right() + 2.0 && p.x > arrow.left() - 4.0);
            clicked = Some((index, on_arrow && row.expandable()));
        }
        if response.double_clicked() {
            clicked = Some((index, true));
        }
        response.context_menu(|ui| {
            context_menu(ui, tree, index, row, actions, cx.repaint);
            if matches!(row.item, RowItem::Value(_)) {
                let label = if marked {
                    REMOVE_BOOKMARK
                } else {
                    ADD_BOOKMARK
                };
                let shortcut = super::toolbar::shortcut(ui, "B");
                let b = egui::Button::new(label).shortcut_text(shortcut);
                if ui.add(b).clicked() {
                    actions.push(Action::Bookmark(super::bookmarks::BookmarkAction::Toggle));
                    ui.close();
                }
            }
        });
    }
    if let Some(search) = cx.search {
        search.request_markers(cx.repaint);
    }
    if let Some((index, toggle)) = clicked {
        tree.selected = Some(index);
        if toggle {
            tree.toggle(index, cx.repaint);
        }
    }
}

fn keyboard(ctx: &egui::Context, tree: &mut TreeView, page: u64, repaint: &Repaint) {
    let keys = [
        (Key::ArrowUp, TreeKey::Up),
        (Key::ArrowDown, TreeKey::Down),
        (Key::ArrowRight, TreeKey::Right),
        (Key::ArrowLeft, TreeKey::Left),
        (Key::Home, TreeKey::Home),
        (Key::End, TreeKey::End),
        (Key::PageUp, TreeKey::PageUp),
        (Key::PageDown, TreeKey::PageDown),
        (Key::Enter, TreeKey::Toggle),
    ];
    let mut pressed = Vec::new();
    ctx.input_mut(|i| {
        for (key, action) in keys {
            // Every press, including key repeat.
            while i.consume_key(Modifiers::NONE, key) {
                pressed.push(action);
            }
        }
        let star = i
            .events
            .iter()
            .filter(|e| matches!(e, egui::Event::Text(t) if t == "*"))
            .count();
        pressed.extend(std::iter::repeat_n(TreeKey::ExpandChildren, star));
    });
    for key in pressed {
        tree.key(key, page, repaint);
    }
}

/// ▸ / ▾ as a filled triangle.
fn disclosure(painter: &egui::Painter, r: Rect, expanded: bool, color: Color32) {
    let icon = if expanded {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    icons::paint(painter, r, icon, color);
}

fn context_menu(
    ui: &mut egui::Ui,
    tree: &mut TreeView,
    index: u64,
    row: &Row,
    actions: &mut Vec<Action>,
    repaint: &Repaint,
) {
    tree.selected = Some(index);
    if row.expandable() {
        let label = if row.expanded { "Collapse" } else { "Expand" };
        if ui.button(label).clicked() {
            tree.toggle(index, repaint);
            ui.close();
        }
        if ui.button("Expand all below").clicked() {
            tree.expand_all(index, u32::MAX, repaint);
            ui.close();
        }
        ui.separator();
    }
    ui.menu_button(COPY_PATH, |ui| {
        for f in PathFormat::ALL {
            if ui.button(f.label()).clicked() {
                actions.push(Action::CopyPath(Some(f)));
                ui.close();
            }
        }
    });
    let (key, kind) = match &row.item {
        RowItem::Value(v) => (v.child.key, Some(v.child.kind)),
        _ => (None, None),
    };
    let mut item = |ui: &mut egui::Ui, enabled: bool, label: &str, action: Action| {
        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
            actions.push(action);
            ui.close();
        }
    };
    item(ui, true, COPY_VALUE, Action::CopyValue(CopyStyle::Raw));
    item(ui, true, COPY_FORMATTED, Action::CopyValue(PRETTY));
    item(
        ui,
        true,
        COPY_MINIFIED,
        Action::CopyValue(CopyStyle::Minified),
    );
    item(ui, key.is_some(), COPY_KEY, Action::CopyKey);
    if kind == Some(ValueKind::String) {
        item(
            ui,
            true,
            COPY_STRING,
            Action::CopyValue(CopyStyle::StringContents),
        );
    }
    let ready = tree.full_index().is_some();
    let export = ui
        .add_enabled(ready, egui::Button::new(EXPORT_VALUE))
        .on_disabled_hover_text(crate::tab_table::NOT_READY);
    if export.clicked() {
        actions.push(Action::Export(ExportWhat::Value));
        ui.close();
    }
    ui.separator();
    if ui.button(SHOW_IN_RAW).clicked() {
        actions.push(Action::ShowInRaw);
        ui.close();
    }
    if let RowItem::Value(v) = &row.item
        && matches!(v.child.kind, ValueKind::Array | ValueKind::Records)
    {
        let ready = tree.full_index().is_some();
        let check = braceray_core::table::table_source(&tree.nav(), &v.child);
        let b = ui.add_enabled(
            ready && check.is_ok(),
            egui::Button::new(OPEN_AS_TABLE).shortcut_text(super::toolbar::shortcut(ui, "4")),
        );
        let b = match check {
            Err(e) => b.on_disabled_hover_text(e.reason()),
            Ok(_) if !ready => b.on_disabled_hover_text(crate::tab_table::NOT_READY),
            Ok(_) => b,
        };
        if b.clicked() {
            actions.push(Action::OpenTable(Some(v.child)));
            ui.close();
        }
        let csv = ui.add_enabled(ready && check.is_ok(), egui::Button::new(EXPORT_CSV));
        let csv = match check {
            Err(e) => csv.on_disabled_hover_text(e.reason()),
            Ok(_) if !ready => csv.on_disabled_hover_text(crate::tab_table::NOT_READY),
            Ok(_) => csv,
        };
        if csv.clicked() {
            actions.push(Action::Export(ExportWhat::Csv));
            ui.close();
        }
    }
}
