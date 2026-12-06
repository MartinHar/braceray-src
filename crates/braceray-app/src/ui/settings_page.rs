//! The Settings page: replaces the content area (sidebar → Settings; Esc or a file in the
//! sidebar goes back). Grouped cards with the label on the left and the control on the
//! right, like macOS System Settings. Every change applies at once.

use braceray_core::path::PathFormat;
use eframe::egui::{self, Align, Layout, RichText, Sense, Stroke, vec2};

use super::Action;
use crate::format;
use crate::settings::{
    CACHE_MAX_RANGE, CACHE_MIN_FILE_RANGE, COPY_LIMIT_RANGE, GROUP_SIZE_RANGE, MAX_RESULTS_RANGE,
    Settings, ThemeChoice, valid_js_root,
};
use crate::theme::{self, Accent, Platform, Tokens};

/// Title of the page (toolbar).
pub const TITLE: &str = "Settings";
/// Accessible name of the index cache switch.
pub const CACHE_SWITCH: &str = "Cache indexes on disk";
/// Label of the "remember search options" switch.
pub const REMEMBER_SWITCH: &str = "Remember search options";
/// Widest the page's column gets.
const COLUMN: f32 = 640.0;
/// Height of a row.
const ROW: f32 = 44.0;

/// What the page shows about the index cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheInfo {
    /// No cache dir (no home directory in the environment).
    Unavailable,
    /// Measuring or clearing.
    Busy,
    /// Bytes in use.
    Size(u64),
}

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// Draws the page into the content area. Edits `settings` in place and pushes
/// [`Action::SettingsChanged`] when anything changed.
pub fn show(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    cache: CacheInfo,
    actions: &mut Vec<Action>,
) {
    let before = settings.clone();
    let t = theme::tokens(ui);
    egui::ScrollArea::vertical()
        .id_salt("settings_page")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let full = ui.available_width();
            let width = (full - 48.0).clamp(320.0, COLUMN);
            ui.add_space(24.0);
            ui.horizontal(|ui| {
                ui.add_space(((full - width) / 2.0).max(0.0));
                ui.vertical(|ui| {
                    ui.set_width(width);
                    page(ui, &t, settings, cache, actions);
                    ui.add_space(32.0);
                });
            });
        });
    if *settings != before {
        actions.push(Action::SettingsChanged);
    }
}

fn page(
    ui: &mut egui::Ui,
    t: &Tokens,
    settings: &mut Settings,
    cache: CacheInfo,
    actions: &mut Vec<Action>,
) {
    group(ui, t, "Appearance", |g| {
        g.row(
            "Theme",
            Some("Follow the system, or always dark or light"),
            |ui| {
                let options = ThemeChoice::ALL.map(|c| (c, c.label()));
                if let Some(c) = super::pane::segmented(ui, &options, settings.theme) {
                    settings.theme = c;
                }
                None
            },
        );
        g.row(
            "Accent",
            Some("Focus, selection and search matches"),
            |ui| {
                // Right to left: reversed, so the swatches read in the usual order.
                for accent in Accent::ALL.into_iter().rev() {
                    if accent_swatch(ui, accent, settings.accent == accent).clicked() {
                        settings.accent = accent;
                    }
                }
                None
            },
        );
    });

    group(ui, t, "Index cache", |g| {
        g.row(
            CACHE_SWITCH,
            Some("Re-opening a file loads its index instead of rebuilding it"),
            |ui| {
                switch(ui, &mut settings.index_cache_enabled, CACHE_SWITCH);
                None
            },
        );
        let on = settings.index_cache_enabled;
        g.row("Max cache size (GB)", None, |ui| {
            let r = ui.add_enabled_ui(on, |ui| {
                gib_slider(
                    ui,
                    &mut settings.index_cache_max_bytes,
                    CACHE_MAX_RANGE,
                    GIB,
                )
            });
            Some(r.inner)
        });
        g.row(
            "Min file size (MB)",
            Some("Smaller files index fast anyway"),
            |ui| {
                let r = ui.add_enabled_ui(on, |ui| {
                    gib_slider(
                        ui,
                        &mut settings.index_cache_min_file_bytes,
                        CACHE_MIN_FILE_RANGE,
                        MIB,
                    )
                });
                Some(r.inner)
            },
        );
        let (text, hint) = match cache {
            CacheInfo::Unavailable => ("Clear cache".to_owned(), "No cache folder on this system"),
            CacheInfo::Busy => ("Clear cache".to_owned(), "Measuring…"),
            CacheInfo::Size(b) => (
                format!("Clear cache ({})", format::bytes(b)),
                "Deletes every cached index",
            ),
        };
        g.row("Cached indexes", Some(hint), |ui| {
            let enabled = matches!(cache, CacheInfo::Size(_));
            if ui
                .add_enabled_ui(enabled, |ui| super::buttons::secondary(ui, &text))
                .inner
                .clicked()
            {
                actions.push(Action::ClearCache);
            }
            None
        });
    });

    group(ui, t, "Search", |g| {
        g.row(
            REMEMBER_SWITCH,
            Some("Aa, ab, .* and All / Keys / Values come back at the next start"),
            |ui| {
                switch(ui, &mut settings.remember_search_options, REMEMBER_SWITCH);
                None
            },
        );
        g.row(
            "Max stored results",
            Some("The count is always exact; F3 reaches matches past this"),
            |ui| {
                Some(
                    ui.add(
                        egui::DragValue::new(&mut settings.max_stored_results)
                            .range(MAX_RESULTS_RANGE.0..=MAX_RESULTS_RANGE.1)
                            .speed(10_000),
                    ),
                )
            },
        );
    });

    group(ui, t, "Tree", |g| {
        g.row(
            "Group size",
            Some("Huge arrays show as [0 … 999], [1000 … 1999], …"),
            |ui| {
                Some(
                    ui.add(
                        egui::DragValue::new(&mut settings.tree_group_size)
                            .range(GROUP_SIZE_RANGE.0..=GROUP_SIZE_RANGE.1)
                            .speed(10),
                    ),
                )
            },
        );
    });

    group(ui, t, "Copy", |g| {
        g.row("Path format", None, |ui| {
            let options = PathFormat::ALL.map(|f| (f, f.label()));
            if let Some(f) = super::pane::segmented(ui, &options, settings.path_format) {
                settings.path_format = f;
            }
            None
        });
        g.row("JavaScript root name", Some("data.orders[0]"), |ui| {
            // Typed text lives in a buffer; only valid names reach the settings.
            let buf_id = ui.make_persistent_id("js_root_buffer");
            let mut root = ui
                .data_mut(|d| d.get_temp::<String>(buf_id))
                .unwrap_or_else(|| settings.js_root.clone());
            let edit = ui
                .add(egui::TextEdit::singleline(&mut root).desired_width(140.0))
                .on_hover_text("Letters, digits, _, $ and dots");
            if valid_js_root(root.trim()) {
                settings.js_root = root.trim().to_owned();
            }
            if edit.has_focus() {
                ui.data_mut(|d| d.insert_temp(buf_id, root));
            } else {
                ui.data_mut(|d| d.remove::<String>(buf_id));
            }
            Some(edit)
        });
        g.row(
            "Ask before copying over (MB)",
            Some("Bigger values ask first and offer to export to a file"),
            |ui| {
                Some(gib_slider(
                    ui,
                    &mut settings.copy_limit_bytes,
                    COPY_LIMIT_RANGE,
                    MIB,
                ))
            },
        );
    });

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if super::empty::text_button(ui, "Reset to defaults").clicked() {
            let recent = std::mem::take(&mut settings.recent_files);
            *settings = Settings {
                recent_files: recent,
                ..Settings::default()
            };
        }
    });
}

/// Rows of one card.
struct Group<'u> {
    ui: &'u mut egui::Ui,
    t: Tokens,
    rows: usize,
}

impl Group<'_> {
    /// A row: `label` (and a faint `hint` below it) on the left, `control` on the right.
    /// `control` returns the widget to name after the label (screen readers, tests).
    fn row(
        &mut self,
        label: &str,
        hint: Option<&str>,
        control: impl FnOnce(&mut egui::Ui) -> Option<egui::Response>,
    ) {
        let ui = &mut *self.ui;
        let t = &self.t;
        if self.rows > 0 {
            let r = ui.available_rect_before_wrap();
            ui.painter().hline(
                (r.left() + 14.0)..=r.right(),
                r.top(),
                Stroke::new(1.0, t.line2),
            );
        }
        self.rows += 1;
        let height = if hint.is_some() { ROW + 6.0 } else { ROW };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let inner = rect.shrink2(vec2(14.0, 0.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::right_to_left(Align::Center)),
        );
        child.spacing_mut().item_spacing.x = 6.0;
        let named = control(&mut child);
        child.with_layout(Layout::top_down(Align::Min), |ui| {
            let used = if hint.is_some() { 32.0 } else { 18.0 };
            ui.add_space(((height - used) / 2.0).max(0.0));
            ui.spacing_mut().item_spacing.y = 1.0;
            let l = ui.add(egui::Label::new(RichText::new(label).color(t.text)).truncate());
            if let Some(r) = named {
                let _ = r.labelled_by(l.id);
            }
            if let Some(h) = hint {
                ui.add(
                    egui::Label::new(
                        RichText::new(h)
                            .size(theme::fonts::SMALL_SIZE)
                            .color(t.faint),
                    )
                    .truncate(),
                );
            }
        });
    }
}

/// A titled card of rows.
fn group(ui: &mut egui::Ui, t: &Tokens, title: &str, add: impl FnOnce(&mut Group<'_>)) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.label(
            RichText::new(title)
                .font(theme::fonts::semibold(theme::fonts::UI_SIZE))
                .color(t.muted),
        );
    });
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(t.panel2)
        .stroke(Stroke::new(1.0, t.line))
        .corner_radius(theme::PANEL_ROUNDING)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut g = Group { ui, t: *t, rows: 0 };
            add(&mut g);
        });
    ui.add_space(14.0);
}

/// An on / off switch (accessible as a checkbox named `label`).
fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let t = theme::tokens(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    if r.clicked() {
        *on = !*on;
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, label));
    let k = ui.ctx().animate_bool(r.id, *on);
    let track = if *on { t.accent } else { t.line };
    ui.painter().rect_filled(rect, 10.0, track);
    let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, k);
    ui.painter()
        .circle_filled(egui::pos2(x, rect.center().y), 8.0, egui::Color32::WHITE);
    r
}

/// A round accent swatch (the accent of the current theme), ringed when selected.
fn accent_swatch(ui: &mut egui::Ui, accent: Accent, selected: bool) -> egui::Response {
    let size = vec2(22.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let dark = ui.visuals().dark_mode;
    let color = Tokens::new(dark, Platform::current(), accent).accent;
    let t = theme::tokens(ui);
    let c = rect.center();
    if selected {
        ui.painter().circle_stroke(c, 10.0, Stroke::new(2.0, color));
        ui.painter().circle_filled(c, 6.5, color);
    } else {
        let ring = if response.hovered() { t.muted } else { t.line };
        ui.painter().circle_filled(c, 8.0, color);
        ui.painter().circle_stroke(c, 9.5, Stroke::new(1.0, ring));
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, accent.label())
    });
    response.on_hover_text(accent.label())
}

/// A drag value in `unit`s (GiB or MiB) that edits a byte count within `range`.
fn gib_slider(
    ui: &mut egui::Ui,
    bytes: &mut u64,
    (lo, hi): (u64, u64),
    unit: u64,
) -> egui::Response {
    let mut value = *bytes as f64 / unit as f64;
    let response = ui.add(
        egui::DragValue::new(&mut value)
            .range(lo as f64 / unit as f64..=hi as f64 / unit as f64)
            .speed(0.1)
            .max_decimals(1),
    );
    if response.changed() {
        *bytes = ((value * unit as f64).round() as u64).clamp(lo, hi);
    }
    response
}
