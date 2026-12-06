//! The differences table: Status · Path · A · B, one row per difference under the
//! filter. Only the rows on screen are read (paths and previews come from the files,
//! cached). Added and removed rows are tinted; a changed value has A tinted red and B
//! green. A ruler beside the scrollbar marks where in file A the differences are; a
//! click on it jumps there.

use braceray_core::diff::{DiffEntry, DiffKind};
use eframe::egui::{self, Align2, FontId, Key, Rect, Role, Sense, Stroke, pos2, vec2};

use super::{color, symbol};
use crate::compare::{CompareView, Filter, Outcome};
use crate::theme::{self, Tokens};
use crate::ui::vlist::{SCROLLBAR, scrollbar};

/// Height of a row.
pub const ROW_HEIGHT: f32 = 26.0;
/// Height of the header row.
const HEADER: f32 = 28.0;
/// Width of the difference ruler.
const RULER: f32 = 10.0;
/// Accessible name of the scrollbar.
const SCROLLBAR_LABEL: &str = "Differences scrollbar";
/// Accessible name of the ruler.
pub const RULER_LABEL: &str = "Difference ruler";

pub(super) fn show(ui: &mut egui::Ui, view: &mut CompareView) -> usize {
    let Some(outcome) = view.outcome.clone() else {
        return 0;
    };
    let t = theme::tokens(ui);
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let total = outcome.len(view.filter) as u64;
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER));
    let body = Rect::from_min_max(pos2(rect.left(), header.bottom()), rect.max);
    let ruler = Rect::from_min_max(
        pos2(body.right() - SCROLLBAR - RULER, body.top()),
        pos2(body.right() - SCROLLBAR, body.bottom()),
    );
    let list = Rect::from_min_max(body.min, pos2(ruler.left(), body.bottom()));
    let full_rows = ((list.height() / ROW_HEIGHT).floor() as u64).max(1);
    let max_scroll = total.saturating_sub(full_rows) as f64;

    keyboard(ui, view, &outcome, full_rows);
    if ui.rect_contains_pointer(body) {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        view.scroll -= f64::from(dy / ROW_HEIGHT);
    }
    if std::mem::take(&mut view.reveal_selected)
        && let Some(row) = view.selected.and_then(|e| outcome.row_of(view.filter, e))
    {
        let r = row as f64;
        if r < view.scroll {
            view.scroll = r;
        } else if r + 1.0 > view.scroll + full_rows as f64 {
            view.scroll = r + 1.0 - full_rows as f64;
        }
    }
    let track = Rect::from_min_max(pos2(ruler.left(), body.top()), body.max);
    scrollbar(
        ui,
        track,
        ruler,
        &mut view.scroll,
        total,
        full_rows,
        egui::Id::unique(("compare_scrollbar", view.id)),
        SCROLLBAR_LABEL,
    );
    view.scroll = view.scroll.clamp(0.0, max_scroll);
    difference_ruler(ui, view, &outcome, ruler, &t);

    let cols = Columns::new(list.width());
    paint_header(ui, &t, header, &cols, &outcome);

    let first = view.scroll.floor() as u64;
    let shift = ((view.scroll - first as f64) as f32) * ROW_HEIGHT;
    let visible = ((list.height() / ROW_HEIGHT).ceil() as u64 + 1).min(total.saturating_sub(first));
    let painter = ui.painter_at(list);
    let mono = FontId::monospace(12.0);
    let font = FontId::proportional(theme::fonts::UI_SIZE);
    let mut drawn = 0;
    for k in 0..visible {
        let row = (first + k) as usize;
        let Some(i) = outcome.entry_at(view.filter, row) else {
            break;
        };
        let top = list.top() + k as f32 * ROW_HEIGHT - shift;
        let r = Rect::from_min_size(pos2(list.left(), top), vec2(list.width(), ROW_HEIGHT));
        let response = ui.interact(
            r.intersect(list),
            egui::Id::unique(("compare_row", view.id, i)),
            Sense::click(),
        );
        let selected = view.selected == Some(i);
        let texts = match view.rows.get(i) {
            Some(r) => r.clone(),
            None => {
                // Built on a worker; usually ready next frame.
                let e = &outcome.diff.entries[i];
                let dots = |s: Option<_>| s.map(|_| "…".to_owned());
                crate::compare::Row {
                    kind: e.kind,
                    path: "…".to_owned(),
                    path_b: None,
                    a: dots(e.left),
                    b: dots(e.right),
                }
            }
        };
        drawn += 1;
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                Role::Row,
                true,
                selected,
                format!("{} {}", texts.kind.label(), texts.path),
            )
        });
        if response.clicked() {
            view.selected = Some(i);
        }
        // Backgrounds: the row's kind, then hover / selection on top.
        let entry = outcome.diff.entries[i];
        match entry.kind {
            DiffKind::Added => {
                painter.rect_filled(r, 0.0, t.added_bg);
            }
            DiffKind::Removed => {
                painter.rect_filled(r, 0.0, t.removed_bg);
            }
            DiffKind::Changed | DiffKind::TypeChanged => {
                painter.rect_filled(cols.a(r), 0.0, t.removed_bg);
                painter.rect_filled(cols.b(r), 0.0, t.added_bg);
            }
            DiffKind::Reordered => {}
        }
        if selected {
            painter.rect_filled(r, 0.0, t.sel);
            painter.rect_filled(
                Rect::from_min_size(r.min, vec2(3.0, ROW_HEIGHT)),
                0.0,
                t.accent,
            );
        } else if response.hovered() {
            painter.rect_filled(r, 0.0, t.hover.gamma_multiply(0.6));
        }
        let cy = r.center().y;
        let kc = color(&t, entry.kind);
        painter.text(
            pos2(list.left() + cols.status.0 + 12.0, cy),
            Align2::LEFT_CENTER,
            format!("{} {}", symbol(entry.kind), entry.kind.label()),
            font.clone(),
            kc,
        );
        clip_text(&painter, &t, cols.path, cy, &texts.path, &mono, t.key);
        let reorder_note = "same members, other order";
        let (a, b) = match entry.kind {
            DiffKind::Reordered => (Some(reorder_note.to_owned()), None),
            _ => (texts.a.clone(), texts.b.clone()),
        };
        let muted = |s: &Option<String>| s.is_none();
        clip_text(
            &painter,
            &t,
            cols.a,
            cy,
            a.as_deref().unwrap_or("—"),
            &mono,
            if muted(&a) || entry.kind == DiffKind::Reordered {
                t.faint
            } else {
                t.text
            },
        );
        clip_text(
            &painter,
            &t,
            cols.b,
            cy,
            b.as_deref().unwrap_or("—"),
            &mono,
            if muted(&b) { t.faint } else { t.text },
        );
        painter.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, t.line2));
    }
    drawn
}

/// Column x ranges.
struct Columns {
    status: (f32, f32),
    path: (f32, f32),
    a: (f32, f32),
    b: (f32, f32),
}

impl Columns {
    fn new(width: f32) -> Self {
        let left = 0.0;
        let status_w = 130.0;
        let rest = (width - status_w).max(300.0);
        let path_w = (rest * 0.34).clamp(160.0, 520.0);
        let value_w = ((rest - path_w) / 2.0).max(80.0);
        let s = (left, left + status_w);
        let p = (s.1, s.1 + path_w);
        let a = (p.1, p.1 + value_w);
        let b = (a.1, a.1 + value_w);
        Columns {
            status: s,
            path: p,
            a,
            b,
        }
    }

    fn a(&self, r: Rect) -> Rect {
        Rect::from_x_y_ranges(r.left() + self.a.0..=r.left() + self.a.1, r.y_range())
    }

    fn b(&self, r: Rect) -> Rect {
        Rect::from_x_y_ranges(r.left() + self.b.0..=r.left() + self.b.1, r.y_range())
    }
}

/// Text in column `x` (relative), cut at its right edge.
fn clip_text(
    painter: &egui::Painter,
    _t: &Tokens,
    x: (f32, f32),
    cy: f32,
    text: &str,
    font: &FontId,
    color: egui::Color32,
) {
    let base = painter.clip_rect().left();
    let (l, r) = (base + x.0 + 12.0, base + x.1 - 8.0);
    if r <= l {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font.clone(), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r - l);
    let g = painter.layout_job(job);
    painter.galley(pos2(l, cy - g.size().y / 2.0), g, color);
}

fn paint_header(ui: &egui::Ui, t: &Tokens, header: Rect, cols: &Columns, outcome: &Outcome) {
    let p = ui.painter_at(header);
    p.rect_filled(header, 0.0, t.panel);
    let font = theme::fonts::semibold(theme::fonts::SMALL_SIZE);
    let cy = header.center().y;
    let titles = [
        (cols.status, "Status".to_owned()),
        (cols.path, "Path".to_owned()),
        (cols.a, format!("A · {}", outcome.names[0])),
        (cols.b, format!("B · {}", outcome.names[1])),
    ];
    for (x, title) in titles {
        let l = header.left() + x.0 + 12.0;
        let mut job = egui::text::LayoutJob::simple_singleline(title, font.clone(), t.muted);
        job.wrap = egui::text::TextWrapping::truncate_at_width((x.1 - x.0 - 20.0).max(0.0));
        let g = p.layout_job(job);
        p.galley(pos2(l, cy - g.size().y / 2.0), g, t.muted);
    }
    p.hline(
        header.x_range(),
        header.bottom() - 0.5,
        Stroke::new(1.0, t.line),
    );
}

/// Position of an entry in its file (0–1): A's offset, or B's for an added value.
fn position(outcome: &Outcome, e: &DiffEntry) -> f32 {
    let (side, span) = match (e.left, e.right) {
        (Some(l), _) => (0, l),
        (None, Some(r)) => (1, r),
        (None, None) => return 0.0,
    };
    let len = outcome.docs[side].len().max(1);
    (span.start as f64 / len as f64) as f32
}

/// Marks per pixel row of the ruler, cached until the filter or the height changes.
#[derive(Debug, Default)]
pub struct RulerCache {
    key: Option<(Filter, u32)>,
    marks: Vec<Option<DiffKind>>,
}

fn difference_ruler(
    ui: &mut egui::Ui,
    view: &mut CompareView,
    outcome: &Outcome,
    rect: Rect,
    t: &Tokens,
) {
    let h = rect.height().max(1.0) as u32;
    let key = Some((view.filter, h));
    if view.ruler.key != key {
        let mut marks = vec![None; h as usize];
        let n = outcome.len(view.filter);
        for row in 0..n {
            let Some(i) = outcome.entry_at(view.filter, row) else {
                break;
            };
            let e = &outcome.diff.entries[i];
            let y = ((position(outcome, e) * h as f32) as usize).min(h as usize - 1);
            // The first kind seen wins a pixel (removed and added stay visible).
            if marks[y].is_none() {
                marks[y] = Some(e.kind);
            }
        }
        view.ruler = RulerCache { key, marks };
    }
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, t.panel);
    for (y, m) in view.ruler.marks.iter().enumerate() {
        if let Some(kind) = m {
            let top = rect.top() + y as f32;
            p.rect_filled(
                Rect::from_min_max(
                    pos2(rect.left() + 2.0, top),
                    pos2(rect.right() - 2.0, top + 2.0),
                ),
                0.0,
                color(t, *kind),
            );
        }
    }
    let r = ui.interact(
        rect,
        egui::Id::unique(("compare_ruler", view.id)),
        Sense::click(),
    );
    crate::ui::label_icon(&r, Role::Button, RULER_LABEL);
    if r.clicked()
        && let Some(pos) = r.interact_pointer_pos()
    {
        let f = (pos.y - rect.top()) / rect.height();
        let n = outcome.len(view.filter);
        let row = partition(n, |row| {
            outcome
                .entry_at(view.filter, row)
                .is_some_and(|i| position(outcome, &outcome.diff.entries[i]) < f)
        });
        if let Some(i) = outcome.entry_at(view.filter, row.min(n.saturating_sub(1))) {
            view.selected = Some(i);
            view.reveal_selected = true;
        }
    }
}

/// First index in `0..n` where `below` is false (rows are close to file order).
fn partition(n: usize, below: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if below(mid) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

/// ↑ ↓ Page Up / Down, Home / End move the selection (when no field has the keyboard).
fn keyboard(ui: &egui::Ui, view: &mut CompareView, outcome: &Outcome, page: u64) {
    if ui.ctx().egui_wants_keyboard_input() || egui::Popup::is_any_open(ui.ctx()) {
        return;
    }
    let n = outcome.len(view.filter);
    if n == 0 {
        return;
    }
    let row = view.selected.and_then(|e| outcome.row_of(view.filter, e));
    let page = page.max(1) as usize;
    let target = ui.input_mut(|i| {
        let cur = row.unwrap_or(0);
        if i.consume_key(egui::Modifiers::NONE, Key::ArrowDown) {
            Some(row.map_or(0, |r| (r + 1).min(n - 1)))
        } else if i.consume_key(egui::Modifiers::NONE, Key::ArrowUp) {
            Some(cur.saturating_sub(1))
        } else if i.consume_key(egui::Modifiers::NONE, Key::PageDown) {
            Some((cur + page).min(n - 1))
        } else if i.consume_key(egui::Modifiers::NONE, Key::PageUp) {
            Some(cur.saturating_sub(page))
        } else if i.consume_key(egui::Modifiers::NONE, Key::Home) {
            Some(0)
        } else if i.consume_key(egui::Modifiers::NONE, Key::End) {
            Some(n - 1)
        } else {
            None
        }
    });
    if let Some(r) = target {
        view.selected = outcome.entry_at(view.filter, r);
        view.reveal_selected = true;
    }
}
