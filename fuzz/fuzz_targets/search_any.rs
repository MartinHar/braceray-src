//! Arbitrary bytes + needle + options → search with tiny chunks and a tiny cap. Must not
//! panic; the count, the stored prefix and next/prev walks must equal a naive
//! non-overlapping scan (ASCII-folded when case-insensitive). With the regex flag the
//! needle is a pattern and the oracle is `find_iter` (when no match holds a line break);
//! with a keys / values scope the walks must agree with the stored results.
#![no_main]

use std::sync::Arc;

use braceray_core::job::no_repaint;
use braceray_core::search::{Scope, SearchHandle, SearchOptions, SearchQuery, start_search};
use libfuzzer_sys::fuzz_target;

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

fn naive(hay: &[u8], needle: &[u8], cs: bool, ww: bool) -> Vec<u64> {
    let n = needle.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i + n <= hay.len() {
        let w = &hay[i..i + n];
        let eq = if cs { w == needle } else { w.eq_ignore_ascii_case(needle) };
        let e = i + n;
        let ok = !ww
            || ((!is_word(hay[i]) || i == 0 || !is_word(hay[i - 1]))
                && (!is_word(hay[e - 1]) || e == hay.len() || !is_word(hay[e])));
        if eq && ok {
            out.push(i as u64);
            i = e;
        } else {
            i += 1;
        }
    }
    out
}

/// Offsets by `next_after` from the first match, and by `prev_before` from the end.
fn walks(h: &SearchHandle, len: usize) -> (Vec<u64>, Vec<u64>) {
    let mut fwd = Vec::new();
    let mut cur = h.prev_before(1).or_else(|| h.next_after(0));
    while let Some(m) = cur {
        fwd.push(m.offset);
        cur = h.next_after(m.offset);
    }
    let mut back = Vec::new();
    let mut off = len as u64 + 1;
    while let Some(m) = h.prev_before(off) {
        back.push(m.offset);
        off = m.offset;
    }
    back.reverse();
    (fwd, back)
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 3 {
        return;
    }
    let flags = data[0];
    let regex = data[1] & 0x20 != 0;
    let scope = [Scope::All, Scope::Keys, Scope::Values, Scope::All][(data[1] >> 3) as usize % 4];
    let nlen = (data[1] as usize % 8) + 1;
    let rest = &data[2..];
    let nlen = nlen.min(rest.len());
    let (needle, hay) = rest.split_at(nlen);
    let Ok(text) = std::str::from_utf8(needle) else { return };
    let cs = flags & 1 != 0;
    let ww = flags & 2 != 0;
    let chunk = [1, 2, 3, 7, 64, 65, 4096][(flags >> 2) as usize % 7];
    let cap = [0, 1, 5, usize::MAX][(flags >> 5) as usize % 4];
    let q = SearchQuery {
        case_sensitive: cs,
        whole_word: ww,
        regex,
        scope,
        ..SearchQuery::new(text)
    };
    let opts = SearchOptions {
        chunk_size: chunk,
        max_stored_results: cap,
        threads: Some(3),
    };
    let h = match start_search(Arc::new(hay.to_vec()), &q, opts, no_repaint()) {
        Ok(h) => h,
        Err(_) if regex => return, // invalid or empty-matching pattern
        Err(e) => panic!("{e}"),
    };
    h.wait();
    if regex || scope != Scope::All {
        let (fwd, back) = walks(&h, hay.len());
        assert_eq!(fwd.len() as u64, h.count());
        assert_eq!(fwd, back);
        let stored: Vec<u64> = (0..h.stored()).map(|i| h.get(i).unwrap().offset).collect();
        assert_eq!(stored, fwd[..fwd.len().min(cap)]);
        if regex && scope == Scope::All && !ww {
            let re = regex::bytes::RegexBuilder::new(text)
                .case_insensitive(!cs)
                .multi_line(true)
                .build()
                .unwrap();
            let want: Vec<_> = re.find_iter(hay).filter(|m| !m.is_empty()).collect();
            if want.iter().all(|m| !m.as_bytes().contains(&b'\n')) {
                let want: Vec<u64> = want.iter().map(|m| m.start() as u64).collect();
                assert_eq!(fwd, want);
            }
        }
        return;
    }
    if !cs && !text.is_ascii() {
        return; // Unicode folding: covered by the proptests' regex oracle.
    }
    let want = naive(hay, needle, cs, ww);
    assert_eq!(h.count(), want.len() as u64);
    let stored: Vec<u64> = (0..h.stored()).map(|i| h.get(i).unwrap().offset).collect();
    assert_eq!(stored, want[..want.len().min(cap)]);
    let mut fwd = Vec::new();
    let mut cur = h.prev_before(1).or_else(|| h.next_after(0));
    while let Some(m) = cur {
        fwd.push(m.offset);
        cur = h.next_after(m.offset);
    }
    assert_eq!(fwd, want);
    let mut back = Vec::new();
    let mut off = hay.len() as u64 + 1;
    while let Some(m) = h.prev_before(off) {
        back.push(m.offset);
        off = m.offset;
    }
    back.reverse();
    assert_eq!(back, want);
});
