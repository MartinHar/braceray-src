//! The record table of a JSON Lines document (step 16): where each record starts and
//! which records are invalid.

use super::lines::LineTable;
use super::parser::expected_text;
use super::{JsonError, parser};

/// One invalid record: the record number and the first error inside its line.
///
/// `#[repr(C)]` and plain old data, so the index cache stores the list as raw bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, bytemuck::Pod, bytemuck::Zeroable)]
pub struct RecordError {
    record: u64,
    offset: u64,
    expected: u32,
    found: u32,
}

const _: () = assert!(std::mem::size_of::<RecordError>() == 24);

/// [`RecordError`] `found` value for "end of the line".
const FOUND_END: u32 = 0x100;

impl RecordError {
    pub(crate) fn new(record: u64, offset: u64, expected: &'static str, found: Option<u8>) -> Self {
        RecordError {
            record,
            offset,
            expected: parser::expected_code(expected),
            found: found.map_or(FOUND_END, u32::from),
        }
    }

    /// The same error with the record number moved by `base` (merging chunks).
    pub(crate) fn shifted(&self, base: u64) -> Self {
        RecordError {
            record: self.record + base,
            ..*self
        }
    }

    /// Number of the invalid record (0-based, among the non-blank lines).
    pub fn record(&self) -> u64 {
        self.record
    }

    /// Offset of the offending byte (the line end for a record cut short).
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// `true` if every field holds a value the builder can produce (cache check).
    pub(crate) fn is_well_formed(&self) -> bool {
        expected_text(self.expected).is_some() && self.found <= FOUND_END
    }

    /// A one-line message for the errors list and the tree, e.g. `Line 4, column 6:
    /// expected ',' or ']', found end of line`.
    ///
    /// # Example
    /// ```
    /// use braceray_core::index::{build_bytes, IndexOptions};
    /// use braceray_core::{CancelToken, Progress};
    ///
    /// let bytes = b"{}\n[1,2\n";
    /// let opts = IndexOptions { json_lines: true, ..IndexOptions::default() };
    /// let index = build_bytes(bytes, &opts, &CancelToken::new(), &Progress::default())?;
    /// let e = index.records().unwrap().errors()[0];
    /// assert_eq!(e.message(bytes, index.lines()), "Line 2, column 5: expected ',' or ']', found end of line");
    /// # Ok::<(), braceray_core::Error>(())
    /// ```
    pub fn message(&self, bytes: &[u8], lines: &LineTable) -> String {
        let e = self.to_json_error(bytes, lines);
        let found = match e.found {
            None | Some(b'\n' | b'\r') => "end of line".to_owned(),
            Some(b) if b.is_ascii_graphic() => format!("'{}'", b as char),
            Some(b' ') => "a space".to_owned(),
            Some(b) => format!("byte 0x{b:02X}"),
        };
        format!(
            "Line {}, column {}: expected {}, found {found}",
            e.line, e.column, e.expected
        )
    }

    /// The full error with its line and column (a lookup in the line table).
    pub fn to_json_error(&self, bytes: &[u8], lines: &LineTable) -> JsonError {
        let (line, column) = lines.line_col(bytes, self.offset);
        JsonError {
            offset: self.offset,
            line,
            column,
            expected: expected_text(self.expected).unwrap_or("value"),
            found: u8::try_from(self.found).ok(),
        }
    }
}

/// The records of a JSON Lines document: every non-blank line is one record.
///
/// # Example
/// ```
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = b"{\"a\": 1}\n\n[2]\r\n{oops}\n";
/// let opts = IndexOptions { json_lines: true, ..IndexOptions::default() };
/// let index = build_bytes(bytes, &opts, &CancelToken::new(), &Progress::default())?;
/// let records = index.records().unwrap();
/// assert_eq!(records.starts(), [0, 10, 15]); // the blank line is skipped
/// assert_eq!(records.errors().len(), 1);
/// let e = records.errors()[0].to_json_error(bytes, index.lines());
/// assert_eq!((e.line, e.column), (4, 2));
/// # Ok::<(), braceray_core::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Records {
    pub(crate) starts: Vec<u64>,
    pub(crate) errors: Vec<RecordError>,
}

impl Records {
    /// Line start of every record, in file order.
    pub fn starts(&self) -> &[u64] {
        &self.starts
    }

    /// The invalid records, sorted by record number.
    pub fn errors(&self) -> &[RecordError] {
        &self.errors
    }

    /// Number of records.
    pub fn len(&self) -> u64 {
        self.starts.len() as u64
    }

    /// `true` when the document has no non-blank line.
    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    /// The error of record `record`, if it is invalid.
    pub fn error_of(&self, record: u64) -> Option<&RecordError> {
        let i = self
            .errors
            .binary_search_by_key(&record, |e| e.record)
            .ok()?;
        self.errors.get(i)
    }

    /// The record whose line holds `offset` (the last record starting at or before it).
    pub fn record_at(&self, offset: u64) -> Option<u64> {
        let i = self
            .starts
            .partition_point(|&s| s <= offset)
            .checked_sub(1)?;
        Some(i as u64)
    }

    /// Bytes used.
    pub fn memory_bytes(&self) -> usize {
        self.starts.capacity() * 8 + self.errors.capacity() * std::mem::size_of::<RecordError>()
    }

    /// `true` if starts increase strictly and every error points at a record and lies in
    /// `len` bytes (index cache check).
    pub(crate) fn is_consistent(&self, len: u64) -> bool {
        let n = self.len();
        self.starts.windows(2).all(|w| w[0] < w[1])
            && self.starts.last().is_none_or(|&s| s < len)
            && self.errors.windows(2).all(|w| w[0].record < w[1].record)
            && self
                .errors
                .iter()
                .all(|e| e.record < n && e.offset <= len && e.is_well_formed())
    }
}
