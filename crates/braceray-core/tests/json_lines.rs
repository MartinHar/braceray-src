//! Step 16 JSON Lines tests: generated files of valid, invalid and blank lines (LF or
//! CRLF) against a per-line oracle: serde for validity and values, the JSON builder on
//! the line alone for exact error positions, the generator for paths and tokens, and
//! `serde_json_path` per record for JSONPath.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use braceray_core::index::{Index, IndexOptions, Validation, build_bytes};
use braceray_core::job::no_repaint;
use braceray_core::jsonpath::{JsonPath, normalized_path, resolve_paths, select};
use braceray_core::nav::{Navigator, PathSegment, ValueKind};
use braceray_core::search::{Scope, SearchOptions, SearchQuery, start_search};
use braceray_core::{CancelToken, Error, Progress};
use common::{J, Layout, Seg, ValueInfo, json_tree, serde_validity, serialize_with_values};
use proptest::prelude::*;
use serde_json::Value;

/// Invalid lines: cut values, stray bytes, unclosed strings (which must not leak into
/// the next line), two values on a line.
const BAD_LINES: &[&str] = &[
    "{\"a\":",
    "[1,2",
    "{oops}",
    "\"open string",
    "{\"key\": \"unterminated",
    "{\"a\": \"x\\\"",
    "]",
    "1 2",
    "{\"a\":1}}",
    "tru",
    "{\"k\" 1}",
    "[\"\\u12g4\"]",
    "{} {}",
    "\u{7f}",
];

#[derive(Debug, Clone)]
enum Line {
    Valid(J),
    Bad(&'static str),
    Blank(&'static str),
}

fn line() -> impl Strategy<Value = Line> {
    prop_oneof![
        6 => json_tree().prop_map(Line::Valid),
        2 => prop::sample::select(BAD_LINES).prop_map(Line::Bad),
        1 => prop::sample::select(&["", " ", "\t", "  \t "][..]).prop_map(Line::Blank),
    ]
}

/// One-line layouts (no newline inside a record).
fn one_line_layout() -> impl Strategy<Value = Layout> {
    let ws = prop::sample::select(&["", " ", "\t", "  "][..]);
    prop_oneof![
        Just(Layout::Minified),
        prop::collection::vec(ws, 1..4).prop_map(Layout::Random),
    ]
}

/// A generated JSON Lines file and what each record should be.
struct File {
    bytes: Vec<u8>,
    /// Non-blank lines in order: line start, line end (before `\r\n` / `\n`), 1-based
    /// line number, and the generator's values (offsets absolute) for valid lines.
    records: Vec<Rec>,
}

struct Rec {
    start: usize,
    end: usize,
    line_no: u64,
    values: Option<Vec<ValueInfo>>,
}

fn render(lines: &[Line], layout: &Layout, crlf: bool, trailing: bool) -> File {
    let mut bytes = Vec::new();
    let mut records = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            bytes.extend_from_slice(if crlf { b"\r\n" } else { b"\n" });
        }
        let start = bytes.len();
        let values = match l {
            Line::Valid(t) => {
                let (text, _, mut values) = serialize_with_values(t, layout);
                for v in &mut values {
                    v.first += start;
                    v.start += start;
                    v.end += start;
                }
                bytes.extend_from_slice(&text);
                Some(values)
            }
            Line::Bad(s) => {
                bytes.extend_from_slice(s.as_bytes());
                None
            }
            Line::Blank(s) => {
                bytes.extend_from_slice(s.as_bytes());
                continue;
            }
        };
        records.push(Rec {
            start,
            end: bytes.len(),
            line_no: i as u64 + 1,
            values,
        });
    }
    if trailing && !lines.is_empty() {
        bytes.extend_from_slice(if crlf { b"\r\n" } else { b"\n" });
    }
    File { bytes, records }
}

fn build(bytes: &[u8], chunk: usize, budget: u64) -> Result<Index, Error> {
    let opts = IndexOptions {
        chunk_size: chunk,
        memory_budget: budget,
        threads: Some(3),
        json_lines: true,
    };
    build_bytes(bytes, &opts, &CancelToken::new(), &Progress::default())
}

fn json_build(bytes: &[u8]) -> Index {
    build_bytes(
        bytes,
        &IndexOptions::default(),
        &CancelToken::new(),
        &Progress::default(),
    )
    .unwrap()
}

/// Record table, error list (exactly the JSON builder's error on the line alone), and
/// every valid record's value and paths.
fn check_index(f: &File, index: &Index) -> Result<(), TestCaseError> {
    let bytes = &f.bytes;
    prop_assert_eq!(index.validation(), &Validation::Valid);
    let records = index.records().expect("a JSON Lines index");
    let starts: Vec<u64> = f.records.iter().map(|r| r.start as u64).collect();
    prop_assert_eq!(records.starts(), &starts[..]);

    let mut want_errors = Vec::new();
    for (k, r) in f.records.iter().enumerate() {
        // The line alone, `\r` included (whitespace to JSON).
        let line_end =
            memchr::memchr(b'\n', &bytes[r.start..]).map_or(bytes.len(), |p| r.start + p);
        let alone = &bytes[r.start..line_end];
        prop_assert_eq!(
            serde_validity(alone).is_ok(),
            r.values.is_some(),
            "line {:?}",
            String::from_utf8_lossy(alone)
        );
        if let Validation::Invalid(e) = json_build(alone).validation() {
            want_errors.push((
                k as u64,
                r.start as u64 + e.offset,
                r.line_no,
                e.column,
                e.expected,
                e.found,
            ));
        }
    }
    let got_errors: Vec<_> = records
        .errors()
        .iter()
        .map(|e| {
            let j = e.to_json_error(bytes, index.lines());
            (e.record(), j.offset, j.line, j.column, j.expected, j.found)
        })
        .collect();
    prop_assert_eq!(got_errors, want_errors);

    let nav = Navigator::new(bytes, index);
    let root = nav.root().unwrap();
    prop_assert_eq!(root.kind, ValueKind::Records);
    let c = nav.container_of(&root).unwrap();
    prop_assert!(c.records);
    prop_assert_eq!(nav.child_count(&c), f.records.len() as u64);
    let children = nav.children(&c, 0..u64::MAX);
    prop_assert_eq!(children.len(), f.records.len());
    for (k, (r, ch)) in f.records.iter().zip(&children).enumerate() {
        let text = &bytes[ch.value.start as usize..ch.value.end as usize];
        let Some(values) = &r.values else {
            // An invalid record spans its line without trailing whitespace.
            let line = &bytes[r.start..r.end];
            prop_assert_eq!(text, line.trim_ascii());
            continue;
        };
        // A valid record is exactly the generator's top-level value.
        let top = values.iter().find(|v| v.path.is_empty()).unwrap();
        prop_assert_eq!(
            (ch.value.start, ch.value.end),
            (top.start as u64, top.end as u64)
        );
        // Every value: node_at_offset → path_of = record index + generator path.
        for v in values {
            let loc = nav.node_at_offset(v.start as u64);
            let path = nav.path_of(&loc);
            let (first, rest) = path.split_first().unwrap();
            prop_assert_eq!(first, &PathSegment::Index(k as u64));
            prop_assert_eq!(rest.len(), v.path.len(), "{:?}", v.path);
            for (seg, want) in rest.iter().zip(&v.path) {
                match (seg, want) {
                    (PathSegment::Index(a), Seg::Index(b)) => prop_assert_eq!(a, b),
                    (PathSegment::Key(span), Seg::Key(body)) => {
                        let raw = span.slice(bytes);
                        let raw = raw.strip_prefix(b"\"").unwrap_or(raw);
                        let raw = raw.strip_suffix(b"\"").unwrap_or(raw);
                        prop_assert_eq!(raw, body.as_bytes());
                    }
                    (a, b) => prop_assert!(false, "{:?} vs {:?}", a, b),
                }
            }
            prop_assert_eq!(nav.address_of(&loc).first().copied(), Some(k as u64));
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn records_errors_and_paths_match_the_oracle(
        lines in prop::collection::vec(line(), 0..24),
        layout in one_line_layout(),
        crlf in any::<bool>(),
        trailing in any::<bool>(),
        chunk in prop::sample::select(&[64usize, 100, 333, 4096, 1 << 20][..]),
    ) {
        let f = render(&lines, &layout, crlf, trailing);
        check_index(&f, &build(&f.bytes, chunk, 0).unwrap())?;
    }

    /// Adaptive mode (tiny node budget): containers deeper than the limit aren't
    /// stored, but every record still reads in full.
    #[test]
    fn adaptive_mode_keeps_every_record(
        lines in prop::collection::vec(line(), 1..24),
        chunk in prop::sample::select(&[64usize, 333, 4096][..]),
    ) {
        let f = render(&lines, &Layout::Minified, false, true);
        let index = build(&f.bytes, chunk, 24 * 8).unwrap();
        check_index(&f, &index)?;
    }

    /// Keys / values search over JSON Lines: inside valid lines, exactly the generator's
    /// tokens; invalid lines (unclosed strings included) never change that.
    #[test]
    fn scoped_search_matches_the_per_line_tokens(
        lines in prop::collection::vec(line(), 1..24),
        crlf in any::<bool>(),
        needle in prop::sample::select(&["a", "key", "\\\"", "e", "1", "\\\\", "u"][..]),
        keys in any::<bool>(),
        chunk in prop::sample::select(&[64usize, 4096, 8 << 20][..]),
    ) {
        let f = render(&lines, &Layout::Minified, crlf, true);
        let scope = if keys { Scope::Keys } else { Scope::Values };
        let mut want = Vec::new();
        let mut valid = Vec::new();
        for r in &f.records {
            let Some(values) = &r.values else { continue };
            valid.push(r.start as u64..r.end as u64);
            for (s, e) in tokens(&f.bytes, values, keys) {
                want.extend(literal_in(&f.bytes, s, e, needle.as_bytes()));
            }
        }
        let opts = SearchOptions {
            chunk_size: chunk,
            max_stored_results: usize::MAX,
            threads: Some(3),
            json_lines: true,
        };
        let q = SearchQuery { case_sensitive: true, scope, ..SearchQuery::new(needle) };
        let h = start_search(Arc::new(f.bytes.clone()), &q, opts, no_repaint()).unwrap();
        h.wait();
        let got: Vec<(u64, u64)> = (0..h.stored())
            .map(|i| h.get(i).unwrap())
            .map(|m| (m.offset, m.end()))
            .filter(|(s, _)| valid.iter().any(|r| r.contains(s)))
            .collect();
        want.sort_unstable();
        prop_assert_eq!(got, want, "{:?} {:?}", needle, scope);
    }

    /// JSONPath over JSON Lines: `$` is each valid record; results equal
    /// `serde_json_path` on every record, in record order.
    #[test]
    fn jsonpath_matches_serde_per_record(
        lines in prop::collection::vec(line(), 1..16),
        q in prop::sample::select(&[
            "$", "$.*", "$..*", "$[0]", "$[-1]", "$..[0]", "$[?@ == null]",
            "$[?@.a || @[0]]", "$..[?length(@) >= 2]", "$[?@ == $[0]]", "$[1:]",
        ][..]),
        chunk in prop::sample::select(&[64usize, 4096][..]),
    ) {
        // Duplicate names aren't I-JSON (serde keeps one of them): skip such files.
        if lines.iter().any(|l| matches!(l, Line::Valid(t) if has_duplicate_keys(t))) {
            return Ok(());
        }
        let f = render(&lines, &Layout::Minified, false, true);
        let index = build(&f.bytes, chunk, 0).unwrap();
        let path = serde_json_path::JsonPath::parse(q).unwrap();
        let mut want = Vec::new();
        for r in &f.records {
            if r.values.is_none() {
                continue;
            }
            // serde_json::Value can't hold numbers like 1E310: skip such files.
            let Ok(doc) = serde_json::from_slice::<Value>(&f.bytes[r.start..r.end]) else {
                return Ok(());
            };
            // Distinct nodes, in document order (Braceray reports each value once).
            let order = preorder(&doc);
            let mut found: Vec<&Value> = path.query(&doc).all();
            found.sort_by_key(|v| order.iter().position(|o| std::ptr::eq(*o, *v)));
            found.dedup_by(|a, b| std::ptr::eq(*a, *b));
            want.extend(found.into_iter().cloned());
        }
        let query = JsonPath::parse(q).unwrap();
        let got: Vec<Value> = select(&f.bytes, &index, &query, &CancelToken::new())
            .unwrap()
            .iter()
            .map(|c| serde_json::from_slice(c.value.slice(&f.bytes)).unwrap())
            .collect();
        prop_assert_eq!(got, want, "{}", q);
    }
}

/// Every node of `doc` in document order (pre-order).
fn preorder(doc: &Value) -> Vec<&Value> {
    let mut out = Vec::new();
    let mut stack = vec![doc];
    while let Some(v) = stack.pop() {
        out.push(v);
        match v {
            Value::Array(a) => stack.extend(a.iter().rev()),
            Value::Object(m) => stack.extend(m.values().rev()),
            _ => {}
        }
    }
    out
}

/// `(start, end)` of every key (with quotes) or every scalar value of a valid line.
fn tokens(bytes: &[u8], values: &[ValueInfo], keys: bool) -> Vec<(usize, usize)> {
    let mut out = BTreeSet::new();
    for v in values {
        if keys {
            if let Some(Seg::Key(k)) = v.path.last()
                && v.first != v.start
            {
                out.insert((v.first, v.first + k.len() + 2));
            }
        } else if !matches!(bytes[v.start], b'{' | b'[') {
            out.insert((v.start, v.end));
        }
    }
    out.into_iter().collect()
}

fn literal_in(bytes: &[u8], s: usize, e: usize, needle: &[u8]) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    let mut i = s;
    while i + needle.len() <= e {
        if &bytes[i..i + needle.len()] == needle {
            out.push((i as u64, (i + needle.len()) as u64));
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

#[test]
fn invalid_lines_fixture_lists_exact_positions() {
    let text = "{\"id\":1}\n{\"id\":2,}\n\n[1,2\r\n{\"id\":4}\n  tru  \n\"ok\"\n{\"a\" 1}";
    let index = build(text.as_bytes(), 4096, 0).unwrap();
    let records = index.records().unwrap();
    assert_eq!(records.len(), 7);
    let errors: Vec<(u64, u64, u64)> = records
        .errors()
        .iter()
        .map(|e| {
            let j = e.to_json_error(text.as_bytes(), index.lines());
            (e.record(), j.line, j.column)
        })
        .collect();
    // (record, line, column): `}` after a comma, the line end of `[1,2` (after its `\r`),
    // the end of `tru`, the `1` where `:` belongs.
    assert_eq!(errors, [(1, 2, 9), (2, 4, 6), (4, 6, 6), (6, 8, 6)]);
    let nav = Navigator::new(text.as_bytes(), &index);
    let ids: Vec<&[u8]> = [0, 3]
        .iter()
        .map(|&k| nav.record(k).unwrap().value.slice(text.as_bytes()))
        .collect();
    assert_eq!(ids, [&b"{\"id\":1}"[..], b"{\"id\":4}"]);
    assert_eq!(nav.record(2).unwrap().value.slice(text.as_bytes()), b"[1,2");
    assert_eq!(nav.record(4).unwrap().value.slice(text.as_bytes()), b"tru");
}

#[test]
fn empty_and_blank_files_have_no_records() {
    for text in ["", "\n", " \r\n\t\n"] {
        let index = build(text.as_bytes(), 64, 0).unwrap();
        assert!(index.records().unwrap().is_empty(), "{text:?}");
        let nav = Navigator::new(text.as_bytes(), &index);
        let c = nav.container_of(&nav.root().unwrap()).unwrap();
        assert_eq!(nav.child_count(&c), 0);
        assert!(nav.children(&c, 0..10).is_empty());
    }
}

#[test]
fn bookmark_paths_resolve_through_the_records_array() {
    let text = b"{\"user\":{\"id\":7}}\n[10,20]\n{oops\n\"x\"\n";
    let index = build(text, 4096, 0).unwrap();
    let nav = Navigator::new(text, &index);
    let paths = [
        "$[0].user.id",
        "$[1][1]",
        "$[3]",
        "$[9]",
        "$[0].nope",
        "$..id",
    ];
    let queries = paths.map(|p| JsonPath::parse(p).unwrap());
    let found = resolve_paths(text, &index, &queries, &CancelToken::new()).unwrap();
    let texts: Vec<Option<&[u8]>> = found
        .iter()
        .map(|c| c.map(|c| c.value.slice(text)))
        .collect();
    assert_eq!(
        texts,
        [
            Some(&b"7"[..]),
            Some(b"20"),
            Some(b"\"x\""),
            None,
            None,
            None
        ]
    );
    // path_of gives exactly that address back.
    let id_at = text.iter().position(|&b| b == b'7').unwrap() as u64;
    let path = nav.path_of(&nav.node_at_offset(id_at));
    assert_eq!(normalized_path(text, &path), "$[0]['user']['id']");
}

#[test]
fn jsonpath_root_is_each_record_and_skips_invalid_lines() {
    let text =
        b"{\"level\":\"info\"}\n{\"level\":\"warn\",\"n\":1}\n{\"level\":\n{\"level\":\"error\"}\n";
    let index = build(text, 64, 0).unwrap();
    let q = JsonPath::parse("$.level").unwrap();
    let found = select(text, &index, &q, &CancelToken::new()).unwrap();
    let texts: Vec<&[u8]> = found.iter().map(|c| c.value.slice(text)).collect();
    assert_eq!(texts, [&b"\"info\""[..], b"\"warn\"", b"\"error\""]);
}

#[test]
fn cancelled_build_stops() {
    let text = b"{\"a\":1}\n".repeat(10_000);
    let cancel = CancelToken::new();
    cancel.cancel();
    let opts = IndexOptions {
        json_lines: true,
        chunk_size: 4096,
        ..IndexOptions::default()
    };
    assert!(matches!(
        build_bytes(&text, &opts, &cancel, &Progress::default()),
        Err(Error::Cancelled)
    ));
}

#[test]
fn progress_reaches_the_end() {
    let text = b"[1,2,3]\n".repeat(5_000);
    let progress = Progress::default();
    let opts = IndexOptions {
        json_lines: true,
        chunk_size: 4096,
        ..IndexOptions::default()
    };
    build_bytes(&text, &opts, &CancelToken::new(), &progress).unwrap();
    assert_eq!(progress.done(), progress.total());
    assert!(progress.total() > 0);
}

/// `true` if some object of `t` has the same key twice, compared decoded: `"\ud83d\ude00"`
/// and `"😀"` are one key (serde keeps only one of them).
fn has_duplicate_keys(t: &J) -> bool {
    let mut stack = vec![t];
    while let Some(t) = stack.pop() {
        match t {
            J::Arr(items) => stack.extend(items),
            J::Obj(members) => {
                let mut seen = BTreeSet::new();
                let decoded = |k: &String| {
                    serde_json::from_str::<String>(&format!("\"{k}\""))
                        .unwrap_or_else(|_| k.clone())
                };
                if !members.iter().all(|(k, _)| seen.insert(decoded(k))) {
                    return true;
                }
                stack.extend(members.iter().map(|(_, v)| v));
            }
            _ => {}
        }
    }
    false
}

#[test]
fn json_fixtures_are_not_detected_as_json_lines() {
    let mut checked = 0;
    for dir in ["valid", "generated", "invalid"] {
        for entry in std::fs::read_dir(common::fixture(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "json")
                || path.to_string_lossy().ends_with(".manifest.json")
            {
                continue;
            }
            let Ok(doc) = braceray_core::Document::open(&path) else {
                continue;
            };
            assert_ne!(
                doc.sniff(),
                braceray_core::Sniff::NdJson,
                "{}",
                path.display()
            );
            checked += 1;
        }
    }
    assert!(checked > 20, "{checked}");
}

#[test]
fn logs_fixture_is_detected_and_matches_its_manifest() {
    let path = common::fixture("generated/logs_16k.ndjson");
    let doc = braceray_core::Document::open(&path).unwrap();
    assert_eq!(doc.sniff(), braceray_core::Sniff::NdJson);
    assert!(braceray_core::document::has_json_lines_extension(&path));
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(path.with_extension("ndjson.manifest.json")).unwrap(),
    )
    .unwrap();
    let index = build(doc.bytes(), 4096, 0).unwrap();
    let records = index.records().unwrap();
    assert_eq!(records.len(), manifest["records"].as_u64().unwrap());
    assert!(records.errors().is_empty());
    // Every line is one record; JSONPath `$.seq` gives 0, 1, 2, …
    let q = JsonPath::parse("$.seq").unwrap();
    let seqs: Vec<u64> = select(doc.bytes(), &index, &q, &CancelToken::new())
        .unwrap()
        .iter()
        .map(|c| {
            std::str::from_utf8(c.value.slice(doc.bytes()))
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect();
    assert_eq!(seqs, (0..records.len()).collect::<Vec<_>>());
}

/// Pretty text of `bytes` from `start` (every row, as text).
fn pretty_text(bytes: &[u8], start: braceray_core::pretty::PrettyPos) -> Vec<String> {
    use braceray_core::pretty::{PrettyOptions, pretty_lines};
    pretty_lines(bytes, start, usize::MAX, &PrettyOptions::default())
        .iter()
        .map(|l| {
            let mut out = Vec::new();
            l.write_text(bytes, 2, &mut out);
            String::from_utf8(out).unwrap()
        })
        .collect()
}

#[test]
fn pretty_mode_formats_each_record_and_anchors_at_records() {
    use braceray_core::pretty::{PrettyOptions, PrettyPos, Seek, anchor_before, seek};
    let records: [&[u8]; 4] = [
        br#"{"a":1,"b":[1,2]}"#,
        b"7",
        br#"  {"c":{}}"#,
        br#"["x",{"y":null}]"#,
    ];
    let mut bytes = Vec::new();
    for (i, r) in records.iter().enumerate() {
        bytes.extend_from_slice(r);
        bytes.extend_from_slice(if i == 1 { b"\n\n" } else { b"\r\n" });
    }
    let index = build(&bytes, 4096, 0).unwrap();
    let nav = Navigator::new(&bytes, &index);
    // The stream equals every record pretty-printed on its own, in order.
    let want: Vec<String> = records
        .iter()
        .flat_map(|r| pretty_text(r, PrettyPos::START))
        .collect();
    assert_eq!(pretty_text(&bytes, PrettyPos::START), want);
    // From any offset: the anchor lies in the same record (never back at the file start
    // for a later record), and seeking from it finds the same row as from the start.
    let opts = PrettyOptions::default();
    let starts = index.records().unwrap().starts();
    for x in 0..bytes.len() as u64 {
        let a = anchor_before(&nav, x);
        let k = starts.partition_point(|&s| s <= x) - 1;
        assert!(a.offset >= starts[k] && a.offset <= x, "{x}: {a:?}");
        let Seek::Found(from_anchor) = seek(&bytes, a, x, usize::MAX, &opts) else {
            panic!("{x}")
        };
        let Seek::Found(from_start) = seek(&bytes, PrettyPos::START, x, usize::MAX, &opts) else {
            panic!("{x}")
        };
        // Same row: same text and end (a row from the anchor may start a few blank bytes
        // later, after the previous record's line break).
        let row = |p| pretty_text_one(&bytes, p);
        assert_eq!(row(from_anchor), row(from_start), "{x}");
    }
}

fn pretty_text_one(bytes: &[u8], p: braceray_core::pretty::PrettyPos) -> (String, u64) {
    let l = &braceray_core::pretty::pretty_lines(bytes, p, 1, &Default::default())[0];
    let mut out = Vec::new();
    l.write_text(bytes, 2, &mut out);
    (String::from_utf8(out).unwrap(), l.source_span().end)
}

#[test]
fn parallel_query_job_equals_select_for_any_unit_size() {
    use braceray_core::jsonpath::start_query;
    let mut text = String::new();
    for i in 0..400 {
        if i % 37 == 3 {
            text.push_str("{\"level\": \"cut\n");
        } else {
            text.push_str(&format!(
                "{{\"level\":\"l{i}\",\"n\":[{i},{{\"level\":{i}}}]}}\n"
            ));
        }
    }
    let bytes = Arc::new(text.into_bytes());
    let index = Arc::new(build(&bytes, 4096, 0).unwrap());
    for q in [
        "$.level",
        "$..level",
        "$.n[?@.level > 300]",
        "$[?@[0] == 7]",
    ] {
        let query = JsonPath::parse(q).unwrap();
        let want: Vec<u64> = select(&bytes, &index, &query, &CancelToken::new())
            .unwrap()
            .iter()
            .map(|c| c.value.start)
            .collect();
        assert!(!want.is_empty(), "{q}");
        for chunk in [1usize, 100, 1000, 1 << 20] {
            let opts = SearchOptions {
                chunk_size: chunk,
                max_stored_results: usize::MAX,
                threads: Some(3),
                json_lines: true,
            };
            let h = start_query(
                Arc::clone(&bytes),
                Arc::clone(&index),
                &query,
                opts,
                no_repaint(),
            );
            h.wait();
            let got: Vec<u64> = (0..h.stored()).map(|i| h.get(i).unwrap().offset).collect();
            assert_eq!(got, want, "{q} chunk {chunk}");
            assert_eq!(h.count(), want.len() as u64);
        }
    }
}
