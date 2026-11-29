//! The search field in the toolbar:
//! `[🔍 search text…  All ▾  Aa ab .*  33 / 490,665  ↑ ↓ ×]`, with an invalid regex's
//! message right under it.
//! The text and toggles belong to the app (one bar for every tab); each tab runs the
//! settled query on its own file.

use std::time::{Duration, Instant};

use braceray_core::search::SearchQuery;
use eframe::egui::{self, Key, RichText, Role};

use super::Action;
use super::icons::{self, Icon};
use crate::search_view::TabSearch;
use crate::settings::{ScopeChoice, SearchToggles};
use crate::theme;

/// Typing waits this long before the search starts.
pub const DEBOUNCE: Duration = Duration::from_millis(150);
/// Hint text of the field (also its accessible name).
pub const HINT: &str = "Search text…";
/// Accessible name of the field.
pub const FIELD: &str = "Search";
/// Accessible names of the buttons.
pub const CASE: &str = "Match case";
/// See [`CASE`].
pub const WORD: &str = "Whole word";
/// See [`CASE`].
pub const REGEX: &str = "Regular expression";
/// See [`CASE`].
pub const NEXT: &str = "Next match";
/// See [`CASE`].
pub const PREV: &str = "Previous match";
/// See [`CASE`].
pub const CLEAR: &str = "Clear search";
/// See [`CASE`].
pub const HISTORY: &str = "Search history";
/// See [`CASE`].
pub const RESULTS: &str = "Results";
/// Accessible name of the scope chip (its value is "All", "Keys" or "Values").
pub const SCOPE: &str = "Search in";
/// Tooltip of `.*`: the regex rules (ADR 038).
pub const REGEX_TIP: &str = "Regular expression (Rust regex syntax). ^ and $ match at line \
                             starts and ends; a match stops at a line break and at 64 KiB; \
                             patterns that can match empty text aren't allowed.";
/// Tooltip of the scope chip.
pub const SCOPE_TIP: &str = "Search in keys, values or everywhere. A match must lie inside \
                             one key or one value (a string with its quotes, a number, true, \
                             false or null).";

/// The bar's state.
#[derive(Debug)]
pub struct SearchBar {
    /// The text in the field.
    pub text: String,
    /// `Aa`.
    pub case_sensitive: bool,
    /// `ab|`.
    pub whole_word: bool,
    /// `.*`.
    pub regex: bool,
    /// `All ▾`.
    pub scope: ScopeChoice,
    /// The query tabs run (the text lags behind typing by [`DEBOUNCE`]).
    pub settled: SearchQuery,
    edited_at: Option<Instant>,
    /// The last edit of the text (kept after it settles; for timings).
    pub last_edit: Option<Instant>,
    /// Focus the field and select its text on the next frame.
    pub focus: bool,
    /// The field had the keyboard focus last frame.
    pub has_focus: bool,
    /// The results panel is expanded.
    pub results_open: bool,
}

impl Default for SearchBar {
    fn default() -> Self {
        SearchBar {
            text: String::new(),
            case_sensitive: false,
            whole_word: false,
            regex: false,
            scope: ScopeChoice::All,
            settled: SearchQuery::default(),
            edited_at: None,
            last_edit: None,
            focus: false,
            has_focus: false,
            results_open: true,
        }
    }
}

impl SearchBar {
    /// An empty bar with these toggles (remembered search options).
    pub fn with_toggles(t: SearchToggles) -> Self {
        SearchBar {
            case_sensitive: t.case_sensitive,
            whole_word: t.whole_word,
            regex: t.regex,
            scope: t.scope,
            ..SearchBar::default()
        }
    }

    /// The toggles as saved in the settings.
    pub fn toggles(&self) -> SearchToggles {
        SearchToggles {
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            regex: self.regex,
            scope: self.scope,
        }
    }

    /// The query of the current text and toggles.
    pub fn query(&self) -> SearchQuery {
        SearchQuery {
            text: self.text.clone(),
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            regex: self.regex,
            scope: self.scope.scope(),
        }
    }

    /// Settles the query now (toggles, Enter, history, clearing).
    pub fn settle(&mut self) {
        self.edited_at = None;
        self.settled = self.query();
    }

    /// Settles the text once typing paused for [`DEBOUNCE`]; returns how long to wait
    /// otherwise.
    pub fn tick(&mut self) -> Option<Duration> {
        let at = self.edited_at?;
        let waited = at.elapsed();
        if waited >= DEBOUNCE {
            self.settle();
            None
        } else {
            Some(DEBOUNCE - waited)
        }
    }

    /// Replaces the text (history pick) and searches right away.
    pub fn set_text(&mut self, text: String) {
        self.text = text;
        self.settle();
    }
}

/// Fields narrower than this drop × and shrink the scope chip.
const NARROW: f32 = 320.0;

/// Height of the search field.
pub const HEIGHT: f32 = 30.0;

/// Draws the search field (`width` wide) for the active tab's `search`: magnifier (history),
/// text, `Aa` / `ab` / `.*`, count, ↑ ↓ and clear, all inside one field. ↓ in an empty
/// field opens the history.
pub fn show(
    ui: &mut egui::Ui,
    bar: &mut SearchBar,
    search: Option<&TabSearch>,
    history: &[String],
    width: f32,
    actions: &mut Vec<Action>,
) {
    let t = theme::tokens(ui);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, HEIGHT), egui::Sense::hover());
    let error = search.is_some_and(|s| s.error.is_some());
    if let Some(message) = search.and_then(|s| s.error.as_deref())
        && !bar.text.is_empty()
    {
        show_error(ui.ctx(), rect, message);
    }
    if bar.has_focus {
        ui.painter()
            .rect_filled(rect.expand(3.0), theme::ROUNDING + 3, t.accent_soft);
    }
    let border = if error {
        t.error
    } else if bar.has_focus {
        t.sel_line
    } else {
        t.line
    };
    ui.painter().rect(
        rect,
        8.0,
        t.bg,
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    let inner = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 6.0, rect.top()),
        egui::pos2(rect.right() - 4.0, rect.bottom()),
    );
    let mut field_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    let ui = &mut field_ui;
    ui.spacing_mut().item_spacing.x = 2.0;

    // Right to left: clear, ↓, ↑, count, toggles, scope; then the magnifier and the text.
    // A narrow field (the smallest windows) drops × (Esc clears) and shrinks the scope
    // chip to its chevron, so the text keeps room.
    let narrow = width < NARROW;
    if !narrow {
        let clear = ui
            .add_enabled_ui(!bar.text.is_empty(), |ui| {
                icons::sized_button(ui, Icon::Close, CLEAR, "Clear (Esc)", false, 22.0, 12.0)
            })
            .inner;
        if clear.clicked() {
            bar.text.clear();
            bar.settle();
        }
    }
    let has = search.is_some_and(|s| s.count() > 0);
    for (icon, name, tip, action) in [
        (
            Icon::ChevronDown,
            NEXT,
            "Next match (Enter, F3)",
            Action::SearchNext,
        ),
        (
            Icon::ChevronUp,
            PREV,
            "Previous match (Shift+Enter, Shift+F3)",
            Action::SearchPrev,
        ),
    ] {
        let b = ui
            .add_enabled_ui(has, |ui| {
                icons::sized_button(ui, icon, name, tip, false, 22.0, 14.0)
            })
            .inner;
        if b.clicked() {
            actions.push(action);
        }
    }
    if search.is_some_and(|s| s.is_stepping()) {
        ui.add(egui::Spinner::new().size(12.0));
    }
    let full = search.map(TabSearch::count_text).unwrap_or_default();
    let mut short = search.map(TabSearch::short_count_text).unwrap_or_default();
    // The text keeps at least 64 pt: past that, the count drops its "/ total" (the
    // tooltip and the results header still have it).
    let chip = if narrow { 24.0 } else { 44.0 };
    let fixed = 3.0 * 26.0 + chip + 26.0 + 16.0; // toggles, scope chip, magnifier, gaps
    let count_w = ui
        .painter()
        .layout_no_wrap(short.clone(), egui::FontId::proportional(12.0), t.muted)
        .size()
        .x
        + 8.0;
    if ui.available_width() - fixed - count_w < 64.0
        && let Some((current, _)) = short.split_once(" / ")
    {
        short = current.to_owned();
    }
    if !short.is_empty() {
        ui.add_space(4.0);
        let color = if error { t.error } else { t.muted };
        let r = ui
            .add(egui::Label::new(
                RichText::new(short).size(12.0).color(color),
            ))
            .on_hover_text(&full);
        // Screen readers and tests get the full sentence ("match 3 of 18,442").
        r.widget_info(|| egui::WidgetInfo::labeled(Role::Label, true, &full));
        ui.add_space(4.0);
    }
    let before = bar.toggles();
    tiny_toggle(ui, &mut bar.regex, ".*", REGEX, REGEX_TIP);
    tiny_toggle(ui, &mut bar.whole_word, "ab", WORD, WORD);
    tiny_toggle(ui, &mut bar.case_sensitive, "Aa", CASE, CASE);
    scope_chip(ui, &mut bar.scope, narrow);
    if before != bar.toggles() {
        bar.settle();
    }

    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let hist = icons::sized_button(
            ui,
            Icon::Search,
            HISTORY,
            if history.is_empty() {
                ""
            } else {
                "Recent searches (↓)"
            },
            false,
            22.0,
            16.0,
        );
        let popup_id = egui::Popup::default_response_id(&hist);
        if hist.clicked() && !history.is_empty() {
            egui::Popup::toggle_id(ui.ctx(), popup_id);
        }

        let id = egui::Id::unique("search_field");
        let field = egui::TextEdit::singleline(&mut bar.text)
            .id(id)
            .hint_text(RichText::new(HINT).color(t.faint))
            .frame(egui::Frame::NONE)
            .desired_width(ui.available_width())
            .min_size(egui::vec2(0.0, 20.0))
            .align(egui::Align2::LEFT_CENTER)
            .margin(egui::Margin::symmetric(2, 0))
            .return_key(None);
        let response = ui.add(field);
        response.widget_info(|| {
            let mut info = egui::WidgetInfo::text_edit(true, &bar.text, &bar.text, HINT);
            info.label = Some(FIELD.to_owned());
            info
        });
        field_keys(ui, bar, &response, history, popup_id, actions);

        egui::Popup::new(popup_id, ui.ctx().clone(), hist.rect, ui.layer_id())
            .kind(egui::PopupKind::Menu)
            .open_memory(None)
            .show(|ui| {
                ui.set_min_width(220.0);
                for h in history {
                    if ui.button(h).clicked() {
                        actions.push(Action::SearchHistory(h.clone()));
                        ui.close();
                    }
                }
            });
    });
}

/// Focus requests, typing, Enter / Shift+Enter, Esc and ↓ (history) of the text field.
fn field_keys(
    ui: &egui::Ui,
    bar: &mut SearchBar,
    response: &egui::Response,
    history: &[String],
    popup_id: egui::Id,
    actions: &mut Vec<Action>,
) {
    let id = response.id;
    if bar.focus {
        bar.focus = false;
        response.request_focus();
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(bar.text.chars().count()),
            );
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
        }
    }
    if response.changed() {
        bar.last_edit = Some(Instant::now());
        if bar.text.is_empty() {
            bar.settle();
        } else {
            bar.edited_at = Some(Instant::now());
        }
    }
    bar.has_focus = response.has_focus();
    if response.has_focus() {
        let (enter, shift, down) = ui.input_mut(|i| {
            let shift = i.consume_key(egui::Modifiers::SHIFT, Key::Enter);
            let enter = shift || i.consume_key(egui::Modifiers::NONE, Key::Enter);
            let down = bar.text.is_empty()
                && !history.is_empty()
                && i.consume_key(egui::Modifiers::NONE, Key::ArrowDown);
            (enter, shift, down)
        });
        if down {
            egui::Popup::open_id(ui.ctx(), popup_id);
        }
        if enter {
            if bar.settled != bar.query() {
                bar.settle();
            }
            actions.push(if shift {
                Action::SearchPrev
            } else {
                Action::SearchNext
            });
        }
    }
    if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
        if bar.text.is_empty() {
            actions.push(Action::CloseSearch);
        } else {
            bar.text.clear();
            bar.settle();
            response.request_focus();
        }
    }
}

/// A small text toggle inside the field (`Aa`, `ab`, `.*`): faint, accent when on.
fn tiny_toggle(
    ui: &mut egui::Ui,
    value: &mut bool,
    text: &str,
    name: &str,
    tip: &str,
) -> egui::Response {
    let t = theme::tokens(ui);
    let font = egui::FontId::new(11.0, egui::FontFamily::Monospace);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, t.faint);
    let size = egui::vec2(galley.size().x + 10.0, 20.0);
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
    let r = r.on_hover_text(tip);
    r.widget_info(|| egui::WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *value, name));
    if r.clicked() {
        *value = !*value;
    }
    if ui.is_rect_visible(rect) {
        let (fill, color) = if *value {
            (t.accent_soft, t.accent_text)
        } else if r.hovered() && ui.is_enabled() {
            (t.hover, t.text)
        } else if ui.is_enabled() {
            (egui::Color32::TRANSPARENT, t.muted)
        } else {
            (egui::Color32::TRANSPARENT, t.faint.gamma_multiply(0.55))
        };
        ui.painter().rect_filled(rect, 5.0, fill);
        let pos = rect.center() - galley.size() / 2.0;
        ui.painter().galley(pos, galley, color);
    }
    r
}

/// Menu labels of the scope choices.
fn scope_menu_label(s: ScopeChoice) -> &'static str {
    match s {
        ScopeChoice::All => "Keys and values",
        ScopeChoice::Keys => "Keys only",
        ScopeChoice::Values => "Values only",
    }
}

/// The scope chip (`All ▾`, accent when not All) and its menu. `compact`: only the
/// chevron (`K ▾` / `V ▾` when a scope is chosen).
fn scope_chip(ui: &mut egui::Ui, scope: &mut ScopeChoice, compact: bool) {
    let t = theme::tokens(ui);
    let font = egui::FontId::proportional(11.5);
    let text = match (compact, *scope) {
        (false, s) => s.label(),
        (true, ScopeChoice::All) => "",
        (true, ScopeChoice::Keys) => "K",
        (true, ScopeChoice::Values) => "V",
    };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, t.muted);
    let pad = if text.is_empty() { 16.0 } else { 22.0 };
    let size = egui::vec2(galley.size().x + pad, 20.0);
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
    let r = if compact {
        r.on_hover_text(format!(
            "{SCOPE}: {}. {SCOPE_TIP}",
            scope_menu_label(*scope)
        ))
    } else {
        r.on_hover_text(SCOPE_TIP)
    };
    let value = scope.label();
    r.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(Role::ComboBox, true, SCOPE);
        info.current_text_value = Some(value.to_owned());
        info
    });
    let popup_id = egui::Popup::default_response_id(&r);
    if r.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }
    if ui.is_rect_visible(rect) {
        let on = *scope != ScopeChoice::All;
        let (fill, color) = if on {
            (t.accent_soft, t.accent_text)
        } else if r.hovered() {
            (t.hover, t.text)
        } else {
            (egui::Color32::TRANSPARENT, t.muted)
        };
        ui.painter().rect_filled(rect, 5.0, fill);
        let pos = egui::pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(pos, galley, color);
        let chevron = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            egui::vec2(10.0, 10.0),
        );
        icons::paint(ui.painter(), chevron, Icon::ChevronDown, color);
    }
    egui::Popup::new(popup_id, ui.ctx().clone(), rect, ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .open_memory(None)
        .show(|ui| {
            ui.set_min_width(150.0);
            for choice in ScopeChoice::ALL {
                if ui
                    .selectable_label(*scope == choice, scope_menu_label(choice))
                    .clicked()
                {
                    *scope = choice;
                    ui.close();
                }
            }
        });
}

/// The message of an invalid query right under the search field at `field`.
pub fn show_error(ctx: &egui::Context, field: egui::Rect, message: &str) {
    egui::Area::new(egui::Id::unique("search_error"))
        .order(egui::Order::Foreground)
        .fixed_pos(field.left_bottom() + egui::vec2(0.0, 4.0))
        .interactable(false)
        .show(ctx, |ui| {
            let t = theme::tokens(ui);
            egui::Frame::new()
                .fill(t.bg)
                .stroke(egui::Stroke::new(1.0, t.error))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_max_width(field.width());
                    ui.add(egui::Label::new(
                        RichText::new(message).size(12.0).color(t.error),
                    ));
                });
        });
}
