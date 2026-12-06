//! Unit tests of the diff (more in `tests/diff.rs`). `PAR_MIN` is tiny here, so every
//! container above 256 bytes is hashed by the parallel path.

use super::hash::{Hasher, Ticker, hash_document, hash_span};
use super::*;
use crate::index::{IndexOptions, build_bytes};
use crate::nav::Navigator;
use crate::path::jsonpath;

fn index(bytes: &[u8], adaptive: bool) -> crate::Index {
    let opts = IndexOptions {
        chunk_size: 64,
        memory_budget: if adaptive { 1 } else { 0 },
        json_lines: bytes.first() == Some(&b'#'),
        ..IndexOptions::default()
    };
    build_bytes(bytes, &opts, &CancelToken::new(), &Progress::default()).unwrap()
}

fn path(nav: &Navigator<'_>, span: Option<Span>) -> String {
    span.map_or_else(String::new, |s| {
        jsonpath(nav.bytes(), &nav.path_of(&nav.node_at_offset(s.start)))
    })
}

/// `(kind, path in A or B)` for every entry.
fn run_with(a: &str, b: &str, opts: &DiffOptions, adaptive: bool) -> Vec<(DiffKind, String)> {
    let (ia, ib) = (index(a.as_bytes(), adaptive), index(b.as_bytes(), adaptive));
    let (na, nb) = (
        Navigator::new(a.as_bytes(), &ia),
        Navigator::new(b.as_bytes(), &ib),
    );
    let d = diff(&na, &nb, opts, &CancelToken::new(), &Progress::default()).unwrap();
    assert_eq!(d.counts.total(), d.entries.len() as u64);
    d.entries
        .iter()
        .map(|e| {
            let p = match e.left {
                Some(_) => path(&na, e.left),
                None => path(&nb, e.right),
            };
            (e.kind, p)
        })
        .collect()
}

fn run(a: &str, b: &str, opts: &DiffOptions) -> Vec<(DiffKind, String)> {
    let full = run_with(a, b, opts, false);
    assert_eq!(full, run_with(a, b, opts, true), "adaptive index differs");
    full
}

fn kinds(v: &[(DiffKind, String)]) -> Vec<(DiffKind, &str)> {
    v.iter().map(|(k, p)| (*k, p.as_str())).collect()
}

use DiffKind::*;

#[test]
fn whitespace_never_counts() {
    let a = r#"{"a":[1,2,{"b":null}],"s":"x y"}"#;
    let b = "{\n  \"a\" : [ 1 , 2 , { \"b\" : null } ] ,\n  \"s\" : \"x y\"\n}\n";
    assert!(run(a, b, &DiffOptions::default()).is_empty());
}

#[test]
fn key_order_is_ignored_or_reported() {
    let a = r#"{"x": {"a": 1, "b": 2}, "y": 3}"#;
    let b = r#"{"y": 3, "x": {"b": 2, "a": 1}}"#;
    assert!(run(a, b, &DiffOptions::default()).is_empty());
    let strict = DiffOptions {
        ignore_key_order: false,
        ..DiffOptions::default()
    };
    assert_eq!(
        kinds(&run(a, b, &strict)),
        [(Reordered, "$"), (Reordered, "$.x")]
    );
}

#[test]
fn scalars_types_members_and_tails() {
    let a = r#"{"n": 1, "s": "a", "t": [1], "gone": 0, "arr": [1, 2, 3]}"#;
    let b = r#"{"n": 2, "s": "a", "t": {"0": 1}, "arr": [1, 5], "new": null}"#;
    assert_eq!(
        kinds(&run(a, b, &DiffOptions::default())),
        [
            (Changed, "$.n"),
            (TypeChanged, "$.t"),
            (Removed, "$.gone"),
            (Changed, "$.arr[1]"),
            (Removed, "$.arr[2]"),
            (Added, "$.new"),
        ]
    );
}

#[test]
fn numbers_by_value_option() {
    let (a, b) = ("[1, 2.50, 1e3, 7]", "[1.0, 2.5, 1000, 8]");
    assert_eq!(run(a, b, &DiffOptions::default()).len(), 4);
    let by_value = DiffOptions {
        numbers_by_value: true,
        ..DiffOptions::default()
    };
    assert_eq!(kinds(&run(a, b, &by_value)), [(Changed, "$[3]")]);
}

#[test]
fn arrays_by_key_field() {
    let a = r#"[{"id": 1, "v": "a"}, {"id": 2, "v": "b"}, {"id": 3, "v": "c"}]"#;
    let b = r#"[{"id": 3, "v": "c"}, {"id": 4, "v": "d"}, {"id": 1, "v": "A"}]"#;
    let by_key = DiffOptions {
        arrays: ArrayMode::Key("id".into()),
        ..DiffOptions::default()
    };
    assert_eq!(
        kinds(&run(a, b, &by_key)),
        [(Changed, "$[0].v"), (Removed, "$[1]"), (Added, "$[1]")]
    );
    // By index, every element differs.
    assert_eq!(run(a, b, &DiffOptions::default()).len(), 6);
}

#[test]
fn arrays_by_lcs() {
    let a = r#"[{"k": 1}, {"k": 2}, {"k": 3}, {"k": 4}]"#;
    let b = r#"[{"k": 1}, {"k": 9}, {"k": 2}, {"k": 3}, {"k": 5}]"#;
    let lcs = DiffOptions {
        arrays: ArrayMode::Lcs,
        ..DiffOptions::default()
    };
    assert_eq!(
        kinds(&run(a, b, &lcs)),
        [(Added, "$[1]"), (Changed, "$[3].k")]
    );
}

#[test]
fn json_lines_and_arrays_compare_by_records() {
    // '#' marks the JSON Lines fixtures (see `index`); the comment line is invalid there.
    let a = "#\n{\"a\": 1}\n{\"a\": 2}\n";
    let b = "#\n{\"a\": 1}\n{\"a\": 3}\n[]\n";
    assert_eq!(
        kinds(&run(a, b, &DiffOptions::default())),
        [(Changed, "$[2].a"), (Added, "$[3]")]
    );
}

#[test]
fn invalid_documents_are_not_compared() {
    let ia = index(b"[1, 2", false);
    let ib = index(b"[1, 2]", false);
    let (na, nb) = (
        Navigator::new(b"[1, 2", &ia),
        Navigator::new(b"[1, 2]", &ib),
    );
    let e = diff(
        &na,
        &nb,
        &DiffOptions::default(),
        &CancelToken::new(),
        &Progress::default(),
    )
    .unwrap_err();
    assert!(e.to_string().contains("file A is not valid JSON"), "{e}");
}

#[test]
fn parallel_and_sequential_hashes_agree() {
    let mut doc = String::from("{\"list\": [");
    for i in 0..400 {
        if i > 0 {
            doc.push(',');
        }
        doc.push_str(&format!(
            r#"{{"id": {i}, "tags": ["a", "b"], "o": {{"x": {i}}}}}"#
        ));
    }
    doc.push_str("], \"n\": 1}");
    for ordered in [false, true] {
        let hasher = Hasher {
            ordered_objects: ordered,
            numbers_by_value: false,
            seed: 42,
        };
        let ix = index(doc.as_bytes(), false);
        let nav = Navigator::new(doc.as_bytes(), &ix);
        let par = hash_document(&nav, &hasher, &CancelToken::new(), &Progress::default()).unwrap();
        let all = Span {
            start: 0,
            end: doc.len() as u64,
        };
        let seq = hash_span(doc.as_bytes(), all, &hasher, None, &mut Ticker::none()).unwrap();
        assert_eq!(par.root, seq);
        for (i, node) in ix.nodes().iter().enumerate() {
            let span = Span {
                start: node.start(),
                end: node.end() + 1,
            };
            let h = hash_span(doc.as_bytes(), span, &hasher, None, &mut Ticker::none()).unwrap();
            assert_eq!(par.nodes[i], h, "node {i}");
        }
    }
}

#[test]
fn entries_are_capped_with_exact_counts() {
    let a = format!(
        "[{}]",
        (0..50).map(|i| i.to_string()).collect::<Vec<_>>().join(",")
    );
    let b = format!(
        "[{}]",
        (0..50)
            .map(|i| (i + 1).to_string())
            .collect::<Vec<_>>()
            .join(",")
    );
    let (ia, ib) = (index(a.as_bytes(), false), index(b.as_bytes(), false));
    let (na, nb) = (
        Navigator::new(a.as_bytes(), &ia),
        Navigator::new(b.as_bytes(), &ib),
    );
    let opts = DiffOptions {
        max_entries: 10,
        ..DiffOptions::default()
    };
    let d = diff(&na, &nb, &opts, &CancelToken::new(), &Progress::default()).unwrap();
    assert_eq!(
        (d.entries.len(), d.counts.changed, d.capped),
        (10, 50, true)
    );
}

#[test]
fn cancel_stops_the_diff() {
    let a = "[1, 2]";
    let (ia, ib) = (index(a.as_bytes(), false), index(b"[1, 3]", false));
    let (na, nb) = (
        Navigator::new(a.as_bytes(), &ia),
        Navigator::new(b"[1, 3]", &ib),
    );
    let cancel = CancelToken::new();
    cancel.cancel();
    let r = diff(
        &na,
        &nb,
        &DiffOptions::default(),
        &cancel,
        &Progress::default(),
    );
    assert!(matches!(r, Err(Error::Cancelled)));
}

#[test]
fn json_export_lists_paths_and_values() {
    let a = r#"{"list": [{"id": 1, "v": 1}, {"id": 2}], "x": "a"}"#;
    let b = r#"{"list": [{"id": 2}, {"id": 1, "v": 2}], "y": [1]}"#;
    let (ia, ib) = (index(a.as_bytes(), false), index(b.as_bytes(), false));
    let (na, nb) = (
        Navigator::new(a.as_bytes(), &ia),
        Navigator::new(b.as_bytes(), &ib),
    );
    let opts = DiffOptions {
        arrays: ArrayMode::Key("id".into()),
        ..DiffOptions::default()
    };
    let (c, p) = (CancelToken::new(), Progress::default());
    let d = diff(&na, &nb, &opts, &c, &p).unwrap();
    let mut out = Vec::new();
    let n = write_export(
        &na,
        &nb,
        &d,
        ExportFormat::Json,
        &mut out,
        "x".as_ref(),
        &c,
        &p,
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(n, 3);
    assert_eq!(
        v,
        serde_json::json!([
            {"kind": "changed", "path": "$.list[0].v", "path_b": "$.list[1].v", "a": 1, "b": 2},
            {"kind": "removed", "path": "$.x", "a": "a"},
            {"kind": "added", "path": "$.y", "b": [1]},
        ])
    );
}

#[test]
fn suggested_keys_need_presence_and_unique_values() {
    let doc = r#"[{"name": "a", "id": 1, "k": 1}, {"name": "b", "id": 2, "k": 1}, {"name": "c", "id": 3, "k": 2}]"#;
    let ix = index(doc.as_bytes(), false);
    let nav = Navigator::new(doc.as_bytes(), &ix);
    assert_eq!(
        suggest_key_fields(&nav, &CancelToken::new()).unwrap(),
        ["id", "name"]
    );
}

#[test]
fn json_lines_root_exports_without_recursing() {
    // One record spanning the whole file: its span equals the records root's.
    let a = "{\"a\": 1}";
    let opts = IndexOptions {
        json_lines: true,
        ..IndexOptions::default()
    };
    let (c, p) = (CancelToken::new(), Progress::default());
    let ia = build_bytes(a.as_bytes(), &opts, &c, &p).unwrap();
    // An object root: the whole records root is the (type changed) value of A.
    let ib = index(b"{\"x\": 1}", false);
    let (na, nb) = (
        Navigator::new(a.as_bytes(), &ia),
        Navigator::new(b"{\"x\": 1}", &ib),
    );
    let d = diff(&na, &nb, &DiffOptions::default(), &c, &p).unwrap();
    for format in [ExportFormat::Json, ExportFormat::Patch] {
        let mut out = Vec::new();
        write_export(&na, &nb, &d, format, &mut out, "x".as_ref(), &c, &p).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert!(v.is_array());
    }
    let mut out = Vec::new();
    write_export(
        &na,
        &nb,
        &d,
        ExportFormat::Json,
        &mut out,
        "x".as_ref(),
        &c,
        &p,
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v[0]["a"], serde_json::json!([{"a": 1}]));
}
