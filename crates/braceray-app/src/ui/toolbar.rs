//! The toolbar (52 px): sidebar toggle, file name with a subtitle (size · index state, or
//! indexing progress), the Tree · Split · Raw control, the search field and
//! the results toggle.

use eframe::egui::{self, Align, Layout, RichText, Role, Sense, vec2};

use super::icons::{self, Icon};
use super::search::{self, SearchBar};
use super::{Action, PaneMode, label_icon, pane_key};
use braceray_core::cache::IndexSource;

use crate::format;
use crate::tab::{OpenDocument, TabState};
use crate::theme::{self, Tokens};

/// Height of the toolbar.
pub const HEIGHT: f32 = 52.0;
/// Accessible name of the sidebar toggle.
pub const SIDEBAR: &str = "Sidebar";
/// Widest the search field gets.
const SEARCH_MAX: f32 = 360.0;
/// Narrowest the search field gets.
const SEARCH_MIN: f32 = 170.0;

/// What the toolbar shows.
pub struct ToolbarContext<'a> {
    /// The Settings page is shown: only the title (no view or search controls).
    pub settings: bool,
    /// The active tab.
    pub tab: Option<&'a OpenDocument>,
    /// Its index.
    pub active: usize,
    /// Current pane mode.
    pub mode: PaneMode,
    /// Space kept free at the left end (the macOS traffic lights).
    pub left_inset: f32,
    /// Search history.
    pub history: &'a [String],
    /// A comparison is shown: its title and subtitle (no view or search controls).
    pub compare: Option<(String, String)>,
}

/// Draws the toolbar.
pub fn show(
    ui: &mut egui::Ui,
    cx: &ToolbarContext<'_>,
    bar: &mut SearchBar,
    actions: &mut Vec<Action>,
) {
    let t = theme::tokens(ui);
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        if cx.left_inset > 0.0 {
            ui.add_space(cx.left_inset);
        }
        let tip = format!("Show or hide the sidebar ({})", shortcut(ui, "0"));
        if icons::button(ui, Icon::Sidebar, SIDEBAR, &tip, false).clicked() {
            actions.push(Action::ToggleSidebar);
        }
        let page = if cx.settings {
            Some((
                super::settings_page::TITLE.to_owned(),
                "Changes apply right away · Esc to go back".to_owned(),
            ))
        } else {
            cx.compare.clone()
        };
        if let Some((title, subtitle)) = page {
            let size = vec2(ui.available_width(), 34.0);
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add(
                    egui::Label::new(
                        RichText::new(title)
                            .font(theme::fonts::semibold(13.0))
                            .color(t.text),
                    )
                    .truncate(),
                );
                ui.add(
                    egui::Label::new(RichText::new(subtitle).size(11.0).color(t.faint)).truncate(),
                );
            });
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let results = icons::button(
                ui,
                Icon::PanelBottom,
                search::RESULTS,
                &format!("Show or hide the results ({})", shortcut_shift(ui, "F")),
                bar.results_open && cx.tab.is_some_and(|t| !t.search.query().text.is_empty()),
            );
            if results.clicked() {
                actions.push(Action::ToggleResults);
            }
            let has_file = cx.tab.is_some();
            // Narrow windows: a compact view switcher and less room kept for the title
            // (it truncates), so the search field keeps room for the typed text.
            let compact = ui.available_width() < COMPACT_BELOW;
            let title_room = if compact { 80.0 } else { 110.0 };
            let room = ui.available_width() - segmented_width(ui, &t, compact) - title_room - 20.0;
            let width = room.clamp(SEARCH_MIN, SEARCH_MAX);
            ui.add_enabled_ui(has_file, |ui| {
                let search = cx.tab.map(|t| &t.search);
                search::show(ui, bar, search, cx.history, width, actions);
            });
            let table = TableSegment {
                on: cx.tab.is_some_and(OpenDocument::table_shown),
                available: cx.tab.map_or(Err(""), |tab| tab.table_target().map(|_| ())),
            };
            ui.add_enabled_ui(has_file, |ui| {
                segmented(ui, &t, cx.mode, table, compact, actions)
            });
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                title(ui, &t, cx);
            });
        });
    });
}

/// File name (semibold) over a subtitle (indexing shows its progress; Cancel is in the
/// content area).
fn title(ui: &mut egui::Ui, t: &Tokens, cx: &ToolbarContext<'_>) {
    let size = vec2(ui.available_width(), 34.0);
    ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.spacing_mut().interact_size.y = 14.0;
        let (name, subtitle) = match cx.tab {
            Some(tab) => (tab.name.clone(), subtitle(tab)),
            None => ("Braceray".to_owned(), "No file open".to_owned()),
        };
        ui.add(
            egui::Label::new(
                RichText::new(name)
                    .font(theme::fonts::semibold(13.0))
                    .color(t.text),
            )
            .truncate(),
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add(egui::Label::new(RichText::new(subtitle).size(11.0).color(t.faint)).truncate());
        });
    });
}

/// `2.15 GB · indexed from cache`, `Indexing… 37 %`, …
pub fn subtitle(tab: &OpenDocument) -> String {
    let size = tab.document().map(|d| format::bytes(d.len()));
    let state = match &tab.state {
        TabState::Opening => "Opening…".to_owned(),
        TabState::Indexing { .. } => {
            let pct = tab.index_progress().map_or(0.0, |p| p.fraction * 100.0);
            format!("Indexing… {pct:.0} %")
        }
        TabState::Ready { loaded, .. } if !loaded.index.is_valid() => "invalid JSON".to_owned(),
        TabState::Ready { loaded, .. } => match loaded.source {
            IndexSource::Cache => "indexed from cache".to_owned(),
            IndexSource::Built => format!("indexed in {}", format::duration(loaded.elapsed)),
        },
        TabState::Failed { .. } => "can't open".to_owned(),
        TabState::Cancelled => "indexing cancelled".to_owned(),
    };
    match size {
        Some(size) => format!("{size} · {state}"),
        None => state,
    }
}

/// The Table segment: shown, and available (or why not).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableSegment {
    /// The table is shown.
    pub on: bool,
    /// `Err(reason)` when the selection can't be shown as a table.
    pub available: Result<(), &'static str>,
}

/// Label of the Table segment.
pub const TABLE: &str = "Table";

/// Below this toolbar width the view switcher is compact.
const COMPACT_BELOW: f32 = 700.0;

/// Segment labels.
fn segment_labels() -> Vec<&'static str> {
    PaneMode::ALL
        .iter()
        .map(|m| m.label())
        .chain(std::iter::once(TABLE))
        .collect()
}

/// Width of each segment.
fn segment_widths(ui: &egui::Ui, t: &Tokens, compact: bool) -> (Vec<f32>, egui::FontId) {
    let (size, pad) = if compact { (11.0, 5.0) } else { (12.0, 10.0) };
    let font = egui::FontId::proportional(size);
    let widths = segment_labels()
        .iter()
        .map(|l| {
            ui.painter()
                .layout_no_wrap((*l).to_owned(), font.clone(), t.text)
                .size()
                .x
                + 2.0 * pad
        })
        .collect();
    (widths, font)
}

/// Width of the whole view switcher.
fn segmented_width(ui: &egui::Ui, t: &Tokens, compact: bool) -> f32 {
    let (widths, _) = segment_widths(ui, t, compact);
    widths.iter().sum::<f32>() + 2.0 * (widths.len() as f32 + 1.0)
}

/// Tree · Split · Raw · Table.
fn segmented(
    ui: &mut egui::Ui,
    t: &Tokens,
    mode: PaneMode,
    table: TableSegment,
    compact: bool,
    actions: &mut Vec<Action>,
) {
    let labels = segment_labels();
    let (widths, font) = segment_widths(ui, t, compact);
    let total = segmented_width(ui, t, compact);
    let (track, _) = ui.allocate_exact_size(vec2(total, 28.0), Sense::hover());
    ui.painter().rect_filled(track, 8.0, t.field);
    let mut x = track.left() + 2.0;
    let file = ui.is_enabled();
    for (k, (label, w)) in labels.iter().zip(widths).enumerate() {
        let rect = egui::Rect::from_min_size(egui::pos2(x, track.top() + 2.0), vec2(w, 24.0));
        x += w + 2.0;
        let pane = PaneMode::ALL.get(k).copied();
        let (on, enabled, key) = match pane {
            Some(m) => {
                let key = match pane_key(m) {
                    egui::Key::Num1 => "1",
                    egui::Key::Num2 => "2",
                    _ => "3",
                };
                (m == mode && !table.on, file, key)
            }
            None => (table.on, file && (table.on || table.available.is_ok()), "4"),
        };
        let id = egui::Id::unique(("pane_mode", *label));
        let r = ui.interact(rect, id, Sense::click());
        let tip = format!("{label} ({})", shortcut(ui, key));
        let r = match (pane, table.available) {
            (None, Err(reason)) if !table.on && file => r.on_hover_text(format!("{tip}\n{reason}")),
            _ => r.on_hover_text(tip),
        };
        let name = format!("{label} view");
        label_icon(&r, Role::RadioButton, &name);
        r.widget_info(|| egui::WidgetInfo::selected(Role::RadioButton, enabled, on, name.clone()));
        if on {
            ui.painter()
                .rect_filled(rect.translate(vec2(0.0, 1.0)), 6.0, t.line);
            ui.painter().rect_filled(rect, 6.0, t.seg_on);
        } else if r.hovered() && enabled {
            ui.painter().rect_filled(rect, 6.0, t.hover);
        }
        let (font, color) = if on {
            (theme::fonts::semibold(font.size), t.text)
        } else if enabled {
            (font.clone(), t.muted)
        } else {
            (font.clone(), t.faint)
        };
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            *label,
            font,
            color,
        );
        if r.clicked() && enabled {
            actions.push(match pane {
                Some(m) => Action::SetPaneMode(m),
                None => Action::OpenTable(None),
            });
        }
    }
}

/// Accessible name of a pane mode button: "Tree view", "Split view", "Raw view".
pub fn mode_label(mode: PaneMode) -> String {
    format!("{} view", mode.label())
}

/// `"⌘O"` on macOS, `"Ctrl+O"` elsewhere.
pub fn shortcut(ui: &egui::Ui, key: &str) -> String {
    if ui.ctx().os() == egui::os::OperatingSystem::Mac {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// `"⌘⇧F"` on macOS, `"Ctrl+Shift+F"` elsewhere.
pub fn shortcut_shift(ui: &egui::Ui, key: &str) -> String {
    if ui.ctx().os() == egui::os::OperatingSystem::Mac {
        format!("⌘⇧{key}")
    } else {
        format!("Ctrl+Shift+{key}")
    }
}
