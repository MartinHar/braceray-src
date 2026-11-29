//! Recursive-descent parser for RFC 9535 JSONPath. Recursion is over the **query text**
//! (tiny), and nesting is limited to [`MAX_NESTING`], so a hostile query can't overflow
//! the stack.

mod filter;

use super::ast::{Lit, Name, Query, Segment, Selector, Slice};
use crate::error::Error;

/// Deepest nesting of filters, parentheses and function calls.
pub(crate) const MAX_NESTING: usize = 64;

/// Most segments in the top-level query (the evaluator keeps one bit per segment).
pub(crate) const MAX_SEGMENTS: usize = 63;

/// Largest index magnitude (RFC 9535 I-JSON range: ±(2^53 − 1)).
const MAX_INT: i64 = (1 << 53) - 1;

/// A syntax error at a byte offset of the query.
#[derive(Debug)]
pub(crate) struct Fail {
    pub message: String,
    pub at: usize,
}

type PResult<T> = Result<T, Fail>;

/// Parses a whole query (`$…`). Whitespace around the query is an error here, as in the
/// RFC; the app trims the input first.
pub(crate) fn parse(text: &str) -> Result<Query, Error> {
    let mut p = Parser {
        s: text,
        b: text.as_bytes(),
        i: 0,
        depth: 0,
    };
    p.query_top().map_err(|f| {
        let at = f.at.min(text.len());
        // `at` is always on a char boundary; count the characters before it.
        let position = text
            .get(..at)
            .map_or(text.chars().count(), |s| s.chars().count());
        Error::JsonPath {
            message: f.message,
            position,
        }
    })
}

pub(super) struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    depth: usize,
}

impl Parser<'_> {
    fn fail<T>(&self, message: impl Into<String>) -> PResult<T> {
        Err(Fail {
            message: message.into(),
            at: self.i,
        })
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn peek_at(&self, k: usize) -> Option<u8> {
        self.b.get(self.i + k).copied()
    }

    fn next_char(&self) -> Option<char> {
        self.s.get(self.i..)?.chars().next()
    }

    /// Describes what is at the cursor, for messages.
    fn found(&self) -> String {
        match self.next_char() {
            None => "the end of the query".to_owned(),
            Some(' ') => "a space".to_owned(),
            Some('\n' | '\r' | '\t') => "a line break or tab".to_owned(),
            Some(c) => format!("'{c}'"),
        }
    }

    fn expected<T>(&self, what: &str) -> PResult<T> {
        self.fail(format!("Expected {what}, found {}", self.found()))
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: u8, what: &str) -> PResult<()> {
        if self.eat(c) {
            Ok(())
        } else {
            self.expected(what)
        }
    }

    /// RFC "S": optional blanks (space, tab, LF, CR).
    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn enter(&mut self) -> PResult<()> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return self.fail(format!(
                "The query is nested too deeply (more than {MAX_NESTING} levels)"
            ));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    fn query_top(&mut self) -> PResult<Query> {
        if self.peek() != Some(b'$') {
            return if self.s.trim_start() != self.s {
                self.fail("Remove the space before '$'")
            } else {
                self.expected("'$' at the start of the query")
            };
        }
        self.i += 1;
        let segments = self.segments()?;
        if self.i < self.b.len() {
            let save = self.i;
            self.ws();
            if self.i == self.b.len() {
                self.i = save;
                return self.fail("Remove the space at the end of the query");
            }
            self.i = save;
            return self.expected("'.', '..' or '[' to start a segment");
        }
        if segments.len() > MAX_SEGMENTS {
            return Err(Fail {
                message: format!("Too many segments (at most {MAX_SEGMENTS})"),
                at: 0,
            });
        }
        Ok(Query {
            absolute: true,
            segments,
        })
    }

    /// `*(S segment)`. Whitespace that isn't followed by a segment is left unread.
    pub(super) fn segments(&mut self) -> PResult<Vec<Segment>> {
        let mut out = Vec::new();
        loop {
            let save = self.i;
            self.ws();
            match self.peek() {
                Some(b'[') => out.push(Segment {
                    descendant: false,
                    selectors: self.bracketed()?,
                }),
                Some(b'.') if self.peek_at(1) == Some(b'.') => {
                    self.i += 2;
                    let selectors = match self.peek() {
                        Some(b'[') => self.bracketed()?,
                        Some(b'*') => {
                            self.i += 1;
                            vec![Selector::Wildcard]
                        }
                        _ if self.at_name_first() => vec![self.shorthand()],
                        _ => return self.expected("a name, '*' or '[' after '..'"),
                    };
                    out.push(Segment {
                        descendant: true,
                        selectors,
                    });
                }
                Some(b'.') => {
                    self.i += 1;
                    let selector = match self.peek() {
                        Some(b'*') => {
                            self.i += 1;
                            Selector::Wildcard
                        }
                        _ if self.at_name_first() => self.shorthand(),
                        _ => return self.expected("a name or '*' after '.'"),
                    };
                    out.push(Segment {
                        descendant: false,
                        selectors: vec![selector],
                    });
                }
                _ => {
                    self.i = save;
                    return Ok(out);
                }
            }
        }
    }

    fn at_name_first(&self) -> bool {
        self.next_char()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii())
    }

    /// `member-name-shorthand` (the cursor is on a name-first character).
    fn shorthand(&mut self) -> Selector {
        let start = self.i;
        while let Some(c) = self.next_char() {
            if c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii() {
                self.i += c.len_utf8();
            } else {
                break;
            }
        }
        Selector::Name(Name {
            text: self.s[start..self.i].to_owned(),
        })
    }

    /// `[ S selector *(S , S selector) S ]` (the cursor is on `[`).
    fn bracketed(&mut self) -> PResult<Vec<Selector>> {
        self.i += 1;
        let mut out = Vec::new();
        loop {
            self.ws();
            out.push(self.selector()?);
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(out);
                }
                _ => return self.expected("',' or ']'"),
            }
        }
    }

    fn selector(&mut self) -> PResult<Selector> {
        match self.peek() {
            Some(b'\'' | b'"') => Ok(Selector::Name(Name {
                text: self.string()?,
            })),
            Some(b'*') => {
                self.i += 1;
                Ok(Selector::Wildcard)
            }
            Some(b'?') => {
                self.i += 1;
                self.enter()?;
                self.ws();
                let e = self.logical()?;
                self.leave();
                Ok(Selector::Filter(Box::new(e)))
            }
            Some(b'-' | b'0'..=b'9' | b':') => self.index_or_slice(),
            _ => self.expected("a selector (a 'name', *, an index, a slice or ?filter)"),
        }
    }

    fn index_or_slice(&mut self) -> PResult<Selector> {
        let start = if self.peek() == Some(b':') {
            None
        } else {
            Some(self.int()?)
        };
        let save = self.i;
        self.ws();
        if !self.eat(b':') {
            self.i = save;
            // `start` is `Some` here: a selector starting with ':' always has the colon.
            return Ok(start.map_or(Selector::Wildcard, Selector::Index));
        }
        self.ws();
        let end = if matches!(self.peek(), Some(b'-' | b'0'..=b'9')) {
            let v = self.int()?;
            self.ws();
            Some(v)
        } else {
            None
        };
        let mut step = None;
        if self.eat(b':') {
            self.ws();
            if matches!(self.peek(), Some(b'-' | b'0'..=b'9')) {
                step = Some(self.int()?);
            }
        }
        Ok(Selector::Slice(Slice { start, end, step }))
    }

    /// `int`: `0` or an optional `-` and digits without a leading zero, in the I-JSON
    /// range.
    fn int(&mut self) -> PResult<i64> {
        let start = self.i;
        let neg = self.eat(b'-');
        let digits = self.i;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.i += 1;
        }
        let text = &self.s[digits..self.i];
        if text.is_empty() {
            return self.expected("a digit");
        }
        if text.len() > 1 && text.starts_with('0') || neg && text == "0" {
            self.i = start;
            return self.fail("An index can't have leading zeros or be -0");
        }
        match text.parse::<i64>() {
            Ok(v) if v <= MAX_INT => Ok(if neg { -v } else { v }),
            _ => {
                self.i = start;
                self.fail("The index is too large (at most 2^53 − 1)")
            }
        }
    }

    /// A string literal in `'…'` or `"…"`, decoded.
    pub(super) fn string(&mut self) -> PResult<String> {
        let Some(q) = self.peek() else {
            return self.expected("a string");
        };
        self.i += 1;
        let mut out = String::new();
        loop {
            let Some(c) = self.next_char() else {
                return self.fail(format!("The string isn't closed: add {}", q as char));
            };
            match c {
                c if c as u32 == u32::from(q) => {
                    self.i += 1;
                    return Ok(out);
                }
                '\\' => {
                    self.i += 1;
                    let e = self.peek();
                    let simple = match e {
                        Some(b'b') => Some('\u{8}'),
                        Some(b'f') => Some('\u{c}'),
                        Some(b'n') => Some('\n'),
                        Some(b'r') => Some('\r'),
                        Some(b't') => Some('\t'),
                        Some(b'/') => Some('/'),
                        Some(b'\\') => Some('\\'),
                        Some(c) if c == q => Some(q as char),
                        _ => None,
                    };
                    if let Some(ch) = simple {
                        self.i += 1;
                        out.push(ch);
                    } else if e == Some(b'u') {
                        self.i += 1;
                        out.push(self.unicode_escape()?);
                    } else {
                        self.i -= 1;
                        return self.fail("Invalid escape in the string");
                    }
                }
                c if (c as u32) < 0x20 => {
                    return self.fail("Control characters must be escaped in a string");
                }
                c => {
                    self.i += c.len_utf8();
                    out.push(c);
                }
            }
        }
    }

    fn hex4(&mut self) -> PResult<u32> {
        let Some(h) = self.s.get(self.i..self.i + 4) else {
            return self.fail("Expected 4 hex digits after \\u");
        };
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return self.fail("Expected 4 hex digits after \\u");
        }
        self.i += 4;
        u32::from_str_radix(h, 16).map_err(|_| Fail {
            message: "Expected 4 hex digits after \\u".to_owned(),
            at: self.i - 4,
        })
    }

    /// After `\u`: one code point, joining a surrogate pair.
    fn unicode_escape(&mut self) -> PResult<char> {
        let at = self.i;
        let hi = self.hex4()?;
        let cp = match hi {
            0xD800..=0xDBFF => {
                if self.peek() != Some(b'\\') || self.peek_at(1) != Some(b'u') {
                    self.i = at;
                    return self.fail("A high surrogate must be followed by \\uDC00–\\uDFFF");
                }
                self.i += 2;
                let lo = self.hex4()?;
                if !(0xDC00..=0xDFFF).contains(&lo) {
                    self.i = at;
                    return self.fail("A high surrogate must be followed by \\uDC00–\\uDFFF");
                }
                0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
            }
            0xDC00..=0xDFFF => {
                self.i = at;
                return self.fail("A lone low surrogate isn't a character");
            }
            cp => cp,
        };
        char::from_u32(cp).ok_or(Fail {
            message: "Invalid \\u escape".to_owned(),
            at,
        })
    }

    /// RFC number literal: `int` or `-0`, optional fraction and exponent.
    pub(super) fn number(&mut self) -> PResult<Lit> {
        let start = self.i;
        self.eat(b'-');
        let int_start = self.i;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.i += 1;
        }
        let int = &self.s[int_start..self.i];
        if int.is_empty() {
            return self.expected("a digit");
        }
        if int.len() > 1 && int.starts_with('0') {
            self.i = start;
            return self.fail("A number can't have leading zeros");
        }
        if self.eat(b'.') {
            let f = self.i;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
            if self.i == f {
                return self.expected("a digit after '.'");
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            let e = self.i;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
            if self.i == e {
                return self.expected("a digit in the exponent");
            }
        }
        match self.s[start..self.i].parse::<f64>() {
            Ok(v) => Ok(Lit::Num(v)),
            Err(_) => {
                self.i = start;
                self.fail("Invalid number")
            }
        }
    }
}

#[cfg(test)]
mod tests;
