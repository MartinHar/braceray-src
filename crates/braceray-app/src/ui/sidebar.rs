//! The sidebar (replaces the tab strip): *Open* files, the active JSON Lines file's
//! *Invalid lines* (step 16, `ui::record_errors`), *Recent* files, *Bookmarks* of the
//! active file (step 15, `ui::bookmarks`), and Settings / Help at the bottom.
//!
//! Open files: click switches, × (on hover, always for the active file) or a middle click
//! closes. Recent files (minus the open ones): click opens; missing files are greyed out
//! with a Remove button on hover. The close / remove buttons always exist for keyboard,
//! screen readers and tests; they are only painted on hover, and the row's own click area
//! leaves them out so the two never overlap.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Align2, Color32, FontId, Rect, Response, Role, Sense, Stroke, TextStyle, pos2, vec2,
};

use super::icons::{self, Icon};
use super::{Action, label_icon};
use crate::format;
use crate::tab::{OpenDocument, TabState};
use crate::theme::{self, Platform, Tokens};

#[path = "sidebar_compare.rs"]
mod compare_items;
pub use compare_items::{COMPARE_FILES, compare_close_label};

/// Height of a sidebar item.
pub const ITEM_HEIGHT: f32 = 30.0;
/// Accessible name of the "+" next to *Open*.
pub const OPEN_FILE: &str = "Open a file";
/// Accessible name of the Clear button of *Recent*.
pub const CLEAR_RECENT: &str = "Clear recent";
/// Accessible name of the help menu button.
pub const HELP: &str = "Help";
/// Help menu entry that opens the keyboard shortcuts.
pub const HELP_SHORTCUTS: &str = "Keyboard shortcuts";
/// Help menu entry that opens the About dialog.
pub const HELP_ABOUT: &str = "About Braceray";

/// Accessible name of a close button.
pub fn close_label(name: &str) -> String {
    format!("Close {name}")
}

/// Accessible name of a missing recent file's remove button.
pub fn remove_label(name: &str) -> String {
    format!("Remove {name}")
}

/// What the sidebar shows.
pub struct SidebarContext<'a> {
    /// Open files.
    pub tabs: &'a [OpenDocument],
    /// The active one.
    pub active: usize,
    /// Recent files, newest first.
    pub recent: &'a [PathBuf],
    /// Recent files that don't exist any more.
    pub missing: &'a HashSet<PathBuf>,
    /// Space kept free at the top (the macOS traffic lights).
    pub top_inset: f32,
    /// The Settings page is shown (its item is the selected one).
    pub settings_open: bool,
    /// The Bookmarks section is expanded.
    pub bookmarks_open: bool,
    /// The bookmark list has the keyboard.
    pub bookmarks_focused: bool,
    /// Comparisons (step 18).
    pub compares: &'a [crate::compare::CompareView],
    /// The comparison shown instead of the active file.
    pub compare_active: Option<usize>,
}

/// Draws the sidebar into the panel's `ui`.
pub fn show(
    ui: &mut egui::Ui,
    cx: &SidebarContext<'_>,
    panel: &mut super::bookmarks::PanelState,
    actions: &mut Vec<Action>,
) {
    let t = theme::tokens(ui);
    ui.add_space(cx.top_inset);
    let footer_h = ITEM_HEIGHT + 16.0;
    let avail = (ui.available_height() - footer_h).max(0.0);
    let marks = super::bookmarks::BookmarksContext {
        tab: cx.tabs.get(cx.active),
        open: cx.bookmarks_open,
        focused: cx.bookmarks_focused,
    };
    let marks_h = super::bookmarks::height(&marks, avail);
    let list_h = (avail - marks_h).max(0.0);
    egui::ScrollArea::vertical()
        .id_salt("sidebar_list")
        .max_height(list_h)
        .min_scrolled_height(list_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            section(ui, &t, "Open", |ui| {
                let r = icons::sized_button(
                    ui,
                    Icon::Plus,
                    OPEN_FILE,
                    &format!("Open a JSON file ({})", super::toolbar::shortcut(ui, "O")),
                    false,
                    22.0,
                    14.0,
                );
                if r.clicked() {
                    actions.push(Action::OpenDialog);
                }
                compare_items::new_button(ui, actions);
            });
            if cx.tabs.is_empty() && cx.compares.is_empty() {
                placeholder(ui, &t, "No open files");
            }
            for (i, tab) in cx.tabs.iter().enumerate() {
                let selected = i == cx.active && !cx.settings_open && cx.compare_active.is_none();
                open_item(ui, &t, i, tab, selected, actions);
            }
            for (i, view) in cx.compares.iter().enumerate() {
                let selected = cx.compare_active == Some(i) && !cx.settings_open;
                compare_items::item(ui, &t, i, view, selected, actions);
            }
            if let Some(tab) = cx.tabs.get(cx.active) {
                super::record_errors::show(ui, &t, tab, actions);
            }

            let open: HashSet<&Path> = cx.tabs.iter().map(|t| t.key.as_path()).collect();
            let recent: Vec<&PathBuf> = cx
                .recent
                .iter()
                .filter(|p| !open.contains(p.as_path()))
                .collect();
            if !recent.is_empty() {
                section(ui, &t, "Recent", |ui| {
                    let r = ui
                        .add(egui::Button::new(small(ui, "Clear", t.faint)).frame(false))
                        .on_hover_text("Forget the recent files");
                    label_icon(&r, Role::Button, CLEAR_RECENT);
                    if r.clicked() {
                        actions.push(Action::ClearRecent);
                    }
                });
                for path in recent {
                    recent_item(ui, &t, path, cx.missing.contains(path), actions);
                }
            }
        });
    super::bookmarks::show(ui, &marks, panel, marks_h, actions);
    footer(ui, &t, cx.settings_open, actions);
}

fn small(ui: &egui::Ui, text: &str, color: Color32) -> egui::RichText {
    let _ = ui;
    egui::RichText::new(text)
        .size(theme::fonts::SMALL_SIZE)
        .color(color)
}

/// A section title (`Open`, `Recent`, …) with optional controls on the right.
fn section(ui: &mut egui::Ui, t: &Tokens, title: &str, right: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.set_height(22.0);
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(title)
                .font(theme::fonts::semibold(11.0))
                .color(t.faint),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    });
}

fn placeholder(ui: &mut egui::Ui, t: &Tokens, text: &str) {
    let (rect, _) = item_rect(ui);
    ui.painter().text(
        pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(theme::fonts::UI_SIZE),
        t.faint,
    );
}

fn item_rect(ui: &mut egui::Ui) -> (Rect, Response) {
    ui.allocate_exact_size(vec2(ui.available_width(), ITEM_HEIGHT), Sense::hover())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Normal,
    Selected,
    Dim,
}

/// What an item shows.
struct Item<'a> {
    icon: Icon,
    name: &'a str,
    /// Small text at the right end (size, state).
    trailing: Option<(&'a str, Color32)>,
    look: Look,
    /// Width kept free at the right end (for the × button).
    reserve: f32,
}

/// Paints an item: background, icon, name (truncated), trailing text.
fn paint_item(ui: &egui::Ui, t: &Tokens, rect: Rect, item: Item<'_>) {
    let Item {
        icon,
        name,
        trailing,
        look,
        reserve,
    } = item;
    if !ui.is_rect_visible(rect) {
        return;
    }
    let mac = Platform::current() == Platform::Mac;
    let p = ui.painter();
    let selected = look == Look::Selected;
    let hovered = ui.rect_contains_pointer(rect);
    let (fg, icon_color) = match look {
        Look::Selected if mac => (t.on_accent, t.on_accent),
        Look::Selected => (t.text, t.accent),
        Look::Normal => (t.text, t.accent),
        Look::Dim => (t.muted, t.faint),
    };
    if selected && mac {
        p.rect_filled(rect, theme::ROUNDING, t.accent);
    } else if selected {
        p.rect_filled(rect, 5.0, t.hover);
        let bar = Rect::from_min_size(
            pos2(rect.left(), rect.top() + 8.0),
            vec2(3.0, rect.height() - 16.0),
        );
        p.rect_filled(bar, 2.0, t.accent);
    } else if hovered && look != Look::Dim {
        p.rect_filled(rect, theme::ROUNDING, t.hover);
    }
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(16.0, 16.0));
    icons::paint(p, icon_rect, icon, icon_color);
    let text_left = rect.left() + 32.0;
    let mut right = rect.right() - 8.0 - reserve;
    if let Some((text, color)) = trailing {
        let color = if selected && mac { t.on_accent } else { color };
        let g = p.layout_no_wrap(
            text.to_owned(),
            FontId::proportional(theme::fonts::SMALL_SIZE),
            color,
        );
        let pos = pos2(right - g.size().x, rect.center().y - g.size().y / 2.0);
        if pos.x > text_left + 40.0 {
            right = pos.x - 6.0;
            p.galley(pos, g, color);
        }
    }
    let font = ui
        .style()
        .text_styles
        .get(&TextStyle::Body)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(theme::fonts::UI_SIZE));
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), font, fg);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - text_left).max(0.0));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    p.galley(pos2(text_left, rect.center().y - g.size().y / 2.0), g, fg);
}

/// The small × / remove button at the right end of `row`. Always registered, painted only
/// when `visible`.
fn trailing_button(
    ui: &mut egui::Ui,
    row: Rect,
    id: egui::Id,
    label: &str,
    visible: bool,
    on_accent: Option<Color32>,
) -> Response {
    let rect = Rect::from_center_size(pos2(row.right() - 15.0, row.center().y), vec2(20.0, 20.0));
    let r = ui.interact(rect, id, Sense::click());
    label_icon(&r, Role::Button, label);
    if visible || r.has_focus() {
        let t = theme::tokens(ui);
        if r.hovered() {
            let fill = if on_accent.is_some() {
                Color32::from_white_alpha(40)
            } else {
                t.line
            };
            ui.painter().rect_filled(rect, 5.0, fill);
        }
        let color = on_accent.unwrap_or(if r.hovered() { t.text } else { t.muted });
        icons::paint(ui.painter(), rect.shrink(4.0), Icon::Close, color);
    }
    r
}

fn open_item(
    ui: &mut egui::Ui,
    t: &Tokens,
    i: usize,
    tab: &OpenDocument,
    selected: bool,
    actions: &mut Vec<Action>,
) {
    let (rect, _) = item_rect(ui);
    let hovered = ui.rect_contains_pointer(rect);
    let show_close = hovered || selected;
    let click_rect = Rect::from_min_max(rect.min, pos2(rect.right() - 28.0, rect.bottom()));
    let response = ui
        .interact(
            click_rect,
            egui::Id::unique(("sidebar_open", tab.id)),
            Sense::click(),
        )
        .on_hover_text(tab.path.display().to_string());
    label_icon(&response, Role::Tab, &tab.name);
    response.widget_info(|| egui::WidgetInfo::selected(Role::Tab, true, selected, &tab.name));
    let status = match &tab.state {
        TabState::Opening => Some(("…".to_owned(), t.faint)),
        TabState::Indexing { .. } => {
            let pct = tab.index_progress().map_or(0.0, |p| p.fraction * 100.0);
            Some((format!("{pct:.0} %"), t.faint))
        }
        TabState::Failed { .. } => Some(("!".to_owned(), t.error)),
        _ if tab.banner.is_some() => Some(("!".to_owned(), t.warn)),
        _ => tab.document().map(|d| (format::bytes(d.len()), t.faint)),
    };
    let trailing = if show_close { None } else { status.as_ref() };
    let look = if selected {
        Look::Selected
    } else {
        Look::Normal
    };
    paint_item(
        ui,
        t,
        rect,
        Item {
            icon: Icon::Braces,
            name: &tab.name,
            trailing: trailing.map(|(s, c)| (s.as_str(), *c)),
            look,
            reserve: if show_close { 22.0 } else { 0.0 },
        },
    );
    let mac = Platform::current() == Platform::Mac;
    let close = trailing_button(
        ui,
        rect,
        egui::Id::unique(("sidebar_close", tab.id)),
        &close_label(&tab.name),
        show_close,
        (selected && mac).then_some(t.on_accent),
    )
    .on_hover_text("Close (Ctrl/Cmd+W)");
    if close.clicked() || response.middle_clicked() {
        actions.push(Action::Close(i));
    } else if response.clicked() {
        actions.push(Action::Focus(i));
    }
}

fn recent_item(
    ui: &mut egui::Ui,
    t: &Tokens,
    path: &Path,
    missing: bool,
    actions: &mut Vec<Action>,
) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let (rect, _) = item_rect(ui);
    let hovered = ui.rect_contains_pointer(rect);
    let id = egui::Id::unique(("sidebar_recent", path));
    if missing {
        let click_rect = Rect::from_min_max(rect.min, pos2(rect.right() - 28.0, rect.bottom()));
        let r = ui
            .interact(click_rect, id, Sense::hover())
            .on_hover_text(format!("{} no longer exists", path.display()));
        r.widget_info(|| {
            egui::WidgetInfo::labeled(Role::Label, false, format!("{name} (missing)"))
        });
        let trailing = (!hovered).then_some(("missing", t.faint));
        paint_item(
            ui,
            t,
            rect,
            Item {
                icon: Icon::Clock,
                name: &name,
                trailing,
                look: Look::Dim,
                reserve: if hovered { 22.0 } else { 0.0 },
            },
        );
        let remove = trailing_button(
            ui,
            rect,
            id.with("remove"),
            &remove_label(&name),
            hovered,
            None,
        )
        .on_hover_text("Remove from the recent files");
        if remove.clicked() {
            actions.push(Action::RemoveRecent(path.to_path_buf()));
        }
    } else {
        let r = ui
            .interact(rect, id, Sense::click())
            .on_hover_text(path.display().to_string());
        label_icon(&r, Role::Link, &name);
        paint_item(
            ui,
            t,
            rect,
            Item {
                icon: Icon::Clock,
                name: &name,
                trailing: None,
                look: Look::Normal,
                reserve: 0.0,
            },
        );
        if r.clicked() {
            actions.push(Action::Open(path.to_path_buf()));
        }
    }
}

fn footer(ui: &mut egui::Ui, t: &Tokens, settings_open: bool, actions: &mut Vec<Action>) {
    let rect = Rect::from_min_max(
        pos2(
            ui.max_rect().left(),
            ui.max_rect().bottom() - ITEM_HEIGHT - 10.0,
        ),
        pos2(ui.max_rect().right(), ui.max_rect().bottom() - 10.0),
    );
    ui.painter()
        .hline(rect.x_range(), rect.top() - 6.0, Stroke::new(1.0, t.line));
    let help_rect = Rect::from_min_size(
        pos2(rect.right() - icons::BUTTON, rect.top() + 1.0),
        vec2(icons::BUTTON, icons::BUTTON),
    );
    let settings_rect = Rect::from_min_max(rect.min, pos2(help_rect.left() - 4.0, rect.bottom()));
    let r = ui
        .interact(
            settings_rect,
            egui::Id::unique("sidebar_settings"),
            Sense::click(),
        )
        .on_hover_text("Settings");
    label_icon(&r, Role::Button, "Settings");
    paint_item(
        ui,
        t,
        settings_rect,
        Item {
            icon: Icon::Gear,
            name: "Settings",
            trailing: None,
            look: if settings_open {
                Look::Selected
            } else {
                Look::Normal
            },
            reserve: 0.0,
        },
    );
    if r.clicked() {
        actions.push(Action::ToggleSettings);
    }
    let help = ui
        .scope_builder(egui::UiBuilder::new().max_rect(help_rect), |ui| {
            icons::button(
                ui,
                Icon::Help,
                HELP,
                "Help: keyboard shortcuts, about Braceray",
                false,
            )
        })
        .inner;
    egui::Popup::menu(&help).show(|ui| {
        if ui.button(HELP_SHORTCUTS).clicked() {
            actions.push(Action::ToggleShortcuts);
            ui.close();
        }
        if ui.button(HELP_ABOUT).clicked() {
            actions.push(Action::ToggleAbout);
            ui.close();
        }
    });
}
