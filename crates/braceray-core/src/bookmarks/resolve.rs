//! Finding bookmarks in a document: by byte offset (same file) or by JSONPath (the file
//! changed), and describing a new bookmark (path, default label, line).

use super::Bookmark;
use crate::error::Error;
use crate::index::Index;
use crate::job::CancelToken;
use crate::jsonpath::{JsonPath, resolve_paths};
use crate::nav::{Navigator, PathSegment, Span};
use crate::path::{decode_key, jsonpath};

/// Longest default label, in characters.
const DEFAULT_LABEL_CHARS: usize = 80;

/// Where a bookmark is in the open document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolved {
    /// The value's bytes.
    pub value: Span,
    /// 1-based line of its first byte.
    pub line: u64,
}

/// A new bookmark's details, from [`describe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Described {
    /// JSONPath of the value.
    pub jsonpath: String,
    /// Default label: the last path segment (`id`, `[3]`, `$` for the root).
    pub label: String,
    /// Where it is.
    pub at: Resolved,
}

/// The value starting exactly at `offset`, if there is one.
fn value_at(nav: &Navigator<'_>, offset: u64) -> Option<Span> {
    let loc = nav.node_at_offset(offset);
    if let Some((_, child)) = loc.steps.last() {
        return (child.value.start == offset).then_some(child.value);
    }
    let node = loc.node?;
    let c = nav.container(node);
    (c.start == offset).then_some(Span {
        start: c.start,
        end: c.end.saturating_add(1).min(nav.bytes().len() as u64),
    })
}

/// Finds `bookmarks` in a document.
///
/// With `same_file` (the identity matches the stored one), a bookmark is where its byte
/// offset says, if a value starts there; otherwise, and always for files that changed, it
/// is found again by its JSONPath. `None` = not found. Results are in input order.
///
/// # Errors
/// [`Error::Cancelled`] when `cancel` fires.
///
/// # Example
/// ```
/// use braceray_core::bookmarks::{Bookmark, resolve};
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::{CancelToken, Progress};
///
/// // Saved for `{"a": [1, 2]}`; the file was regenerated with a new member first.
/// let old = Bookmark::new("[1]", "$.a[1]", 10);
/// let bytes = br#"{"new": 0, "a": [1, 2]}"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let found = resolve(bytes, &index, &[old], false, &CancelToken::new())?;
/// let at = found[0].unwrap();
/// assert_eq!(at.value.slice(bytes), b"2");
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn resolve(
    bytes: &[u8],
    index: &Index,
    bookmarks: &[Bookmark],
    same_file: bool,
    cancel: &CancelToken,
) -> Result<Vec<Option<Resolved>>, Error> {
    let nav = Navigator::new(bytes, index);
    let mut found: Vec<Option<Span>> = vec![None; bookmarks.len()];
    let mut by_path = Vec::new();
    let mut queries = Vec::new();
    for (i, b) in bookmarks.iter().enumerate() {
        if i % 256 == 0 {
            cancel.check()?;
        }
        if same_file && !b.not_found {
            found[i] = value_at(&nav, b.byte_offset);
        }
        if found[i].is_none()
            && let Ok(q) = JsonPath::parse(&b.jsonpath)
        {
            by_path.push(i);
            queries.push(q);
        }
    }
    let resolved = resolve_paths(bytes, index, &queries, cancel)?;
    for (i, child) in by_path.into_iter().zip(resolved) {
        found[i] = child.map(|c| c.value);
    }
    let mut out = Vec::with_capacity(found.len());
    for (i, span) in found.into_iter().enumerate() {
        if i % 256 == 0 {
            cancel.check()?;
        }
        out.push(span.map(|value| Resolved {
            value,
            line: nav.line_col(value.start).0,
        }));
    }
    Ok(out)
}

/// The details of a new bookmark on the value starting at `offset`, or `None` if no
/// value starts there.
///
/// # Example
/// ```
/// use braceray_core::bookmarks::describe;
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = b"{\n  \"users\": [{\"e-mail\": \"x@y\"}]\n}";
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let offset = bytes.windows(5).position(|w| w == b"\"x@y\"").unwrap() as u64;
/// let d = describe(bytes, &index, offset).unwrap();
/// assert_eq!(d.jsonpath, "$.users[0]['e-mail']");
/// assert_eq!(d.label, "e-mail");
/// assert_eq!(d.at.line, 2);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn describe(bytes: &[u8], index: &Index, offset: u64) -> Option<Described> {
    let nav = Navigator::new(bytes, index);
    let value = match nav.root() {
        Some(root) if root.value.start == offset => root.value,
        _ => value_at(&nav, offset)?,
    };
    let path = nav.path_of(&nav.node_at_offset(offset));
    Some(Described {
        jsonpath: jsonpath(bytes, &path),
        label: default_label(bytes, &path),
        at: Resolved {
            value,
            line: nav.line_col(offset).0,
        },
    })
}

/// The last segment of `path`: a decoded key (cut to 80 characters), `[i]`, or `$`.
pub fn default_label(bytes: &[u8], path: &[PathSegment]) -> String {
    match path.last() {
        None => "$".to_owned(),
        Some(PathSegment::Index(i)) => format!("[{i}]"),
        Some(PathSegment::Key(k)) => {
            let key = decode_key(k.slice(bytes));
            match key.char_indices().nth(DEFAULT_LABEL_CHARS) {
                Some((i, _)) => format!("{}…", &key[..i]),
                None if key.is_empty() => "\"\"".to_owned(),
                None => key,
            }
        }
    }
}
