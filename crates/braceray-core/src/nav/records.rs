//! JSON Lines navigation (step 16): the virtual records root and its children, read
//! straight from the record table (no checkpoints needed: every record start is known).

use std::ops::Range;

use super::{Child, Container, Navigator, NodeRef, Span, ValueKind, scan};
use crate::document::is_json_ws;
use crate::index::{ContainerKind, Records};

impl Navigator<'_> {
    /// The record table, for a JSON Lines index.
    pub fn records(&self) -> Option<&Records> {
        self.index.records()
    }

    /// The virtual records root (call only for a JSON Lines index).
    pub(super) fn records_root(&self) -> Child {
        Child {
            key: None,
            value: Span {
                start: 0,
                end: self.bytes.len() as u64,
            },
            kind: ValueKind::Records,
        }
    }

    /// The records container, for a JSON Lines index.
    pub(super) fn records_container(&self) -> Option<Container> {
        self.index.is_json_lines().then_some(Container {
            kind: ContainerKind::Array,
            start: 0,
            end: self.bytes.len() as u64,
            node: None,
            records: true,
        })
    }

    /// Record `k` as a child of the records root. An invalid record spans its whole line
    /// (without trailing whitespace), so the bad bytes show and copy in full.
    pub fn record(&self, k: u64) -> Option<Child> {
        let records = self.records()?;
        let starts = records.starts();
        let line_start = *starts.get(usize::try_from(k).ok()?)? as usize;
        let bound = starts
            .get(k as usize + 1)
            .map_or(self.bytes.len(), |&s| s as usize)
            .min(self.bytes.len());
        let pos = scan::skip_ws(self.bytes, line_start, bound);
        if records.error_of(k).is_some() {
            let line = &self.bytes[pos..bound];
            let end = memchr::memchr(b'\n', line).map_or(bound, |p| pos + p);
            let end = pos
                + self.bytes[pos..end]
                    .iter()
                    .rposition(|&b| !is_json_ws(b))
                    .map_or(0, |p| p + 1);
            let kind = match self.bytes.get(pos) {
                Some(b'{') => ValueKind::Object,
                Some(b'[') => ValueKind::Array,
                Some(b'"') => ValueKind::String,
                Some(b't' | b'f') => ValueKind::Bool,
                Some(b'n') => ValueKind::Null,
                _ => ValueKind::Number,
            };
            return Some(Child {
                key: None,
                value: Span::new(pos, end.max(pos)),
                kind,
            });
        }
        let mut ends = scan::Ends::unlimited(&[]);
        self.value_at(pos, bound, None, None, &mut ends)
    }

    /// Records `range` (clamped to the record count).
    pub(super) fn record_children(&self, range: Range<u64>) -> Vec<Child> {
        let n = self.records().map_or(0, Records::len);
        (range.start.min(n)..range.end.min(n))
            .filter_map(|k| self.record(k))
            .collect()
    }

    /// `child_at` on the records container: the record whose line holds `pos` (or the
    /// first record after it), and the next record's line start.
    pub(super) fn record_at_pos(&self, pos: usize) -> Option<(Child, usize)> {
        let records = self.records()?;
        let k = records.record_at(pos as u64).unwrap_or(0);
        let child = self.record(k)?;
        let next = records
            .starts()
            .get(k as usize + 1)
            .map_or(self.bytes.len(), |&s| s as usize);
        Some((child, next))
    }

    /// The record holding `offset` inside its value, with its number.
    pub(super) fn record_containing(&self, offset: u64) -> Option<(u64, Child)> {
        let k = self.records()?.record_at(offset)?;
        let child = self.record(k)?;
        child.value.contains(offset).then_some((k, child))
    }

    /// For a top-level node of a JSON Lines index: its record number and record child.
    pub(super) fn record_of_node(&self, n: NodeRef) -> Option<(u64, Child)> {
        if !self.index.is_json_lines() {
            return None;
        }
        self.record_containing(self.node(n).start())
    }

    /// The record whose value starts at `value_start` (the first non-blank byte of its
    /// line), if any: tells record rows apart from values inside records.
    pub fn record_starting_at(&self, value_start: u64) -> Option<u64> {
        let records = self.records()?;
        let k = records.record_at(value_start)?;
        let line_start = *records.starts().get(k as usize)? as usize;
        let start = usize::try_from(value_start).ok()?;
        self.bytes
            .get(line_start..start)?
            .iter()
            .all(|&b| is_json_ws(b))
            .then_some(k)
    }

    /// The 1-based file line of record `k`.
    pub fn record_line(&self, k: u64) -> Option<u64> {
        let start = *self.records()?.starts().get(usize::try_from(k).ok()?)?;
        Some(self.index.lines().line_of(self.bytes, start))
    }
}
