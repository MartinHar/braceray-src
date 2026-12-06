//! Tab-separated text of table cells (pastes into spreadsheets).

use crate::error::Error;
use crate::nav::{Child, ValueKind};
use crate::path::{CHECK_EVERY, decode_escapes, strip_quotes};

use super::TableRow;

/// Appends one TSV field for a cell to `out`: a string decoded (no quotes), other values
/// as written, nothing for a missing cell. A field holding a tab, a line break or `"` is
/// quoted, with `"` doubled (the convention Excel, LibreOffice and Sheets read).
///
/// A string starting with `=`, `+`, `-`, `@`, a tab or a carriage return gets a leading
/// `'`, so a spreadsheet shows it as text instead of running it as a formula (CSV
/// injection). Numbers are written as they are (`-12.5` stays a number).
///
/// # Example
/// ```
/// use braceray_core::nav::{Child, Span, ValueKind};
/// use braceray_core::table::tsv_field;
///
/// let bytes = br#""a\tb""#;
/// let cell = Child { key: None, value: Span { start: 0, end: 6 }, kind: ValueKind::String };
/// let mut out = Vec::new();
/// tsv_field(bytes, Some(&cell), &mut out);
/// assert_eq!(out, b"\"a\tb\"");
/// ```
pub fn tsv_field(bytes: &[u8], cell: Option<&Child>, out: &mut Vec<u8>) {
    let Some(cell) = cell else {
        return;
    };
    let raw = cell.value.slice(bytes);
    let start = out.len();
    if cell.kind == ValueKind::String {
        // The no-op check never fails.
        let _ = decode_escapes(strip_quotes(raw), out, |_| Ok(()));
        if out.get(start).is_some_and(|b| is_formula_start(*b)) {
            out.insert(start, b'\'');
        }
    } else if is_plain_scalar(raw, cell.kind)
        || matches!(cell.kind, ValueKind::Object | ValueKind::Array)
    {
        out.extend_from_slice(raw);
    } else {
        // Not a valid number / literal (a file opened with "Open anyway"): text.
        out.extend_from_slice(raw);
        if out.get(start).is_some_and(|b| is_formula_start(*b)) {
            out.insert(start, b'\'');
        }
    }
    let field = &out[start..];
    if field
        .iter()
        .any(|&b| matches!(b, b'\t' | b'\n' | b'\r' | b'"'))
    {
        let mut quoted = Vec::with_capacity(field.len() + 8);
        quoted.push(b'"');
        for &b in field {
            if b == b'"' {
                quoted.push(b'"');
            }
            quoted.push(b);
        }
        quoted.push(b'"');
        out.truncate(start);
        out.extend_from_slice(&quoted);
    }
}

/// `true` for a first byte that makes a spreadsheet read a cell as a formula.
pub(crate) fn is_formula_start(b: u8) -> bool {
    matches!(b, b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r')
}

/// `true` when `raw` is exactly a valid JSON number (`kind` Number), `true` / `false`
/// (Bool) or `null` (Null). Cells are read from the bytes as they are, and a file opened
/// despite errors can hold a token such as `-2+cmd|…` where a number should be: that one
/// is written as text, with the formula guard.
pub(crate) fn is_plain_scalar(raw: &[u8], kind: ValueKind) -> bool {
    match kind {
        ValueKind::Bool => raw == b"true" || raw == b"false",
        ValueKind::Null => raw == b"null",
        ValueKind::Number => is_json_number(raw),
        _ => false,
    }
}

/// The JSON number grammar: `-? (0 | [1-9][0-9]*) (. [0-9]+)? ([eE] [+-]? [0-9]+)?`.
fn is_json_number(raw: &[u8]) -> bool {
    let digits = |s: &[u8], i: usize| s[i..].iter().take_while(|b| b.is_ascii_digit()).count();
    let mut i = usize::from(raw.first() == Some(&b'-'));
    match raw.get(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => i += digits(raw, i),
        _ => return false,
    }
    if raw.get(i) == Some(&b'.') {
        let n = digits(raw, i + 1);
        if n == 0 {
            return false;
        }
        i += 1 + n;
    }
    if matches!(raw.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(raw.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let n = digits(raw, i);
        if n == 0 {
            return false;
        }
        i += n;
    }
    i == raw.len()
}

/// Appends `rows` × `columns` (column ids, in the order to write) as TSV to `out`: one
/// line per row, ending in `\n`. Invalid JSON Lines records give empty fields. Calls
/// `check(bytes written)` about every 4 MB and stops at its error (size guards, cancel).
///
/// # Errors
/// The error `check` returns.
pub fn write_tsv(
    bytes: &[u8],
    rows: &[TableRow],
    columns: &[usize],
    out: &mut Vec<u8>,
    mut check: impl FnMut(usize) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut next = out.len() + CHECK_EVERY;
    for row in rows {
        for (n, &col) in columns.iter().enumerate() {
            if n > 0 {
                out.push(b'\t');
            }
            tsv_field(bytes, row.cells.get(col).and_then(Option::as_ref), out);
            if out.len() >= next {
                check(out.len())?;
                next = out.len() + CHECK_EVERY;
            }
        }
        out.push(b'\n');
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::Span;

    fn field(bytes: &[u8], kind: ValueKind) -> Vec<u8> {
        let cell = Child {
            key: None,
            value: Span {
                start: 0,
                end: bytes.len() as u64,
            },
            kind,
        };
        let mut out = b"x".to_vec();
        tsv_field(bytes, Some(&cell), &mut out);
        out.split_off(1)
    }

    #[test]
    fn fields_are_quoted_when_needed() {
        assert_eq!(field(br#""plain""#, ValueKind::String), b"plain");
        assert_eq!(
            field(br#""say \"hi\"""#, ValueKind::String),
            br#""say ""hi""""#
        );
        assert_eq!(field(br#""l1\nl2""#, ValueKind::String), b"\"l1\nl2\"");
        assert_eq!(
            field(r#""Ереван \u00e9""#.as_bytes(), ValueKind::String),
            "Ереван é".as_bytes()
        );
        assert_eq!(field(b"12.5", ValueKind::Number), b"12.5");
        assert_eq!(field(b"-12.5", ValueKind::Number), b"-12.5");
        // Formula-like strings are neutralised.
        assert_eq!(
            field(br#""=HYPERLINK(\"x\")""#, ValueKind::String),
            br#""'=HYPERLINK(""x"")""#
        );
        assert_eq!(field(br#""+1""#, ValueKind::String), b"'+1");
        assert_eq!(field(br#""-1""#, ValueKind::String), b"'-1");
        assert_eq!(field(br#""@SUM(A1)""#, ValueKind::String), b"'@SUM(A1)");
        assert_eq!(field(br#""\tx""#, ValueKind::String), b"\"'\tx\"");
        assert_eq!(field(br#""a=b""#, ValueKind::String), b"a=b");
        assert_eq!(
            field(b"{\"a\": 1}", ValueKind::Object),
            b"\"{\"\"a\"\": 1}\""
        );
        assert_eq!(field(b"[1,\n 2]", ValueKind::Array), b"\"[1,\n 2]\"");
        // Tokens that only look like numbers or literals (an invalid file) are text.
        assert_eq!(field(b"-2+3", ValueKind::Number), b"'-2+3");
        assert_eq!(field(b"tru=1", ValueKind::Bool), b"tru=1");
        assert_eq!(field(b"true", ValueKind::Bool), b"true");
        assert_eq!(field(b"null", ValueKind::Null), b"null");
    }

    #[test]
    fn the_json_number_grammar() {
        for ok in [
            "0", "-0", "12", "-12.5", "1e9", "1E+9", "2.5e-3", "40134E-2",
        ] {
            assert!(is_json_number(ok.as_bytes()), "{ok}");
        }
        for bad in [
            "", "-", "01", "1.", ".5", "1e", "1e+", "+1", "1x", "-2+cmd", "1.2.3",
        ] {
            assert!(!is_json_number(bad.as_bytes()), "{bad}");
        }
    }
}
