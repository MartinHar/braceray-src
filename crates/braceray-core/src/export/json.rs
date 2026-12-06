//! Search or JSONPath results → a JSON array or JSON Lines file.
//!
//! Each match becomes an *item*: the matched value, its nearest enclosing object, or the
//! top-level element (record) holding it ([`Unit`]). Matches come in file order, so an
//! item equal to or inside the item written last is a duplicate and is skipped without a
//! lookup (several matches in one record cost one record). An item that *contains* the
//! one written before it (an object around an inner object that matched first) is still
//! written: dropping it would need the whole result list in memory.
//!
//! "Original" items are byte ranges copied from the mapped file; pretty and minified
//! items go through the streaming formatter of [`crate::copy`].

use std::io::Write;
use std::path::Path;

use crate::copy::{CopyStyle, write_styled};
use crate::diff::cursor::ChildCursor;
use crate::error::Error;
use crate::job::{CancelToken, Progress};
use crate::jsonpath::normalized_path;
use crate::nav::{CHECKPOINT_EVERY, Child, Container, Navigator, Span, ValueKind};
use crate::search::Match;

/// What is written for each match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// The value the match is in (for a match in a key: that member's value).
    Value,
    /// The innermost object containing the match (the value itself when it is an
    /// object); the matched value when there is no such object.
    Object,
    /// The element of the top-level array, or the JSON Lines record, holding the match;
    /// the matched value when the top level is an object or a scalar.
    Record,
}

/// How items are laid out in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layout {
    /// One JSON array: `[` items separated by commas `]`.
    Array,
    /// JSON Lines: one item per line. Items are never pretty here, and an "original"
    /// item that spans lines is written minified.
    Lines,
}

/// Whether a match is somewhere in the text or is a whole value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Found {
    /// A text search: the match can start anywhere (in a key, inside a string, …).
    Text,
    /// A JSONPath query: each match is exactly one value.
    Values,
}

/// Options of [`write_results`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct JsonOptions {
    /// What each match becomes.
    pub unit: Unit,
    /// Array or JSON Lines.
    pub layout: Layout,
    /// [`CopyStyle::Raw`] (as in the file), [`CopyStyle::Pretty`] or
    /// [`CopyStyle::Minified`]; `StringContents` counts as `Raw`.
    pub style: CopyStyle,
    /// Wrap each item as `{"path": "$['a'][0]", "value": …}` (RFC 9535 normalized path).
    pub with_path: bool,
}

impl JsonOptions {
    /// The defaults for the document of `nav`: [`default_unit`], a JSON array, original
    /// formatting, no paths.
    pub fn for_document(nav: &Navigator<'_>) -> Self {
        Self {
            unit: default_unit(nav),
            layout: Layout::Array,
            style: CopyStyle::Raw,
            with_path: false,
        }
    }
}

/// What [`write_results`] wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JsonSummary {
    /// Items written.
    pub items: u64,
    /// Matches read (several can give one item).
    pub matches: u64,
}

/// [`Unit::Record`] when the top level is an array or JSON Lines, else [`Unit::Value`].
///
/// # Example
/// ```
/// use braceray_core::export::json::{default_unit, Unit};
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"[{"a": 1}]"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// assert_eq!(default_unit(&Navigator::new(bytes, &index)), Unit::Record);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn default_unit(nav: &Navigator<'_>) -> Unit {
    match nav.root().map(|r| r.kind) {
        Some(ValueKind::Array | ValueKind::Records) => Unit::Record,
        _ => Unit::Value,
    }
}

/// Writes the items of `matches` (in file order, as a search or a JSONPath query gives
/// them) to `out`. `path` names the file in write errors; `progress` follows the match
/// offsets through the document.
///
/// # Errors
/// [`Error::Write`] / [`Error::DiskFull`], [`Error::Cancelled`].
///
/// # Example
/// ```
/// use braceray_core::export::json::{write_results, Found, JsonOptions, Layout, Unit};
/// use braceray_core::copy::CopyStyle;
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::search::Match;
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"[{"name": "Ann", "tag": "x"}, {"name": "Bob"}, {"name": "Annie"}]"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let nav = Navigator::new(bytes, &index);
/// // A text search for "Ann": two matches in records 0 and 2.
/// let at = |s: &str| bytes.windows(s.len()).position(|w| w == s.as_bytes()).unwrap() as u64;
/// let matches = [Match { offset: at("Ann\""), len: 3 }, Match { offset: at("Annie"), len: 3 }];
/// let opts = JsonOptions { unit: Unit::Record, layout: Layout::Lines, style: CopyStyle::Minified, with_path: true };
/// let mut out = Vec::new();
/// let sum = write_results(&nav, matches, Found::Text, &opts, &mut out, "o.json".as_ref(),
///                         &CancelToken::new(), &Progress::default())?;
/// assert_eq!(sum.items, 2);
/// assert_eq!(
///     String::from_utf8(out).unwrap(),
///     "{\"path\":\"$[0]\",\"value\":{\"name\":\"Ann\",\"tag\":\"x\"}}\n\
///      {\"path\":\"$[2]\",\"value\":{\"name\":\"Annie\"}}\n"
/// );
/// # Ok::<(), braceray_core::Error>(())
/// ```
#[allow(clippy::too_many_arguments)]
pub fn write_results(
    nav: &Navigator<'_>,
    matches: impl IntoIterator<Item = Match>,
    found: Found,
    options: &JsonOptions,
    out: &mut impl Write,
    path: &Path,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<JsonSummary, Error> {
    let bytes = nav.bytes();
    progress.reset(bytes.len() as u64);
    let mut w = ItemWriter {
        nav,
        options,
        out,
        path,
        cancel,
        buf: Vec::new(),
        items: 0,
    };
    w.raw(match (options.layout, options.style) {
        (Layout::Lines, _) => b"",
        _ => b"[",
    })?;
    let mut sum = JsonSummary::default();
    let mut last: Option<Span> = None;
    let mut records = RecordCursor::new(nav);
    let mut reported = 0u64;
    for m in matches {
        sum.matches += 1;
        if sum.matches.is_multiple_of(1024) {
            cancel.check()?;
        }
        if m.offset > reported {
            progress.add(m.offset.min(bytes.len() as u64) - reported);
            reported = m.offset.min(bytes.len() as u64);
        }
        // In file order: a match inside the last item gives that item or one inside it.
        if options.unit == Unit::Record && last.is_some_and(|l| l.contains(m.offset)) {
            continue;
        }
        let Some(span) = item_span(nav, &mut records, m, found, options.unit) else {
            continue;
        };
        if last.is_some_and(|l| l.start <= span.start && span.end <= l.end) {
            continue;
        }
        w.item(span)?;
        last = Some(span);
    }
    w.finish()?;
    progress.add(bytes.len() as u64 - reported);
    sum.items = w.items;
    Ok(sum)
}

/// The item of match `m` (see [`Unit`]).
fn item_span(
    nav: &Navigator<'_>,
    records: &mut Option<RecordCursor>,
    m: Match,
    found: Found,
    unit: Unit,
) -> Option<Span> {
    let offset = m.offset;
    match unit {
        Unit::Value => value_span(nav, m, found),
        Unit::Record => records
            .as_mut()
            .and_then(|r| r.record_at(nav, offset))
            .map(|c| c.value)
            .or_else(|| value_span(nav, m, found)),
        Unit::Object => {
            let loc = nav.node_at_offset(offset);
            let inner = loc
                .steps
                .iter()
                .rev()
                .find(|(_, c)| c.kind == ValueKind::Object && c.value.contains(offset));
            if let Some((_, c)) = inner {
                return Some(c.value);
            }
            let mut n = loc.node;
            while let Some(id) = n {
                let c = nav.container(id);
                if c.kind == crate::index::ContainerKind::Object {
                    return Some(Span {
                        start: c.start,
                        end: c.end + 1,
                    });
                }
                n = nav.parent(id);
            }
            value_span(nav, m, found)
        }
    }
}

/// The value holding match `m`.
fn value_span(nav: &Navigator<'_>, m: Match, found: Found) -> Option<Span> {
    if found == Found::Values {
        return Some(Span {
            start: m.offset,
            end: m.end(),
        });
    }
    let loc = nav.node_at_offset(m.offset);
    if let Some((_, c)) = loc.steps.last() {
        return Some(c.value);
    }
    if let Some(id) = loc.node {
        let c = nav.container(id);
        return Some(Span {
            start: c.start,
            end: c.end + 1,
        });
    }
    nav.root()
        .filter(|r| r.value.contains(m.offset))
        .map(|r| r.value)
}

/// The top-level element holding an offset, for offsets in increasing order: walks the
/// array's children forward once (jumping ahead by checkpoint when the next offset is
/// far), instead of a walk from the nearest checkpoint for every match.
struct RecordCursor {
    c: Container,
    /// Offsets of every [`CHECKPOINT_EVERY`]-th child (empty for JSON Lines).
    starts: Vec<usize>,
    cursor: ChildCursor,
    /// The child read last.
    current: Option<Child>,
}

impl RecordCursor {
    /// `None` when the top level isn't an array or JSON Lines.
    fn new(nav: &Navigator<'_>) -> Option<Self> {
        let root = nav.root()?;
        if !matches!(root.kind, ValueKind::Array | ValueKind::Records) {
            return None;
        }
        let c = nav.container_of(&root)?;
        let starts = if c.records {
            Vec::new()
        } else {
            nav.checkpoints(&c).starts.clone()
        };
        Some(Self {
            c,
            starts,
            cursor: ChildCursor::new(c),
            current: None,
        })
    }

    fn record_at(&mut self, nav: &Navigator<'_>, offset: u64) -> Option<Child> {
        if self.c.records {
            // The record table answers directly.
            return nav.child_containing(&self.c, offset).map(|(_, c)| c);
        }
        if offset <= self.c.start || offset >= self.c.end {
            return None;
        }
        let k = self
            .starts
            .partition_point(|&s| s as u64 <= offset)
            .checked_sub(1)?;
        let jump = k as u64 * CHECKPOINT_EVERY;
        let behind = self.current.is_none_or(|c| offset < first_byte(&c));
        if behind || jump > self.cursor.index() {
            self.cursor = ChildCursor::at(self.c, self.starts[k], jump);
            self.current = None;
        }
        loop {
            if let Some(c) = self.current
                && offset < c.value.end
            {
                return (offset >= first_byte(&c)).then_some(c);
            }
            self.current = Some(self.cursor.next(nav)?.child);
        }
    }
}

/// Where a child starts: its key, or its value in an array.
fn first_byte(c: &Child) -> u64 {
    c.key.map_or(c.value.start, |k| k.start)
}

struct ItemWriter<'a, 'n, W: Write> {
    nav: &'a Navigator<'n>,
    options: &'a JsonOptions,
    out: &'a mut W,
    path: &'a Path,
    cancel: &'a CancelToken,
    buf: Vec<u8>,
    items: u64,
}

impl<W: Write> ItemWriter<'_, '_, W> {
    fn raw(&mut self, s: &[u8]) -> Result<(), Error> {
        self.out
            .write_all(s)
            .map_err(|e| Error::write(self.path, e))
    }

    /// The style an item is written in.
    fn style(&self, src: &[u8]) -> CopyStyle {
        match (self.options.layout, self.options.style) {
            (_, CopyStyle::StringContents) | (Layout::Array, CopyStyle::Raw) => CopyStyle::Raw,
            (Layout::Array, style) => style,
            (Layout::Lines, CopyStyle::Pretty { .. } | CopyStyle::Minified) => CopyStyle::Minified,
            (Layout::Lines, _) if memchr::memchr2(b'\n', b'\r', src).is_some() => {
                CopyStyle::Minified
            }
            (Layout::Lines, _) => CopyStyle::Raw,
        }
    }

    fn item(&mut self, span: Span) -> Result<(), Error> {
        let src = span.slice(self.nav.bytes());
        let style = self.style(src);
        let pretty = match style {
            CopyStyle::Pretty { indent } => Some(usize::from(indent)),
            _ => None,
        };
        // Separator and indentation of the item inside the array.
        match self.options.layout {
            Layout::Array => {
                let sep: &[u8] = match (self.items, pretty, style) {
                    (0, _, CopyStyle::Minified) => b"",
                    (_, _, CopyStyle::Minified) => b",",
                    (0, _, _) => b"\n",
                    _ => b",\n",
                };
                self.raw(sep)?;
                if let Some(w) = pretty {
                    self.indent(w)?;
                }
            }
            Layout::Lines => {}
        }
        if self.options.with_path {
            let loc = self.nav.node_at_offset(span.start);
            let p = normalized_path(self.nav.bytes(), &self.nav.path_of(&loc));
            let quoted = serde_json::to_string(&p).unwrap_or_else(|_| "\"$\"".to_owned());
            match pretty {
                Some(w) => {
                    self.raw(b"{\n")?;
                    self.indent(2 * w)?;
                    self.raw(b"\"path\": ")?;
                    self.raw(quoted.as_bytes())?;
                    self.raw(b",\n")?;
                    self.indent(2 * w)?;
                    self.raw(b"\"value\": ")?;
                    self.value(src, style, 2)?;
                    self.raw(b"\n")?;
                    self.indent(w)?;
                    self.raw(b"}")?;
                }
                None if style == CopyStyle::Minified => {
                    self.raw(b"{\"path\":")?;
                    self.raw(quoted.as_bytes())?;
                    self.raw(b",\"value\":")?;
                    self.value(src, style, 0)?;
                    self.raw(b"}")?;
                }
                None => {
                    self.raw(b"{\"path\": ")?;
                    self.raw(quoted.as_bytes())?;
                    self.raw(b", \"value\": ")?;
                    self.value(src, style, 0)?;
                    self.raw(b"}")?;
                }
            }
        } else {
            self.value(src, style, 1)?;
        }
        if self.options.layout == Layout::Lines {
            self.raw(b"\n")?;
        }
        self.items += 1;
        Ok(())
    }

    fn value(&mut self, src: &[u8], style: CopyStyle, depth: usize) -> Result<(), Error> {
        write_styled(
            src,
            style,
            depth,
            &mut self.out,
            &mut self.buf,
            self.path,
            self.cancel,
        )
    }

    fn indent(&mut self, n: usize) -> Result<(), Error> {
        const SPACES: [u8; 64] = [b' '; 64];
        self.raw(&SPACES[..n.min(SPACES.len())])
    }

    fn finish(&mut self) -> Result<(), Error> {
        match self.options.layout {
            Layout::Lines => Ok(()),
            Layout::Array if self.options.style == CopyStyle::Minified || self.items == 0 => {
                self.raw(b"]\n")
            }
            Layout::Array => self.raw(b"\n]\n"),
        }
    }
}

#[cfg(test)]
#[path = "json_tests.rs"]
mod tests;
