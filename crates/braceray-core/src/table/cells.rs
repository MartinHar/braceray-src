//! Cell text for display.

use crate::nav::{Child, ValueKind};
use crate::path::{decode_escapes, strip_quotes};

/// Text of a cell, cut to a byte budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellText {
    /// The text: a string with escapes decoded, other values as written (containers with
    /// whitespace runs folded to one space).
    pub text: String,
    /// The value was longer than the budget.
    pub truncated: bool,
}

/// Display text of `child`'s value: at most about `max_bytes` bytes of the file are
/// read, so a 200 MB string costs the same as a short one. Strings are decoded (lossy
/// UTF-8, without quotes); a cut never splits an escape or a character.
///
/// # Example
/// ```
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::table::cell_text;
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"["caf\u00e9", {"a":
///   [1, 2]}]"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let nav = Navigator::new(bytes, &index);
/// let items = nav.children(&nav.root_container().unwrap(), 0..2);
/// assert_eq!(cell_text(bytes, &items[0], 100).text, "café");
/// assert_eq!(cell_text(bytes, &items[1], 100).text, r#"{"a": [1, 2]}"#);
/// let cut = cell_text(bytes, &items[0], 4);
/// assert_eq!((cut.text.as_str(), cut.truncated), ("caf", true));
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn cell_text(bytes: &[u8], child: &Child, max_bytes: usize) -> CellText {
    let raw = child.value.slice(bytes);
    match child.kind {
        ValueKind::String => {
            let body = strip_quotes(raw);
            let truncated = body.len() > max_bytes;
            let mut part = &body[..body.len().min(max_bytes)];
            if truncated {
                part = cut_before_partial_escape(part);
            }
            let mut out = Vec::with_capacity(part.len());
            // The no-op check never fails.
            let _ = decode_escapes(part, &mut out, |_| Ok(()));
            CellText {
                text: lossy_cut(&out, truncated),
                truncated,
            }
        }
        ValueKind::Object | ValueKind::Array | ValueKind::Records => {
            let truncated = raw.len() > max_bytes;
            let part = &raw[..raw.len().min(max_bytes)];
            let mut out = Vec::with_capacity(part.len());
            let mut space = false;
            for &b in part {
                if matches!(b, b' ' | b'\n' | b'\r' | b'\t') {
                    space = true;
                } else {
                    if space && !out.is_empty() {
                        out.push(b' ');
                    }
                    space = false;
                    out.push(b);
                }
            }
            CellText {
                text: lossy_cut(&out, truncated),
                truncated,
            }
        }
        _ => {
            let truncated = raw.len() > max_bytes;
            CellText {
                text: String::from_utf8_lossy(&raw[..raw.len().min(max_bytes)]).into_owned(),
                truncated,
            }
        }
    }
}

/// `part` without a trailing, incomplete escape (`\`, `\u12`, the first half of a
/// surrogate pair).
fn cut_before_partial_escape(part: &[u8]) -> &[u8] {
    let tail_from = part.len().saturating_sub(12);
    let mut i = tail_from;
    let mut cut = part.len();
    // Walk escapes in the tail from a point that is not inside one: back up over the
    // backslash run before `tail_from` so pairs (`\\`) stay aligned.
    while i > 0 && part[i - 1] == b'\\' {
        i -= 1;
    }
    while i < part.len() {
        if part[i] != b'\\' {
            i += 1;
            continue;
        }
        let len = match part.get(i + 1) {
            None => 2,
            Some(b'u') => {
                // A high surrogate (`\uD800`–`\uDBFF`) needs its low half too.
                let pair = part.get(i + 2..i + 4).is_some_and(|h| {
                    h[0] | 0x20 == b'd' && matches!(h[1] | 0x20, b'8' | b'9' | b'a' | b'b')
                });
                if pair { 12 } else { 6 }
            }
            Some(_) => 2,
        };
        if i + len > part.len() {
            cut = i;
            break;
        }
        i += len;
    }
    &part[..cut]
}

/// Lossy UTF-8; when `cut`, an incomplete character at the end is dropped.
fn lossy_cut(bytes: &[u8], cut: bool) -> String {
    if cut
        && let Err(e) = std::str::from_utf8(bytes)
        && e.error_len().is_none()
    {
        return String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned();
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_escapes_are_cut() {
        assert_eq!(cut_before_partial_escape(br"ab\"), b"ab");
        assert_eq!(cut_before_partial_escape(br"ab\u00"), b"ab");
        assert_eq!(cut_before_partial_escape(br"ab\u00e9"), br"ab\u00e9");
        assert_eq!(cut_before_partial_escape(br"ab\ud83d"), b"ab");
        assert_eq!(
            cut_before_partial_escape(br"ab\ud83d\ude00"),
            br"ab\ud83d\ude00"
        );
        assert_eq!(cut_before_partial_escape(br"ab\\"), br"ab\\");
        assert_eq!(
            cut_before_partial_escape(br"\\\\\\\\\\\\\\\\x\"),
            br"\\\\\\\\\\\\\\\\x"
        );
    }

    #[test]
    fn incomplete_characters_are_dropped() {
        let s = "aé".as_bytes();
        assert_eq!(lossy_cut(&s[..2], true), "a");
        assert_eq!(lossy_cut(&s[..2], false), "a\u{FFFD}");
    }
}
