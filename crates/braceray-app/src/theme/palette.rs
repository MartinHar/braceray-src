//! The colour tokens of the Native design (`docs/design/ui-directions.html` → *Chosen:
//! Native*): one set per theme and platform, plus the accent the user picked.
//!
//! The reference page's `faint` and punctuation greys are a little darker (light) or
//! lighter (dark) here, and accent-coloured text uses [`Tokens::accent_text`], so every text
//! token reaches 4.5:1 on every background it's drawn on (step 12b; the contrast tests).
//! Light strings and numbers are a shade darker for the same reason (selected rows).

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};

/// The accent colour setting (Settings → Appearance).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    /// `#0a7f9e` / `#2cc5e8` (default, the "ray" colour of the icon).
    #[default]
    Cyan,
    /// `#2563eb` / `#5b9bff`.
    Blue,
    /// `#7c3aed` / `#a78bfa`.
    Violet,
    /// `#15803d` / `#3ccf82` (strings move to teal).
    Green,
    /// `#c2410c` / `#fb923c` (numbers move to teal).
    Orange,
    /// `#be185d` / `#f472b6`.
    Pink,
}

impl Accent {
    /// All accents, in the order the settings show them.
    pub const ALL: [Accent; 6] = [
        Accent::Cyan,
        Accent::Blue,
        Accent::Violet,
        Accent::Green,
        Accent::Orange,
        Accent::Pink,
    ];

    /// Name in the UI.
    pub fn label(self) -> &'static str {
        match self {
            Accent::Cyan => "Cyan",
            Accent::Blue => "Blue",
            Accent::Violet => "Violet",
            Accent::Green => "Green",
            Accent::Orange => "Orange",
            Accent::Pink => "Pink",
        }
    }

    /// `(light, light as text, dark, text on dark)`. On light backgrounds the text on the
    /// accent is white; light-theme accent-coloured text is darkened where the accent
    /// itself falls short of 4.5:1 on a selection.
    fn shades(self) -> (u32, u32, u32, u32) {
        match self {
            Accent::Cyan => (0x0a7f9e, 0x09728e, 0x2cc5e8, 0x04212b),
            Accent::Blue => (0x2563eb, 0x2460e4, 0x5b9bff, 0x06142e),
            Accent::Violet => (0x7c3aed, 0x7c3aed, 0xa78bfa, 0x1a0d38),
            Accent::Green => (0x15803d, 0x147a3a, 0x3ccf82, 0x032a14),
            Accent::Orange => (0xc2410c, 0xbc3f0c, 0xfb923c, 0x2b1103),
            Accent::Pink => (0xbe185d, 0xbe185d, 0xf472b6, 0x3a0820),
        }
    }
}

/// Which platform's greys and selection style to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    /// Finder style: accent-filled sidebar selection, full-size content view.
    Mac,
    /// File Explorer style: neutral selection with an accent bar (also Linux).
    Windows,
}

impl Platform {
    /// The platform the app was built for (Linux uses the Windows look).
    pub const fn current() -> Platform {
        if cfg!(target_os = "macos") {
            Platform::Mac
        } else {
            Platform::Windows
        }
    }
}

/// Every colour the UI draws with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    /// `true` for the dark set.
    pub dark: bool,
    /// Content background (tree, raw view).
    pub bg: Color32,
    /// Zebra rows, quiet areas.
    pub panel: Color32,
    /// Results inspector, popups, the active segment.
    pub panel2: Color32,
    /// Separators and control outlines.
    pub line: Color32,
    /// Lighter separator (under pane headers).
    pub line2: Color32,
    /// Main text.
    pub text: Color32,
    /// Secondary text (labels, pane headers).
    pub muted: Color32,
    /// Tertiary text (counts, line numbers, section titles).
    pub faint: Color32,
    /// Hover fill.
    pub hover: Color32,
    /// Filled controls (segmented control track, chips).
    pub field: Color32,
    /// Sidebar background.
    pub sidebar: Color32,
    /// Toolbar and path bar background.
    pub toolbar: Color32,
    /// The selected segment of a segmented control.
    pub seg_on: Color32,
    /// The accent.
    pub accent: Color32,
    /// Accent-coloured text (links, the current result's path).
    pub accent_text: Color32,
    /// Text on an accent fill.
    pub on_accent: Color32,
    /// Focus ring, toggled icon buttons (10 / 12 % accent).
    pub accent_soft: Color32,
    /// Search match highlight (16 / 22 % accent). Text on it is drawn in
    /// [`text`](Self::text), not in its syntax colour.
    pub hl: Color32,
    /// Selected row (10 / 12 % accent).
    pub sel: Color32,
    /// Focused field border (45 / 50 % accent).
    pub sel_line: Color32,
    /// Syntax: keys.
    pub key: Color32,
    /// Syntax: strings.
    pub string: Color32,
    /// Syntax: numbers.
    pub number: Color32,
    /// Syntax: `true` / `false` / `null`.
    pub literal: Color32,
    /// Syntax: punctuation.
    pub punct: Color32,
    /// Errors (invalid JSON, failed search).
    pub error: Color32,
    /// Warnings (file changed on disk); also changed values in a diff.
    pub warn: Color32,
    /// Diff: changed values (text and symbols).
    pub changed: Color32,
    /// Diff: values only in B (text and symbols).
    pub added: Color32,
    /// Diff: values only in A.
    pub removed: Color32,
    /// Diff: background of an added row (translucent).
    pub added_bg: Color32,
    /// Diff: background of a removed row (translucent).
    pub removed_bg: Color32,
    /// Diff: background of a changed value (translucent).
    pub changed_bg: Color32,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// `rgb` at `alpha` (0–1) as a premultiplied translucent colour.
fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0).round() as u8)
}

impl Tokens {
    /// The token set for a theme, platform and accent.
    ///
    /// ```
    /// use braceray_app::theme::{Accent, Platform, Tokens};
    /// let t = Tokens::new(true, Platform::Mac, Accent::Cyan);
    /// assert_eq!(t.accent, eframe::egui::Color32::from_rgb(0x2c, 0xc5, 0xe8));
    /// ```
    pub fn new(dark: bool, platform: Platform, accent: Accent) -> Tokens {
        let win = platform == Platform::Windows;
        let (light_acc, light_text, dark_acc, on_dark) = accent.shades();
        let mut t = if dark {
            Tokens {
                dark,
                bg: hex(if win { 0x1c1c1c } else { 0x17191d }),
                panel: hex(if win { 0x1f1f1f } else { 0x12161c }),
                panel2: hex(if win { 0x232323 } else { 0x1e2025 }),
                line: hex(if win { 0x2e2e2e } else { 0x2a2d33 }),
                line2: hex(0x1b2129),
                text: hex(0xdbe2ea),
                muted: hex(0x9aa5b2),
                faint: hex(0x8d96a3),
                hover: hex(if win { 0x2d2d2d } else { 0x1a2028 }),
                field: hex(if win { 0x2b2b2b } else { 0x1a2028 }),
                sidebar: hex(if win { 0x202020 } else { 0x1c1e22 }),
                toolbar: hex(if win { 0x272727 } else { 0x202227 }),
                seg_on: hex(if win { 0x3a3a3a } else { 0x262e38 }),
                accent: hex(dark_acc),
                accent_text: hex(dark_acc),
                on_accent: hex(on_dark),
                accent_soft: alpha(hex(dark_acc), 0.12),
                hl: alpha(hex(dark_acc), 0.22),
                sel: alpha(hex(dark_acc), 0.12),
                sel_line: alpha(hex(dark_acc), 0.5),
                key: hex(0x8cc4ff),
                string: hex(0x9fd69a),
                number: hex(0xf2b37b),
                literal: hex(0xc9a6ff),
                punct: hex(0x8d97a3),
                error: hex(0xf87171),
                warn: hex(0xfbbf24),
                changed: hex(0xfbbf24),
                added: hex(0x7ee08f),
                removed: hex(0xff8f8a),
                added_bg: alpha(hex(0x3fb950), 0.14),
                removed_bg: alpha(hex(0xf85149), 0.14),
                changed_bg: alpha(hex(0xfbbf24), 0.14),
            }
        } else {
            Tokens {
                dark,
                bg: hex(0xffffff),
                panel: hex(0xf7f8fa),
                panel2: hex(0xffffff),
                line: hex(0xe5e8ec),
                line2: hex(0xeef0f3),
                text: hex(0x1b2128),
                muted: hex(0x56616d),
                faint: hex(0x626b76),
                hover: hex(if win { 0xefefef } else { 0xf1f3f6 }),
                field: hex(0xf2f4f7),
                sidebar: hex(if win { 0xf3f3f3 } else { 0xeceef1 }),
                toolbar: hex(if win { 0xfafafa } else { 0xf6f6f7 }),
                seg_on: hex(0xffffff),
                accent: hex(light_acc),
                accent_text: hex(light_text),
                on_accent: Color32::WHITE,
                accent_soft: alpha(hex(light_acc), 0.10),
                hl: alpha(hex(light_acc), 0.16),
                sel: alpha(hex(light_acc), 0.10),
                sel_line: alpha(hex(light_acc), 0.45),
                key: hex(0x1d5fa8),
                string: hex(0x2e7930),
                number: hex(0xab4f0e),
                literal: hex(0x7a3fd1),
                punct: hex(0x626a75),
                error: hex(0xb91c1c),
                warn: hex(0xb45309),
                changed: hex(0x93410a),
                added: hex(0x1a7334),
                removed: hex(0xb42318),
                added_bg: alpha(hex(0x2da44e), 0.12),
                removed_bg: alpha(hex(0xe5534b), 0.11),
                changed_bg: alpha(hex(0xf59e0b), 0.16),
            }
        };
        // Keep syntax colours out of the accent's way.
        let teal = hex(if dark { 0x5fd8c8 } else { 0x0f766e });
        match accent {
            Accent::Green => t.string = teal,
            Accent::Orange => t.number = teal,
            _ => {}
        }
        t
    }

    /// Every text-on-background pair the UI draws, as `(text, background)` token names
    /// with opaque colours (translucent backgrounds composited over [`Tokens::bg`]).
    /// The contrast test checks each one.
    pub fn text_pairs(&self) -> Vec<(String, Color32, Color32)> {
        let over = |c: Color32| composite(c, self.bg);
        let ui_text = [
            ("text", self.text),
            ("muted", self.muted),
            ("faint", self.faint),
        ];
        let syntax = [
            ("key", self.key),
            ("string", self.string),
            ("number", self.number),
            ("literal", self.literal),
            ("punct", self.punct),
        ];
        let status = [("error", self.error), ("warn", self.warn)];
        let accent_text = [("accent_text", self.accent_text)];
        let chrome = [
            ("bg", self.bg),
            ("panel", self.panel),
            ("panel2", self.panel2),
            ("hover", self.hover),
            ("field", self.field),
            ("sidebar", self.sidebar),
            ("toolbar", self.toolbar),
            ("sel", over(self.sel)),
        ];
        // Tree, raw view and results rows: content, zebra, hover, selection.
        let rows = [
            ("bg", self.bg),
            ("panel", self.panel),
            ("panel2", self.panel2),
            ("hover", self.hover),
            ("sel", over(self.sel)),
        ];
        let notices = [
            ("bg", self.bg),
            ("panel2", self.panel2),
            ("toolbar", self.toolbar),
        ];
        let segment = [("text", self.text)];
        let mut out = Vec::new();
        let mut add = |texts: &[(&str, Color32)], bgs: &[(&str, Color32)]| {
            for (tn, tc) in texts {
                for (bn, bc) in bgs {
                    out.push((format!("{tn} on {bn}"), *tc, *bc));
                }
            }
        };
        add(&ui_text, &chrome);
        add(&accent_text, &chrome);
        add(&syntax, &rows);
        add(&ui_text, &rows);
        add(&status, &notices);
        add(&segment, &[("seg_on", self.seg_on)]);
        add(&[("muted", self.muted)], &[("field", self.field)]);
        // Diff rows: status and values on their tints, and on plain rows.
        let diff_text = [
            ("added", self.added),
            ("removed", self.removed),
            ("changed", self.changed),
            ("text", self.text),
            ("muted", self.muted),
        ];
        add(
            &diff_text,
            &[
                ("bg", self.bg),
                ("added_bg", over(self.added_bg)),
                ("removed_bg", over(self.removed_bg)),
                ("changed_bg", over(self.changed_bg)),
                ("sel", over(self.sel)),
            ],
        );
        // Matched text is drawn in `text` on the match highlight, on any row.
        for (bn, bc) in rows {
            out.push((
                format!("text on hl over {bn}"),
                self.text,
                composite(self.hl, bc),
            ));
        }
        out
    }
}

/// `fg` (premultiplied, possibly translucent) drawn over the opaque `bg`.
pub fn composite(fg: Color32, bg: Color32) -> Color32 {
    let a = f32::from(fg.a()) / 255.0;
    let ch = |f: u8, b: u8| (f32::from(f) + f32::from(b) * (1.0 - a)).round() as u8;
    Color32::from_rgb(ch(fg.r(), bg.r()), ch(fg.g(), bg.g()), ch(fg.b(), bg.b()))
}

/// WCAG 2 contrast ratio of two opaque colours (1–21).
pub fn contrast(a: Color32, b: Color32) -> f32 {
    fn lum(c: Color32) -> f32 {
        let ch = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.039_28 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    }
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: f32 = 4.5;

    /// Every token set with a label: platform × theme × accent.
    fn all() -> Vec<(String, Tokens)> {
        let mut out = Vec::new();
        for p in [Platform::Mac, Platform::Windows] {
            for dark in [false, true] {
                for a in Accent::ALL {
                    out.push((format!("{p:?} dark={dark} {a:?}"), Tokens::new(dark, p, a)));
                }
            }
        }
        out
    }

    #[test]
    fn every_text_token_reaches_4_5_on_every_background() {
        let mut fails = Vec::new();
        for (name, t) in all() {
            for (pair, fg, bg) in t.text_pairs() {
                let c = contrast(fg, bg);
                if c < MIN {
                    fails.push(format!("{name}: {pair}: {c:.2}"));
                }
            }
        }
        assert!(fails.is_empty(), "below {MIN}:1:\n{}", fails.join("\n"));
    }

    #[test]
    fn text_on_the_accent_reaches_4_5() {
        for (name, t) in all() {
            let c = contrast(t.on_accent, t.accent);
            assert!(c >= MIN, "{name}: on_accent: {c:.2}");
            // The current match in the raw view: on-accent text on the accent fill.
            let hl_cur = composite(t.accent, t.bg);
            assert!(contrast(t.on_accent, hl_cur) >= MIN);
        }
    }

    #[test]
    fn contrast_of_known_pairs() {
        assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01);
        assert!((contrast(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 0.001);
        // #767676 on white is the classic 4.54:1.
        assert!((contrast(hex(0x767676), Color32::WHITE) - 4.54).abs() < 0.01);
    }

    #[test]
    fn green_and_orange_move_syntax_to_teal() {
        let cyan = Tokens::new(false, Platform::Mac, Accent::Cyan);
        let green = Tokens::new(false, Platform::Mac, Accent::Green);
        let orange = Tokens::new(true, Platform::Mac, Accent::Orange);
        assert_ne!(green.string, cyan.string);
        assert_eq!(green.number, cyan.number);
        assert_eq!(orange.number, hex(0x5fd8c8));
    }

    #[test]
    fn accent_serializes_lowercase() {
        assert_eq!(
            serde_json::to_string(&Accent::Violet).ok().as_deref(),
            Some("\"violet\"")
        );
    }
}
