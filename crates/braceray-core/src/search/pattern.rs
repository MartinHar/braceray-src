//! Regex queries (step 13): compiling with memory limits, readable error messages and
//! the match rules that keep chunked search exact.
//!
//! **Rules.** `^` and `$` match at line starts and ends (multi-line mode). A match never
//! contains a line break and is at most [`MAX_REGEX_MATCH`] bytes: a longer match is cut
//! at its first `\n` and at that length. Patterns that can match empty text (`a*`, `x?`,
//! `^`) are rejected: an empty match has nothing to show or jump to, and finding one at
//! every byte would make the search crawl.

use regex::bytes::{Regex, RegexBuilder};
use regex_syntax::ParserBuilder;

use crate::error::Error;

/// Longest regex match in bytes. Chunks look this far past their end, so every match that
/// starts in a chunk is found there.
pub const MAX_REGEX_MATCH: usize = 64 << 10;

/// Memory limit of the compiled program and of the lazy DFA cache, each.
const SIZE_LIMIT: usize = 50 << 20;

/// Compiles a regex query. Whole word wraps the pattern in `\b(?:…)\b`.
///
/// Errors: [`Error::Regex`] with a short message such as "Unclosed group at position 1".
pub(crate) fn compile(text: &str, case_sensitive: bool, whole_word: bool) -> Result<Regex, Error> {
    check_syntax(text, case_sensitive)?;
    let pattern = if whole_word {
        format!(r"\b(?:{text})\b")
    } else {
        text.to_owned()
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!case_sensitive)
        .multi_line(true)
        .unicode(true)
        .size_limit(SIZE_LIMIT)
        .dfa_size_limit(SIZE_LIMIT)
        .build()
        .map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => regex_error(format!(
                "The pattern is too complex (it would need more than {} MB)",
                SIZE_LIMIT >> 20
            )),
            other => regex_error(capitalize(&other.to_string())),
        })
}

/// Parses `text` on its own (so positions refer to what the user typed) and rejects
/// patterns that can match empty text.
fn check_syntax(text: &str, case_sensitive: bool) -> Result<(), Error> {
    let hir = ParserBuilder::new()
        .case_insensitive(!case_sensitive)
        .multi_line(true)
        .unicode(true)
        .utf8(false)
        .build()
        .parse(text)
        .map_err(|e| {
            let (kind, span) = match &e {
                regex_syntax::Error::Parse(e) => (e.kind().to_string(), *e.span()),
                regex_syntax::Error::Translate(e) => (e.kind().to_string(), *e.span()),
                _ => (
                    e.to_string(),
                    regex_syntax::ast::Span::splat(regex_syntax::ast::Position::new(0, 1, 1)),
                ),
            };
            let at = span.start;
            if text.contains('\n') {
                regex_error(format!(
                    "{} at line {}, position {}",
                    capitalize(&kind),
                    at.line,
                    at.column
                ))
            } else {
                regex_error(format!("{} at position {}", capitalize(&kind), at.column))
            }
        })?;
    if hir.properties().minimum_len() == Some(0) {
        return Err(regex_error(
            "The pattern can match empty text (like a* or x?); make it match at least one \
             character"
                .to_owned(),
        ));
    }
    Ok(())
}

fn regex_error(message: String) -> Error {
    Error::Regex { message }
}

/// `"unclosed group"` → `"Unclosed group"`.
fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The leftmost regex match `(start, end)` with `start >= from` in `hay[..end_limit]`,
/// after the cutting rules (line break, [`MAX_REGEX_MATCH`]). A match that is cut to
/// nothing (it starts with `\n`) is skipped.
pub(crate) fn find(
    re: &Regex,
    hay: &[u8],
    from: usize,
    end_limit: usize,
) -> Option<(usize, usize)> {
    let hay = &hay[..end_limit];
    let mut pos = from;
    while pos <= hay.len() {
        let m = re.find_at(hay, pos)?;
        let s = m.start();
        let mut e = m.end().min(s + MAX_REGEX_MATCH);
        if let Some(nl) = memchr::memchr(b'\n', &hay[s..e]) {
            e = s + nl;
        }
        if e > s {
            return Some((s, e));
        }
        pos = s + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(text: &str) -> String {
        match compile(text, false, false) {
            Err(Error::Regex { message }) => message,
            other => panic!("expected an error for {text:?}, got {other:?}"),
        }
    }

    fn all(re: &Regex, hay: &[u8]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut pos = 0;
        while let Some((s, e)) = find(re, hay, pos, hay.len()) {
            out.push((s, e));
            pos = e;
        }
        out
    }

    #[test]
    fn readable_errors() {
        assert_eq!(err("(abc"), "Unclosed group at position 1");
        assert_eq!(err("ab[c"), "Unclosed character class at position 3");
        assert!(err("a{2,1}").starts_with("Invalid repetition count range"));
        assert!(err("a{2,1}").ends_with("at position 2"));
        assert!(err("abc)").starts_with("Unopened group at position 4"));
        assert!(
            err("a\n(b").contains("at line 2, position 1"),
            "{}",
            err("a\n(b")
        );
        assert!(err("a*").contains("empty text"));
        assert!(err("^").contains("empty text"));
        assert!(err("(x|)").contains("empty text"));
    }

    #[test]
    fn size_limit_gives_a_message() {
        // Large counted repetition of a Unicode class: far beyond 50 MB of program.
        let msg = err(r"\w{1000}\w{1000}\w{1000}");
        assert!(msg.contains("too complex"), "{msg}");
    }

    #[test]
    fn multi_line_anchors_and_case() {
        let re = compile(r"^ab$", false, false).unwrap();
        assert_eq!(all(&re, b"ab\nAB\nabc"), [(0, 2), (3, 5)]);
        let re = compile("ab", true, false).unwrap();
        assert_eq!(all(&re, b"ab AB"), [(0, 2)]);
        let re = compile("ёлка", false, false).unwrap();
        assert_eq!(all(&re, "ЁЛКА".as_bytes()).len(), 1);
    }

    #[test]
    fn whole_word_wraps_in_word_boundaries() {
        let re = compile(r"id|uuid", true, true).unwrap();
        assert_eq!(all(&re, b"id idx uuid xid"), [(0, 2), (7, 11)]);
    }

    #[test]
    fn matches_stop_at_line_breaks() {
        let re = compile(r"a[\s\S]+", true, false).unwrap();
        assert_eq!(all(&re, b"xab\ncd\naz"), [(1, 3), (7, 9)]);
        // A match that starts with the line break is skipped; the next one is found.
        let re = compile(r"\s+", true, false).unwrap();
        assert_eq!(all(&re, b"a,\n  b"), [(3, 5)]);
    }

    #[test]
    fn long_matches_are_cut() {
        let hay = vec![b'a'; MAX_REGEX_MATCH * 2 + 10];
        let re = compile("a+", true, false).unwrap();
        let m = all(&re, &hay);
        assert_eq!(m[0], (0, MAX_REGEX_MATCH));
        assert_eq!(m[1], (MAX_REGEX_MATCH, 2 * MAX_REGEX_MATCH));
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn catastrophic_pattern_is_linear() {
        let re = compile("(a+)+$", true, false).unwrap();
        let mut hay = vec![b'a'; 1 << 20];
        hay.push(b'b');
        let t = std::time::Instant::now();
        assert_eq!(find(&re, &hay, 0, hay.len()), None);
        assert!(t.elapsed().as_millis() < 1000, "{:?}", t.elapsed());
    }
}
