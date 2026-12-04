//! Column discovery: the keys of the elements, in first-seen order, with counts.

use std::collections::HashMap;
use std::ops::ControlFlow;

use rayon::prelude::*;

use super::{element_count, for_each_element, for_each_member, is_invalid_record, key_bytes};
use crate::error::Error;
use crate::job::{CancelToken, Progress};
use crate::nav::{CHECKPOINT_EVERY, Container, Navigator, ValueKind};
use crate::path::decode_key;

/// Elements read from the start by [`Discovery::Sample`].
pub const SAMPLE_HEAD: u64 = 10_000;
/// Elements read spread over the rest by [`Discovery::Sample`] (at checkpoints).
pub const SAMPLE_SPREAD: u64 = 1_000;
/// At most this many columns are kept; keys first seen after that are ignored.
pub const MAX_COLUMNS: usize = 65_536;
/// At most this many bytes of key text are kept (over all columns); keys first seen
/// after that are ignored.
pub const MAX_KEY_BYTES: usize = 16 << 20;
/// Runs read in parallel before their keys are merged (bounds the memory of key lists
/// waiting for the merge).
const MERGE_BATCH: usize = 64;

/// How much of the array [`discover_columns`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discovery {
    /// The first [`SAMPLE_HEAD`] elements and [`SAMPLE_SPREAD`] more spread evenly over
    /// the rest. Fast; may miss rare keys.
    Sample,
    /// Every element (a full pass over the array).
    Full,
}

/// What a column shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ColumnKey {
    /// The member with this raw key (without quotes, escapes as written).
    Member(Box<[u8]>),
    /// Elements that aren't objects: the element itself (the `(value)` column).
    Value,
}

/// One column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// What it shows.
    pub key: ColumnKey,
    /// Header text: the key with escapes decoded, or `(value)`.
    pub name: String,
    /// In how many of the scanned elements it occurs.
    pub count: u64,
}

/// The columns of a table, in first-seen order (column id = position).
#[derive(Debug, Clone, Default)]
pub struct Columns {
    columns: Vec<Column>,
    lookup: HashMap<Box<[u8]>, u32>,
    value: Option<u32>,
    scanned: u64,
    total: u64,
    exact: bool,
}

impl Columns {
    /// Number of columns.
    pub fn len(&self) -> usize {
        self.columns.len()
    }

    /// `true` when there are no columns.
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    /// The columns in first-seen order.
    pub fn as_slice(&self) -> &[Column] {
        &self.columns
    }

    /// Column `id`.
    pub fn get(&self, id: usize) -> Option<&Column> {
        self.columns.get(id)
    }

    /// The column of a raw key (quotes stripped).
    pub fn member_column(&self, raw_key: &[u8]) -> Option<usize> {
        self.lookup.get(raw_key).map(|&i| i as usize)
    }

    /// The `(value)` column, if some scanned element isn't an object.
    pub fn value_column(&self) -> Option<usize> {
        self.value.map(|i| i as usize)
    }

    /// Elements looked at.
    pub fn scanned_rows(&self) -> u64 {
        self.scanned
    }

    /// Elements in the array.
    pub fn total_rows(&self) -> u64 {
        self.total
    }

    /// `true` after a full scan of every element.
    pub fn is_exact(&self) -> bool {
        self.exact
    }

    /// Column ids for display: first-seen order, with columns found in fewer than 1 % of
    /// the scanned elements moved to the end (in their first-seen order).
    pub fn display_order(&self) -> Vec<usize> {
        let rare = |c: &Column| c.count.saturating_mul(100) < self.scanned;
        let common = (0..self.len()).filter(|&i| !rare(&self.columns[i]));
        let rare_ids = (0..self.len()).filter(|&i| rare(&self.columns[i]));
        common.chain(rare_ids).collect()
    }

    fn push(&mut self, key: ColumnKey, count: u64) {
        let id = self.columns.len() as u32;
        let name = match &key {
            ColumnKey::Member(raw) => {
                self.lookup.insert(raw.clone(), id);
                let mut quoted = Vec::with_capacity(raw.len() + 2);
                quoted.push(b'"');
                quoted.extend_from_slice(raw);
                quoted.push(b'"');
                decode_key(&quoted)
            }
            ColumnKey::Value => {
                self.value = Some(id);
                "(value)".to_owned()
            }
        };
        self.columns.push(Column { key, name, count });
    }
}

/// Where a key was first seen: (element index, member position).
type FirstSeen = (u64, u32);

/// Keys found in a run of elements.
#[derive(Default)]
struct Found {
    order: Vec<(ColumnKey, FirstSeen, u64)>,
    members: HashMap<Box<[u8]>, usize>,
    value: Option<usize>,
    scanned: u64,
    key_bytes: usize,
}

impl Found {
    fn see_member(&mut self, raw: &[u8], first: FirstSeen) {
        if let Some(&i) = self.members.get(raw) {
            self.order[i].2 += 1;
        } else if self.order.len() < MAX_COLUMNS && self.key_bytes + raw.len() <= MAX_KEY_BYTES {
            self.key_bytes += raw.len();
            self.members.insert(raw.into(), self.order.len());
            self.order.push((ColumnKey::Member(raw.into()), first, 1));
        }
    }

    fn see_value(&mut self, first: FirstSeen) {
        if let Some(i) = self.value {
            self.order[i].2 += 1;
        } else if self.order.len() < MAX_COLUMNS {
            self.value = Some(self.order.len());
            self.order.push((ColumnKey::Value, first, 1));
        }
    }
}

/// The columns of `array` (see [`Discovery`]): keys in first-seen order with how often
/// they occur in the scanned elements. Invalid JSON Lines records are skipped. A worker
/// call: builds the checkpoint table of `array`; [`Discovery::Full`] reads every element
/// in parallel and reports progress in elements.
///
/// # Errors
/// [`Error::Cancelled`] when `cancel` fires.
///
/// # Example
/// ```
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::table::{discover_columns, Discovery};
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"[{"id": 1, "name": "a"}, {"id": 2, "tag": "x"}, 7]"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let nav = Navigator::new(bytes, &index);
/// let array = nav.root_container().unwrap();
/// let cols = discover_columns(&nav, &array, Discovery::Full, &CancelToken::new(), &Progress::default())?;
/// let names: Vec<_> = cols.as_slice().iter().map(|c| c.name.as_str()).collect();
/// assert_eq!(names, ["id", "name", "tag", "(value)"]);
/// assert_eq!(cols.get(0).unwrap().count, 2);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn discover_columns(
    nav: &Navigator<'_>,
    array: &Container,
    mode: Discovery,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<Columns, Error> {
    let total = element_count(nav, array);
    let mut runs: Vec<(u64, u64)> = Vec::new();
    match mode {
        Discovery::Full => {
            let mut s = 0;
            while s < total {
                let e = (s + CHECKPOINT_EVERY).min(total);
                runs.push((s, e));
                s = e;
            }
        }
        Discovery::Sample => {
            let head = total.min(SAMPLE_HEAD);
            let mut s = 0;
            while s < head {
                let e = (s + CHECKPOINT_EVERY).min(head);
                runs.push((s, e));
                s = e;
            }
            // Spread: elements at checkpoints after the head (no walking needed).
            let first_cp = head.div_ceil(CHECKPOINT_EVERY);
            let cps = total.div_ceil(CHECKPOINT_EVERY);
            let avail = cps.saturating_sub(first_cp);
            let take = avail.min(SAMPLE_SPREAD);
            for j in 0..take {
                let cp = first_cp + j * avail / take;
                let i = cp * CHECKPOINT_EVERY;
                if i < total {
                    runs.push((i, i + 1));
                }
            }
        }
    }
    progress.reset(total);
    let mut merged = Merged::default();
    for batch in runs.chunks(MERGE_BATCH) {
        let found: Vec<Found> = batch
            .par_iter()
            .map(|&(s, e)| scan_run(nav, array, s..e, cancel, progress))
            .collect::<Result<_, Error>>()?;
        merged.add(found);
    }
    // A sample whose head covers the whole array saw every element.
    let exact = mode == Discovery::Full || total <= SAMPLE_HEAD;
    Ok(merged.finish(total, exact))
}

/// The keys of elements `range`.
fn scan_run(
    nav: &Navigator<'_>,
    array: &Container,
    range: std::ops::Range<u64>,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<Found, Error> {
    let mut f = Found::default();
    let n = range.end - range.start;
    for_each_element(nav, array, range, cancel, |i, el| {
        if is_invalid_record(nav, array, i) {
            return ControlFlow::Continue(());
        }
        f.scanned += 1;
        if el.kind == ValueKind::Object {
            let mut pos = 0u32;
            for_each_member(nav, &el, |m| {
                f.see_member(key_bytes(nav.bytes(), &m), (i, pos));
                pos += 1;
                ControlFlow::Continue(())
            });
        } else {
            f.see_value((i, 0));
        }
        ControlFlow::Continue(())
    })?;
    progress.add(n);
    Ok(f)
}

/// Keys of the runs merged so far: first-seen position = the earliest, counts add up.
/// Batches come in run order, so once the caps are reached a later batch can't hold a
/// key seen earlier than the kept ones: new keys are then only counted if already kept.
#[derive(Default)]
struct Merged {
    all: HashMap<ColumnKey, (FirstSeen, u64)>,
    key_bytes: usize,
    scanned: u64,
}

impl Merged {
    fn add(&mut self, found: Vec<Found>) {
        let mut fresh: Vec<(ColumnKey, FirstSeen, u64)> = Vec::new();
        for f in found {
            self.scanned += f.scanned;
            for (key, first, count) in f.order {
                match self.all.get_mut(&key) {
                    Some(e) => {
                        e.0 = e.0.min(first);
                        e.1 += count;
                    }
                    None => fresh.push((key, first, count)),
                }
            }
        }
        // New keys of this batch: combine duplicates, then keep the earliest within the caps.
        fresh.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut combined: Vec<(ColumnKey, FirstSeen, u64)> = Vec::with_capacity(fresh.len());
        for (key, first, count) in fresh {
            match combined.last_mut() {
                Some(last) if last.0 == key => last.2 += count,
                _ => combined.push((key, first, count)),
            }
        }
        combined.sort_unstable_by_key(|(_, first, _)| *first);
        for (key, first, count) in combined {
            let len = match &key {
                ColumnKey::Member(raw) => raw.len(),
                ColumnKey::Value => 0,
            };
            if self.all.len() >= MAX_COLUMNS || self.key_bytes + len > MAX_KEY_BYTES {
                break;
            }
            self.key_bytes += len;
            self.all.insert(key, (first, count));
        }
    }

    fn finish(self, total: u64, exact: bool) -> Columns {
        let mut list: Vec<_> = self.all.into_iter().collect();
        list.sort_unstable_by_key(|(_, (first, _))| *first);
        let mut cols = Columns {
            scanned: self.scanned,
            total,
            exact,
            ..Columns::default()
        };
        for (key, (_, count)) in list {
            cols.push(key, count);
        }
        cols
    }
}
