//! Sorting rows by one column: one 24-byte key per row, extracted in parallel per
//! checkpoint block, then a parallel sort. Returns the row permutation.

use std::cmp::Ordering;
use std::ops::ControlFlow;

use rayon::prelude::*;

use super::{
    ColumnKey, Columns, element_count, for_each_element, for_each_member, is_invalid_record,
    key_bytes,
};
use crate::error::Error;
use crate::job::{CancelToken, Progress};
use crate::nav::{CHECKPOINT_EVERY, Child, Container, Navigator, ValueKind, scan};

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    /// Smallest first.
    Ascending,
    /// Largest first.
    Descending,
}

// Value classes, in ascending order. `NULL` and `MISSING` stay last in both directions.
const NUMBER: u8 = 0;
const STRING: u8 = 1;
const FALSE: u8 = 2;
const TRUE: u8 = 3;
const OBJECT: u8 = 4;
const ARRAY: u8 = 5;
const NULL: u8 = 6;
const MISSING: u8 = 7;

/// String bytes kept in a key; longer strings are compared in full from the file.
const PREFIX: usize = 11;

/// Sort key of one row: `prefix[0]` is the class, then an order-preserving number or the
/// first string bytes. `offset`: the string value's start, for full comparisons.
#[derive(Debug, Clone, Copy, Default)]
struct Key {
    prefix: [u8; 1 + PREFIX],
    row: u32,
    offset: u64,
}

const _: () = assert!(std::mem::size_of::<Key>() == 24);

/// The rows of `array` sorted by column `column` of `columns`: numbers by value, strings
/// by their raw bytes (escapes as written), then `false`, `true`, objects, arrays; `null`
/// and missing values come last in both directions. Equal values keep their row order.
/// Invalid JSON Lines records count as missing.
///
/// A worker call: extracts one key per row in parallel (progress counts rows), then
/// sorts. Uses 24 bytes per row while sorting, 4 bytes per row for the result.
///
/// # Errors
/// [`Error::Cancelled`] when `cancel` fires; [`Error::FileTooLarge`] for more than
/// `u32::MAX` rows.
///
/// # Example
/// ```
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::table::{discover_columns, sort_rows, Discovery, SortOrder};
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"[{"p": 3}, {"p": null}, {"p": 1.5}, {}, {"p": 2}]"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let nav = Navigator::new(bytes, &index);
/// let array = nav.root_container().unwrap();
/// let (token, progress) = (CancelToken::new(), Progress::default());
/// let cols = discover_columns(&nav, &array, Discovery::Full, &token, &progress)?;
/// let asc = sort_rows(&nav, &array, &cols, 0, SortOrder::Ascending, &token, &progress)?;
/// assert_eq!(asc, [2, 4, 0, 1, 3]);
/// let desc = sort_rows(&nav, &array, &cols, 0, SortOrder::Descending, &token, &progress)?;
/// assert_eq!(desc, [0, 4, 2, 1, 3]);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn sort_rows(
    nav: &Navigator<'_>,
    array: &Container,
    columns: &Columns,
    column: usize,
    order: SortOrder,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<Vec<u32>, Error> {
    let total = element_count(nav, array);
    let n = u32::try_from(total).map_err(|_| Error::FileTooLarge)?;
    let key = columns.get(column).map(|c| &c.key);
    progress.reset(u64::from(n));
    let mut keys = vec![Key::default(); n as usize];
    keys.par_chunks_mut(CHECKPOINT_EVERY as usize)
        .enumerate()
        .try_for_each(|(block, out)| {
            let start = block as u64 * CHECKPOINT_EVERY;
            let end = start + out.len() as u64;
            for (j, k) in out.iter_mut().enumerate() {
                k.prefix[0] = MISSING;
                k.row = (start + j as u64) as u32;
            }
            for_each_element(nav, array, start..end, cancel, |i, el| {
                if !is_invalid_record(nav, array, i) {
                    out[(i - start) as usize] = extract(nav, key, &el, i as u32);
                }
                ControlFlow::Continue(())
            })?;
            progress.add(out.len() as u64);
            Ok::<(), Error>(())
        })?;
    let bytes = nav.bytes();
    let desc = order == SortOrder::Descending;
    keys.par_sort_unstable_by(|a, b| {
        if cancel.is_cancelled() {
            return Ordering::Equal;
        }
        compare(bytes, a, b, desc)
    });
    cancel.check()?;
    Ok(keys.into_iter().map(|k| k.row).collect())
}

/// The key of element `el` (row `row`) for the column `key`.
fn extract(nav: &Navigator<'_>, key: Option<&ColumnKey>, el: &Child, row: u32) -> Key {
    let value = match key {
        Some(ColumnKey::Value) if el.kind != ValueKind::Object => Some(*el),
        Some(ColumnKey::Member(raw)) if el.kind == ValueKind::Object => {
            let mut found = None;
            for_each_member(nav, el, |m| {
                if key_bytes(nav.bytes(), &m) == &raw[..] {
                    found = Some(m);
                    return ControlFlow::Break(());
                }
                ControlFlow::Continue(())
            });
            found
        }
        _ => None,
    };
    let mut k = Key {
        row,
        ..Key::default()
    };
    let Some(v) = value else {
        k.prefix[0] = MISSING;
        return k;
    };
    let raw = v.value.slice(nav.bytes());
    k.prefix[0] = match v.kind {
        ValueKind::Number => match parse_number(raw) {
            Some(x) => {
                k.prefix[1..9].copy_from_slice(&ordered_bits(x).to_be_bytes());
                NUMBER
            }
            // Not a number after all (a malformed token): sort it as text.
            None => string_key(&mut k, raw, v.value.start),
        },
        ValueKind::String => {
            let body = &raw[1.min(raw.len())..];
            string_key(&mut k, body, v.value.start + 1)
        }
        ValueKind::Bool => {
            if raw.first() == Some(&b't') {
                TRUE
            } else {
                FALSE
            }
        }
        ValueKind::Null => NULL,
        ValueKind::Object => OBJECT,
        ValueKind::Array | ValueKind::Records => ARRAY,
    };
    k
}

/// Fills a string key: the first [`PREFIX`] body bytes (zero-padded: a raw JSON string
/// never holds a 0 byte, so a shorter string sorts first) and the body offset.
fn string_key(k: &mut Key, body: &[u8], offset: u64) -> u8 {
    let body = body.strip_suffix(b"\"").unwrap_or(body);
    let n = body.len().min(PREFIX);
    k.prefix[1..1 + n].copy_from_slice(&body[..n]);
    k.offset = offset;
    STRING
}

fn parse_number(raw: &[u8]) -> Option<f64> {
    std::str::from_utf8(raw).ok()?.parse::<f64>().ok()
}

/// `f64` bits whose unsigned order is the numeric order.
fn ordered_bits(x: f64) -> u64 {
    let b = (if x == 0.0 { 0.0 } else { x }).to_bits(); // -0 == 0
    if b >> 63 == 1 { !b } else { b | 1 << 63 }
}

fn compare(bytes: &[u8], a: &Key, b: &Key, desc: bool) -> Ordering {
    let (ca, cb) = (a.prefix[0], b.prefix[0]);
    let (last_a, last_b) = (ca >= NULL, cb >= NULL);
    let by_value = match (last_a, last_b) {
        (false, true) => return Ordering::Less,
        (true, false) => return Ordering::Greater,
        (true, true) => ca.cmp(&cb),
        (false, false) => {
            let o = a.prefix.cmp(&b.prefix).then_with(|| {
                if ca == STRING && a.prefix[PREFIX] != 0 {
                    string_body(bytes, a.offset).cmp(string_body(bytes, b.offset))
                } else {
                    Ordering::Equal
                }
            });
            if desc { o.reverse() } else { o }
        }
    };
    by_value.then(a.row.cmp(&b.row))
}

/// The raw body of the string (or malformed number token) at `offset`.
fn string_body(bytes: &[u8], offset: u64) -> &[u8] {
    let start = (offset as usize).min(bytes.len());
    if start > 0 && bytes[start - 1] == b'"' {
        let end = scan::string_end(bytes, start - 1, bytes.len()).unwrap_or(bytes.len());
        &bytes[start..end.saturating_sub(1).max(start)]
    } else {
        let end = scan::scalar_end(bytes, start, bytes.len());
        &bytes[start..end]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_bits_keep_number_order() {
        let xs = [
            f64::NEG_INFINITY,
            -1e300,
            -2.5,
            -1.0,
            -0.0,
            0.0,
            1e-300,
            1.0,
            2.5,
            1e300,
            f64::INFINITY,
        ];
        for w in xs.windows(2) {
            assert!(ordered_bits(w[0]) <= ordered_bits(w[1]), "{w:?}");
        }
        assert_eq!(ordered_bits(-0.0), ordered_bits(0.0));
    }

    #[test]
    fn key_is_24_bytes() {
        assert_eq!(std::mem::size_of::<Key>(), 24);
    }
}
