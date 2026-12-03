//! Keys-only / values-only search (step 13): which JSON token holds a match.
//!
//! Before a scoped search, the job computes the string state (inside a string? next byte
//! escaped?) at every [`STATE_BLOCK`] boundary, with the index builder's phase A / B
//! summaries (architecture.md §3.2). It needs only the bytes, so scoped search works
//! while the index is still building. A [`ScopeCursor`] then classifies candidates in
//! increasing order with the SIMD classifier, moving forward from the last candidate or
//! from the nearest checkpoint.
//!
//! **Tokens.** A string token runs from its opening to its closing quote (both included);
//! it is a **key** when the next non-whitespace byte after it is `:`, else a **value**.
//! Numbers and literals (`true`, `false`, `null`) are values. A match counts only if it
//! lies inside one token of the wanted kind, so `": "` across a key and its value, or a
//! match on `{`, `,` or whitespace, counts only in [`Scope::All`].
//!
//! **JSON Lines** (step 16): a raw newline can't be inside a valid string, so every line
//! starts outside a string. The checkpoints and the cursor restart the string state at
//! each `\n`, and a string token or a key's `:` never reaches past one, so an invalid
//! line can't change how the next lines are read.

use rayon::prelude::*;

use crate::document::is_json_ws;
use crate::index::chunk;
use crate::index::simd::{self, Block, ScanState, Simd};
use crate::job::{CancelToken, Progress};

use super::Scope;

/// Distance between string-state checkpoints (bytes; a multiple of 64).
pub(crate) const STATE_BLOCK: usize = 64 << 10;

/// The string state at every [`STATE_BLOCK`] boundary of the searched bytes.
#[derive(Debug, Default)]
pub(crate) struct StringStates {
    states: Vec<ScanState>,
    /// Restart the string state at every newline (JSON Lines).
    json_lines: bool,
}

impl StringStates {
    /// Computes the checkpoints in parallel on the current rayon pool. Adds the byte count
    /// to `progress`. `None` if cancelled. `json_lines`: every line starts outside a
    /// string.
    pub(crate) fn build(
        bytes: &[u8],
        json_lines: bool,
        cancel: &CancelToken,
        progress: &Progress,
    ) -> Option<Self> {
        let simd = simd::best();
        let summaries = bytes
            .par_chunks(STATE_BLOCK)
            .map(|c| {
                if cancel.is_cancelled() {
                    return None;
                }
                let summary = chunk::summarize(&simd, c, cancel, progress)?;
                // JSON Lines: a block with a newline ends in the state of its last line,
                // read from a fresh start (the byte after a newline is never escaped).
                let tail = json_lines
                    .then(|| memchr::memrchr(b'\n', c))
                    .flatten()
                    .map(|nl| {
                        let mut state = ScanState::default();
                        simd::scan(&simd, &c[nl + 1..], &mut state, |_, _| {});
                        state
                    });
                Some((summary, tail))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut states = Vec::with_capacity(summaries.len());
        let mut state = ScanState::default();
        for (summary, tail) in &summaries {
            states.push(state);
            state = tail.unwrap_or_else(|| chunk::advance(state, summary));
        }
        Some(StringStates { states, json_lines })
    }
}

/// What kind of token a byte belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Key,
    Value,
    /// Structural characters, whitespace, or bytes outside any valid token.
    Other,
}

/// A token seen by the cursor: candidates starting in `from..end` belong to it.
#[derive(Debug, Clone, Copy)]
struct Token {
    from: usize,
    end: usize,
    kind: Kind,
}

/// Classifies candidate matches for one walk (candidates must come in increasing order to
/// be cheap; any order is correct).
pub(crate) struct ScopeCursor<'a> {
    bytes: &'a [u8],
    states: &'a StringStates,
    scope: Scope,
    simd: Simd,
    /// Start of the loaded 64-byte block, or `usize::MAX` before the first load.
    block_start: usize,
    block: Block,
    /// State after the loaded block (for loading the next one).
    after: ScanState,
    last: Option<Token>,
}

impl<'a> ScopeCursor<'a> {
    /// A cursor for `scope` (not [`Scope::All`]) over the bytes the states were built from.
    pub(crate) fn new(bytes: &'a [u8], states: &'a StringStates, scope: Scope) -> Self {
        ScopeCursor {
            bytes,
            states,
            scope,
            simd: simd::best(),
            block_start: usize::MAX,
            block: Block::default(),
            after: ScanState::default(),
            last: None,
        }
    }

    /// `true` if the match `bytes[s..e]` lies inside one token of the cursor's scope.
    pub(crate) fn accepts(&mut self, s: usize, e: usize) -> bool {
        let want = match self.scope {
            Scope::All => return true,
            Scope::Keys => Kind::Key,
            Scope::Values => Kind::Value,
        };
        let t = self.token_at(s);
        t.kind == want && e <= t.end
    }

    fn token_at(&mut self, p: usize) -> Token {
        if let Some(t) = self.last
            && t.from <= p
            && p < t.end
        {
            return t;
        }
        let t = self.classify(p);
        self.last = Some(t);
        t
    }

    fn classify(&mut self, p: usize) -> Token {
        let bytes = self.bytes;
        let other = Token {
            from: p,
            end: p + 1,
            kind: Kind::Other,
        };
        if p >= bytes.len() {
            return other;
        }
        self.seek(p);
        let bit = 1u64 << (p - self.block_start);
        if self.block.in_string & bit != 0 {
            // Inside a string (or on its opening quote): the close is the next real quote.
            // An unclosed string (JSON Lines: one cut by its line end) is a value.
            return match self.next_quote_after(p) {
                Some(close) if self.bytes[close] == b'"' => self.string_token(p, close),
                end => Token {
                    from: p,
                    end: end.unwrap_or(bytes.len()),
                    kind: Kind::Value,
                },
            };
        }
        match bytes[p] {
            b'"' if self.block.escaped & bit == 0 => self.string_token(p, p),
            b if is_scalar_byte(b) => {
                let end = bytes[p..]
                    .iter()
                    .position(|&c| !is_scalar_byte(c))
                    .map_or(bytes.len(), |i| p + i);
                Token {
                    from: p,
                    end,
                    kind: Kind::Value,
                }
            }
            _ => other,
        }
    }

    /// The string token closed by the quote at `close` (`from` is a byte inside it).
    fn string_token(&self, from: usize, close: usize) -> Token {
        let mut i = close + 1;
        while i < self.bytes.len()
            && is_json_ws(self.bytes[i])
            && !(self.states.json_lines && self.bytes[i] == b'\n')
        {
            i += 1;
        }
        let kind = if self.bytes.get(i) == Some(&b':') {
            Kind::Key
        } else {
            Kind::Value
        };
        Token {
            from,
            end: close + 1,
            kind,
        }
    }

    /// The first unescaped quote after `p` (JSON Lines: or newline), moving the cursor
    /// forward.
    fn next_quote_after(&mut self, p: usize) -> Option<usize> {
        let rel = p - self.block_start;
        let mut mask = self.stops() & !(u64::MAX >> (63 - rel));
        loop {
            if mask != 0 {
                return Some(self.block_start + mask.trailing_zeros() as usize);
            }
            let next = self.block_start + 64;
            if next >= self.bytes.len() {
                return None;
            }
            self.load_next();
            mask = self.stops();
        }
    }

    /// Bytes that end a string in the loaded block.
    fn stops(&self) -> u64 {
        let newlines = if self.states.json_lines {
            self.block.raw.newline
        } else {
            0
        };
        self.block.string_quotes() | newlines
    }

    /// Loads the 64-byte block holding `p`, moving forward from the loaded block when it
    /// is at or after the nearest checkpoint, else starting at that checkpoint.
    fn seek(&mut self, p: usize) {
        let target = p & !63;
        if self.block_start == target {
            return;
        }
        let checkpoint = p / STATE_BLOCK * STATE_BLOCK;
        if self.block_start == usize::MAX
            || self.block_start > target
            || self.block_start < checkpoint
        {
            let k = p / STATE_BLOCK;
            self.after = self.states.states.get(k).copied().unwrap_or_default();
            self.block_start = checkpoint;
            self.load_at(checkpoint);
        }
        while self.block_start < target {
            self.load_next();
        }
    }

    fn load_next(&mut self) {
        let next = self.block_start + 64;
        self.load_at(next);
    }

    /// Classifies the block at `start` with the state in `self.after`.
    fn load_at(&mut self, start: usize) {
        let end = (start + 64).min(self.bytes.len());
        let src = &self.bytes[start..end];
        let raw = if let Ok(block) = <&[u8; 64]>::try_from(src) {
            self.simd.classify(block)
        } else {
            let mut padded = [b' '; 64];
            padded[..src.len()].copy_from_slice(src);
            self.simd.classify(&padded).truncate(src.len())
        };
        self.block = simd::finish_block(&self.simd, raw, &mut self.after);
        if self.states.json_lines {
            restart_at_newlines(&mut self.block, &mut self.after);
        }
        self.block_start = start;
    }
}

/// JSON Lines: every newline is outside a string. A string still open at a newline (an
/// invalid line) is closed there: the in-string bits from that newline on are flipped,
/// lowest such newline first. Escapes need no fix (a newline is never a backslash).
fn restart_at_newlines(block: &mut Block, after: &mut ScanState) {
    let mut open = block.raw.newline & block.in_string;
    if open == 0 {
        return;
    }
    while open != 0 {
        block.in_string ^= u64::MAX << open.trailing_zeros();
        open = block.raw.newline & block.in_string;
    }
    after.in_string_carry = ((block.in_string as i64) >> 63) as u64;
}

/// Bytes of a number or literal run (anything outside strings that isn't whitespace or
/// structural).
fn is_scalar_byte(b: u8) -> bool {
    !matches!(
        b,
        b' ' | b'\t' | b'\n' | b'\r' | b'{' | b'}' | b'[' | b']' | b':' | b',' | b'"'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn states(bytes: &[u8]) -> StringStates {
        StringStates::build(bytes, false, &CancelToken::new(), &Progress::default()).unwrap()
    }

    /// Kind of the token at every offset, one letter each: K, V or '.'.
    fn kinds(bytes: &[u8]) -> String {
        let st = states(bytes);
        let mut c = ScopeCursor::new(bytes, &st, Scope::Keys);
        (0..bytes.len())
            .map(|p| match c.token_at(p).kind {
                Kind::Key => 'K',
                Kind::Value => 'V',
                Kind::Other => '.',
            })
            .collect()
    }

    #[test]
    fn token_kinds() {
        let doc = br#"{"a": "b", "c\"d" : [1, true, "x:y"], "e":-2.5}"#;
        assert_eq!(
            kinds(doc),
            r#".KKK..VVV..KKKKKK....V..VVVV..VVVVV...KKK.VVVV."#
        );
    }

    #[test]
    fn accepts_only_whole_tokens() {
        let doc = br#"{"name": "name"}"#;
        let st = states(doc);
        let mut keys = ScopeCursor::new(doc, &st, Scope::Keys);
        assert!(keys.accepts(2, 6)); // name
        assert!(keys.accepts(1, 7)); // "name"
        assert!(!keys.accepts(1, 8)); // "name": spans the colon
        assert!(!keys.accepts(10, 14)); // the value
        let mut values = ScopeCursor::new(doc, &st, Scope::Values);
        assert!(values.accepts(10, 14));
        assert!(values.accepts(9, 15));
        assert!(!values.accepts(6, 10)); // ": " + quote
        assert!(!values.accepts(2, 6));
    }

    #[test]
    fn strings_across_checkpoints_and_any_order() {
        // A key whose content spans several state blocks, then a value.
        let mut doc = b"{\"".to_vec();
        doc.extend(std::iter::repeat_n(b'k', STATE_BLOCK * 2 + 7));
        doc.extend_from_slice(b"\" : \"v\\\"");
        doc.extend(std::iter::repeat_n(b'w', STATE_BLOCK));
        doc.extend_from_slice(b"\"}");
        let st = states(&doc);
        let mut c = ScopeCursor::new(&doc, &st, Scope::Keys);
        let key_mid = STATE_BLOCK + 5;
        let value_mid = doc.len() - 100;
        // Backwards and forwards: the cursor resets to checkpoints as needed.
        for p in [value_mid, key_mid, 2, value_mid, STATE_BLOCK * 2] {
            let want = if p < STATE_BLOCK * 2 + 9 {
                Kind::Key
            } else {
                Kind::Value
            };
            assert_eq!(c.token_at(p).kind, want, "offset {p}");
            c.last = None;
        }
    }

    #[test]
    fn unterminated_and_garbage_never_panic() {
        for doc in [
            &b"\"abc"[..],
            b"\\\"",
            b"\"a\\",
            b"",
            b"::::",
            b"\xff\xfe\"",
        ] {
            let _ = kinds(doc);
        }
        assert_eq!(kinds(b"\"abc"), "VVVV");
    }
}
