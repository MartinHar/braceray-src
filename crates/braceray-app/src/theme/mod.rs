//! The visual system of the Native design (step 12b, ADR 032): colour tokens per theme,
//! platform and accent ([`Tokens`]), fonts ([`fonts`]), and the egui style built from them.
//!
//! Widgets read colours with [`tokens`]; the accent the user picked lives in the egui
//! context ([`set_accent`]), so changing it applies on the next frame.

pub mod fonts;
mod palette;

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Shadow, Stroke, TextStyle, Theme,
    ThemePreference, Visuals,
};

pub use palette::{Accent, Platform, Tokens, composite, contrast};

use crate::settings::ThemeChoice;

/// Corner radius of controls (buttons, fields, rows).
pub const ROUNDING: u8 = 7;
/// Corner radius of floating panels (windows, menus, popups).
pub const PANEL_ROUNDING: u8 = 12;

fn accent_id() -> egui::Id {
    egui::Id::unique("braceray-accent")
}

/// The accent stored in `ctx` (Cyan until [`set_accent`] runs).
pub fn accent_of(ctx: &egui::Context) -> Accent {
    ctx.data(|d| d.get_temp::<Accent>(accent_id()))
        .unwrap_or_default()
}

/// Makes `accent` current: stores it and rebuilds both themes' visuals.
pub fn set_accent(ctx: &egui::Context, accent: Accent) {
    ctx.data_mut(|d| d.insert_temp(accent_id(), accent));
    for theme in [Theme::Dark, Theme::Light] {
        ctx.set_visuals_of(theme, visuals(&token_set(ctx, theme == Theme::Dark)));
    }
}

/// The tokens of `ctx`'s accent for the dark or light theme.
pub fn token_set(ctx: &egui::Context, dark: bool) -> Tokens {
    Tokens::new(dark, Platform::current(), accent_of(ctx))
}

/// The tokens for `ui` (its theme, the platform, the current accent).
pub fn tokens(ui: &egui::Ui) -> Tokens {
    token_set(ui.ctx(), ui.visuals().dark_mode)
}

/// The tokens of the theme `ctx` shows now.
pub fn tokens_ctx(ctx: &egui::Context) -> Tokens {
    token_set(ctx, ctx.theme() == Theme::Dark)
}

/// Installs the bundled fonts, text styles, spacing and both themes' visuals for
/// `accent` (once, at startup).
pub fn install(ctx: &egui::Context, accent: Accent) {
    fonts::install(ctx, fonts::bundled());
    for theme in [Theme::Dark, Theme::Light] {
        ctx.style_mut_of(theme, |style| {
            use FontFamily::{Monospace, Proportional};
            style.text_styles = [
                (
                    TextStyle::Small,
                    FontId::new(fonts::SMALL_SIZE, Proportional),
                ),
                (TextStyle::Body, FontId::new(fonts::UI_SIZE, Proportional)),
                (TextStyle::Button, FontId::new(fonts::UI_SIZE, Proportional)),
                (TextStyle::Heading, fonts::semibold(17.0)),
                (
                    TextStyle::Monospace,
                    FontId::new(fonts::CODE_SIZE, Monospace),
                ),
            ]
            .into();
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(10.0, 4.0);
            style.spacing.interact_size.y = 28.0;
            style.spacing.window_margin = egui::Margin::same(14);
            style.spacing.menu_margin = egui::Margin::same(6);
        });
    }
    set_accent(ctx, accent);
}

/// Switches the theme (instant: egui repaints with the other visuals next frame).
pub fn apply(ctx: &egui::Context, choice: ThemeChoice) {
    ctx.set_theme(preference(choice));
}

/// The egui preference of a choice.
pub fn preference(choice: ThemeChoice) -> ThemePreference {
    match choice {
        ThemeChoice::System => ThemePreference::System,
        ThemeChoice::Dark => ThemePreference::Dark,
        ThemeChoice::Light => ThemePreference::Light,
    }
}

/// egui's visuals from the tokens: quiet fills, 1 px lines, the accent only for focus and
/// selection.
fn visuals(t: &Tokens) -> Visuals {
    let mut v = if t.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    let r = CornerRadius::same(ROUNDING);
    let big = CornerRadius::same(PANEL_ROUNDING);
    v.override_text_color = None;
    v.weak_text_color = Some(t.muted);
    v.hyperlink_color = t.accent_text;
    v.panel_fill = t.bg;
    v.window_fill = t.panel2;
    v.window_stroke = Stroke::new(1.0, t.line);
    v.extreme_bg_color = t.bg;
    v.text_edit_bg_color = Some(t.bg);
    v.faint_bg_color = t.panel;
    v.code_bg_color = t.field;
    v.error_fg_color = t.error;
    v.warn_fg_color = t.warn;
    v.selection.bg_fill = t.hl;
    v.selection.stroke = Stroke::new(1.0, t.accent_text);
    v.window_corner_radius = big;
    v.menu_corner_radius = big;
    let shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(if t.dark { 90 } else { 26 }),
    };
    v.window_shadow = shadow;
    v.popup_shadow = shadow;
    v.window_highlight_topmost = false;

    let ws = &mut v.widgets;
    ws.noninteractive.bg_fill = t.panel2;
    ws.noninteractive.weak_bg_fill = t.panel2;
    ws.noninteractive.bg_stroke = Stroke::new(1.0, t.line);
    ws.noninteractive.fg_stroke = Stroke::new(1.0, t.text);
    ws.inactive.bg_fill = t.field;
    ws.inactive.weak_bg_fill = t.field;
    ws.inactive.bg_stroke = Stroke::NONE;
    ws.inactive.fg_stroke = Stroke::new(1.0, t.text);
    ws.hovered.bg_fill = t.hover;
    ws.hovered.weak_bg_fill = t.hover;
    ws.hovered.bg_stroke = Stroke::new(1.0, t.line);
    ws.hovered.fg_stroke = Stroke::new(1.5, t.text);
    ws.active.bg_fill = t.hover;
    ws.active.weak_bg_fill = t.hover;
    ws.active.bg_stroke = Stroke::new(1.0, t.sel_line);
    ws.active.fg_stroke = Stroke::new(1.5, t.text);
    ws.open.bg_fill = t.hover;
    ws.open.weak_bg_fill = t.hover;
    ws.open.bg_stroke = Stroke::new(1.0, t.line);
    ws.open.fg_stroke = Stroke::new(1.0, t.text);
    for w in [
        &mut ws.noninteractive,
        &mut ws.inactive,
        &mut ws.hovered,
        &mut ws.active,
        &mut ws.open,
    ] {
        w.corner_radius = r;
        w.expansion = 0.0;
    }
    v
}

/// The accent of `ui`'s theme.
pub fn accent(ui: &egui::Ui) -> Color32 {
    tokens(ui).accent
}

/// Error colour (banner stripe, messages).
pub fn error_color(ui: &egui::Ui) -> Color32 {
    tokens(ui).error
}

/// Warning colour (file changed on disk).
pub fn warn_color(ui: &egui::Ui) -> Color32 {
    tokens(ui).warn
}

/// Background of search matches.
pub fn search_soft(ui: &egui::Ui) -> Color32 {
    tokens(ui).hl
}

/// Background of the current search match (text on it uses [`Tokens::on_accent`]).
pub fn search_strong(ui: &egui::Ui) -> Color32 {
    tokens(ui).accent
}
