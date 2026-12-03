//! The text of one tree row: `key : value-preview   {12}` with type colours, plus a
//! plain-text label for screen readers and tests.

use braceray_core::index::ContainerKind;
use braceray_core::nav::{Navigator, ValueKind};
use braceray_core::tree::{Row, RowItem, ValueRow};
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Color32, FontId};

use crate::format;
use crate::theme::Tokens;

/// Characters shown of a string, key or number.
pub const PREVIEW_CHARS: usize = 120;

/// Strings longer than this get a size badge.
pub const BIG_VALUE_BYTES: u64 = 1 << 20;

/// Colours of the row parts.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Object keys.
    pub key: Color32,
    /// String values.
    pub string: Color32,
    /// Numbers.
    pub number: Color32,
    /// `true`, `false`, `null`.
    pub literal: Color32,
    /// Brackets, colons.
    pub punct: Color32,
    /// Indices and group ranges.
    pub index: Color32,
    /// Counts and size notes.
    pub faint: Color32,
    /// Other text.
    pub text: Color32,
    /// Invalid JSON Lines records.
    pub error: Color32,
}

impl Palette {
    /// The palette of a token set.
    pub fn new(t: &Tokens) -> Self {
        Palette {
            key: t.key,
            string: t.string,
            number: t.number,
            literal: t.literal,
            punct: t.punct,
            index: t.muted,
            faint: t.faint,
            text: t.text,
            error: t.error,
        }
    }
}

/// The type name of a row (tooltip, path bar): `object`, `array`, `string`, …
pub fn type_name(row: &Row) -> Option<&'static str> {
    match &row.item {
        RowItem::Value(v) => Some(kind_name(v.child.kind)),
        RowItem::Group { .. } => Some("group"),
        RowItem::Loading { .. } => None,
    }
}

/// The name of a value kind.
pub fn kind_name(kind: ValueKind) -> &'static str {
    match kind {
        ValueKind::Object => "object",
        ValueKind::Array => "array",
        ValueKind::String => "string",
        ValueKind::Number => "number",
        ValueKind::Bool => "boolean",
        ValueKind::Null => "null",
        ValueKind::Records => "records",
    }
}

/// Builds the row text into `job` / `label`.
struct Writer<'p> {
    job: LayoutJob,
    label: String,
    font: FontId,
    palette: &'p Palette,
}

impl Writer<'_> {
    fn push(&mut self, text: &str, color: Color32) {
        self.label.push_str(text);
        self.job.append(
            text,
            0.0,
            TextFormat {
                font_id: self.font.clone(),
                color,
                ..TextFormat::default()
            },
        );
    }

    fn badge(&mut self, text: &str) {
        self.label.push_str("  ");
        self.job.append(
            text,
            12.0,
            TextFormat {
                font_id: FontId::proportional(self.font.size - 1.5),
                color: self.palette.faint,
                ..TextFormat::default()
            },
        );
        self.label.push_str(text);
    }
}

/// What a JSON Lines record row shows instead of its index (step 16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordLabel {
    /// 1-based file line of the record.
    pub line: u64,
    /// For an invalid line: "Line 4, column 6: expected …".
    pub error: Option<String>,
}

/// The record label of `row` if it shows a JSON Lines record (a value that starts its
/// line, under the records root). A few binary searches and a short line count.
pub fn record_label(nav: &Navigator<'_>, row: &Row) -> Option<RecordLabel> {
    let RowItem::Value(v) = &row.item else {
        return None;
    };
    let records = nav.records()?;
    if v.child.kind == ValueKind::Records || v.child.key.is_some() {
        return None;
    }
    let k = nav.record_starting_at(v.child.value.start)?;
    let lines = nav.index().lines();
    Some(RecordLabel {
        line: nav.record_line(k)?,
        error: records.error_of(k).map(|e| e.message(nav.bytes(), lines)),
    })
}

/// The laid-out text and accessible label of `row`.
///
/// `cut_at` is the end of the preview prefix in preview mode: a container reaching it may
/// have more children than counted, shown as `[1,234+]`.
pub fn row_text(
    bytes: &[u8],
    row: &Row,
    palette: &Palette,
    font: FontId,
    cut_at: Option<u64>,
) -> (LayoutJob, String) {
    row_text_with(bytes, row, palette, font, cut_at, None)
}

/// [`row_text`] for a row that may be a JSON Lines record: `#line` instead of `[index]`,
/// and an invalid record as `⚠ raw text  message` in the error colour.
pub fn row_text_with(
    bytes: &[u8],
    row: &Row,
    palette: &Palette,
    font: FontId,
    cut_at: Option<u64>,
    record: Option<&RecordLabel>,
) -> (LayoutJob, String) {
    let mut w = Writer {
        job: LayoutJob::default(),
        label: String::new(),
        font,
        palette,
    };
    w.job.wrap.max_rows = 1;
    w.job.wrap.break_anywhere = true;
    match &row.item {
        RowItem::Value(v) => match record {
            Some(r) => record_row(&mut w, bytes, v, r, cut_at),
            None => value_row(&mut w, bytes, v, cut_at),
        },
        RowItem::Group { range, .. } => {
            let text = format!(
                "[{} … {}]",
                format::group_digits(range.start),
                format::group_digits(range.end - 1)
            );
            w.push(&text, palette.index);
            w.badge(&format!(
                "{} items",
                format::group_digits(range.end - range.start)
            ));
        }
        RowItem::Loading { index, .. } => {
            w.push(
                &format!("[{}]", format::group_digits(*index)),
                palette.punct,
            );
            w.push("  loading…", palette.punct);
        }
    }
    (w.job, w.label)
}

/// A record row: `#line : value` (or `#line : ⚠ raw line  message`).
fn record_row(
    w: &mut Writer<'_>,
    bytes: &[u8],
    v: &ValueRow,
    r: &RecordLabel,
    cut_at: Option<u64>,
) {
    let palette = *w.palette;
    let Some(message) = &r.error else {
        w.push(&format!("#{}", format::group_digits(r.line)), palette.index);
        value_part(w, bytes, v, cut_at);
        return;
    };
    w.push(&format!("#{}", format::group_digits(r.line)), palette.error);
    w.push(" : ", palette.punct);
    w.push("⚠ ", palette.error);
    w.push(&preview_text(v.child.value.slice(bytes)).0, palette.text);
    w.label.push_str("  ");
    w.job.append(
        message,
        12.0,
        TextFormat {
            font_id: FontId::proportional(w.font.size - 1.5),
            color: palette.error,
            ..TextFormat::default()
        },
    );
    w.label.push_str(message);
}

fn value_row(w: &mut Writer<'_>, bytes: &[u8], v: &ValueRow, cut_at: Option<u64>) {
    let palette = *w.palette;
    match (v.parent, v.child.key) {
        (None, _) if v.child.kind == ValueKind::Records => {}
        (None, _) => w.push("root", palette.text),
        (Some(ContainerKind::Object), Some(key)) => {
            w.push(&preview_text(inner(key.slice(bytes))).0, palette.key)
        }
        _ => w.push(
            &format!("[{}]", format::group_digits(v.index)),
            palette.index,
        ),
    }
    value_part(w, bytes, v, cut_at);
}

/// ` : value` of a value row.
fn value_part(w: &mut Writer<'_>, bytes: &[u8], v: &ValueRow, cut_at: Option<u64>) {
    let palette = *w.palette;
    if v.child.kind == ValueKind::Records {
        // The JSON Lines root: "Records (12,345)".
        let count = v.count.map_or_else(|| "…".to_owned(), format::group_digits);
        w.push(&format!("Records ({count})"), palette.text);
        return;
    }
    w.push(" : ", palette.punct);
    let raw = v.child.value.slice(bytes);
    let len = v.child.value.end - v.child.value.start;
    match v.child.kind {
        ValueKind::String => {
            let (text, cut) = preview_text(inner(raw));
            w.push("\"", palette.string);
            w.push(&text, palette.string);
            w.push(if cut { "…\"" } else { "\"" }, palette.string);
            if len > BIG_VALUE_BYTES {
                w.badge(&format::bytes(len));
            }
        }
        ValueKind::Number => w.push(&preview_text(raw).0, palette.number),
        ValueKind::Bool | ValueKind::Null => w.push(&preview_text(raw).0, palette.literal),
        ValueKind::Object | ValueKind::Array => {
            let (open, close) = if v.child.kind == ValueKind::Object {
                ("{", "}")
            } else {
                ("[", "]")
            };
            let cut_off = cut_at.is_some_and(|at| v.child.value.end >= at);
            let count = match v.count {
                Some(0) if !cut_off => String::new(),
                Some(n) if cut_off => format!("{}+", format::group_digits(n)),
                Some(n) => format::group_digits(n),
                None => "…".to_owned(),
            };
            w.push(&format!("{open}{count}{close}"), palette.faint);
            if len > BIG_VALUE_BYTES && !cut_off {
                w.badge(&format::bytes(len));
            }
        }
        ValueKind::Records => {} // handled above
    }
}

/// Bytes between the quotes of a string or key.
fn inner(raw: &[u8]) -> &[u8] {
    let raw = raw.strip_prefix(b"\"").unwrap_or(raw);
    raw.strip_suffix(b"\"").unwrap_or(raw)
}

/// Up to [`PREVIEW_CHARS`] characters of `raw`, decoded lossily (escapes stay as
/// written, invalid UTF-8 and control characters become `�`); `true` if cut.
pub fn preview_text(raw: &[u8]) -> (String, bool) {
    // 4 bytes per char at most, so the window never cuts the shown characters.
    let window = &raw[..raw.len().min(PREVIEW_CHARS * 4)];
    let decoded = String::from_utf8_lossy(window);
    let mut out = String::with_capacity(window.len().min(PREVIEW_CHARS * 4));
    let mut chars = decoded.chars();
    for c in chars.by_ref().take(PREVIEW_CHARS) {
        out.push(if c.is_control() { '\u{FFFD}' } else { c });
    }
    let cut = chars.next().is_some() || window.len() < raw.len();
    (out, cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews() {
        assert_eq!(preview_text(b"abc"), ("abc".to_owned(), false));
        assert_eq!(preview_text("Բարև 世界 🎉".as_bytes()).0, "Բարև 世界 🎉");
        assert_eq!(preview_text(br"a\nb\u00e9").0, r"a\nb\u00e9");
        assert_eq!(preview_text(b"ok\xFF\xFEend").0, "ok\u{FFFD}\u{FFFD}end");
        assert_eq!(preview_text(b"tab\there").0, "tab\u{FFFD}here");
        let long = "é".repeat(500);
        let (text, cut) = preview_text(long.as_bytes());
        assert!(cut);
        assert_eq!(text.chars().count(), PREVIEW_CHARS);
        assert!(!text.contains('\u{FFFD}'));
        let emoji = "🎉".repeat(PREVIEW_CHARS);
        assert_eq!(preview_text(emoji.as_bytes()), (emoji.clone(), false));
    }
}
