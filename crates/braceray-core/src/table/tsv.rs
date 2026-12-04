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
        if out
            .get(start)
            .is_some_and(|b| matches!(b, b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r'))
        {
            out.insert(start, b'\'');
        }
    } else {
        out.extend_from_slice(raw);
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
    }
}
