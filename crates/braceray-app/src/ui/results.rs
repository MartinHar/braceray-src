//! The results panel: a header (count, cap note, "Copy all paths") and a virtual list of
//! the stored matches, `#312  $.orders[48213].customer.email  …anna.p@example.com…  line
//! 1,204,331`. Paths and lines come from a worker for the rows on screen.

use braceray_core::job::Repaint;
use braceray_core::search::Match;
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Align2, FontId, Key, Modifiers, Rect, Role, Sense, pos2, vec2};

use super::Action;
use super::vlist::{SCROLLBAR, scrollbar};
use crate::format;
use crate::search_view::TabSearch;
use crate::theme;
use crate::tree_view::TreeView;

/// Height of one row in points.
pub const ROW_HEIGHT: f32 = 26.0;
/// Accessible name of the scrollbar.
pub const SCROLLBAR_LABEL: &str = "Results scrollbar";
/// Label of the copy button.
pub const COPY_ALL: &str = "Copy all paths";
/// Placeholder while a row's path is computed.
pub const PENDING: &str = "…";
/// Bytes of context shown before / after a match.
const BEFORE: u64 = 32;
const AFTER: u64 = 48;

/// What the panel needs besides the search.
pub struct ResultsContext<'a> {
    /// Stable id of the tab.
    pub tab_id: u64,
    /// Wakes the UI when row info arrives.
    pub repaint: &'a Repaint,
    /// The list has the keyboard focus.
    pub focused: bool,
}

/// What happened in the panel this frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ResultsOutput {
    /// Jump to stored match `i`.
    pub jump: Option<usize>,
    /// The pointer went down in the list (it takes the keyboard focus).
    pub focus: bool,
    /// Rows drawn.
    pub rows_drawn: usize,
}

/// Draws the header and the list into `ui`.
pub fn show(
    ui: &mut egui::Ui,
    search: &mut TabSearch,
    tree: Option<&TreeView>,
    cx: ResultsContext<'_>,
    actions: &mut Vec<Action>,
) -> ResultsOutput {
    let mut out = ResultsOutput::default();
    super::results_header::show(ui, search, tree, cx.repaint, actions);
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let total = search.stored() as u64;
    if total == 0 {
        let text = if search.query().text.is_empty() {
            "Type in the search box to find text in the file."
        } else if search.is_done() {
            "No matches."
        } else {
            "Searching…"
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(13.0),
            ui.visuals().weak_text_color(),
        );
        return out;
    }
    let list = Rect::from_min_max(rect.min, pos2(rect.right() - SCROLLBAR, rect.bottom()));
    let full_rows = ((list.height() / ROW_HEIGHT).floor() as u64).max(1);
    let max_scroll = total.saturating_sub(full_rows) as f64;
    let ctx = ui.ctx().clone();

    if cx.focused && !ctx.egui_wants_keyboard_input() && !egui::Popup::is_any_open(&ctx) {
        keyboard(&ctx, search, total, full_rows, &mut out);
    }
    if ui.rect_contains_pointer(rect) {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        search.scroll -= f64::from(dy / ROW_HEIGHT);
    }
    if let Some(r) = search.scroll_to.take() {
        let r = r as f64;
        if r < search.scroll {
            search.scroll = r;
        } else if r + 1.0 > search.scroll + full_rows as f64 {
            search.scroll = r + 1.0 - full_rows as f64;
        }
    }
    scrollbar(
        ui,
        rect,
        list,
        &mut search.scroll,
        total,
        full_rows,
        egui::Id::unique(("results_scrollbar", cx.tab_id)),
        SCROLLBAR_LABEL,
    );
    search.scroll = search.scroll.clamp(0.0, max_scroll);

    let first = search.scroll.floor() as u64;
    let shift = ((search.scroll - first as f64) as f32) * ROW_HEIGHT;
    let visible = ((list.height() / ROW_HEIGHT).ceil() as u64 + 1).min(total - first);
    let rows: Vec<(usize, Match)> = (first..first + visible)
        .filter_map(|i| search.get(i as usize).map(|m| (i as usize, m)))
        .collect();
    out.rows_drawn = rows.len();
    if let Some(tree) = tree {
        let matches: Vec<Match> = rows.iter().map(|(_, m)| *m).collect();
        search.info.request(&matches, tree, cx.repaint);
    }

    let font = FontId::monospace(12.0);
    let small = FontId::proportional(theme::fonts::SMALL_SIZE);
    let digit_w = ui.fonts_mut(|f| f.glyph_width(&small, '0')).max(1.0);
    let pad = 14.0;
    let num_w = ((format::group_digits(total).len() as f32 + 1.0) * digit_w + 12.0).max(44.0);
    let line_w = (format::group_digits(u64::MAX >> 40).len() as f32 + 5.0) * digit_w + 12.0;
    let rest = (list.width() - pad * 2.0 - num_w - line_w).max(100.0);
    let path_w = (rest * 0.26).clamp(120.0, 300.0);
    let painter = ui.painter_at(list);
    let t = theme::tokens(ui);
    let mac = theme::Platform::current() == theme::Platform::Mac;
    // While the index builds, previews are read here (the indexer is reading the file, so
    // its pages are in memory); afterwards they come with the path from the worker, so a
    // jump through cold parts of a big file never reads the disk on the UI thread.
    let bytes = tree
        .filter(|t| t.is_preview())
        .map(|t| t.document().bytes());
    let current = search.current.and_then(|c| c.index);

    for (k, (i, m)) in rows.iter().enumerate() {
        let top = list.top() + k as f32 * ROW_HEIGHT - shift;
        let row_rect = Rect::from_min_size(pos2(list.left(), top), vec2(list.width(), ROW_HEIGHT));
        let id = egui::Id::unique(("result_row", cx.tab_id, *i));
        let response = ui.interact(row_rect.intersect(list), id, Sense::CLICK);
        let is_current = current == Some(*i);
        let is_selected = search.list_selected == Some(*i);
        // The current match: accent fill on macOS (Finder), selection tint elsewhere.
        let filled = is_current && mac;
        if filled {
            painter.rect_filled(row_rect, 0.0, t.accent);
        } else if is_current || is_selected {
            painter.rect_filled(row_rect, 0.0, t.sel);
        } else if response.hovered() {
            painter.rect_filled(row_rect, 0.0, t.hover);
        } else if i % 2 == 1 {
            painter.rect_filled(row_rect, 0.0, t.panel);
        }
        let (c_num, c_path, c_snip, c_hit, hit_bg) = if filled {
            let on = t.on_accent;
            (on, on, on, on, egui::Color32::from_white_alpha(70))
        } else if is_current {
            (t.faint, t.accent_text, t.muted, t.text, t.hl)
        } else {
            (t.faint, t.text, t.muted, t.text, t.hl)
        };
        let cy = row_rect.center().y;
        let num = format!("#{}", format::group_digits(*i as u64 + 1));
        painter.text(
            pos2(list.left() + pad + num_w - 12.0, cy),
            Align2::RIGHT_CENTER,
            &num,
            small.clone(),
            c_num,
        );
        let info = search.info.get(m.offset).cloned();
        let path = info.as_ref().map_or(PENDING, |r| r.path.as_str());
        let path_rect = Rect::from_min_size(
            pos2(list.left() + pad + num_w, top),
            vec2(path_w - 12.0, ROW_HEIGHT),
        );
        let drawn = ui.painter_at(path_rect.intersect(list)).text(
            pos2(path_rect.left(), cy),
            Align2::LEFT_CENTER,
            path,
            font.clone(),
            if info.is_some() { c_path } else { c_num },
        );
        // A clipped path shows in full in a tooltip over the path column.
        let response = if info.is_some()
            && drawn.right() > path_rect.right()
            && ui.rect_contains_pointer(path_rect.intersect(list))
        {
            response.on_hover_text(tooltip_path(path))
        } else {
            response
        };
        let (before, hit, after) = match (&info, bytes) {
            (Some(r), _) => r.preview.clone(),
            (None, Some(b)) => preview(b, *m),
            (None, None) => (String::new(), String::new(), String::new()),
        };
        let prev_rect = Rect::from_min_max(
            pos2(path_rect.right() + 12.0, top),
            pos2(list.right() - pad - line_w, top + ROW_HEIGHT),
        );
        let mut job = LayoutJob::default();
        let fmt = |color, background| TextFormat {
            font_id: font.clone(),
            color,
            background,
            ..TextFormat::default()
        };
        job.append(&before, 0.0, fmt(c_snip, egui::Color32::TRANSPARENT));
        job.append(&hit, 0.0, fmt(c_hit, hit_bg));
        job.append(&after, 0.0, fmt(c_snip, egui::Color32::TRANSPARENT));
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        ui.painter_at(prev_rect.intersect(list)).galley(
            pos2(prev_rect.left(), cy - galley.size().y / 2.0),
            galley,
            c_snip,
        );
        let line = info.as_ref().map_or(String::new(), |r| {
            format!("line {}", format::group_digits(r.line))
        });
        painter.text(
            pos2(list.right() - pad, cy),
            Align2::RIGHT_CENTER,
            &line,
            small.clone(),
            c_num,
        );
        let label = format!("{num} {path} {before}{hit}{after} {line}");
        response.widget_info(|| {
            egui::WidgetInfo::selected(Role::Row, true, is_current || is_selected, label.clone())
        });
        if response.clicked() {
            search.list_selected = Some(*i);
            out.jump = Some(*i);
        }
    }
    let pressed = ui.input(|i| i.pointer.primary_pressed() || i.pointer.secondary_pressed());
    if pressed && ui.rect_contains_pointer(rect) {
        out.focus = true;
    }
    out
}

/// ↑ / ↓ / PageUp / PageDown / Home / End move the list selection; Enter jumps to it.
fn keyboard(
    ctx: &egui::Context,
    search: &mut TabSearch,
    total: u64,
    page: u64,
    out: &mut ResultsOutput,
) {
    let last = total.saturating_sub(1) as i64;
    let mut at = search
        .list_selected
        .or(search.current.and_then(|c| c.index))
        .map(|i| i as i64);
    let mut moved = false;
    ctx.input_mut(|i| {
        let page = page.max(1) as i64;
        for (key, delta) in [
            (Key::ArrowDown, 1),
            (Key::ArrowUp, -1),
            (Key::PageDown, page),
            (Key::PageUp, -page),
        ] {
            while i.consume_key(Modifiers::NONE, key) {
                at = Some(at.map_or(0, |a| (a + delta).clamp(0, last)));
                moved = true;
            }
        }
        if i.consume_key(Modifiers::NONE, Key::Home) {
            at = Some(0);
            moved = true;
        }
        if i.consume_key(Modifiers::NONE, Key::End) {
            at = Some(last);
            moved = true;
        }
        if i.consume_key(Modifiers::NONE, Key::Enter) {
            out.jump = at.map(|a| a as usize);
        }
    });
    if moved && let Some(a) = at {
        search.list_selected = Some(a as usize);
        search.scroll_to = Some(a as usize);
    }
}

/// Bytes of a path shown at most in its tooltip (paths of values deep in a file can be
/// megabytes long; laying those out every frame would blow the frame budget).
const TOOLTIP_MAX: usize = 4096;

/// The tooltip text of a clipped path: the whole path, or for a very long one its start
/// and end around "…" (cut on character boundaries) and its length.
pub fn tooltip_path(path: &str) -> std::borrow::Cow<'_, str> {
    if path.len() <= TOOLTIP_MAX {
        return path.into();
    }
    let half = TOOLTIP_MAX / 2;
    let mut head = half;
    while !path.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = path.len() - half;
    while !path.is_char_boundary(tail) {
        tail += 1;
    }
    format!(
        "{} … {}\n({} characters)",
        &path[..head],
        &path[tail..],
        format::group_digits(path.chars().count() as u64)
    )
    .into()
}

/// Most bytes of the match itself in a preview.
const MATCH_PREVIEW: u64 = 160;

/// Context around a match: `(before, match, after)`, on character boundaries, with
/// line breaks, tabs and runs of spaces shown as one space and "…" where the text is cut.
/// A match longer than [`MATCH_PREVIEW`] bytes is cut there (with "…", and no text after).
pub fn preview(bytes: &[u8], m: Match) -> (String, String, String) {
    let len = bytes.len() as u64;
    let s = m.offset.min(len);
    let full_end = m.end().min(len);
    // A JSONPath result can be a whole (huge) object: show only its start.
    let mut e = full_end.min(s + MATCH_PREVIEW);
    while e > s && e < full_end && (bytes[e as usize] & 0xC0) == 0x80 {
        e -= 1;
    }
    if e < full_end {
        let mut shown = String::new();
        for c in String::from_utf8_lossy(&bytes[s as usize..e as usize]).chars() {
            let c = if c.is_control() { ' ' } else { c };
            if !(c == ' ' && shown.ends_with(' ')) {
                shown.push(c);
            }
        }
        shown.push('…');
        let mut a = s.saturating_sub(BEFORE);
        while a < s && (bytes[a as usize] & 0xC0) == 0x80 {
            a += 1;
        }
        let before = String::from_utf8_lossy(&bytes[a as usize..s as usize])
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>();
        let before = if a > 0 {
            format!("…{before}")
        } else {
            before
        };
        return (before, shown, String::new());
    }
    let mut a = s.saturating_sub(BEFORE);
    while a < s && (bytes[a as usize] & 0xC0) == 0x80 {
        a += 1;
    }
    let mut b = (e + AFTER).min(len);
    while b > e && b < len && (bytes[b as usize] & 0xC0) == 0x80 {
        b -= 1;
    }
    // Control characters become spaces and runs of whitespace one space (pretty files).
    let clean = |r: std::ops::Range<u64>| -> String {
        let mut out = String::new();
        for c in String::from_utf8_lossy(&bytes[r.start as usize..r.end as usize]).chars() {
            let c = if c.is_control() { ' ' } else { c };
            if !(c == ' ' && out.ends_with(' ')) {
                out.push(c);
            }
        }
        out
    };
    let mut before = clean(a..s);
    if a > 0 {
        before.insert(0, '…');
    }
    let mut after = clean(e..b);
    if b < len {
        after.push('…');
    }
    (before, clean(s..e), after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_matches_are_cut() {
        let bytes = format!("[{{\"a\": \"{}\"}}]", "é".repeat(200)).into_bytes();
        let m = Match {
            offset: 1,
            len: (bytes.len() - 2) as u32,
        };
        let (before, shown, after) = preview(&bytes, m);
        assert_eq!(before, "[");
        assert!(shown.ends_with('…') && shown.len() <= MATCH_PREVIEW as usize + 3);
        assert!(after.is_empty());
    }

    #[test]
    fn tooltip_keeps_paths_up_to_the_limit() {
        let path = format!("$.{}", "a".repeat(TOOLTIP_MAX - 2));
        assert_eq!(tooltip_path(&path), path.as_str());
    }

    #[test]
    fn tooltip_cuts_long_paths_on_character_boundaries() {
        // Two-byte characters at an odd start, so a plain byte cut would split one.
        let path = format!("$.k{}", "ж".repeat(TOOLTIP_MAX));
        let tip = tooltip_path(&path);
        let (text, note) = tip.split_once('\n').unwrap();
        let (head, tail) = text.split_once(" … ").unwrap();
        assert!(path.starts_with(head) && path.ends_with(tail));
        assert!(head.len() <= TOOLTIP_MAX / 2 && tail.len() <= TOOLTIP_MAX / 2);
        assert!(head.len() >= TOOLTIP_MAX / 2 - 1 && tail.len() >= TOOLTIP_MAX / 2 - 1);
        assert_eq!(note, "(4,099 characters)");
    }
}
