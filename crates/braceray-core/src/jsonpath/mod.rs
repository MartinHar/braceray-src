//! JSONPath queries (RFC 9535) over the document and its index, without a DOM.
//!
//! Supported: `$`, `.name` / `['name']` / `["name"]`, `*`, indices (negative too),
//! slices, unions, descendants (`..`), filters (`?` with `== != < <= > >=`, `&&`, `||`,
//! `!`, parentheses, existence tests, literals) and the functions `length`, `count`,
//! `match`, `search` and `value`, with the RFC's type rules.
//!
//! **Results** are the selected values in **document order, each at most once** (the RFC
//! nodelist can list a value twice, as in `$[0,0]`, or in another order; a viewer shows
//! each match once, where it is in the file). Filters inside a query follow the RFC
//! exactly (so `count(@[0,0])` is 2).
//!
//! **Limits:** numbers compare as `f64` (integers beyond 2^53 lose precision); the
//! top-level query has at most 63 segments; filters nest at most 64 levels.

mod ast;
mod eval;
mod iregexp;
mod job;
mod parser;

pub use job::start_query;

use std::fmt;
use std::str::FromStr;

use crate::error::Error;
use crate::index::Index;
use crate::job::CancelToken;
use crate::nav::{Child, Navigator, PathSegment};
use crate::path::decode_key;

/// A parsed JSONPath query.
///
/// # Example
/// ```
/// use braceray_core::jsonpath::JsonPath;
///
/// let q = JsonPath::parse("$.store.book[?@.price < 10].title")?;
/// assert_eq!(q.as_str(), "$.store.book[?@.price < 10].title");
///
/// let err = JsonPath::parse("$.a[1").unwrap_err();
/// assert_eq!(err.to_string(), "Expected ',' or ']', found the end of the query (at position 6)");
/// # Ok::<(), braceray_core::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct JsonPath {
    text: String,
    query: ast::Query,
}

impl JsonPath {
    /// Parses `text`. Errors: [`Error::JsonPath`] with a message and the character
    /// position of the problem. Surrounding whitespace is an error (trim first).
    pub fn parse(text: &str) -> Result<JsonPath, Error> {
        Ok(JsonPath {
            text: text.to_owned(),
            query: parser::parse(text)?,
        })
    }

    /// The query text.
    pub fn as_str(&self) -> &str {
        &self.text
    }
}

impl FromStr for JsonPath {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Error> {
        JsonPath::parse(s)
    }
}

impl fmt::Display for JsonPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// Runs `query` over the whole document on the calling thread and returns the selected
/// values in document order (each once). For tools and tests; the app uses
/// [`start_query`].
///
/// # Errors
/// [`Error::Cancelled`] when `cancel` fires.
///
/// # Example
/// ```
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::jsonpath::{select, JsonPath};
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"{"items": [{"price": 5}, {"price": 12}, {"price": 30}]}"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let q = JsonPath::parse("$.items[?@.price > 10].price")?;
/// let found = select(bytes, &index, &q, &CancelToken::new())?;
/// let texts: Vec<&[u8]> = found.iter().map(|c| c.value.slice(bytes)).collect();
/// assert_eq!(texts, [&b"12"[..], b"30"]);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn select(
    bytes: &[u8],
    index: &Index,
    query: &JsonPath,
    cancel: &CancelToken,
) -> Result<Vec<Child>, Error> {
    let ctx = eval::Ctx::new(Navigator::new(bytes, index), cancel);
    let mut out = Vec::new();
    ctx.walk(&query.query, eval::Unit::all(), &mut |c| out.push(c))?;
    Ok(out)
}

/// Resolves many queries against one document: for each, the first value it selects (in
/// document order), or `None`. Singular queries (`$.a[3]['b c']`, what bookmarks store)
/// are followed directly, reading only the children up to each step's target, so this is
/// fast even on huge files; other queries walk the document.
///
/// JSON Lines: `$` is the records array here (`$[12].user` is the `user` of record 12),
/// the address [`Navigator::path_of`] gives; only singular queries resolve.
///
/// # Errors
/// [`Error::Cancelled`] when `cancel` fires.
///
/// # Example
/// ```
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::jsonpath::{resolve_paths, JsonPath};
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"{"a": [10, {"b c": true}], "d": null}"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let queries = ["$.a[1]['b c']", "$.d", "$.nope", "$..b"].map(|q| JsonPath::parse(q).unwrap());
/// let found = resolve_paths(bytes, &index, &queries, &CancelToken::new())?;
/// let texts: Vec<Option<&[u8]>> = found.iter().map(|c| c.map(|c| c.value.slice(bytes))).collect();
/// assert_eq!(texts, [Some(&b"true"[..]), Some(b"null"), None, None]);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn resolve_paths(
    bytes: &[u8],
    index: &Index,
    queries: &[JsonPath],
    cancel: &CancelToken,
) -> Result<Vec<Option<Child>>, Error> {
    let ctx = eval::Ctx::new(Navigator::new(bytes, index), cancel);
    let mut out = Vec::with_capacity(queries.len());
    for q in queries {
        cancel.check()?;
        out.push(ctx.first_in_document(&q.query)?);
    }
    Ok(out)
}

/// The RFC 9535 normalized path of `path`: `$`, then `['name']` or `[index]` per step.
///
/// # Example
/// ```
/// use braceray_core::jsonpath::normalized_path;
/// use braceray_core::nav::{PathSegment, Span};
///
/// let bytes = br#"{"it's": [1]}"#;
/// let path = [PathSegment::Key(Span { start: 1, end: 7 }), PathSegment::Index(0)];
/// assert_eq!(normalized_path(bytes, &path), r"$['it\'s'][0]");
/// ```
pub fn normalized_path(bytes: &[u8], path: &[PathSegment]) -> String {
    use fmt::Write as _;
    let mut out = String::from("$");
    for seg in path {
        match seg {
            PathSegment::Index(i) => {
                let _ = write!(out, "[{i}]");
            }
            PathSegment::Key(span) => {
                out.push_str("['");
                for c in decode_key(span.slice(bytes)).chars() {
                    match c {
                        '\u{8}' => out.push_str("\\b"),
                        '\u{c}' => out.push_str("\\f"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        '\t' => out.push_str("\\t"),
                        '\'' => out.push_str("\\'"),
                        '\\' => out.push_str("\\\\"),
                        c if (c as u32) < 0x20 => {
                            let _ = write!(out, "\\u{:04x}", c as u32);
                        }
                        c => out.push(c),
                    }
                }
                out.push_str("']");
            }
        }
    }
    out
}
