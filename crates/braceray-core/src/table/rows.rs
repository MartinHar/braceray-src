//! The cells of table rows.

use std::ops::ControlFlow;

use super::{Columns, for_each_element, for_each_member, is_invalid_record, key_bytes};
use crate::error::Error;
use crate::job::CancelToken;
use crate::nav::{Child, Container, Navigator, ValueKind};

/// One row: an element and its cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRow {
    /// Element index in the array (JSON Lines: record number).
    pub index: u64,
    /// The element.
    pub element: Child,
    /// One entry per column id: the value, or `None` when the element has no such key.
    pub cells: Vec<Option<Child>>,
    /// JSON Lines: the record is an invalid line (no cells).
    pub invalid: bool,
}

/// Result of [`rows_if_ready`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableRows {
    /// The rows that could be read, in the order asked for.
    pub rows: Vec<TableRow>,
    /// Containers to [`prepare`](Navigator::prepare) on a worker before the missing rows
    /// can be read (the array itself, or elements with big unindexed values).
    pub pending: Vec<Container>,
}

/// The rows `indices` of `array` without slow work (for the UI thread): runs of
/// consecutive indices are read together. Rows that need a worker first are left out
/// and their containers listed in [`TableRows::pending`].
///
/// # Example
/// ```
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::table::{discover_columns, rows_if_ready, Discovery};
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"[{"id": 1, "name": "a"}, {"id": 2}]"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let nav = Navigator::new(bytes, &index);
/// let array = nav.root_container().unwrap();
/// let cols = discover_columns(&nav, &array, Discovery::Sample, &CancelToken::new(), &Progress::default())?;
/// let got = rows_if_ready(&nav, &array, &cols, &[1]);
/// let row = &got.rows[0];
/// assert_eq!(row.cells[0].unwrap().value.slice(bytes), b"2");
/// assert_eq!(row.cells[1], None); // no "name"
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn rows_if_ready(
    nav: &Navigator<'_>,
    array: &Container,
    columns: &Columns,
    indices: &[u64],
) -> TableRows {
    let mut out = TableRows::default();
    for run in runs(indices) {
        let elements = match super::single(array) {
            Some(obj) => Some(if run.0 == 0 { vec![obj] } else { Vec::new() }),
            None => nav.children_if_ready(array, run.0..run.1),
        };
        let Some(elements) = elements else {
            if !out.pending.contains(array) {
                out.pending.push(*array);
            }
            continue;
        };
        for (i, element) in (run.0..).zip(elements) {
            let mut row = new_row(nav, array, columns, i, element);
            if !row.invalid && element.kind == ValueKind::Object {
                let Some(obj) = nav.container_of(&element) else {
                    continue;
                };
                let Some(members) = nav.children_if_ready(&obj, 0..u64::MAX) else {
                    out.pending.push(obj);
                    continue;
                };
                for m in members {
                    fill(nav, columns, &mut row, m);
                }
            }
            out.rows.push(row);
        }
    }
    out
}

/// The rows `indices` of `array` (a worker call: builds checkpoint tables and scans
/// unindexed values as needed). Checks `cancel` between runs.
///
/// # Errors
/// [`Error::Cancelled`] when `cancel` fires.
pub fn rows(
    nav: &Navigator<'_>,
    array: &Container,
    columns: &Columns,
    indices: &[u64],
    cancel: &CancelToken,
) -> Result<Vec<TableRow>, Error> {
    let mut out = Vec::with_capacity(indices.len());
    for run in runs(indices) {
        cancel.check()?;
        for_each_element(nav, array, run.0..run.1, cancel, |i, element| {
            let mut row = new_row(nav, array, columns, i, element);
            if !row.invalid && element.kind == ValueKind::Object {
                for_each_member(nav, &element, |m| {
                    fill(nav, columns, &mut row, m);
                    ControlFlow::Continue(())
                });
            }
            out.push(row);
            ControlFlow::Continue(())
        })?;
    }
    Ok(out)
}

fn new_row(
    nav: &Navigator<'_>,
    array: &Container,
    columns: &Columns,
    index: u64,
    element: Child,
) -> TableRow {
    let invalid = is_invalid_record(nav, array, index);
    let mut cells = vec![None; columns.len()];
    if !invalid
        && element.kind != ValueKind::Object
        && let Some(v) = columns.value_column()
    {
        cells[v] = Some(element);
    }
    TableRow {
        index,
        element,
        cells,
        invalid,
    }
}

fn fill(nav: &Navigator<'_>, columns: &Columns, row: &mut TableRow, member: Child) {
    if let Some(col) = columns.member_column(key_bytes(nav.bytes(), &member))
        && row.cells[col].is_none()
    {
        row.cells[col] = Some(member);
    }
}

/// Splits `indices` into runs of consecutive values `(start, end)`, in order.
fn runs(indices: &[u64]) -> Vec<(u64, u64)> {
    let mut out: Vec<(u64, u64)> = Vec::new();
    for &i in indices {
        match out.last_mut() {
            Some(last) if last.1 == i => last.1 += 1,
            _ => out.push((i, i + 1)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn runs_group_consecutive_indices() {
        assert_eq!(runs(&[]), vec![]);
        assert_eq!(runs(&[3, 4, 5, 9, 2, 3]), vec![(3, 6), (9, 10), (2, 4)]);
    }
}
