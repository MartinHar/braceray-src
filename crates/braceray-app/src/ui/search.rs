//! The search field in the toolbar:
//! `[🔍 search text…  All ▾  Aa ab .* $  33 / 490,665  ↑ ↓ ×]`, with an invalid query's
//! message right under it. `$` switches to JSONPath queries (on by itself when the text
//! starts with `$`).
//! The text and toggles belong to the app (one bar for every tab); each tab runs the
//! settled query on its own file.

use std::time::{Duration, Instant};

use braceray_core::search::SearchQuery;
use eframe::egui::{self, Key, RichText, Role};

use super::Action;
use super::icons::{self, Icon};
pub use super::search_widgets::{EXAMPLES, EXAMPLES_NAME, caret_lines};
use super::search_widgets::{scope_chip, show_error, show_examples, tiny_toggle};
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
pub const JSONPATH: &str = "JSONPath query";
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
/// Hint text of the field in JSONPath mode.
pub const HINT_JSONPATH: &str = "JSONPath, like $..price";
/// Hint text of the field in JSONPath mode on a JSON Lines file (step 16).
pub const HINT_JSONPATH_RECORDS: &str = "JSONPath, $ = each record, like $.level";
/// Tooltip of `$`.
pub const JSONPATH_TIP: &str = "JSONPath query (RFC 9535), like $.items[*].email, $..price or \
                                $.items[?@.price > 10]. Turns on by itself when the text \
                                starts with $; click to search for the text instead.";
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
    /// `$`: the text is a JSONPath query.
    pub jsonpath: bool,
    /// `$` was turned on because the text starts with `$` (it turns off with it).
    jsonpath_auto: bool,
    /// `$` was turned off by hand for this text (starting with `$`); it stays off while
    /// the text extends it (typing on), and auto-switching resumes for any other text.
    jsonpath_off: Option<String>,
    /// The query tabs run (the text lags behind typing by [`DEBOUNCE`]).
    pub settled: SearchQuery,
    /// The settled text is a JSONPath query.
    pub settled_jsonpath: bool,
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
            jsonpath: false,
            jsonpath_auto: false,
            jsonpath_off: None,
            settled: SearchQuery::default(),
            settled_jsonpath: false,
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
        self.settled_jsonpath = self.jsonpath;
    }

    /// `true` if the text or a toggle differs from the settled query.
    pub fn is_unsettled(&self) -> bool {
        self.settled != self.query() || self.settled_jsonpath != self.jsonpath
    }

    /// After a text change: `$` follows a leading `$` unless it was turned off by hand.
    pub fn auto_mode(&mut self) {
        let dollar = self.text.trim_start().starts_with('$');
        if self
            .jsonpath_off
            .as_ref()
            .is_some_and(|t| !self.text.starts_with(t.as_str()))
        {
            self.jsonpath_off = None;
        }
        if dollar && !self.jsonpath && self.jsonpath_off.is_none() {
            self.jsonpath = true;
            self.jsonpath_auto = true;
        } else if !dollar && self.jsonpath && self.jsonpath_auto {
            self.jsonpath = false;
            self.jsonpath_auto = false;
        }
    }

    /// The `$` toggle was clicked (its new value is in `jsonpath`).
    fn mode_clicked(&mut self) {
        self.jsonpath_auto = false;
        self.jsonpath_off =
            (!self.jsonpath && self.text.trim_start().starts_with('$')).then(|| self.text.clone());
        self.settle();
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
        self.jsonpath_off = None;
        self.auto_mode();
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
    if let Some(s) = search
        && let Some(message) = s.error.as_deref()
        && !bar.text.is_empty()
    {
        let caret = s.error_pos.map(|p| (bar.text.as_str(), p));
        show_error(ui.ctx(), rect, message, caret);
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
    let toggles = if narrow { 3.0 } else { 4.0 };
    let fixed = toggles * 26.0 + chip + 26.0 + 16.0; // toggles, scope chip, magnifier, gaps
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
    // A narrow field keeps the old four controls: `$` shows only in JSONPath mode (to turn
    // it off; it turns on by itself), and there the text toggles, which don't apply, hide.
    if (!narrow || bar.jsonpath)
        && tiny_toggle(ui, &mut bar.jsonpath, "$", JSONPATH, JSONPATH_TIP).clicked()
    {
        bar.mode_clicked();
    }
    let before = bar.toggles();
    if !(narrow && bar.jsonpath) {
        // The text toggles don't apply to JSONPath.
        ui.add_enabled_ui(!bar.jsonpath, |ui| {
            tiny_toggle(ui, &mut bar.regex, ".*", REGEX, REGEX_TIP);
            tiny_toggle(ui, &mut bar.whole_word, "ab", WORD, WORD);
            tiny_toggle(ui, &mut bar.case_sensitive, "Aa", CASE, CASE);
            scope_chip(ui, &mut bar.scope, narrow);
        });
    }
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
        let records = search.is_some_and(|s| s.json_lines);
        let hint = match (bar.jsonpath, records) {
            (true, true) => HINT_JSONPATH_RECORDS,
            (true, false) => HINT_JSONPATH,
            (false, _) => HINT,
        };
        let field = egui::TextEdit::singleline(&mut bar.text)
            .id(id)
            .hint_text(RichText::new(hint).color(t.faint))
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
        let allowed = bar.jsonpath && bar.text.trim() == "$";
        show_examples(
            ui,
            &response,
            rect,
            (allowed && bar.has_focus, allowed),
            records,
            actions,
        );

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
        bar.auto_mode();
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
            if bar.is_unsettled() {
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
