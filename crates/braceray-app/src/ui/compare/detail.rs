//! The selected difference side by side (bottom panel, resizable): both values pretty
//! printed, lines only on one side tinted, and for two strings the changed characters.
//! "Show in A" / "Show in B" open the file at that value.

use std::collections::HashMap;

use braceray_core::copy::{CopyStyle, render};
use braceray_core::diff::DiffKind;
use braceray_core::job::{CancelToken, Progress};
use braceray_core::nav::Span;
use eframe::egui::{self, Align, Color32, FontId, Layout, RichText, TextFormat, vec2};

use super::{button, color, symbol};
use crate::compare::{CompareView, Detail};
use crate::format;
use crate::theme::{self, Tokens};
use crate::ui::Action;

/// Label of the Show in A button.
pub const SHOW_IN_A: &str = "Show in A";
/// Label of the Show in B button.
pub const SHOW_IN_B: &str = "Show in B";
/// Values up to this size are shown in the panel.
const SHOW_BYTES: u64 = 256 << 10;
/// Most characters of a pretty value in the panel.
const MAX_TEXT: usize = 512 << 10;
/// Strings up to this size get character highlights.
const CHAR_DIFF_BYTES: usize = 1 << 20;

pub(super) fn panel(ui: &mut egui::Ui, view: &mut CompareView, actions: &mut Vec<Action>) {
    let t = theme::tokens(ui);
    let max = (ui.available_height() * 0.7).max(160.0);
    egui::Panel::bottom(egui::Id::unique(("compare_detail", view.id)))
        .resizable(true)
        .default_size(240.0_f32.min(max))
        .size_range(120.0..=max)
        .frame(egui::Frame::new().fill(t.panel2))
        .show(ui, |ui| show(ui, view, actions));
}

fn show(ui: &mut egui::Ui, view: &mut CompareView, actions: &mut Vec<Action>) {
    let t = theme::tokens(ui);
    let (Some(outcome), Some(i)) = (view.outcome.clone(), view.selected) else {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("Select a difference to see both values.").color(t.faint));
        });
        return;
    };
    let Some(entry) = outcome.diff.entries.get(i).copied() else {
        return;
    };
    if view.detail.as_ref().is_none_or(|d| d.entry != i) {
        view.detail = Some(build(&outcome, i));
    }
    let Some(detail) = view.detail.clone() else {
        return;
    };
    let path = view
        .rows
        .get(i)
        .map_or_else(|| "…".to_owned(), |r| r.path.clone());
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(16, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} {}", symbol(entry.kind), entry.kind.label()))
                        .font(theme::fonts::semibold(13.0))
                        .color(color(&t, entry.kind)),
                );
                ui.add(egui::Label::new(RichText::new(&path).monospace().color(t.key)).truncate());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (side, label, span) in
                        [(1, SHOW_IN_B, entry.right), (0, SHOW_IN_A, entry.left)]
                    {
                        let r = ui
                            .add_enabled_ui(span.is_some(), |ui| button(ui, label))
                            .inner;
                        if r.clicked()
                            && let Some(span) = span
                        {
                            actions.push(Action::ShowInFile(
                                outcome.docs[side].path().to_path_buf(),
                                span,
                            ));
                        }
                    }
                });
            });
        });
    let rect = ui.available_rect_before_wrap();
    let half = (rect.width() - 1.0) / 2.0;
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1.0, t.line),
    );
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        for side in 0..2 {
            ui.allocate_ui_with_layout(
                vec2(half, rect.height()),
                Layout::top_down(Align::Min),
                |ui| {
                    pane(
                        ui,
                        &t,
                        view.id,
                        side,
                        &detail.texts[side],
                        &outcome.names[side],
                    );
                },
            );
        }
    });
}

/// What the panel shows for one side.
#[derive(Debug, Clone)]
pub enum SideText {
    /// Not in this file.
    Missing,
    /// Too big for the panel.
    TooBig(u64),
    /// The text, with highlighted byte ranges.
    Text(String, Vec<std::ops::Range<usize>>),
}

fn pane(ui: &mut egui::Ui, t: &Tokens, id: u64, side: usize, text: &SideText, name: &str) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(16, 4))
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!("{} · {name}", ["A", "B"][side]))
                    .size(theme::fonts::SMALL_SIZE)
                    .color(t.faint),
            );
        });
    egui::ScrollArea::both()
        .id_salt(("compare_detail_side", id, side))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(16, 2))
                .show(ui, |ui| match text {
                    SideText::Missing => {
                        ui.label(RichText::new(["Not in A", "Not in B"][side]).color(t.faint));
                    }
                    SideText::TooBig(n) => {
                        ui.label(
                            RichText::new(format!(
                                "This value is {}: too big to show here. Use Show in {}.",
                                format::bytes(*n),
                                ["A", "B"][side]
                            ))
                            .color(t.faint),
                        );
                    }
                    SideText::Text(s, marks) => {
                        let bg = if side == 0 { t.removed_bg } else { t.added_bg };
                        let strong = if side == 0 { t.removed } else { t.added };
                        ui.add(egui::Label::new(job(s, marks, t, bg, strong)).extend());
                    }
                });
        });
}

/// `text` in monospace with `marks` on a tinted background.
fn job(
    text: &str,
    marks: &[std::ops::Range<usize>],
    t: &Tokens,
    bg: Color32,
    strong: Color32,
) -> egui::text::LayoutJob {
    let font = FontId::monospace(theme::fonts::CODE_SIZE);
    let plain = TextFormat::simple(font.clone(), t.text);
    let marked = TextFormat {
        background: bg,
        color: t.text,
        underline: egui::Stroke::new(1.0, strong.gamma_multiply(0.6)),
        ..TextFormat::simple(font, t.text)
    };
    let mut job = egui::text::LayoutJob::default();
    let mut pos = 0;
    for m in marks {
        let (s, e) = (m.start.min(text.len()), m.end.min(text.len()));
        if s < pos || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
            continue;
        }
        job.append(&text[pos..s], 0.0, plain.clone());
        job.append(&text[s..e], 0.0, marked.clone());
        pos = e;
    }
    job.append(&text[pos..], 0.0, plain);
    job
}

/// Builds both sides' texts for entry `i` (UI thread: values up to 256 KB).
fn build(outcome: &crate::compare::Outcome, i: usize) -> Detail {
    let e = outcome.diff.entries[i];
    let text = |side: usize, span: Option<Span>| -> SideText {
        let Some(span) = span else {
            return SideText::Missing;
        };
        let len = span.end - span.start;
        if len > SHOW_BYTES {
            return SideText::TooBig(len);
        }
        let bytes = outcome.docs[side].bytes();
        match render(
            bytes,
            span,
            CopyStyle::Pretty { indent: 2 },
            MAX_TEXT,
            &CancelToken::new(),
            &Progress::default(),
        ) {
            Ok(s) => SideText::Text(s, Vec::new()),
            Err(_) => SideText::TooBig(len),
        }
    };
    let mut texts = [text(0, e.left), text(1, e.right)];
    if matches!(e.kind, DiffKind::Changed | DiffKind::TypeChanged)
        && let [SideText::Text(a, ma), SideText::Text(b, mb)] = &mut texts
    {
        let one_line = !a.contains('\n') && !b.contains('\n');
        if one_line && a.len() <= CHAR_DIFF_BYTES && b.len() <= CHAR_DIFF_BYTES {
            let (ra, rb) = char_marks(a, b);
            *ma = vec![ra];
            *mb = vec![rb];
        } else {
            let (la, lb) = line_marks(a, b);
            *ma = la;
            *mb = lb;
        }
    }
    Detail { entry: i, texts }
}

/// The differing middle of two one-line texts (common prefix and suffix left out).
pub fn char_marks(a: &str, b: &str) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
    let prefix: usize = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let (ra, rb) = (&a[prefix..], &b[prefix..]);
    let suffix: usize = ra
        .chars()
        .rev()
        .zip(rb.chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum();
    (prefix..a.len() - suffix, prefix..b.len() - suffix)
}

/// Lines of `a` that `b` doesn't have (as many times), and the other way round.
pub fn line_marks(a: &str, b: &str) -> (Vec<std::ops::Range<usize>>, Vec<std::ops::Range<usize>>) {
    fn lines(s: &str) -> Vec<(usize, &str)> {
        let mut out = Vec::new();
        let mut pos = 0;
        for l in s.split('\n') {
            out.push((pos, l));
            pos += l.len() + 1;
        }
        out
    }
    let (la, lb) = (lines(a), lines(b));
    let only = |mine: &[(usize, &str)], other: &[(usize, &str)]| {
        let mut left: HashMap<&str, usize> = HashMap::new();
        for (_, l) in other {
            *left.entry(l.trim_end_matches(',')).or_default() += 1;
        }
        mine.iter()
            .filter(|(_, l)| {
                let k = l.trim_end_matches(',');
                match left.get_mut(k) {
                    Some(n) if *n > 0 => {
                        *n -= 1;
                        false
                    }
                    _ => true,
                }
            })
            .map(|&(s, l)| s..s + l.len())
            .collect()
    };
    (only(&la, &lb), only(&lb, &la))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_marks_cover_the_changed_middle() {
        assert_eq!(char_marks("\"abcXYdef\"", "\"abcZdef\""), (4..6, 4..5));
        assert_eq!(char_marks("12.5", "12.75"), (3..3, 3..4));
        assert_eq!(char_marks("\"é1\"", "\"é2\""), (3..4, 3..4));
    }

    #[test]
    fn line_marks_ignore_trailing_commas_and_repeats() {
        let a = "{\n  \"a\": 1,\n  \"b\": 2\n}";
        let b = "{\n  \"b\": 2,\n  \"a\": 3\n}";
        let (ma, mb) = line_marks(a, b);
        assert_eq!(
            ma.iter().map(|r| &a[r.clone()]).collect::<Vec<_>>(),
            ["  \"a\": 1,"]
        );
        assert_eq!(
            mb.iter().map(|r| &b[r.clone()]).collect::<Vec<_>>(),
            ["  \"a\": 3"]
        );
    }
}
