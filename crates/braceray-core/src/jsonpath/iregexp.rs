//! I-Regexp (RFC 9485), the pattern language of `match()` and `search()`, translated to
//! the `regex` crate.
//!
//! Differences handled: `.` matches any character except `\n` and `\r`; `^` and `$`
//! anchor at the start / end of the string (as the compliance suite expects); inside a class, `[`, `&`, `~` are literal (the `regex` crate
//! reads them as nesting / set operations). Escapes other than RFC 9485's single-character
//! escapes and `\p{…}` / `\P{…}` (such as `\d`, `\w`, `\b`) are rejected, as are anchors
//! and groups the RFC doesn't have.

use regex::{Regex, RegexBuilder};

/// Compiled size limit (patterns come from the query, so they are small).
const SIZE_LIMIT: usize = 1 << 20;

/// Compiles `pattern` for `match()` (`full`: the whole string must match) or `search()`.
/// `None` if it isn't a valid I-Regexp (the function is then false).
pub(crate) fn compile(pattern: &str, full: bool) -> Option<Regex> {
    let body = translate(pattern)?;
    let text = if full {
        format!(r"\A(?:{body})\z")
    } else {
        body
    };
    RegexBuilder::new(&text)
        .size_limit(SIZE_LIMIT)
        .dfa_size_limit(SIZE_LIMIT)
        .build()
        .ok()
}

/// The `regex` crate form of an I-Regexp, or `None` if it isn't valid.
fn translate(pattern: &str) -> Option<String> {
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut chars = pattern.chars().peekable();
    let mut in_class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let e = chars.next()?;
                match e {
                    'p' | 'P' => {
                        out.push('\\');
                        out.push(e);
                        if chars.next()? != '{' {
                            return None;
                        }
                        out.push('{');
                        loop {
                            let n = chars.next()?;
                            out.push(n);
                            if n == '}' {
                                break;
                            }
                            if !n.is_ascii_alphanumeric() {
                                return None;
                            }
                        }
                    }
                    'n' | 'r' | 't' | '(' | ')' | '*' | '+' | '-' | '.' | '?' | '[' | '\\'
                    | ']' | '^' | '{' | '|' | '}' => {
                        out.push('\\');
                        out.push(e);
                    }
                    _ => return None,
                }
            }
            '[' if !in_class => {
                in_class = true;
                out.push('[');
                if chars.peek() == Some(&'^') {
                    chars.next();
                    out.push('^');
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            '[' | '&' | '~' if in_class => {
                out.push('\\');
                out.push(c);
            }
            '.' if !in_class => out.push_str(r"[^\n\r]"),
            _ => out.push(c),
        }
    }
    (!in_class).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_skips_line_breaks() {
        let re = compile("a.c", true).unwrap();
        assert!(re.is_match("abc"));
        assert!(re.is_match("a\u{2028}c"));
        assert!(!re.is_match("a\nc"));
        assert!(!re.is_match("a\rc"));
        assert!(!re.is_match("xabc"), "match() is anchored");
        assert!(compile("a.c", false).unwrap().is_match("xxabcxx"));
    }

    #[test]
    fn caret_and_dollar_anchor_the_string() {
        assert!(compile("^ab.*", true).unwrap().is_match("abc"));
        let re = compile("b$", false).unwrap();
        assert!(re.is_match("ab"));
        assert!(!re.is_match("b\nc"), "no multi-line mode");
    }

    #[test]
    fn classes_and_properties() {
        assert!(compile("[a-c]+", true).unwrap().is_match("abcab"));
        assert!(compile("[^a]", true).unwrap().is_match("b"));
        assert!(compile(r"\p{Lu}+", true).unwrap().is_match("ÀB"));
        assert!(compile("[&~]", true).unwrap().is_match("~"));
        assert!(compile(r"[\]]", true).unwrap().is_match("]"));
    }

    #[test]
    fn invalid_patterns() {
        for p in ["(", "[a", r"\d", r"\w", "a{2", r"\p{L", "\\"] {
            assert!(compile(p, true).is_none(), "{p}");
        }
    }
}
