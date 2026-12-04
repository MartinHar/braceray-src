//! Table view (step 16b): an array of objects (or the records of a JSON Lines file) as
//! rows and columns.
//!
//! - [`table_source`]: is a value shown as a table?
//! - [`discover_columns`]: the columns (keys in first-seen order, with counts), from a
//!   sample or an exact pass. Shared with the CSV export (step 17).
//! - [`rows_if_ready`] / [`rows`]: the cells of some rows, for the UI thread / workers.
//! - [`sort_rows`]: a row permutation sorted by one column (parallel, cancellable).
//! - [`rows_with_matches`]: the rows that hold search matches.
//! - [`cell_text`], [`tsv_field`], [`write_tsv`]: text for display and for copying.
//!
//! Keys are compared as raw bytes (as written in the file, escapes not decoded). When an
//! object has the same key twice, the first occurrence fills the cell.

mod cells;
mod columns;
mod filter;
mod rows;
mod sort;
mod tsv;

use std::ops::ControlFlow;
use std::ops::Range;

pub use cells::{CellText, cell_text};
pub use columns::{
    Column, ColumnKey, Columns, Discovery, MAX_COLUMNS, SAMPLE_HEAD, SAMPLE_SPREAD,
    discover_columns,
};
pub use filter::rows_with_matches;
pub use rows::{TableRow, TableRows, rows, rows_if_ready};
pub use sort::{SortOrder, sort_rows};
pub use tsv::{tsv_field, write_tsv};

use crate::error::Error;
use crate::job::CancelToken;
use crate::nav::{CHECKPOINT_EVERY, Child, Container, Navigator, ValueKind, scan};

/// Elements looked at by [`table_source`].
const SOURCE_SAMPLE: u64 = 100;

/// Why a value can't be shown as a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotTable {
    /// Not an array (an object or a scalar).
    NotArray,
    /// An empty array.
    Empty,
    /// Fewer than half of the first elements are objects.
    NotObjects,
}

impl NotTable {
    /// A short reason for a tooltip.
    pub fn reason(self) -> &'static str {
        match self {
            NotTable::NotArray => "Table view needs an array of objects",
            NotTable::Empty => "The array is empty",
            NotTable::NotObjects => "Most elements of this array aren't objects",
        }
    }
}

/// The container to show as a table for `child`: JSON Lines records always; an array
/// when at least half of its first 100 elements are objects. Never slow: when the first
/// elements aren't readable without a worker, the array is accepted.
///
/// # Example
/// ```
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::table::{table_source, NotTable};
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"{"rows": [{"a": 1}, {"a": 2}], "n": [1, 2]}"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let nav = Navigator::new(bytes, &index);
/// let root = nav.root().unwrap();
/// let members = nav.children(&nav.container_of(&root).unwrap(), 0..2);
/// assert!(table_source(&nav, &members[0]).is_ok());
/// assert_eq!(table_source(&nav, &members[1]), Err(NotTable::NotObjects));
/// assert_eq!(table_source(&nav, &root), Err(NotTable::NotArray));
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn table_source(nav: &Navigator<'_>, child: &Child) -> Result<Container, NotTable> {
    if !matches!(child.kind, ValueKind::Array | ValueKind::Records) {
        return Err(NotTable::NotArray);
    }
    let c = nav.container_of(child).ok_or(NotTable::NotArray)?;
    if c.records {
        return Ok(c);
    }
    let Some(first) = nav.children_if_ready(&c, 0..SOURCE_SAMPLE) else {
        return Ok(c);
    };
    if first.is_empty() {
        return Err(NotTable::Empty);
    }
    let objects = first.iter().filter(|e| e.kind == ValueKind::Object).count();
    if objects * 2 >= first.len() {
        Ok(c)
    } else {
        Err(NotTable::NotObjects)
    }
}

/// `true` when record `k` of a JSON Lines `array` is an invalid line.
pub(crate) fn is_invalid_record(nav: &Navigator<'_>, array: &Container, k: u64) -> bool {
    array.records && nav.records().is_some_and(|r| r.error_of(k).is_some())
}

/// Calls `f(index, element)` for the elements `range` of `array` (a worker call: builds
/// the checkpoint table, scans unindexed containers). Checks `cancel` every
/// [`CHECKPOINT_EVERY`] elements. `f` can stop early.
pub(crate) fn for_each_element(
    nav: &Navigator<'_>,
    array: &Container,
    range: Range<u64>,
    cancel: &CancelToken,
    mut f: impl FnMut(u64, Child) -> ControlFlow<()>,
) -> Result<(), Error> {
    if array.records {
        let n = nav.records().map_or(0, |r| r.len());
        for k in range.start.min(n)..range.end.min(n) {
            if k.is_multiple_of(CHECKPOINT_EVERY) {
                cancel.check()?;
            }
            if let Some(child) = nav.record(k)
                && f(k, child).is_break()
            {
                break;
            }
        }
        return Ok(());
    }
    let cps = nav.checkpoints(array);
    let end = range.end.min(cps.count);
    if range.start >= end {
        return Ok(());
    }
    let k = ((range.start / CHECKPOINT_EVERY) as usize).min(cps.starts.len() - 1);
    let (mut idx, mut pos) = (k as u64 * CHECKPOINT_EVERY, cps.starts[k]);
    let mut hint = nav.first_node_after(pos);
    let mut ends = scan::Ends::unlimited(&cps.big_ends);
    while idx < end {
        if idx.is_multiple_of(CHECKPOINT_EVERY) {
            cancel.check()?;
        }
        let Some((child, next)) = nav.child_at(array, pos, Some(&mut hint), &mut ends) else {
            break;
        };
        if idx >= range.start && f(idx, child).is_break() {
            break;
        }
        idx += 1;
        pos = next;
    }
    Ok(())
}

/// Calls `f` for each member of the object `obj` in order (a worker call: unindexed
/// containers are scanned). `f` can stop early.
pub(crate) fn for_each_member(
    nav: &Navigator<'_>,
    obj: &Child,
    mut f: impl FnMut(Child) -> ControlFlow<()>,
) {
    let Some(c) = nav.container_of(obj) else {
        return;
    };
    let mut pos = c.start as usize + 1;
    let mut hint = nav.first_node_after(pos);
    let mut ends = scan::Ends::unlimited(&[]);
    while let Some((member, next)) = nav.child_at(&c, pos, Some(&mut hint), &mut ends) {
        if f(member).is_break() {
            break;
        }
        pos = next;
    }
}

/// Number of elements of `array` (a worker call: may build the checkpoint table).
pub(crate) fn element_count(nav: &Navigator<'_>, array: &Container) -> u64 {
    nav.child_count(array)
}

/// The raw key bytes of a member (its quotes stripped).
pub(crate) fn key_bytes<'b>(bytes: &'b [u8], member: &Child) -> &'b [u8] {
    member
        .key
        .map_or(&[][..], |k| crate::path::strip_quotes(k.slice(bytes)))
}
