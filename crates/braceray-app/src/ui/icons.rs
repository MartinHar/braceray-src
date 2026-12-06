//! Stroke icons (1.5 px lines on a 16-unit grid), drawn with the painter from the shapes of
//! the reference design (`docs/design/ui-directions.html`). No icon font, so no missing
//! glyphs, and they scale with the UI.

use eframe::egui::epaint::{CubicBezierShape, PathShape, PathStroke};
use eframe::egui::{self, Color32, Pos2, Rect, Response, Role, Sense, Shape, Stroke, pos2, vec2};

use super::label_icon;
use crate::theme;

/// An icon of the set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Magnifier.
    Search,
    /// Chevron right (collapsed).
    ChevronRight,
    /// Chevron down (expanded, next).
    ChevronDown,
    /// Chevron up (previous).
    ChevronUp,
    /// Close / clear.
    Close,
    /// `{ }`, a JSON file.
    Braces,
    /// Clock, a recent file.
    Clock,
    /// Bookmark.
    Bookmark,
    /// Gear, settings.
    Gear,
    /// Two sheets, copy.
    Copy,
    /// Window with a left column, the sidebar.
    Sidebar,
    /// Window with a bottom strip, the results inspector.
    PanelBottom,
    /// Arrow right, go to.
    GoTo,
    /// Folder, open a file.
    Folder,
    /// Plus.
    Plus,
    /// Circle with a question mark, help.
    Help,
    /// Two sheets side by side, a comparison of two files.
    Compare,
    /// Two opposite arrows, swap A and B.
    Swap,
}

/// Point `(x, y)` of the 16-unit grid inside `r`.
fn at(r: Rect, x: f32, y: f32) -> Pos2 {
    pos2(
        r.left() + x * r.width() / 16.0,
        r.top() + y * r.height() / 16.0,
    )
}

fn line(p: &egui::Painter, r: Rect, pts: &[(f32, f32)], s: Stroke) {
    let pts: Vec<Pos2> = pts.iter().map(|&(x, y)| at(r, x, y)).collect();
    p.add(Shape::Path(PathShape::line(pts, PathStroke::from(s))));
}

fn closed(p: &egui::Painter, r: Rect, pts: &[(f32, f32)], s: Stroke) {
    let pts: Vec<Pos2> = pts.iter().map(|&(x, y)| at(r, x, y)).collect();
    p.add(Shape::Path(PathShape::closed_line(
        pts,
        PathStroke::from(s),
    )));
}

fn curve(p: &egui::Painter, r: Rect, c: [(f32, f32); 4], s: Stroke) {
    let pts = c.map(|(x, y)| at(r, x, y));
    p.add(Shape::CubicBezier(CubicBezierShape::from_points_stroke(
        pts,
        false,
        Color32::TRANSPARENT,
        PathStroke::from(s),
    )));
}

fn circle(p: &egui::Painter, r: Rect, (x, y): (f32, f32), rad: f32, s: Stroke) {
    p.circle_stroke(at(r, x, y), rad * r.width() / 16.0, s);
}

fn rrect(p: &egui::Painter, r: Rect, (x, y, w, h): (f32, f32, f32, f32), rad: f32, s: Stroke) {
    let k = r.width() / 16.0;
    let rect = Rect::from_min_size(at(r, x, y), vec2(w * k, h * k));
    p.rect_stroke(rect, rad * k, s, egui::StrokeKind::Middle);
}

/// Paints `icon` into `rect` (square) in `color`.
pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let k = rect.width() / 16.0;
    let s = Stroke::new(1.5 * k.max(0.75), color);
    let p = painter;
    let r = rect;
    match icon {
        Icon::Search => {
            circle(p, r, (7.0, 7.0), 4.5, s);
            line(p, r, &[(10.5, 10.5), (14.0, 14.0)], s);
        }
        Icon::ChevronRight => line(p, r, &[(6.0, 3.5), (10.5, 8.0), (6.0, 12.5)], s),
        Icon::ChevronDown => line(p, r, &[(3.5, 6.0), (8.0, 10.5), (12.5, 6.0)], s),
        Icon::ChevronUp => line(p, r, &[(3.5, 10.0), (8.0, 5.5), (12.5, 10.0)], s),
        Icon::Close => {
            line(p, r, &[(4.5, 4.5), (11.5, 11.5)], s);
            line(p, r, &[(11.5, 4.5), (4.5, 11.5)], s);
        }
        Icon::Compare => {
            closed(p, r, &[(2.0, 2.5), (7.0, 2.5), (7.0, 13.5), (2.0, 13.5)], s);
            closed(
                p,
                r,
                &[(9.0, 2.5), (14.0, 2.5), (14.0, 13.5), (9.0, 13.5)],
                s,
            );
            line(p, r, &[(3.8, 6.0), (5.2, 6.0)], s);
            line(p, r, &[(10.8, 6.0), (12.2, 6.0)], s);
            line(p, r, &[(10.8, 9.5), (12.2, 9.5)], s);
        }
        Icon::Swap => {
            line(p, r, &[(2.5, 5.5), (13.0, 5.5)], s);
            line(p, r, &[(10.0, 2.5), (13.0, 5.5), (10.0, 8.5)], s);
            line(p, r, &[(13.5, 10.5), (3.0, 10.5)], s);
            line(p, r, &[(6.0, 7.5), (3.0, 10.5), (6.0, 13.5)], s);
        }
        Icon::Braces => {
            for side in [1.0f32, -1.0] {
                let x = |v: f32| if side > 0.0 { v } else { 16.0 - v };
                curve(
                    p,
                    r,
                    [(x(6.0), 2.5), (x(4.4), 2.5), (x(4.0), 3.2), (x(4.0), 4.5)],
                    s,
                );
                line(p, r, &[(x(4.0), 4.5), (x(4.0), 6.1)], s);
                curve(
                    p,
                    r,
                    [(x(4.0), 6.1), (x(4.0), 7.0), (x(3.5), 7.5), (x(2.5), 8.0)],
                    s,
                );
                curve(
                    p,
                    r,
                    [(x(2.5), 8.0), (x(3.5), 8.5), (x(4.0), 9.0), (x(4.0), 9.9)],
                    s,
                );
                line(p, r, &[(x(4.0), 9.9), (x(4.0), 11.5)], s);
                curve(
                    p,
                    r,
                    [
                        (x(4.0), 11.5),
                        (x(4.0), 12.8),
                        (x(4.4), 13.5),
                        (x(6.0), 13.5),
                    ],
                    s,
                );
            }
        }
        Icon::Clock => {
            circle(p, r, (8.0, 8.0), 5.8, s);
            line(p, r, &[(8.0, 4.8), (8.0, 8.0), (10.2, 9.4)], s);
        }
        Icon::Bookmark => closed(
            p,
            r,
            &[
                (4.5, 2.5),
                (11.5, 2.5),
                (11.5, 13.5),
                (8.0, 11.0),
                (4.5, 13.5),
            ],
            s,
        ),
        Icon::Gear => {
            circle(p, r, (8.0, 8.0), 2.2, s);
            for (a, b) in [
                ((8.0, 1.8), (8.0, 3.6)),
                ((8.0, 12.4), (8.0, 14.2)),
                ((1.8, 8.0), (3.6, 8.0)),
                ((12.4, 8.0), (14.2, 8.0)),
                ((3.6, 3.6), (4.9, 4.9)),
                ((11.1, 11.1), (12.4, 12.4)),
                ((3.6, 12.4), (4.9, 11.1)),
                ((11.1, 4.9), (12.4, 3.6)),
            ] {
                line(p, r, &[a, b], s);
            }
        }
        Icon::Copy => {
            rrect(p, r, (5.5, 5.5, 8.0, 8.0), 1.5, s);
            line(
                p,
                r,
                &[
                    (10.5, 3.5),
                    (10.5, 2.0),
                    (2.5, 2.0),
                    (2.5, 10.0),
                    (4.0, 10.0),
                ],
                s,
            );
        }
        Icon::Sidebar => {
            rrect(p, r, (2.0, 3.0, 12.0, 10.0), 1.5, s);
            line(p, r, &[(6.5, 3.0), (6.5, 13.0)], s);
        }
        Icon::PanelBottom => {
            rrect(p, r, (2.0, 3.0, 12.0, 10.0), 1.5, s);
            line(p, r, &[(2.0, 9.5), (14.0, 9.5)], s);
        }
        Icon::GoTo => {
            line(p, r, &[(3.0, 8.0), (12.0, 8.0)], s);
            line(p, r, &[(9.0, 4.5), (12.5, 8.0), (9.0, 11.5)], s);
        }
        Icon::Folder => closed(
            p,
            r,
            &[
                (2.0, 3.5),
                (6.2, 3.5),
                (7.5, 5.0),
                (14.0, 5.0),
                (14.0, 13.0),
                (2.0, 13.0),
            ],
            s,
        ),
        Icon::Plus => {
            line(p, r, &[(8.0, 3.0), (8.0, 13.0)], s);
            line(p, r, &[(3.0, 8.0), (13.0, 8.0)], s);
        }
        Icon::Help => {
            circle(p, r, (8.0, 8.0), 6.0, s);
            curve(p, r, [(6.0, 6.3), (6.0, 4.0), (10.0, 4.0), (10.0, 6.3)], s);
            curve(p, r, [(10.0, 6.3), (10.0, 7.6), (8.0, 7.8), (8.0, 9.3)], s);
            p.circle_filled(at(r, 8.0, 11.6), 0.9 * k, color);
        }
    }
}

/// Size of an icon button.
pub const BUTTON: f32 = 28.0;

/// A frameless icon button (28 × 28, 16 px icon) with an accessible `label` and a tooltip.
/// `on` tints it with the accent (a toggled state).
pub fn button(ui: &mut egui::Ui, icon: Icon, label: &str, tooltip: &str, on: bool) -> Response {
    sized_button(ui, icon, label, tooltip, on, BUTTON, 16.0)
}

/// [`button`] at another size.
pub fn sized_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    tooltip: &str,
    on: bool,
    size: f32,
    icon_size: f32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    label_icon(&response, Role::Button, label);
    if ui.is_rect_visible(rect) {
        let t = theme::tokens(ui);
        let enabled = ui.is_enabled();
        let (hover, press) = super::buttons::motion(ui, &response, enabled);
        let base = if on {
            t.accent_soft
        } else {
            Color32::TRANSPARENT
        };
        let hovered = if on { t.accent_soft } else { t.hover };
        let fill = super::buttons::mix(
            super::buttons::mix(base, hovered, hover),
            t.line,
            0.5 * press,
        );
        ui.painter().rect_filled(rect, theme::ROUNDING, fill);
        let color = if on {
            t.accent
        } else if !enabled {
            t.faint.gamma_multiply(0.6)
        } else {
            super::buttons::mix(t.muted, t.text, hover)
        };
        let icon_rect = Rect::from_center_size(rect.center(), vec2(icon_size, icon_size));
        paint(ui.painter(), icon_rect, icon, color);
    }
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

/// Paints `icon` at the next position as a non-interactive `size` square.
pub fn show(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint(ui.painter(), rect, icon, color);
    }
    response
}

/// A filled five-pointed star (★) of outer `radius` centred on `c`: bookmarks in the
/// gutters and the sidebar.
pub fn star(painter: &egui::Painter, c: Pos2, radius: f32, color: Color32) {
    let inner = radius * 0.42;
    let point = |k: usize, r: f32| {
        let a = std::f32::consts::PI * (k as f32 / 5.0) - std::f32::consts::FRAC_PI_2;
        pos2(c.x + r * a.cos(), c.y + r * a.sin())
    };
    // Five triangles from the centre (the outline isn't convex, so not one polygon).
    for k in 0..5 {
        let tip = point(2 * k, radius);
        let left = point((2 * k + 9) % 10, inner);
        let right = point(2 * k + 1, inner);
        painter.add(Shape::convex_polygon(
            vec![c, left, tip, right],
            color,
            Stroke::NONE,
        ));
    }
}
