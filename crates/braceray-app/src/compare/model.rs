//! The comparison's setup choices, the results filter and a finished run's outcome.

use std::sync::Arc;

use braceray_core::diff::{ArrayMode, Diff, DiffKind, DiffOptions};
use braceray_core::nav::{NavCache, Navigator};
use braceray_core::{Document, Index};

/// "Arrays" in the setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrayChoice {
    /// Element by element.
    Index,
    /// By a key field.
    Key,
    /// Longest common subsequence.
    Lcs,
}

/// The setup's choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    /// How array elements pair.
    pub arrays: ArrayChoice,
    /// The key field for [`ArrayChoice::Key`].
    pub key_field: String,
    /// Same members in another order are equal.
    pub ignore_key_order: bool,
    /// `1.0` equals `1`.
    pub numbers_by_value: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            arrays: ArrayChoice::Index,
            key_field: String::new(),
            ignore_key_order: true,
            numbers_by_value: false,
        }
    }
}

impl Setup {
    /// The core options.
    pub fn options(&self) -> DiffOptions {
        let arrays = match self.arrays {
            ArrayChoice::Index => ArrayMode::Index,
            ArrayChoice::Key if self.key_field.trim().is_empty() => ArrayMode::Index,
            ArrayChoice::Key => ArrayMode::Key(self.key_field.trim().to_owned()),
            ArrayChoice::Lcs => ArrayMode::Lcs,
        };
        DiffOptions {
            ignore_key_order: self.ignore_key_order,
            numbers_by_value: self.numbers_by_value,
            arrays,
            ..DiffOptions::default()
        }
    }
}

/// Which differences the table lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// Every difference.
    All,
    /// One kind.
    Kind(DiffKind),
}

/// A finished diff and what the results page needs to read it.
pub struct Outcome {
    /// The diff.
    pub diff: Diff,
    /// Entry indices of each kind, in entry order.
    pub by_kind: Vec<(DiffKind, Vec<u32>)>,
    /// The two documents and their indexes (A, B).
    pub docs: [Arc<Document>; 2],
    /// Their indexes.
    pub indexes: [Arc<Index>; 2],
    /// File names when it ran.
    pub names: [String; 2],
    /// A short text of the options ("arrays by `id` · key order ignored").
    pub summary: String,
}

impl Outcome {
    /// Entry indices the filter shows (`None`: all of them, in order).
    pub fn filtered(&self, filter: Filter) -> Option<&[u32]> {
        match filter {
            Filter::All => None,
            Filter::Kind(k) => self
                .by_kind
                .iter()
                .find(|(kind, _)| *kind == k)
                .map(|(_, v)| v.as_slice()),
        }
    }

    /// Number of rows the filter shows.
    pub fn len(&self, filter: Filter) -> usize {
        self.filtered(filter)
            .map_or(self.diff.entries.len(), <[u32]>::len)
    }

    /// Entry index of row `row` under `filter`.
    pub fn entry_at(&self, filter: Filter, row: usize) -> Option<usize> {
        match self.filtered(filter) {
            None => (row < self.diff.entries.len()).then_some(row),
            Some(v) => v.get(row).map(|&i| i as usize),
        }
    }

    /// Row of entry `entry` under `filter`, if shown.
    pub fn row_of(&self, filter: Filter, entry: usize) -> Option<usize> {
        match self.filtered(filter) {
            None => (entry < self.diff.entries.len()).then_some(entry),
            Some(v) => v.binary_search(&(entry as u32)).ok(),
        }
    }

    /// A navigator over side `side` (0 = A) using `cache`.
    pub fn nav<'a>(&'a self, side: usize, cache: &'a NavCache) -> Navigator<'a> {
        Navigator::with_cache(self.docs[side].bytes(), &self.indexes[side], cache)
    }
}
