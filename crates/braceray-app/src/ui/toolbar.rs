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
        if cx.settings {
            let size = vec2(ui.available_width(), 34.0);
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    RichText::new(super::settings_page::TITLE)
                        .font(theme::fonts::semibold(13.0))
                        .color(t.text),
                );
                ui.label(
                    RichText::new("Changes apply right away · Esc to go back")
                        .size(11.0)
                        .color(t.faint),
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
            // The title needs ~110 px; the segmented control ~150.
            let room = ui.available_width() - 150.0 - 110.0 - 20.0;
            let width = room.clamp(SEARCH_MIN, SEARCH_MAX);
            ui.add_enabled_ui(has_file, |ui| {
                let search = cx.tab.map(|t| &t.search);
                search::show(ui, bar, search, cx.history, width, actions);
            });
            ui.add_enabled_ui(has_file, |ui| segmented(ui, &t, cx.mode, actions));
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

/// Tree · Split · Raw.
fn segmented(ui: &mut egui::Ui, t: &Tokens, mode: PaneMode, actions: &mut Vec<Action>) {
    let font = egui::FontId::proportional(12.0);
    let pad = vec2(10.0, 3.0);
    let widths: Vec<f32> = PaneMode::ALL
        .iter()
        .map(|m| {
            ui.painter()
                .layout_no_wrap(m.label().to_owned(), font.clone(), t.text)
                .size()
                .x
                + 2.0 * pad.x
        })
        .collect();
    let total = widths.iter().sum::<f32>() + 2.0 * (PaneMode::ALL.len() as f32 + 1.0);
    let (track, _) = ui.allocate_exact_size(vec2(total, 28.0), Sense::hover());
    ui.painter().rect_filled(track, 8.0, t.field);
    let mut x = track.left() + 2.0;
    let enabled = ui.is_enabled();
    for (m, w) in PaneMode::ALL.into_iter().zip(widths) {
        let rect = egui::Rect::from_min_size(egui::pos2(x, track.top() + 2.0), vec2(w, 24.0));
        x += w + 2.0;
        let id = egui::Id::unique(("pane_mode", m.label()));
        let r = ui.interact(rect, id, Sense::click());
        let key = match pane_key(m) {
            egui::Key::Num1 => "1",
            egui::Key::Num2 => "2",
            _ => "3",
        };
        let r = r.on_hover_text(format!("{} ({})", m.label(), shortcut(ui, key)));
        label_icon(&r, Role::RadioButton, &mode_label(m));
        r.widget_info(|| {
            egui::WidgetInfo::selected(Role::RadioButton, enabled, m == mode, mode_label(m))
        });
        let on = m == mode;
        if on {
            ui.painter()
                .rect_filled(rect.translate(vec2(0.0, 1.0)), 6.0, t.line);
            ui.painter().rect_filled(rect, 6.0, t.seg_on);
        } else if r.hovered() && enabled {
            ui.painter().rect_filled(rect, 6.0, t.hover);
        }
        let (font, color) = if on {
            (theme::fonts::semibold(12.0), t.text)
        } else {
            (font.clone(), t.muted)
        };
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            m.label(),
            font,
            color,
        );
        if r.clicked() && enabled {
            actions.push(Action::SetPaneMode(m));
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
