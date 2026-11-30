//! The sidebar's *Bookmarks* section (step 15): `★ label` over `$.path · line N`, in the
//! user's order. Click jumps, double-click renames, drag reorders, ✕ / Delete removes;
//! ↑ / ↓ / Enter when the list has the keyboard. The header collapses the section
//! (Ctrl/Cmd+Shift+B) and copies every path. Rows are virtualized.

mod row;

use eframe::egui::{self, Align2, FontId, Key, Modifiers, Rect, Role, Sense, pos2, vec2};

use super::icons::{self, Icon};
use super::{Action, label_icon};
use crate::bookmarks::TabBookmarks;
use crate::format;
use crate::tab::OpenDocument;
use crate::theme::{self, Tokens};

/// Height of a bookmark row (two lines).
pub const ROW_HEIGHT: f32 = 40.0;
/// Height of the section header.
pub const HEADER_HEIGHT: f32 = 32.0;
/// Accessible name of the header (collapses / expands the section).
pub const HEADER: &str = "Bookmarks";
/// Accessible name of the "Copy all as JSONPath list" button.
pub const COPY_ALL: &str = "Copy all as JSONPath list";
/// Accessible name of the rename field.
pub const RENAME: &str = "Bookmark name";
/// Shown without an open file.
pub const NO_FILE: &str = "Open a file to add bookmarks";
/// Shown while the index is built or the bookmarks are found.
pub const WAITING: &str = "Available when indexing is done";
/// Shown while the saved bookmarks are found in the file.
pub const FINDING: &str = "Finding bookmarks…";
/// Text of a bookmark whose path isn't in the file any more.
pub const NOT_FOUND: &str = "⚠ not found";

/// Something done to the bookmarks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookmarkAction {
    /// Add or remove the bookmark on the tree selection (Ctrl/Cmd+B, context menu).
    Toggle,
    /// Show bookmark `n` (panel order).
    Jump(usize),
    /// Next (`true`) / previous bookmark in document order (F2 / Shift+F2).
    Step(bool),
    /// Select row `n` of the panel.
    Select(usize),
    /// Rename bookmark `n`.
    Rename(usize, String),
    /// Move bookmark `from` to position `to`.
    Move {
        /// Old position.
        from: usize,
        /// New position.
        to: usize,
    },
    /// Delete bookmark `n`.
    Delete(usize),
    /// Copy every path, one per line.
    CopyAll,
    /// Collapse or expand the section (Ctrl/Cmd+Shift+B).
    TogglePanel,
}

/// Accessible name of bookmark `label`'s delete button.
pub fn delete_label(label: &str) -> String {
    format!("Delete bookmark {label}")
}

/// Rename and drag state of the panel (one panel for all tabs).
#[derive(Debug, Default)]
pub struct PanelState {
    renaming: Option<Rename>,
    drag: Option<Drag>,
}

#[derive(Debug)]
struct Rename {
    tab_id: u64,
    index: usize,
    text: String,
    focused: bool,
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    tab_id: u64,
    from: usize,
    /// Insertion point (0 ..= len).
    to: usize,
}

impl PanelState {
    /// `true` while a name is being edited.
    pub fn is_renaming(&self) -> bool {
        self.renaming.is_some()
    }

    /// Starts renaming bookmark `index` of tab `tab_id` (as a double-click does).
    pub fn start_rename(&mut self, tab_id: u64, index: usize, label: &str) {
        self.renaming = Some(Rename {
            tab_id,
            index,
            text: label.to_owned(),
            focused: false,
        });
    }
}

/// What the section draws.
pub struct BookmarksContext<'a> {
    /// The active tab, if any.
    pub tab: Option<&'a OpenDocument>,
    /// The section is expanded.
    pub open: bool,
    /// The list has the keyboard.
    pub focused: bool,
}

/// Height the section wants out of `avail` (the sidebar's list area).
pub fn height(cx: &BookmarksContext<'_>, avail: f32) -> f32 {
    if !cx.open {
        return HEADER_HEIGHT.min(avail);
    }
    let rows = cx
        .tab
        .map(|t| &t.bookmarks)
        .filter(|b| b.is_ready())
        .map_or(1, |b| b.items().len().max(1));
    let want = HEADER_HEIGHT + rows as f32 * ROW_HEIGHT + 4.0;
    let cap = (avail * 0.55).max(HEADER_HEIGHT + 2.0 * ROW_HEIGHT);
    want.min(cap).min(avail)
}

/// Draws the section in a `h` high strip at the cursor.
pub fn show(
    ui: &mut egui::Ui,
    cx: &BookmarksContext<'_>,
    panel: &mut PanelState,
    h: f32,
    actions: &mut Vec<Action>,
) {
    let t = theme::tokens(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_HEIGHT.min(h)));
    let items = cx
        .tab
        .map(|t| &t.bookmarks)
        .filter(|b| b.is_ready())
        .map_or(&[][..], TabBookmarks::items);
    header_row(ui, &t, header, cx.open, items.len(), actions);
    if !cx.open || h <= HEADER_HEIGHT {
        return;
    }
    let list = Rect::from_min_max(pos2(rect.left(), header.bottom()), rect.max);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list));
    let Some(tab) = cx.tab else {
        placeholder(&child, &t, list, NO_FILE);
        return;
    };
    let b = &tab.bookmarks;
    if !b.is_ready() {
        let text = if b.is_waiting() { WAITING } else { FINDING };
        placeholder(&child, &t, list, text);
        return;
    }
    if items.is_empty() {
        let hint = format!(
            "{} bookmarks the selection",
            super::toolbar::shortcut(&child, "B")
        );
        placeholder(&child, &t, list, &hint);
        return;
    }
    if cx.focused {
        keyboard(&child, b, panel, actions);
    }
    if panel.drag.is_some_and(|d| d.tab_id != tab.id) {
        panel.drag = None;
    }
    if panel.renaming.as_ref().is_some_and(|r| r.tab_id != tab.id) {
        panel.renaming = None;
    }
    child.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt(("bookmarks_list", tab.id))
        .auto_shrink([false, false])
        .max_height(list.height())
        .show_rows(&mut child, ROW_HEIGHT, items.len(), |ui, range| {
            for i in range {
                row::show(
                    ui,
                    &t,
                    tab.id,
                    i,
                    &items[i],
                    b.selected == Some(i),
                    panel,
                    actions,
                );
            }
        });
    finish_drag(ui, panel, items.len(), actions);
}

fn header_row(
    ui: &mut egui::Ui,
    t: &Tokens,
    rect: Rect,
    open: bool,
    count: usize,
    actions: &mut Vec<Action>,
) {
    let copy_rect = Rect::from_center_size(
        pos2(rect.right() - 15.0, rect.top() + 10.0 + 11.0),
        vec2(22.0, 22.0),
    );
    let title = Rect::from_min_max(
        pos2(rect.left(), rect.top() + 10.0),
        pos2(copy_rect.left() - 4.0, rect.bottom()),
    );
    let r = ui
        .interact(title, egui::Id::unique("bookmarks_header"), Sense::click())
        .on_hover_text(format!(
            "Show or hide the bookmarks ({})",
            super::toolbar::shortcut_shift(ui, "B")
        ));
    r.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, open, HEADER));
    if r.clicked() {
        actions.push(Action::Bookmark(BookmarkAction::TogglePanel));
    }
    let p = ui.painter();
    let chevron = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let mid = title.center().y;
    icons::paint(
        p,
        Rect::from_center_size(pos2(title.left() + 6.0, mid), vec2(10.0, 10.0)),
        chevron,
        t.faint,
    );
    let g = p.layout_no_wrap(HEADER.to_owned(), theme::fonts::semibold(11.0), t.faint);
    let x = title.left() + 14.0;
    p.galley(pos2(x, mid - g.size().y / 2.0), g.clone(), t.faint);
    if count > 0 {
        p.text(
            pos2(x + g.size().x + 6.0, mid),
            Align2::LEFT_CENTER,
            format::group_digits(count as u64),
            FontId::proportional(11.0),
            t.faint,
        );
        let copy = ui
            .scope_builder(egui::UiBuilder::new().max_rect(copy_rect), |ui| {
                icons::sized_button(
                    ui,
                    Icon::Copy,
                    COPY_ALL,
                    "Copy all as JSONPath list (one path per line)",
                    false,
                    22.0,
                    13.0,
                )
            })
            .inner;
        if copy.clicked() {
            actions.push(Action::Bookmark(BookmarkAction::CopyAll));
        }
    }
}

fn placeholder(ui: &egui::Ui, t: &Tokens, list: Rect, text: &str) {
    let row = Rect::from_min_size(list.min, vec2(list.width(), 30.0));
    let r = ui.interact(
        row,
        egui::Id::unique(("bookmarks_placeholder", text)),
        Sense::hover(),
    );
    label_icon(&r, Role::Label, text);
    let p = ui.painter();
    icons::paint(
        p,
        Rect::from_center_size(pos2(row.left() + 16.0, row.center().y), vec2(16.0, 16.0)),
        Icon::Bookmark,
        t.faint,
    );
    let font = FontId::proportional(theme::fonts::SMALL_SIZE);
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, t.muted);
    job.wrap = egui::text::TextWrapping::truncate_at_width((row.width() - 40.0).max(0.0));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    p.galley(
        pos2(row.left() + 32.0, row.center().y - g.size().y / 2.0),
        g,
        t.muted,
    );
}

fn keyboard(ui: &egui::Ui, b: &TabBookmarks, panel: &PanelState, actions: &mut Vec<Action>) {
    let ctx = ui.ctx();
    if panel.is_renaming() || ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx) {
        return;
    }
    let n = b.items().len();
    let sel = b.selected.filter(|&s| s < n);
    ctx.input_mut(|i| {
        if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
            let next = sel.map_or(0, |s| (s + 1).min(n - 1));
            actions.push(Action::Bookmark(BookmarkAction::Select(next)));
        }
        if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
            let prev = sel.map_or(0, |s| s.saturating_sub(1));
            actions.push(Action::Bookmark(BookmarkAction::Select(prev)));
        }
        if let Some(s) = sel {
            if i.consume_key(Modifiers::NONE, Key::Enter) {
                actions.push(Action::Bookmark(BookmarkAction::Jump(s)));
            }
            if i.consume_key(Modifiers::NONE, Key::Delete)
                || i.consume_key(Modifiers::NONE, Key::Backspace)
            {
                actions.push(Action::Bookmark(BookmarkAction::Delete(s)));
            }
        }
    });
}

/// Ends a drag when the button is released: moves the bookmark to the insertion point.
fn finish_drag(ui: &egui::Ui, panel: &mut PanelState, len: usize, actions: &mut Vec<Action>) {
    let Some(d) = panel.drag else {
        return;
    };
    if ui.input(|i| i.pointer.any_down()) {
        ui.ctx().request_repaint();
        return;
    }
    panel.drag = None;
    let to = if d.to > d.from { d.to - 1 } else { d.to }.min(len.saturating_sub(1));
    if to != d.from {
        actions.push(Action::Bookmark(BookmarkAction::Move { from: d.from, to }));
    }
}
