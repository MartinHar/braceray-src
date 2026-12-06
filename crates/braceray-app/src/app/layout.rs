//! The window layout of the Native design (step 12b): sidebar · toolbar · content · results
//! inspector · path bar. Panel sizes the user drags are saved once the drag ends.

use braceray_core::job::Repaint;
use eframe::egui;

use super::BracerayApp;
use crate::settings::{RESULTS_HEIGHT_RANGE, SIDEBAR_WIDTH_RANGE};
use crate::theme;
use crate::ui::{self, Action};

/// Height of the path bar.
pub const PATH_BAR_HEIGHT: f32 = 28.0;
/// macOS: height of the traffic lights' strip at the top of the sidebar.
pub const TITLEBAR_HEIGHT: f32 = 52.0;
/// macOS: left edge of the first traffic light.
pub const TRAFFIC_LIGHTS_LEFT: f32 = 18.0;
/// macOS: width the traffic lights need when the sidebar is hidden.
const TRAFFIC_LIGHTS_WIDTH: f32 = 84.0;

/// Makes `rect` move the window when dragged and zoom it on a double click (macOS
/// full-size content view). Registered before the widgets on top of it, which win.
fn window_drag_area(ui: &egui::Ui, rect: egui::Rect, id: &str) {
    let r = ui.interact(
        rect,
        egui::Id::unique(("window_drag", id)),
        egui::Sense::click_and_drag(),
    );
    if r.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if r.double_clicked() {
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }
}

/// Stores a dragged panel size in `slot`; `true` when it should be saved (changed and the
/// pointer is up).
/// A 1 px separator across `x` at `y`, on top of the panels.
fn hline(ui: &egui::Ui, y: f32, x: egui::Rangef, color: egui::Color32) {
    ui.ctx()
        .layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique("separators"),
        ))
        .hline(x, y, egui::Stroke::new(1.0, color));
}

/// Toolbar title and subtitle of a comparison.
fn compare_heading(view: &crate::compare::CompareView) -> (String, String) {
    let sub = if let Some(p) = view.progress() {
        format!("Comparing… {:.0} %", p * 100.0)
    } else if let (true, Some(o)) = (view.show_results, &view.outcome) {
        match o.diff.counts.total() {
            0 => "No differences".to_owned(),
            1 => "1 difference".to_owned(),
            n => format!("{} differences", crate::format::group_digits(n)),
        }
    } else {
        "Compare two files".to_owned()
    };
    (view.title(), sub)
}

fn remember(ui: &egui::Ui, slot: &mut f32, size: f32) -> bool {
    if (size - *slot).abs() < 0.5 || ui.input(|i| i.pointer.any_down()) {
        return false;
    }
    *slot = size;
    true
}

impl BracerayApp {
    /// Draws every panel; returns the rows drawn by the content (debug overlay).
    pub(super) fn layout(
        &mut self,
        ui: &mut egui::Ui,
        repaint: &Repaint,
        actions: &mut Vec<Action>,
    ) -> usize {
        let t = theme::tokens(ui);
        if self.settings.sidebar_visible {
            self.sidebar(ui, &t, actions);
        }
        let toolbar = egui::Panel::top("toolbar")
            .exact_size(ui::toolbar::HEIGHT)
            .frame(
                egui::Frame::new()
                    .fill(t.toolbar)
                    .inner_margin(egui::Margin::symmetric(12, 0)),
            )
            .show(ui, |ui| {
                if self.top_inset > 0.0 {
                    window_drag_area(ui, ui.max_rect(), "toolbar");
                }
                let cx = ui::toolbar::ToolbarContext {
                    settings: self.show_settings,
                    tab: self.tabs.get(self.active),
                    active: self.active,
                    mode: self.settings.pane_mode,
                    // macOS without the sidebar: the traffic lights are in the toolbar.
                    left_inset: if self.top_inset > 0.0 && !self.settings.sidebar_visible {
                        TRAFFIC_LIGHTS_WIDTH
                    } else {
                        0.0
                    },
                    history: &self.settings.search_history,
                    compare: self.active_compare().map(compare_heading),
                };
                ui::toolbar::show(ui, &cx, &mut self.search, actions);
            })
            .response
            .rect;
        hline(ui, toolbar.bottom() - 0.5, toolbar.x_range(), t.line);
        self.run_search(ui.ctx(), repaint);
        let compare = self.compare_active.filter(|&c| c < self.compares.len());
        if !self.show_settings && compare.is_none() {
            self.path_bar(ui, &t, actions);
            self.results_panel(ui, &t, repaint, actions);
        }
        let active = self.active;
        if self.show_settings {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(t.bg))
                .show(ui, |ui| {
                    ui::settings_page::show(ui, &mut self.settings, self.cache_info, actions);
                });
            return 0;
        }
        if let Some(c) = compare {
            let view = &mut self.compares[c];
            return egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(t.bg))
                .show(ui, |ui| ui::compare::show(ui, view, repaint, actions))
                .inner;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg))
            .show(ui, |ui| match self.tabs.get_mut(active) {
                Some(tab) => {
                    ui::body::show(ui, active, tab, self.settings.pane_mode, repaint, actions)
                }
                None => {
                    ui::empty::show(ui, actions);
                    0
                }
            })
            .inner
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, t: &theme::Tokens, actions: &mut Vec<Action>) {
        let (lo, hi) = SIDEBAR_WIDTH_RANGE;
        let panel = egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(self.settings.sidebar_width)
            .size_range(lo..=hi)
            .frame(
                egui::Frame::new()
                    .fill(t.sidebar)
                    .inner_margin(egui::Margin::symmetric(10, 0)),
            )
            .show(ui, |ui| {
                if self.top_inset > 0.0 {
                    let mut strip = ui.max_rect();
                    strip.set_height(self.top_inset);
                    window_drag_area(ui, strip.expand2(egui::vec2(10.0, 0.0)), "sidebar");
                }
                let cx = ui::sidebar::SidebarContext {
                    tabs: &self.tabs,
                    active: self.active,
                    recent: &self.settings.recent_files,
                    missing: &self.missing_recent,
                    settings_open: self.show_settings,
                    top_inset: self.top_inset,
                    bookmarks_open: self.settings.bookmarks_open,
                    bookmarks_focused: self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.panes.focus == crate::panes::Pane::Bookmarks),
                    compares: &self.compares,
                    compare_active: self.compare_active,
                };
                ui::sidebar::show(ui, &cx, &mut self.bookmark_panel, actions);
            });
        if remember(
            ui,
            &mut self.settings.sidebar_width,
            panel.response.rect.width(),
        ) {
            self.store.save(&self.settings);
        }
    }

    /// Breadcrumb + copy path on the left, Ln / Col · index · memory on the right.
    fn path_bar(&mut self, ui: &mut egui::Ui, t: &theme::Tokens, actions: &mut Vec<Action>) {
        let repaint = self.repaint();
        let format = self.settings.path_format;
        let memory = self.memory;
        let expanded = self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.crumbs.is_expanded());
        let height = if expanded {
            ui::breadcrumb::EXPANDED_BAR_HEIGHT
        } else {
            PATH_BAR_HEIGHT
        };
        let bar = egui::Panel::bottom("path_bar")
            .exact_size(height)
            .frame(
                egui::Frame::new()
                    .fill(t.toolbar)
                    .inner_margin(egui::Margin::symmetric(12, 0)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = 22.0;
                ui.spacing_mut().button_padding = egui::vec2(6.0, 2.0);
                let Some(tab) = self.tabs.get_mut(self.active) else {
                    ui.horizontal_centered(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui::status::show(ui, None, memory);
                        });
                    });
                    return;
                };
                let line = ui::status::StatusLine::of(tab);
                let mut switch_mode = false;
                let mut status = |ui: &mut egui::Ui| {
                    switch_mode |= ui::status::show(ui, Some(&line), memory);
                };
                match tab.tree.as_mut() {
                    Some(tree) => {
                        ui.horizontal_centered(|ui| {
                            ui::icons::show(ui, ui::icons::Icon::Braces, 14.0, t.accent);
                            let cx = ui::breadcrumb::BarContext {
                                tab_id: tab.id,
                                repaint: &repaint,
                                format,
                                js_root: &self.settings.js_root,
                            };
                            ui::breadcrumb::show(
                                ui,
                                tree,
                                &mut tab.crumbs,
                                &mut tab.copy,
                                &cx,
                                &mut status,
                                actions,
                            );
                        });
                    }
                    None => {
                        ui.horizontal_centered(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| status(ui),
                            );
                        });
                    }
                }
                if switch_mode {
                    actions.push(Action::SetJsonLines(self.active, !tab.json_lines));
                }
            })
            .response
            .rect;
        hline(ui, bar.top() + 0.5, bar.x_range(), t.line);
    }

    /// The results inspector of the active tab (above the path bar).
    fn results_panel(
        &mut self,
        ui: &mut egui::Ui,
        t: &theme::Tokens,
        repaint: &Repaint,
        actions: &mut Vec<Action>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if tab.search.query().text.is_empty() || !self.search.results_open {
            return;
        }
        let tab_id = tab.id;
        let (lo, _) = RESULTS_HEIGHT_RANGE;
        let max = (ui.available_height() * 0.8).max(lo + 30.0);
        let panel = egui::Panel::bottom("results_panel")
            .resizable(true)
            .default_size(self.settings.results_height.min(max))
            .size_range(lo..=max)
            .frame(egui::Frame::new().fill(t.panel2))
            .show(ui, |ui| {
                let cx = ui::results::ResultsContext {
                    tab_id,
                    repaint,
                    focused: tab.panes.focus == crate::panes::Pane::Results,
                };
                ui::results::show(ui, &mut tab.search, tab.tree.as_ref(), cx, actions)
            });
        let out = panel.inner;
        if out.focus {
            tab.panes.focus = crate::panes::Pane::Results;
        }
        if let Some(i) = out.jump {
            actions.push(Action::SearchJump(i));
        }
        let h = panel.response.rect.height();
        if h < max - 1.0 && remember(ui, &mut self.settings.results_height, h) {
            self.store.save(&self.settings);
        }
    }
}
