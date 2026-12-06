//! The app's buttons: one set of sizes and one motion for every screen.
//!
//! egui's stock button switches its fill in a single frame and sizes itself from the
//! text, so rows that mix kinds (a filled primary next to a text button) end up with
//! different heights and baselines. These buttons have a fixed height per [`Size`], text
//! centred on whole pixels, and ease their fill on hover (120 ms) and press (60 ms, with
//! a 1 px sink), so every button in the app looks and moves the same.

use eframe::egui::{
    self, Color32, Response, Role, Sense, Stroke, StrokeKind, TextStyle, TextWrapMode, WidgetText,
    vec2,
};

use egui::emath::GuiRounding as _;

use super::label_icon;
use crate::theme::{self, Tokens};

/// Hover fade in seconds.
pub const HOVER_TIME: f32 = 0.12;
/// Press fade in seconds.
pub const PRESS_TIME: f32 = 0.06;

/// What a button is for (decides its colours).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The one accent-filled action of a screen or dialog.
    Primary,
    /// A framed secondary action.
    Secondary,
    /// Accent text without a frame until hovered (links, "Cancel", "Copy details").
    Quiet,
    /// Plain text without a frame until hovered (toolbars, headers).
    Plain,
}

/// Height of a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// 32 px: empty states and error screens.
    Large,
    /// 28 px: dialogs and pages.
    Normal,
    /// 22 px: headers and strips (12 px text).
    Small,
}

impl Size {
    /// Height in points.
    pub fn height(self) -> f32 {
        match self {
            Size::Large => 32.0,
            Size::Normal => 28.0,
            Size::Small => 22.0,
        }
    }

    fn pad(self) -> f32 {
        match self {
            Size::Large => 16.0,
            Size::Normal => 12.0,
            Size::Small => 8.0,
        }
    }
}

/// A button of `kind` and `size` labelled `text`.
pub fn button(ui: &mut egui::Ui, text: &str, kind: Kind, size: Size) -> Response {
    let style = match size {
        Size::Small => TextStyle::Small,
        _ => TextStyle::Button,
    };
    // Semibold through the font, not `strong()`: that bakes egui's strong colour into
    // the text, so it wouldn't take the button's own colour.
    let rich = match (kind, size) {
        (Kind::Primary, Size::Small) => {
            egui::RichText::new(text).font(theme::fonts::semibold(theme::fonts::SMALL_SIZE))
        }
        (Kind::Primary, _) => {
            egui::RichText::new(text).font(theme::fonts::semibold(theme::fonts::UI_SIZE))
        }
        _ => egui::RichText::new(text).text_style(style.clone()),
    };
    let galley =
        WidgetText::from(rich).into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, style);
    let min_w = if kind == Kind::Primary { 72.0 } else { 0.0 };
    let w = (galley.size().x + 2.0 * size.pad()).max(min_w).round();
    let (rect, response) = ui.allocate_exact_size(vec2(w, size.height()), Sense::click());
    label_icon(&response, Role::Button, text);
    if ui.is_rect_visible(rect) {
        let t = theme::tokens(ui);
        let enabled = ui.is_enabled();
        let (hover, press) = motion(ui, &response, enabled);
        let c = colors(&t, kind, hover, press);
        let rect = rect.translate(vec2(0.0, press)); // 1 px sink while pressed
        let p = ui.painter();
        p.rect(rect, theme::ROUNDING, c.fill, c.stroke, StrokeKind::Inside);
        if response.has_focus() {
            p.rect_stroke(
                rect.expand(2.0),
                theme::ROUNDING + 2,
                Stroke::new(2.0, t.accent.gamma_multiply(0.6)),
                StrokeKind::Outside,
            );
        }
        // A disabled `Ui` already fades everything it paints.
        let text_color = c.text;
        // Whole pixels: half-pixel text looks blurred and sits off-centre.
        let pos = (rect.center() - galley.size() / 2.0).round_to_pixels(ui.pixels_per_point());
        ui.painter().galley(pos, galley, text_color);
    }
    response
}

/// [`button`] at [`Size::Normal`].
pub fn primary(ui: &mut egui::Ui, text: &str) -> Response {
    button(ui, text, Kind::Primary, Size::Normal)
}

/// [`Kind::Secondary`] at [`Size::Normal`].
pub fn secondary(ui: &mut egui::Ui, text: &str) -> Response {
    button(ui, text, Kind::Secondary, Size::Normal)
}

/// [`Kind::Quiet`] at [`Size::Normal`].
pub fn quiet(ui: &mut egui::Ui, text: &str) -> Response {
    button(ui, text, Kind::Quiet, Size::Normal)
}

/// [`Kind::Plain`] at [`Size::Small`]: header and strip actions.
pub fn small(ui: &mut egui::Ui, text: &str) -> Response {
    button(ui, text, Kind::Plain, Size::Small)
}

/// Eased hover (0–1) and press sink (0–1 px) of `response`.
pub fn motion(ui: &egui::Ui, response: &Response, enabled: bool) -> (f32, f32) {
    let ctx = ui.ctx();
    let hover = ctx.animate_bool_with_time_and_easing(
        response.id.with("hover"),
        enabled && (response.hovered() || response.has_focus()),
        HOVER_TIME,
        egui::emath::easing::cubic_out,
    );
    let press = ctx.animate_bool_with_time(
        response.id.with("press"),
        enabled && response.is_pointer_button_down_on(),
        PRESS_TIME,
    );
    (hover, press)
}

/// Colours of a button.
struct Colors {
    fill: Color32,
    stroke: Stroke,
    text: Color32,
}

fn colors(t: &Tokens, kind: Kind, hover: f32, press: f32) -> Colors {
    match kind {
        Kind::Primary => {
            // Hover lightens in dark mode and darkens in light mode; press goes further.
            let toward = if t.dark {
                Color32::WHITE
            } else {
                Color32::BLACK
            };
            let k = 0.10 * hover + 0.08 * press;
            Colors {
                fill: mix(t.accent, toward, k),
                stroke: Stroke::NONE,
                text: t.on_accent,
            }
        }
        Kind::Secondary => Colors {
            fill: mix(mix(t.bg, t.hover, hover), t.line, 0.5 * press),
            stroke: Stroke::new(1.0, t.line),
            text: t.text,
        },
        Kind::Quiet | Kind::Plain => {
            let hovered = mix(t.hover, t.line, 0.5 * press);
            Colors {
                fill: mix(Color32::TRANSPARENT, hovered, hover.max(press)),
                stroke: Stroke::NONE,
                text: if kind == Kind::Quiet {
                    t.accent_text
                } else {
                    mix(t.muted, t.text, hover)
                },
            }
        }
    }
}

/// Linear mix of two colours (`k` = 0 → `a`, 1 → `b`), alpha included.
pub fn mix(a: Color32, b: Color32, k: f32) -> Color32 {
    let k = k.clamp(0.0, 1.0);
    if k <= 0.0 {
        return a;
    }
    let l = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * k).round() as u8;
    let (a, b) = (a.to_array(), b.to_array());
    Color32::from_rgba_premultiplied(l(a[0], b[0]), l(a[1], b[1]), l(a[2], b[2]), l(a[3], b[3]))
}

/// Buttons side by side in one row, vertically centred, placed as a group: `align`
/// [`egui::Align::Center`] centres them, [`egui::Align::Max`] puts them at the right edge
/// (dialogs). They are added in reading order (so Tab moves left to right); the row's
/// width is measured once and kept, so the group doesn't jump between frames.
pub fn row(ui: &mut egui::Ui, align: egui::Align, add: impl FnOnce(&mut egui::Ui)) {
    let id = ui.make_persistent_id(("buttons_row", align as u8));
    let width: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
    let free = (ui.available_width() - width).max(0.0);
    let pad = match align {
        egui::Align::Min => 0.0,
        egui::Align::Center => (free / 2.0).round(),
        egui::Align::Max => free,
    };
    let r = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.add_space(pad);
        add(ui);
    });
    let used = r.response.rect.width() - pad;
    if (used - width).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, used));
        ui.ctx().request_discard("buttons row width");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_ends_and_middle() {
        let a = Color32::from_rgb(0, 100, 200);
        let b = Color32::from_rgb(200, 100, 0);
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, 0.5), Color32::from_rgb(100, 100, 100));
        assert_eq!(mix(a, b, 7.0), b, "clamped");
    }
}
