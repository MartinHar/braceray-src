//! Structural diff of two documents (step 18, ADR 048).
//!
//! 1. **Hashes:** every stored container of both files gets a canonical hash of its token
//!    stream (whitespace never counts; with "Ignore key order" objects combine members
//!    order-free). Both files are hashed at once, big containers in parallel.
//! 2. **Walk:** top-down with an explicit stack. Equal hashes mean equal subtrees, which
//!    are skipped, so the cost follows the size of the differences. Objects match members
//!    by key; arrays by index, by a key field, or by a longest common subsequence.
//! 3. **Entries** come out in walk order (document order of A, with B-only members after
//!    the matched ones of their object): exact counts per kind, stored up to a cap.
//!
//! Keys and strings are compared as raw bytes (escapes as written, like the table view,
//! ADR 045). Scalars are compared exactly, containers by their 64-bit hash.

mod arrays;
mod compare;
pub(crate) mod cursor;
mod export;
mod hash;
mod keys;
mod number;
#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub use export::{ExportFormat, write_export};
pub use keys::suggest_key_fields;

use crate::error::Error;
use crate::index::Validation;
use crate::job::{CancelToken, Progress};
use crate::nav::{Navigator, Span};

/// Default number of stored entries (the counts stay exact beyond it).
pub const DEFAULT_MAX_ENTRIES: usize = 1_000_000;
/// Arrays longer than this (on either side) are compared by index in LCS mode.
pub const LCS_LIMIT: u64 = 100_000;

/// How array elements are paired.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ArrayMode {
    /// Element `i` of A with element `i` of B; a length change adds or removes the tail.
    #[default]
    Index,
    /// Objects with the same value of this field (the raw key text, without quotes) are
    /// paired, wherever they are. Arrays whose elements don't have it use the index.
    Key(String),
    /// Longest common subsequence of the elements (insertions and removals in the
    /// middle), for arrays of at most [`LCS_LIMIT`] elements; longer ones use the index.
    Lcs,
}

/// What counts as a difference.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DiffOptions {
    /// Objects with the same members in another order are equal. Off: a different order
    /// is reported as [`DiffKind::Reordered`].
    pub ignore_key_order: bool,
    /// `1`, `1.0` and `1e0` are equal (exact decimal comparison, no rounding).
    pub numbers_by_value: bool,
    /// How array elements are paired.
    pub arrays: ArrayMode,
    /// Most entries kept (counts stay exact).
    pub max_entries: usize,
}

impl Default for DiffOptions {
    fn default() -> Self {
        DiffOptions {
            ignore_key_order: true,
            numbers_by_value: false,
            arrays: ArrayMode::Index,
            max_entries: DEFAULT_MAX_ENTRIES,
        }
    }
}

/// Kind of a difference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DiffKind {
    /// Only in B.
    Added,
    /// Only in A.
    Removed,
    /// A scalar with another value (same type).
    Changed,
    /// Another type (string → number, object → array, …).
    TypeChanged,
    /// An object with the same members in another order ("Ignore key order" off).
    Reordered,
}

impl DiffKind {
    /// Every kind, in display order.
    pub const ALL: [DiffKind; 5] = [
        DiffKind::Changed,
        DiffKind::Added,
        DiffKind::Removed,
        DiffKind::TypeChanged,
        DiffKind::Reordered,
    ];

    /// Name for the UI and exports ("Changed").
    pub fn label(self) -> &'static str {
        match self {
            DiffKind::Added => "Added",
            DiffKind::Removed => "Removed",
            DiffKind::Changed => "Changed",
            DiffKind::TypeChanged => "Type changed",
            DiffKind::Reordered => "Reordered",
        }
    }

    /// Name in exported JSON ("type_changed").
    pub fn id(self) -> &'static str {
        match self {
            DiffKind::Added => "added",
            DiffKind::Removed => "removed",
            DiffKind::Changed => "changed",
            DiffKind::TypeChanged => "type_changed",
            DiffKind::Reordered => "reordered",
        }
    }
}

/// One difference: the value in A and / or in B.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DiffEntry {
    /// What changed.
    pub kind: DiffKind,
    /// The value in A (`None` for [`DiffKind::Added`]).
    pub left: Option<Span>,
    /// The value in B (`None` for [`DiffKind::Removed`]).
    pub right: Option<Span>,
}

/// Exact number of differences per kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffCounts {
    /// Values only in B.
    pub added: u64,
    /// Values only in A.
    pub removed: u64,
    /// Scalars with another value.
    pub changed: u64,
    /// Values of another type.
    pub type_changed: u64,
    /// Objects in another key order.
    pub reordered: u64,
}

impl DiffCounts {
    /// Count of `kind`.
    pub fn get(&self, kind: DiffKind) -> u64 {
        match kind {
            DiffKind::Added => self.added,
            DiffKind::Removed => self.removed,
            DiffKind::Changed => self.changed,
            DiffKind::TypeChanged => self.type_changed,
            DiffKind::Reordered => self.reordered,
        }
    }

    fn add(&mut self, kind: DiffKind) {
        let n = match kind {
            DiffKind::Added => &mut self.added,
            DiffKind::Removed => &mut self.removed,
            DiffKind::Changed => &mut self.changed,
            DiffKind::TypeChanged => &mut self.type_changed,
            DiffKind::Reordered => &mut self.reordered,
        };
        *n += 1;
    }

    /// All differences.
    pub fn total(&self) -> u64 {
        DiffKind::ALL.iter().map(|&k| self.get(k)).sum()
    }
}

/// The result of [`diff`].
#[derive(Debug)]
pub struct Diff {
    /// Differences in walk order, at most `options.max_entries`.
    pub entries: Vec<DiffEntry>,
    /// Exact counts (also beyond the cap).
    pub counts: DiffCounts,
    /// More differences than were stored.
    pub capped: bool,
    /// Arrays compared by index because they were too long for LCS mode.
    pub lcs_fallbacks: u64,
    /// The options used.
    pub options: DiffOptions,
    /// Time taken by hashing and comparing.
    pub elapsed: Duration,
    hashes: hash::Prepared,
}

impl Diff {
    /// `true` when the documents are equal under the options.
    pub fn is_identical(&self) -> bool {
        self.counts.total() == 0
    }
}

/// Compares the documents of `a` and `b` (both indexed). A worker call: `progress` is reset
/// to about three times the bytes of A plus B (hashing both, then the walk over A).
///
/// # Errors
/// [`Error::NotComparable`] when a file isn't valid JSON, [`Error::Cancelled`].
///
/// # Example
/// ```
/// use braceray_core::diff::{diff, DiffKind, DiffOptions};
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::{CancelToken, Progress};
///
/// let a = br#"{"id": 1, "tags": ["x", "y"], "total": 9.5}"#;
/// let b = br#"{ "total": 9.75, "tags": ["x", "y", "z"], "id": 1 }"#;
/// let (c, p) = (CancelToken::new(), Progress::default());
/// let ia = build_bytes(a, &IndexOptions::default(), &c, &p)?;
/// let ib = build_bytes(b, &IndexOptions::default(), &c, &p)?;
/// let (na, nb) = (Navigator::new(a, &ia), Navigator::new(b, &ib));
///
/// let d = diff(&na, &nb, &DiffOptions::default(), &c, &p)?;
/// assert_eq!(d.counts.changed, 1); // total
/// assert_eq!(d.counts.added, 1); // "z"
/// let kinds: Vec<DiffKind> = d.entries.iter().map(|e| e.kind).collect();
/// assert_eq!(kinds, [DiffKind::Added, DiffKind::Changed]);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn diff(
    a: &Navigator<'_>,
    b: &Navigator<'_>,
    options: &DiffOptions,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<Diff, Error> {
    let started = Instant::now();
    for (nav, name) in [(a, "A"), (b, "B")] {
        if let Validation::Invalid(e) = nav.index().validation() {
            return Err(Error::NotComparable {
                message: format!("file {name} is not valid JSON ({e})."),
            });
        }
    }
    let (la, lb) = (a.bytes().len() as u64, b.bytes().len() as u64);
    progress.reset(2 * la + lb);
    let hasher = hash::Hasher {
        ordered_objects: !options.ignore_key_order,
        numbers_by_value: options.numbers_by_value,
        seed: hash::random_seed(),
    };
    let (ha, hb) = rayon::join(
        || hash::hash_document(a, &hasher, cancel, progress),
        || hash::hash_document(b, &hasher, cancel, progress),
    );
    let hashes = hash::Prepared {
        a: ha?,
        b: hb?,
        hasher,
    };
    let mut collect = compare::Collect::new(options.max_entries);
    let lcs_fallbacks =
        compare::walk(a, b, &hashes, options, &mut collect, cancel, Some(progress))?;
    Ok(Diff {
        entries: collect.entries,
        counts: collect.counts,
        capped: collect.capped,
        lcs_fallbacks,
        options: options.clone(),
        elapsed: started.elapsed(),
        hashes,
    })
}
