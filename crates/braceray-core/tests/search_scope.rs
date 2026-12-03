//! Step 13 search tests: regex against `Regex::find_iter`, keys / values scope against a
//! walk of the generated tree (proptest) and of serde trees (golden and generated
//! fixtures) and a chunk-boundary matrix. Cancel latency is in `search_cancel.rs`.

mod common;

use std::sync::Arc;

use braceray_core::job::no_repaint;
use braceray_core::search::{Match, Scope, SearchHandle, SearchOptions, SearchQuery, start_search};
use common::{Seg, json_tree, layout, serialize_with_values};
use proptest::prelude::*;
use regex::bytes::RegexBuilder;

const CHUNKS: [usize; 6] = [64, 65, 127, 4096, 1 << 20, 8 << 20];

fn search(hay: &Arc<Vec<u8>>, q: &SearchQuery, chunk: usize, cap: usize) -> SearchHandle {
    let opts = SearchOptions {
        chunk_size: chunk,
        max_stored_results: cap,
        threads: Some(4),
        ..SearchOptions::default()
    };
    let h = start_search(hay.clone(), q, opts, no_repaint()).unwrap();
    h.wait();
    assert!(h.is_done());
    h
}

fn all(h: &SearchHandle) -> Vec<(u64, u64)> {
    (0..h.stored())
        .map(|i| h.get(i).unwrap())
        .map(|m| (m.offset, m.end()))
        .collect()
}

/// Count, stored matches and a next / prev walk equal `want`.
fn check(h: &SearchHandle, want: &[(u64, u64)], label: &str) {
    assert_eq!(h.count(), want.len() as u64, "count: {label}");
    assert_eq!(all(h), want, "stored: {label}");
    let mut fwd = Vec::new();
    let mut cur = h.get(0);
    while let Some(m) = cur {
        fwd.push((m.offset, m.end()));
        cur = h.next_after(m.offset);
    }
    assert_eq!(fwd, want, "next_after: {label}");
}

fn regex_query(text: &str, cs: bool, scope: Scope) -> SearchQuery {
    SearchQuery {
        case_sensitive: cs,
        regex: true,
        scope,
        ..SearchQuery::new(text)
    }
}

/// The reference for regex queries: one `find_iter` over the whole haystack.
fn find_iter(hay: &[u8], pattern: &str, cs: bool) -> Vec<(u64, u64)> {
    let re = RegexBuilder::new(pattern)
        .case_insensitive(!cs)
        .multi_line(true)
        .build()
        .unwrap();
    re.find_iter(hay)
        .filter(|m| !m.is_empty())
        .map(|m| (m.start() as u64, m.end() as u64))
        .collect()
}

/// Tokens of a serialized tree: `(start, end, is_key)` for every key and scalar value.
fn tokens(bytes: &[u8], tree_values: &[common::ValueInfo]) -> Vec<(usize, usize, bool)> {
    let mut out = Vec::new();
    for v in tree_values {
        if let Some(Seg::Key(k)) = v.path.last()
            && v.first != v.start
        {
            out.push((v.first, v.first + k.len() + 2, true));
        }
        if !matches!(bytes[v.start], b'{' | b'[') {
            out.push((v.start, v.end, false));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Non-overlapping literal matches inside `bytes[s..e]` (ASCII case folding).
fn literal_in(bytes: &[u8], s: usize, e: usize, needle: &[u8], cs: bool) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    let mut i = s;
    while i + needle.len() <= e {
        let w = &bytes[i..i + needle.len()];
        let eq = if cs {
            w == needle
        } else {
            w.eq_ignore_ascii_case(needle)
        };
        if eq {
            out.push((i as u64, (i + needle.len()) as u64));
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

/// The scope oracle: matches of `find(token)` in every token of the wanted kind.
fn scoped(
    toks: &[(usize, usize, bool)],
    scope: Scope,
    mut find: impl FnMut(usize, usize) -> Vec<(u64, u64)>,
) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    for &(s, e, key) in toks {
        if key == (scope == Scope::Keys) {
            out.extend(find(s, e));
        }
    }
    out
}

/// Needles for the scope proptests: pieces of keys, escapes and structure.
const NEEDLES: &[&str] = &[
    "a",
    "key",
    "\\\"",
    ":",
    "\":\"",
    "\"",
    "\"key\"",
    "k",
    "\\",
    "{",
    ",",
    "ull",
    "true",
    "1",
    "-",
    "Ереван",
];

/// Regex patterns whose matches never contain a line break and stay inside one token's
/// characters (letters, digits): the per-token reference sees the same matches.
const TOKEN_PATTERNS: &[&str] = &[r"[a-z]+", r"\d+", r"k[a-z]*", r"[А-Яа-я]+", r"tr|nu"];

/// Patterns for the whole-file regex check (no line breaks inside a match).
const PATTERNS: &[&str] = &[
    r"[a-z]+",
    r"\d+",
    r#""[^"\n]*""#,
    r"\bkey\b",
    r"a|key",
    r"[{}\[\]]",
    r"^[ \t]*\S",
    r"\S+$",
    r"\\.",
    r"[^ \n]+",
    r"Ер[а-я]+",
    r#"":[ \t]*\d"#,
];

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    #[test]
    fn keys_and_values_match_the_tree_walk(
        tree in json_tree(),
        lay in layout(),
        needle in prop::sample::select(NEEDLES),
        cs in any::<bool>(),
        keys in any::<bool>(),
        chunk in prop::sample::select(&CHUNKS[..4]),
    ) {
        let (bytes, _, values) = serialize_with_values(&tree, &lay);
        let cs = cs || !needle.is_ascii();
        let scope = if keys { Scope::Keys } else { Scope::Values };
        let toks = tokens(&bytes, &values);
        let want = scoped(&toks, scope, |s, e| literal_in(&bytes, s, e, needle.as_bytes(), cs));
        let q = SearchQuery { case_sensitive: cs, scope, ..SearchQuery::new(needle) };
        let bytes = Arc::new(bytes);
        let h = search(&bytes, &q, chunk, usize::MAX);
        check(&h, &want, &format!("{needle:?} {scope:?} chunk {chunk}"));
    }

    #[test]
    fn regex_matches_find_iter(
        tree in json_tree(),
        lay in layout(),
        pattern in prop::sample::select(PATTERNS),
        cs in any::<bool>(),
        chunk in prop::sample::select(&CHUNKS[..4]),
    ) {
        let (bytes, _, _) = serialize_with_values(&tree, &lay);
        let want = find_iter(&bytes, pattern, cs);
        let bytes = Arc::new(bytes);
        let h = search(&bytes, &regex_query(pattern, cs, Scope::All), chunk, usize::MAX);
        check(&h, &want, &format!("{pattern:?} chunk {chunk}"));
    }

    #[test]
    fn scoped_regex_matches_the_tree_walk(
        tree in json_tree(),
        lay in layout(),
        pattern in prop::sample::select(TOKEN_PATTERNS),
        keys in any::<bool>(),
        chunk in prop::sample::select(&CHUNKS[..4]),
    ) {
        let (bytes, _, values) = serialize_with_values(&tree, &lay);
        let scope = if keys { Scope::Keys } else { Scope::Values };
        let toks = tokens(&bytes, &values);
        let re = RegexBuilder::new(pattern).build().unwrap();
        let want = scoped(&toks, scope, |s, e| {
            re.find_iter(&bytes[s..e])
                .map(|m| ((s + m.start()) as u64, (s + m.end()) as u64))
                .collect()
        });
        let bytes = Arc::new(bytes);
        let h = search(&bytes, &regex_query(pattern, true, scope), chunk, usize::MAX);
        check(&h, &want, &format!("{pattern:?} {scope:?} chunk {chunk}"));
    }
}

#[test]
fn keys_with_colons_quotes_and_escapes() {
    // Keys holding `":"`, escaped quotes and backslashes; values that look like keys.
    let doc = br#"{"a\":\"b": "x", "c\\": {"\"": ":"}, "d": "\"e\": 1", "f" : ["g:"]}"#;
    let bytes = Arc::new(doc.to_vec());
    let count = |text: &str, scope| {
        let q = SearchQuery {
            case_sensitive: true,
            scope,
            ..SearchQuery::new(text)
        };
        search(&bytes, &q, 64, usize::MAX).count()
    };
    assert_eq!(count("\\\":\\\"", Scope::Keys), 1); // inside the first key
    assert_eq!(count("\\\":\\\"", Scope::Values), 0);
    // A key's end quote + colon spans two tokens; `\":` inside the first key counts.
    assert_eq!(count("\":", Scope::Keys), 1);
    assert_eq!(count("\":", Scope::Values), 2); // ":" and "\"e\": 1"
    assert_eq!(count("\":", Scope::All), 7);
    assert_eq!(count(":", Scope::Values), 3); // ":" "\"e\": 1" "g:"
    assert_eq!(count(":", Scope::Keys), 1); // a\":\"b
    assert_eq!(count("\"\\\"\"", Scope::Keys), 1); // the key "\""
    assert_eq!(count("e", Scope::Values), 1);
    assert_eq!(count("f", Scope::Keys), 1);
    assert_eq!(count("\\", Scope::Keys), 5);
    assert_eq!(count("\\", Scope::Values), 2);
}

/// Strings, numbers and literals of a serde tree: `(text as serialized, is_key)`.
fn serde_tokens(v: &serde_json::Value) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut stack = vec![v];
    while let Some(v) = stack.pop() {
        match v {
            serde_json::Value::Object(m) => {
                for (k, child) in m {
                    out.push((serde_json::to_string(k).unwrap(), true));
                    stack.push(child);
                }
            }
            serde_json::Value::Array(a) => stack.extend(a),
            scalar => out.push((serde_json::to_string(scalar).unwrap(), false)),
        }
    }
    out
}

fn literal_count(text: &str, needle: &str) -> u64 {
    let b = text.as_bytes();
    literal_in(b, 0, b.len(), needle.as_bytes(), true).len() as u64
}

/// Keys / values counts on a file equal the serde tree walk (strings re-serialized by
/// serde, so the fixture must use serde's escaping; needles avoid digits and `e`, which
/// numbers may spell differently).
fn check_serde(path: &std::path::Path, needles: &[&str]) {
    let raw = std::fs::read(path).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let toks = serde_tokens(&value);
    let bytes = Arc::new(raw);
    for &needle in needles {
        for scope in [Scope::Keys, Scope::Values] {
            let want: u64 = toks
                .iter()
                .filter(|(_, key)| *key == (scope == Scope::Keys))
                .map(|(t, _)| literal_count(t, needle))
                .sum();
            for chunk in [4096, 8 << 20] {
                let q = SearchQuery {
                    case_sensitive: true,
                    scope,
                    ..SearchQuery::new(needle)
                };
                let h = search(&bytes, &q, chunk, 1000);
                let label = format!("{} {needle:?} {scope:?} chunk {chunk}", path.display());
                assert_eq!(h.count(), want, "{label}");
            }
        }
    }
}

#[test]
fn golden_fixtures_match_serde() {
    for name in [
        "valid/mixed_nested.json",
        "valid/structural_in_strings.json",
        "valid/unicode.json",
        "valid/nested_empties.json",
    ] {
        check_serde(&common::fixture(name), &["a", "\"", ":", "{", "id", "ull"]);
    }
}

#[test]
fn generated_fixtures_match_serde_and_find_iter() {
    use gen_fixtures::orders::{RecordsOpts, generate_orders};
    let dir = tempfile::tempdir().unwrap();
    for minified in [false, true] {
        let path = dir.path().join(format!("orders_{minified}.json"));
        let opts = RecordsOpts {
            size: 4 << 20,
            seed: 7,
            minified,
        };
        generate_orders(&path, opts).unwrap();
        check_serde(&path, &["id", "needle", "\"name\"", "a", "ull", "true"]);
        let bytes = Arc::new(std::fs::read(&path).unwrap());
        for pattern in [
            r"\b[A-Z]{3}-\d{4}\b",
            r#""[a-z_]+":"#,
            r"\d{3,}",
            r"(?i)NEEDLE\w*",
        ] {
            let want = find_iter(&bytes, pattern, true);
            for chunk in [4096, 1 << 20] {
                let h = search(&bytes, &regex_query(pattern, true, Scope::All), chunk, 1000);
                assert_eq!(h.count(), want.len() as u64, "{pattern} chunk {chunk}");
                let first: Vec<_> = want.iter().take(1000).copied().collect();
                assert_eq!(all(&h), first, "{pattern} chunk {chunk}");
            }
        }
    }
}

/// Boundary matrix: a key and a value planted on every offset around a chunk border.
#[test]
fn chunk_boundary_matrix() {
    for chunk in [64usize, 65, 127] {
        for pad in 0..80 {
            let mut doc = Vec::from(&b"{\"p\": \""[..]);
            doc.extend(std::iter::repeat_n(b'x', pad));
            doc.extend_from_slice(br#"", "needle": "needle", "n": ["needle"], "k\"needle": 1}"#);
            let bytes = Arc::new(doc);
            let q = |scope, regex| SearchQuery {
                case_sensitive: true,
                regex,
                scope,
                ..SearchQuery::new(if regex { "ne+dle" } else { "needle" })
            };
            for regex in [false, true] {
                let keys = search(&bytes, &q(Scope::Keys, regex), chunk, usize::MAX);
                let values = search(&bytes, &q(Scope::Values, regex), chunk, usize::MAX);
                let any = search(&bytes, &q(Scope::All, regex), chunk, usize::MAX);
                let label = format!("chunk {chunk} pad {pad} regex {regex}");
                assert_eq!(keys.count(), 2, "{label}");
                assert_eq!(values.count(), 2, "{label}");
                assert_eq!(any.count(), 4, "{label}");
            }
        }
    }
}

#[test]
fn regex_matches_are_cut_at_line_breaks_and_never_empty() {
    let bytes = Arc::new(b"ab\ncd\n\nef".to_vec());
    let h = search(&bytes, &regex_query(r"[a-z\n]+", true, Scope::All), 64, 100);
    assert_eq!(all(&h), [(0, 2), (3, 5), (7, 9)]);
    let e = start_search(
        bytes,
        &regex_query("x*", true, Scope::All),
        SearchOptions::default(),
        no_repaint(),
    );
    assert!(matches!(e, Err(braceray_core::Error::Regex { .. })));
}

#[test]
fn regex_chunks_are_capped() {
    // The chunk size is capped to 1 MiB for regex: the progress moves in ≤ 1 MiB steps,
    // so the search stops within one such step after a cancel.
    assert_eq!(braceray_core::search::REGEX_CHUNK, 1 << 20);
}

#[test]
fn scoped_search_progress_counts_both_passes() {
    let doc = br#"{"needle": "needle"}"#.repeat(1000);
    let bytes = Arc::new(doc);
    let q = SearchQuery {
        scope: Scope::Values,
        ..SearchQuery::new("needle")
    };
    let h = search(&bytes, &q, 4096, 10);
    assert_eq!(h.count(), 1000);
    assert_eq!(h.progress(), 1.0);
    assert_eq!(h.get(0), Some(Match { offset: 12, len: 6 }));
}

/// The 100 MB criterion: regex vs `find_iter` and keys / values vs a serde walk on the
/// bench fixture (`target/bench-fixtures/orders_100m.json`, created by `cargo bench
/// --bench search` or here). Release only:
/// `cargo test -p braceray-core --release --test search_scope -- --ignored`.
#[test]
#[ignore = "100 MB; run in release"]
fn regex_and_scope_on_a_100m_fixture() {
    use gen_fixtures::orders::{RecordsOpts, generate_orders};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/bench-fixtures");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("orders_100m.json");
    if !path.exists() {
        let opts = RecordsOpts {
            size: 100 << 20,
            seed: 42,
            minified: false,
        };
        generate_orders(&path, opts).unwrap();
    }
    check_serde(&path, &["id", "email", "\"name\"", "true"]);
    let bytes = Arc::new(std::fs::read(&path).unwrap());
    for pattern in [
        r"\b[A-Z]{3}-\d{5}\b",
        r#""[a-z_]+": \d+"#,
        r"[a-z0-9.]+@[a-z]+\.[a-z]+",
    ] {
        let want = find_iter(&bytes, pattern, true);
        for chunk in [4096, 65_537, 1 << 20] {
            let h = search(&bytes, &regex_query(pattern, true, Scope::All), chunk, 1000);
            assert_eq!(h.count(), want.len() as u64, "{pattern} chunk {chunk}");
            let first: Vec<_> = want.iter().take(1000).copied().collect();
            assert_eq!(all(&h), first, "{pattern} chunk {chunk}");
        }
    }
}
