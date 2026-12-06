//! An array of objects (or a JSON Lines file) → CSV that opens in Excel, LibreOffice and
//! Google Sheets.
//!
//! Columns come from [`crate::table::discover_columns`], so the CSV and the Table view
//! agree; [`flatten_columns`] optionally replaces a column holding objects by one column
//! per member (`customer.email`). Cells: strings with escapes decoded, numbers and
//! `true` / `false` as written, `null` as [`CsvOptions::null_text`], nested values as
//! compact JSON. Quoting follows RFC 4180; a string that a spreadsheet would run as a
//! formula gets a leading `'` (ADR 045, the same rule as the table's TSV copy).

use std::collections::HashMap;
use std::io::Write;
use std::ops::ControlFlow;
use std::path::Path;

use crate::copy::{CopyStyle, write_styled};
use crate::error::Error;
use crate::job::{CancelToken, Progress};
use crate::nav::{CHECKPOINT_EVERY, Child, Container, Navigator, Span, ValueKind};
use crate::path::{decode_escapes, decode_key, strip_quotes};
use crate::table::{
    ColumnKey, Columns, Discovery, SAMPLE_HEAD, element_count, for_each_element, for_each_member,
    is_formula_start, is_invalid_record, is_plain_scalar, key_bytes,
};

/// Rows Excel shows at most (the header included); a bigger CSV is still written fully.
pub const EXCEL_MAX_ROWS: u64 = 1_048_576;

/// What a CSV column holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CsvKey {
    /// The member with this raw key (quotes stripped, escapes as written).
    Member(Box<[u8]>),
    /// Member `.1` of the object in member `.0` (flattened, [`flatten_columns`]).
    Nested(Box<[u8]>, Box<[u8]>),
    /// Elements that aren't objects: the element itself.
    Value,
}

/// One column of the CSV: what it holds and its header.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CsvColumn {
    /// What it holds.
    pub key: CsvKey,
    /// Header text.
    pub name: String,
}

impl CsvColumn {
    /// The columns `ids` (in that order) of a table's `columns`.
    pub fn from_table(columns: &Columns, ids: &[usize]) -> Vec<CsvColumn> {
        ids.iter()
            .filter_map(|&id| columns.get(id))
            .map(|c| CsvColumn {
                key: match &c.key {
                    ColumnKey::Member(k) => CsvKey::Member(k.clone()),
                    ColumnKey::Value => CsvKey::Value,
                },
                name: c.name.clone(),
            })
            .collect()
    }
}

/// How nested objects and arrays are written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Nested {
    /// As compact JSON text in the cell.
    #[default]
    Json,
    /// Objects one level deep become columns `key.member` ([`flatten_columns`]); deeper
    /// values and arrays stay JSON text.
    Flatten,
}

/// Options of [`write_csv`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CsvOptions {
    /// Field separator: `,` (default), `;` or tab.
    pub delimiter: u8,
    /// End lines with CRLF (default, what Excel writes) instead of LF.
    pub crlf: bool,
    /// Start with a UTF-8 byte-order mark (default on: Excel then reads the file as
    /// UTF-8).
    pub bom: bool,
    /// Text of a `null` value (default empty).
    pub null_text: String,
    /// Prefix strings that start like a formula (`=`, `+`, `-`, `@`, tab, CR) with `'`
    /// (default on, ADR 045).
    pub protect_formulas: bool,
}

impl Default for CsvOptions {
    fn default() -> Self {
        Self {
            delimiter: b',',
            crlf: true,
            bom: true,
            null_text: String::new(),
            protect_formulas: true,
        }
    }
}

/// Which elements become rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rows<'a> {
    /// Every element, in order.
    All,
    /// These element indices, in this order (a table's sort and filter).
    Indices(&'a [u64]),
}

/// What [`write_csv`] wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CsvSummary {
    /// Data rows written (the header not counted).
    pub rows: u64,
    /// Columns.
    pub columns: usize,
    /// Elements left out: not objects (and no [`CsvKey::Value`] column), or invalid
    /// JSON Lines records.
    pub skipped: u64,
}

impl CsvSummary {
    /// `true` when Excel won't show every row ([`EXCEL_MAX_ROWS`], header included).
    pub fn exceeds_excel(&self) -> bool {
        self.rows + 1 > EXCEL_MAX_ROWS
    }
}

/// Replaces each column whose values (in the elements `mode` reads) include objects by
/// one column per member of those objects, `key.member` in first-seen order. The column
/// itself stays too when some of its values aren't objects (or `null`). Columns are kept
/// in order.
///
/// # Errors
/// [`Error::Cancelled`].
///
/// # Example
/// ```
/// use braceray_core::export::csv::{flatten_columns, CsvColumn};
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::table::{discover_columns, Discovery};
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"[{"id": 1, "who": {"name": "Ann", "mail": "a@x"}}, {"id": 2, "who": {"name": "Bob"}}]"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let nav = Navigator::new(bytes, &index);
/// let array = nav.root_container().unwrap();
/// let (c, p) = (CancelToken::new(), Progress::default());
/// let table = discover_columns(&nav, &array, Discovery::Full, &c, &p)?;
/// let cols = CsvColumn::from_table(&table, &table.display_order());
/// let flat = flatten_columns(&nav, &array, cols, Discovery::Full, &c, &p)?;
/// let names: Vec<_> = flat.iter().map(|c| c.name.as_str()).collect();
/// assert_eq!(names, ["id", "who.name", "who.mail"]);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn flatten_columns(
    nav: &Navigator<'_>,
    array: &Container,
    columns: Vec<CsvColumn>,
    mode: Discovery,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<Vec<CsvColumn>, Error> {
    let bytes = nav.bytes();
    let total = element_count(nav, array);
    let end = match mode {
        Discovery::Full => total,
        Discovery::Sample => total.min(SAMPLE_HEAD),
    };
    let mut wanted: HashMap<&[u8], Found> = HashMap::new();
    for c in &columns {
        if let CsvKey::Member(k) = &c.key {
            wanted.insert(k, Found::default());
        }
    }
    progress.reset(end);
    for_each_element(nav, array, 0..end, cancel, |i, el| {
        if i.is_multiple_of(CHECKPOINT_EVERY) {
            progress.add(CHECKPOINT_EVERY.min(end - i));
        }
        if el.kind != ValueKind::Object || is_invalid_record(nav, array, i) {
            return ControlFlow::Continue(());
        }
        for_each_member(nav, &el, |m| {
            if let Some(f) = wanted.get_mut(key_bytes(bytes, &m)) {
                match m.kind {
                    ValueKind::Object => {
                        f.objects = true;
                        for_each_member(nav, &m, |sub| {
                            let k = key_bytes(bytes, &sub);
                            if f.subkeys.len() < crate::table::MAX_COLUMNS
                                && f.seen.insert(k.into())
                            {
                                f.subkeys.push(k.into());
                            }
                            ControlFlow::Continue(())
                        });
                    }
                    ValueKind::Null => {}
                    _ => f.other = true,
                }
            }
            ControlFlow::Continue(())
        });
        ControlFlow::Continue(())
    })?;
    let mut out = Vec::with_capacity(columns.len());
    for c in &columns {
        let CsvKey::Member(k) = &c.key else {
            out.push(c.clone());
            continue;
        };
        let Some(f) = wanted.get(&k[..]).filter(|f| f.objects) else {
            out.push(c.clone());
            continue;
        };
        if f.other {
            out.push(c.clone());
        }
        for sub in &f.subkeys {
            out.push(CsvColumn {
                key: CsvKey::Nested(k.clone(), sub.clone()),
                name: format!("{}.{}", c.name, decode_key(sub)),
            });
        }
    }
    Ok(out)
}

/// What [`flatten_columns`] learns about one column.
#[derive(Default)]
struct Found {
    objects: bool,
    other: bool,
    subkeys: Vec<Box<[u8]>>,
    seen: std::collections::HashSet<Box<[u8]>>,
}

/// Writes the elements of `array` (`rows`) as CSV with `columns` to `out`: the header,
/// then one line per element. `path` names the file in write errors; `progress` counts
/// rows.
///
/// # Errors
/// [`Error::Write`] / [`Error::DiskFull`], [`Error::Cancelled`].
///
/// # Example
/// ```
/// use braceray_core::export::csv::{write_csv, CsvColumn, CsvOptions, Rows};
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::table::{discover_columns, Discovery};
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"[{"id": 1, "name": "Ann, \"A\""}, {"id": 2, "tags": [1, 2], "x": null}, 7]"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let nav = Navigator::new(bytes, &index);
/// let array = nav.root_container().unwrap();
/// let (c, p) = (CancelToken::new(), Progress::default());
/// let table = discover_columns(&nav, &array, Discovery::Full, &c, &p)?;
/// // Leave out the "(value)" column: the 7 is skipped.
/// let cols = CsvColumn::from_table(&table, &[0, 1, 2, 3]);
/// let opts = CsvOptions { crlf: false, bom: false, ..CsvOptions::default() };
/// let mut out = Vec::new();
/// let sum = write_csv(&nav, &array, &cols, Rows::All, &opts, &mut out, "o.csv".as_ref(), &c, &p)?;
/// assert_eq!(
///     String::from_utf8(out).unwrap(),
///     "id,name,tags,x\n1,\"Ann, \"\"A\"\"\",,\n2,,\"[1,2]\",\n"
/// );
/// assert_eq!((sum.rows, sum.skipped), (2, 1));
/// # Ok::<(), braceray_core::Error>(())
/// ```
#[allow(clippy::too_many_arguments)]
pub fn write_csv(
    nav: &Navigator<'_>,
    array: &Container,
    columns: &[CsvColumn],
    rows: Rows<'_>,
    options: &CsvOptions,
    out: &mut impl Write,
    path: &Path,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<CsvSummary, Error> {
    let mut w = RowWriter {
        nav,
        columns,
        options,
        path,
        cancel,
        line: Vec::with_capacity(4096),
        scratch: Vec::new(),
        members: HashMap::new(),
        sub: None,
        has_value: columns.iter().any(|c| c.key == CsvKey::Value),
        summary: CsvSummary {
            columns: columns.len(),
            ..CsvSummary::default()
        },
    };
    let io = |e| Error::write(path, e);
    if options.bom {
        out.write_all(b"\xEF\xBB\xBF").map_err(io)?;
    }
    w.header();
    out.write_all(&w.line).map_err(io)?;
    match rows {
        Rows::All => {
            let total = element_count(nav, array);
            progress.reset(total);
            let mut failed = None;
            for_each_element(nav, array, 0..total, cancel, |i, el| {
                match w.row(i, &el, array, out) {
                    Ok(()) => {}
                    Err(e) => {
                        failed = Some(e);
                        return ControlFlow::Break(());
                    }
                }
                if (i + 1).is_multiple_of(CHECKPOINT_EVERY) {
                    progress.add(CHECKPOINT_EVERY);
                }
                ControlFlow::Continue(())
            })?;
            if let Some(e) = failed {
                return Err(e);
            }
        }
        Rows::Indices(indices) => {
            progress.reset(indices.len() as u64);
            let reader = ElementReader::new(nav, array, cancel)?;
            for (n, &i) in indices.iter().enumerate() {
                if n.is_multiple_of(CHECKPOINT_EVERY as usize) {
                    cancel.check()?;
                    progress.add(CHECKPOINT_EVERY.min((indices.len() - n) as u64));
                }
                if let Some(el) = reader.get(i) {
                    w.row(i, &el, array, out)?;
                }
            }
        }
    }
    Ok(w.summary)
}

/// Random access to the elements of an array: where every element is, found in one pass
/// (16 bytes per element); JSON Lines records are read from the record table.
struct ElementReader<'a, 'n> {
    nav: &'a Navigator<'n>,
    array: Container,
    spans: Vec<Span>,
}

impl<'a, 'n> ElementReader<'a, 'n> {
    fn new(nav: &'a Navigator<'n>, array: &Container, cancel: &CancelToken) -> Result<Self, Error> {
        let mut spans = Vec::new();
        if !array.records {
            let total = element_count(nav, array);
            spans.reserve(usize::try_from(total).unwrap_or(0));
            for_each_element(nav, array, 0..total, cancel, |_, el| {
                spans.push(el.value);
                ControlFlow::Continue(())
            })?;
        }
        Ok(Self {
            nav,
            array: *array,
            spans,
        })
    }

    fn get(&self, i: u64) -> Option<Child> {
        if self.array.records {
            return self.nav.record(i);
        }
        let value = *self.spans.get(usize::try_from(i).ok()?)?;
        let kind = match value.slice(self.nav.bytes()).first()? {
            b'{' => ValueKind::Object,
            b'[' => ValueKind::Array,
            b'"' => ValueKind::String,
            b't' | b'f' => ValueKind::Bool,
            b'n' => ValueKind::Null,
            _ => ValueKind::Number,
        };
        Some(Child {
            key: None,
            value,
            kind,
        })
    }
}

/// An object's members by raw key.
type Members<'n> = HashMap<&'n [u8], Child>;

struct RowWriter<'a, 'n> {
    nav: &'a Navigator<'n>,
    columns: &'a [CsvColumn],
    options: &'a CsvOptions,
    path: &'a Path,
    cancel: &'a CancelToken,
    line: Vec<u8>,
    scratch: Vec<u8>,
    /// The members of the current element by raw key (first occurrence wins).
    members: Members<'n>,
    /// The members of the nested object last looked up: `(its key, members)`.
    sub: Option<(&'n [u8], Members<'n>)>,
    has_value: bool,
    summary: CsvSummary,
}

impl<'n> RowWriter<'_, 'n> {
    fn end_line(&mut self) {
        if self.options.crlf {
            self.line.push(b'\r');
        }
        self.line.push(b'\n');
    }

    fn header(&mut self) {
        self.line.clear();
        for (n, c) in self.columns.iter().enumerate() {
            if n > 0 {
                self.line.push(self.options.delimiter);
            }
            let start = self.line.len();
            self.line.extend_from_slice(c.name.as_bytes());
            self.finish_field(start, true);
        }
        self.end_line();
    }

    fn row(
        &mut self,
        index: u64,
        el: &Child,
        array: &Container,
        out: &mut impl Write,
    ) -> Result<(), Error> {
        let object = el.kind == ValueKind::Object;
        if is_invalid_record(self.nav, array, index) || (!object && !self.has_value) {
            self.summary.skipped += 1;
            return Ok(());
        }
        let bytes: &'n [u8] = self.nav.bytes();
        self.members.clear();
        self.sub = None;
        if object {
            let members = &mut self.members;
            for_each_member(self.nav, el, |m| {
                members.entry(key_bytes(bytes, &m)).or_insert(m);
                ControlFlow::Continue(())
            });
        }
        self.line.clear();
        for n in 0..self.columns.len() {
            if n > 0 {
                self.line.push(self.options.delimiter);
            }
            let cell = match &self.columns[n].key {
                CsvKey::Member(k) => self.members.get(&k[..]).copied(),
                CsvKey::Value => (!object).then_some(*el),
                CsvKey::Nested(k, s) => self.nested(k, s),
            };
            if let Some(cell) = cell {
                self.cell(&cell)?;
            }
        }
        self.end_line();
        out.write_all(&self.line)
            .map_err(|e| Error::write(self.path, e))?;
        self.summary.rows += 1;
        Ok(())
    }

    /// Member `sub` of the object in member `key` of the current element.
    fn nested(&mut self, key: &[u8], sub: &[u8]) -> Option<Child> {
        let bytes: &'n [u8] = self.nav.bytes();
        if self.sub.as_ref().is_none_or(|(k, _)| *k != key) {
            let (&k, obj) = self.members.get_key_value(key)?;
            let mut map = HashMap::new();
            if obj.kind == ValueKind::Object {
                for_each_member(self.nav, obj, |m| {
                    map.entry(key_bytes(bytes, &m)).or_insert(m);
                    ControlFlow::Continue(())
                });
            }
            self.sub = Some((k, map));
        }
        self.sub.as_ref()?.1.get(sub).copied()
    }

    fn cell(&mut self, cell: &Child) -> Result<(), Error> {
        let bytes = self.nav.bytes();
        let raw = cell.value.slice(bytes);
        let start = self.line.len();
        match cell.kind {
            ValueKind::String => {
                // The no-op check never fails.
                let _ = decode_escapes(strip_quotes(raw), &mut self.line, |_| Ok(()));
                self.finish_field(start, true);
            }
            ValueKind::Null | ValueKind::Number | ValueKind::Bool
                if !is_plain_scalar(raw, cell.kind) =>
            {
                // Not a valid literal (a file opened despite errors): text, guarded.
                self.line.extend_from_slice(raw);
                self.finish_field(start, true);
            }
            ValueKind::Null => {
                self.line
                    .extend_from_slice(self.options.null_text.as_bytes());
                self.finish_field(start, false);
            }
            ValueKind::Object | ValueKind::Array | ValueKind::Records => {
                write_styled(
                    raw,
                    CopyStyle::Minified,
                    0,
                    &mut self.line,
                    &mut self.scratch,
                    self.path,
                    self.cancel,
                )?;
                self.finish_field(start, false);
            }
            ValueKind::Number | ValueKind::Bool => {
                self.line.extend_from_slice(raw);
                self.finish_field(start, false);
            }
        }
        Ok(())
    }

    /// Neutralises a formula (strings) and quotes the field `line[start..]` when needed.
    fn finish_field(&mut self, start: usize, text: bool) {
        if text
            && self.options.protect_formulas
            && self.line.get(start).is_some_and(|b| is_formula_start(*b))
        {
            self.line.insert(start, b'\'');
        }
        let d = self.options.delimiter;
        let field = &self.line[start..];
        if !field
            .iter()
            .any(|&b| b == d || matches!(b, b'"' | b'\n' | b'\r'))
        {
            return;
        }
        self.scratch.clear();
        self.scratch.push(b'"');
        for &b in field {
            if b == b'"' {
                self.scratch.push(b'"');
            }
            self.scratch.push(b);
        }
        self.scratch.push(b'"');
        self.line.truncate(start);
        self.line.extend_from_slice(&self.scratch);
    }
}

#[cfg(test)]
#[path = "csv_tests.rs"]
mod tests;
