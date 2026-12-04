//! Step 16b table tests: columns, cells, sort and the match filter against serde
//! oracles on generated arrays (objects with missing keys, nested values, non-object
//! elements), in full and adaptive indexes, and on JSON Lines.

mod common;

use std::cmp::Ordering;

use braceray_core::index::{Index, IndexOptions, build_bytes};
use braceray_core::nav::{Container, Navigator};
use braceray_core::table::{
    ColumnKey, Columns, Discovery, NotTable, SortOrder, TableRow, discover_columns, rows,
    rows_if_ready, rows_with_matches, sort_rows, table_source, write_tsv,
};
use braceray_core::{CancelToken, Error, Progress};
use common::{J, json_tree, layout, serialize};
use proptest::prelude::*;
use serde_json::Value;

/// Encoded key bodies; all decode to different texts.
const KEYS: &[&str] = &[
    "id",
    "name",
    "a",
    "b\\n",
    "caf\\u00e9",
    "x y",
    "Ереван",
    "z",
];

/// `tree` without number exponents (serde rejects `1e999` as out of range).
fn tame(tree: J) -> J {
    match tree {
        J::Num(n) => J::Num(n.split(['e', 'E']).next().unwrap_or("0").to_owned()),
        J::Arr(v) => J::Arr(v.into_iter().map(tame).collect()),
        J::Obj(v) => J::Obj(v.into_iter().map(|(k, x)| (k, tame(x))).collect()),
        other => other,
    }
}

fn value() -> impl Strategy<Value = J> {
    json_tree().prop_map(tame)
}

fn element() -> impl Strategy<Value = J> {
    let object =
        prop::collection::vec((prop::sample::select(KEYS), value()), 0..6).prop_map(|members| {
            let mut seen = Vec::new();
            J::Obj(
                members
                    .into_iter()
                    .filter(|(k, _)| {
                        let new = !seen.contains(k);
                        seen.push(*k);
                        new
                    })
                    .map(|(k, v)| (k.to_owned(), v))
                    .collect(),
            )
        });
    // Non-object elements: no objects (their duplicate keys would count differently).
    let other = value().prop_filter("not an object", |j| !matches!(j, J::Obj(_)));
    prop_oneof![4 => object, 1 => other]
}

fn index(bytes: &[u8], adaptive: bool) -> Index {
    let opts = IndexOptions {
        memory_budget: if adaptive { 1 } else { u64::MAX },
        ..IndexOptions::default()
    };
    build_bytes(bytes, &opts, &CancelToken::new(), &Progress::default()).unwrap()
}

fn columns(nav: &Navigator<'_>, array: &Container, mode: Discovery) -> Columns {
    discover_columns(nav, array, mode, &CancelToken::new(), &Progress::default()).unwrap()
}

/// Oracle columns: (name, count) in first-seen order.
fn oracle_columns(elements: &[Value]) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = Vec::new();
    let mut bump = |name: &str| match out.iter_mut().find(|(n, _)| n == name) {
        Some(e) => e.1 += 1,
        None => out.push((name.to_owned(), 1)),
    };
    for e in elements {
        match e {
            Value::Object(m) => m.keys().for_each(|k| bump(k)),
            _ => bump("(value)"),
        }
    }
    out
}

fn names(cols: &Columns) -> Vec<(String, u64)> {
    cols.as_slice()
        .iter()
        .map(|c| (c.name.clone(), c.count))
        .collect()
}

fn parse(raw: &[u8]) -> Value {
    serde_json::from_slice(raw).unwrap()
}

/// Checks every cell of `got` against the serde elements.
fn check_rows(bytes: &[u8], cols: &Columns, got: &[TableRow], elements: &[Value]) {
    assert_eq!(got.len(), elements.len());
    for (row, want) in got.iter().zip(elements) {
        assert_eq!(parse(row.element.value.slice(bytes)), *want);
        for (id, col) in cols.as_slice().iter().enumerate() {
            let expected = match (&col.key, want) {
                (ColumnKey::Value, Value::Object(_)) => None,
                (ColumnKey::Value, v) => Some(v.clone()),
                (ColumnKey::Member(_), Value::Object(m)) => m.get(&col.name).cloned(),
                (ColumnKey::Member(_), _) => None,
            };
            let cell = row.cells[id].map(|c| parse(c.value.slice(bytes)));
            assert_eq!(cell, expected, "row {} column {}", row.index, col.name);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(192))]

    /// Columns and cells equal the serde oracle, full and adaptive, from both row
    /// readers; the sample of a small array is the full result.
    #[test]
    fn columns_and_cells_match_serde(
        elements in prop::collection::vec(element(), 0..40),
        lay in layout(),
        adaptive in any::<bool>(),
    ) {
        let (bytes, _) = serialize(&J::Arr(elements), &lay);
        let values = match parse(&bytes) { Value::Array(v) => v, _ => unreachable!() };
        let idx = index(&bytes, adaptive);
        let nav = Navigator::new(&bytes, &idx);
        let array = nav.root_container().unwrap();

        let full = columns(&nav, &array, Discovery::Full);
        prop_assert_eq!(names(&full), oracle_columns(&values));
        prop_assert!(full.is_exact());
        prop_assert_eq!(full.total_rows(), values.len() as u64);
        let sample = columns(&nav, &array, Discovery::Sample);
        prop_assert_eq!(names(&sample), names(&full));
        // Small arrays fit in the sample's head: every element was seen.
        prop_assert!(sample.is_exact());

        let all: Vec<u64> = (0..values.len() as u64).collect();
        let worker = rows(&nav, &array, &full, &all, &CancelToken::new()).unwrap();
        check_rows(&bytes, &full, &worker, &values);

        let mut ready = rows_if_ready(&nav, &array, &full, &all);
        for c in &ready.pending {
            nav.prepare(c, &CancelToken::new()).unwrap();
        }
        if !ready.pending.is_empty() {
            ready = rows_if_ready(&nav, &array, &full, &all);
        }
        prop_assert!(ready.pending.is_empty());
        prop_assert_eq!(&ready.rows, &worker);

        // Arbitrary order (a sorted view) gives the same rows.
        let rev: Vec<u64> = all.iter().rev().copied().collect();
        let back = rows(&nav, &array, &full, &rev, &CancelToken::new()).unwrap();
        prop_assert!(back.iter().rev().eq(worker.iter()));
    }

    /// `rows_with_matches` = the elements whose span holds an offset.
    #[test]
    fn match_filter_matches_spans(
        elements in prop::collection::vec(element(), 1..30),
        lay in layout(),
        picks in prop::collection::vec(any::<prop::sample::Index>(), 0..20),
    ) {
        let (bytes, _) = serialize(&J::Arr(elements), &lay);
        let idx = index(&bytes, false);
        let nav = Navigator::new(&bytes, &idx);
        let array = nav.root_container().unwrap();
        let mut offsets: Vec<u64> = picks.iter().map(|p| p.index(bytes.len()) as u64).collect();
        offsets.sort_unstable();
        let spans = nav.children(&array, 0..u64::MAX);
        let want: Vec<u64> = spans
            .iter()
            .enumerate()
            .filter(|(_, c)| offsets.iter().any(|&o| c.value.contains(o)))
            .map(|(i, _)| i as u64)
            .collect();
        prop_assert_eq!(rows_with_matches(&nav, &array, &offsets, &CancelToken::new()).unwrap(), want);
    }
}

/// Sort values: numbers, plain strings (sharing long prefixes), bools, null, nested,
/// missing.
#[derive(Debug, Clone)]
enum P {
    Missing,
    Json(&'static str),
}

fn sort_value() -> impl Strategy<Value = P> {
    prop::sample::select(
        &[
            P::Missing,
            P::Json("null"),
            P::Json("true"),
            P::Json("false"),
            P::Json("0"),
            P::Json("-0.0"),
            P::Json("-12.5"),
            P::Json("3"),
            P::Json("3.0"),
            P::Json("1e3"),
            P::Json("12345678901234567890"),
            P::Json("\"\""),
            P::Json("\"a\""),
            P::Json("\"B\""),
            P::Json("\"Ереван\""),
            P::Json("\"long-prefix-0001\""),
            P::Json("\"long-prefix-0002\""),
            P::Json("\"long-prefix-\""),
            P::Json("\"long-prefi\""),
            P::Json("{\"x\": 1}"),
            P::Json("[1, 2]"),
            P::Json("[]"),
        ][..],
    )
}

fn class(v: Option<&Value>) -> u8 {
    match v {
        Some(Value::Number(_)) => 0,
        Some(Value::String(_)) => 1,
        Some(Value::Bool(false)) => 2,
        Some(Value::Bool(true)) => 3,
        Some(Value::Object(_)) => 4,
        Some(Value::Array(_)) => 5,
        Some(Value::Null) => 6,
        None => 7,
    }
}

fn oracle_sort(values: &[Option<Value>], desc: bool) -> Vec<u32> {
    let mut rows: Vec<u32> = (0..values.len() as u32).collect();
    rows.sort_by(|&a, &b| {
        let (va, vb) = (values[a as usize].as_ref(), values[b as usize].as_ref());
        let (ca, cb) = (class(va), class(vb));
        let o = if ca >= 6 || cb >= 6 {
            return ca.cmp(&cb).then(a.cmp(&b));
        } else if ca != cb {
            ca.cmp(&cb)
        } else {
            match (va.unwrap(), vb.unwrap()) {
                (Value::Number(x), Value::Number(y)) => x
                    .as_f64()
                    .unwrap()
                    .partial_cmp(&y.as_f64().unwrap())
                    .unwrap(),
                (Value::String(x), Value::String(y)) => x.cmp(y),
                _ => Ordering::Equal,
            }
        };
        if desc { o.reverse() } else { o }.then(a.cmp(&b))
    });
    rows
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// The permutation equals a stable sort of the serde values, both directions;
    /// non-object elements count as missing for a member column.
    #[test]
    fn sort_matches_serde(
        cells in prop::collection::vec((sort_value(), any::<bool>()), 0..60),
        adaptive in any::<bool>(),
        desc in any::<bool>(),
    ) {
        let mut text = String::from("[");
        let mut values = Vec::new();
        for (i, (p, object)) in cells.iter().enumerate() {
            if i > 0 {
                text.push_str(",\n");
            }
            match (p, object) {
                (P::Json(v), true) => {
                    text.push_str(&format!("{{\"q\": {i}, \"p\": {v}}}"));
                    values.push(Some(serde_json::from_str::<Value>(v).unwrap()));
                }
                (P::Missing, true) => {
                    text.push_str(&format!("{{\"q\": {i}}}"));
                    values.push(None);
                }
                _ => {
                    text.push_str("[\"not an object\"]");
                    values.push(None);
                }
            }
        }
        text.push(']');
        let bytes = text.into_bytes();
        let idx = index(&bytes, adaptive);
        let nav = Navigator::new(&bytes, &idx);
        let array = nav.root_container().unwrap();
        let cols = columns(&nav, &array, Discovery::Full);
        let order = if desc { SortOrder::Descending } else { SortOrder::Ascending };
        match cols.member_column(b"p") {
            Some(p) => {
                let got = sort_rows(&nav, &array, &cols, p, order, &CancelToken::new(), &Progress::default()).unwrap();
                prop_assert_eq!(got, oracle_sort(&values, desc));
            }
            None => prop_assert!(values.iter().all(Option::is_none)),
        }
    }
}

/// More than `SAMPLE_HEAD` elements: keys seen only late are missed by the sample but
/// found by the full scan; the head's columns are a prefix of the full order, and the
/// sample is a subset with the same relative order.
#[test]
fn sample_is_prefix_consistent_subset() {
    let mut text = String::from("[");
    for i in 0..40_000u32 {
        if i > 0 {
            text.push(',');
        }
        text.push_str(&format!("{{\"id\": {i}, \"v\": {}", i % 7));
        if i == 25_000 {
            text.push_str(", \"rare_late\": 1"); // not at a checkpoint: only the full scan
        }
        if i == 20_480 {
            text.push_str(", \"at_checkpoint\": 1"); // 20 × 1024: in the spread sample
        }
        if i % 1000 == 999 {
            text.push_str(", \"sometimes\": true");
        }
        text.push('}');
    }
    text.push(']');
    let bytes = text.into_bytes();
    let idx = index(&bytes, false);
    let nav = Navigator::new(&bytes, &idx);
    let array = nav.root_container().unwrap();
    let full = columns(&nav, &array, Discovery::Full);
    let sample = columns(&nav, &array, Discovery::Sample);
    let full_names: Vec<_> = full.as_slice().iter().map(|c| c.name.as_str()).collect();
    let sample_names: Vec<_> = sample.as_slice().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        full_names,
        ["id", "v", "sometimes", "at_checkpoint", "rare_late"]
    );
    assert_eq!(sample_names, ["id", "v", "sometimes", "at_checkpoint"]);
    assert!(!sample.is_exact());
    assert_eq!(sample.total_rows(), 40_000);
    assert!(sample.scanned_rows() > 10_000 && sample.scanned_rows() < 11_100);
    // "sometimes" is in 1 of 1000 elements: rare, so displayed last.
    assert_eq!(full.display_order(), [0, 1, 2, 3, 4]); // all rare ones keep their order
    assert_eq!(full.get(2).unwrap().count, 40);
    let order: Vec<_> = full
        .display_order()
        .into_iter()
        .map(|i| full_names[i])
        .collect();
    assert_eq!(&order[..2], ["id", "v"]);
}

#[test]
fn rare_columns_go_last() {
    let mut text = String::from("[");
    for i in 0..300 {
        if i > 0 {
            text.push(',');
        }
        if i == 0 {
            text.push_str("{\"rare\": 1, \"id\": 0}");
        } else {
            text.push_str(&format!("{{\"id\": {i}, \"name\": \"n\"}}"));
        }
    }
    text.push(']');
    let bytes = text.into_bytes();
    let idx = index(&bytes, false);
    let nav = Navigator::new(&bytes, &idx);
    let cols = columns(&nav, &nav.root_container().unwrap(), Discovery::Sample);
    let names: Vec<_> = cols.as_slice().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["rare", "id", "name"]);
    assert_eq!(cols.display_order(), [1, 2, 0]);
}

#[test]
fn json_lines_rows_and_invalid_records() {
    let bytes = b"{\"a\": 1}\n{oops\n\n{\"b\": \"x\", \"a\": 2}\r\n7\n".to_vec();
    let opts = IndexOptions {
        json_lines: true,
        ..IndexOptions::default()
    };
    let idx = build_bytes(&bytes, &opts, &CancelToken::new(), &Progress::default()).unwrap();
    let nav = Navigator::new(&bytes, &idx);
    let root = nav.root().unwrap();
    let array = table_source(&nav, &root).unwrap();
    let cols = columns(&nav, &array, Discovery::Sample);
    let names: Vec<_> = cols.as_slice().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["a", "b", "(value)"]);
    assert_eq!(cols.scanned_rows(), 3, "the invalid line is skipped");
    let got = rows_if_ready(&nav, &array, &cols, &[0, 1, 2, 3]);
    assert!(got.pending.is_empty());
    let invalid: Vec<bool> = got.rows.iter().map(|r| r.invalid).collect();
    assert_eq!(invalid, [false, true, false, false]);
    assert!(got.rows[1].cells.iter().all(Option::is_none));
    assert_eq!(got.rows[2].cells[0].unwrap().value.slice(&bytes), b"2");
    assert_eq!(got.rows[3].cells[2].unwrap().value.slice(&bytes), b"7");
    let a = cols.member_column(b"a").unwrap();
    let sorted = sort_rows(
        &nav,
        &array,
        &cols,
        a,
        SortOrder::Descending,
        &CancelToken::new(),
        &Progress::default(),
    )
    .unwrap();
    assert_eq!(sorted, [2, 0, 1, 3]);
    let hits = [bytes.iter().position(|&b| b == b'x').unwrap() as u64];
    assert_eq!(
        rows_with_matches(&nav, &array, &hits, &CancelToken::new()).unwrap(),
        [2]
    );
}

#[test]
fn table_source_reasons() {
    let bytes = br#"{"o": {"a": 1}, "e": [], "s": [1, 2, {"a": 1}], "t": [{"a": 1}, 2]}"#;
    let idx = index(bytes, false);
    let nav = Navigator::new(bytes, &idx);
    let members = nav.children(&nav.root_container().unwrap(), 0..4);
    assert_eq!(table_source(&nav, &members[0]), Err(NotTable::NotArray));
    assert_eq!(table_source(&nav, &members[1]), Err(NotTable::Empty));
    assert_eq!(table_source(&nav, &members[2]), Err(NotTable::NotObjects));
    assert!(table_source(&nav, &members[3]).is_ok());
}

#[test]
fn cancel_stops_discovery_and_sort() {
    let text = format!("[{}{{\"a\": 0}}]", "{\"a\": 1},".repeat(50_000));
    let bytes = text.into_bytes();
    let idx = index(&bytes, false);
    let nav = Navigator::new(&bytes, &idx);
    let array = nav.root_container().unwrap();
    let cols = columns(&nav, &array, Discovery::Sample);
    let token = CancelToken::new();
    token.cancel();
    let p = Progress::default();
    assert!(matches!(
        discover_columns(&nav, &array, Discovery::Full, &token, &p),
        Err(Error::Cancelled)
    ));
    assert!(matches!(
        sort_rows(&nav, &array, &cols, 0, SortOrder::Ascending, &token, &p),
        Err(Error::Cancelled)
    ));
    assert!(matches!(
        rows(&nav, &array, &cols, &[0, 1], &token),
        Err(Error::Cancelled)
    ));
}

#[test]
fn tsv_of_a_rectangle() {
    let bytes =
        r#"[{"a": "tab\there", "b": 1}, {"b": "say \"hi\"", "a": "Ереван\nline"}, {"a": null}]"#
            .as_bytes()
            .to_vec();
    let idx = index(&bytes, false);
    let nav = Navigator::new(&bytes, &idx);
    let array = nav.root_container().unwrap();
    let cols = columns(&nav, &array, Discovery::Full);
    let got = rows(&nav, &array, &cols, &[0, 1, 2], &CancelToken::new()).unwrap();
    let mut out = Vec::new();
    write_tsv(&bytes, &got, &[1, 0], &mut out, |_| Ok(())).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "1\t\"tab\there\"\n\"say \"\"hi\"\"\"\t\"Ереван\nline\"\n\tnull\n"
    );
}

/// Deep nesting: a table of the elements of a 100k-deep chain doesn't recurse.
#[test]
fn deep_values_in_cells() {
    let depth = 100_000;
    let mut text = String::from("[{\"d\": ");
    text.push_str(&"[".repeat(depth));
    text.push_str(&"]".repeat(depth));
    text.push_str("}, {\"d\": 1}]");
    let bytes = text.into_bytes();
    for adaptive in [false, true] {
        let idx = index(&bytes, adaptive);
        let nav = Navigator::new(&bytes, &idx);
        let array = nav.root_container().unwrap();
        let cols = columns(&nav, &array, Discovery::Full);
        let got = rows(&nav, &array, &cols, &[0, 1], &CancelToken::new()).unwrap();
        assert_eq!(got[0].cells[0].unwrap().value.end as usize, 7 + 2 * depth);
        let sorted = sort_rows(
            &nav,
            &array,
            &cols,
            0,
            SortOrder::Ascending,
            &CancelToken::new(),
            &Progress::default(),
        )
        .unwrap();
        assert_eq!(sorted, [1, 0]);
    }
}

/// Every element with a new key: the columns stop at `MAX_COLUMNS`, keeping the earliest.
#[test]
fn column_count_is_capped_globally() {
    use braceray_core::table::MAX_COLUMNS;
    let n = MAX_COLUMNS + 5_000;
    let mut text = String::from("[");
    for i in 0..n {
        if i > 0 {
            text.push(',');
        }
        text.push_str(&format!("{{\"k{i}\": 1, \"id\": {i}}}"));
    }
    text.push(']');
    let bytes = text.into_bytes();
    let idx = index(&bytes, false);
    let nav = Navigator::new(&bytes, &idx);
    let cols = columns(&nav, &nav.root_container().unwrap(), Discovery::Full);
    assert_eq!(cols.len(), MAX_COLUMNS);
    assert_eq!(cols.get(0).unwrap().name, "k0");
    assert_eq!(cols.get(1).unwrap().name, "id");
    assert_eq!(
        cols.get(1).unwrap().count,
        n as u64,
        "kept keys are still counted"
    );
    assert_eq!(
        cols.get(MAX_COLUMNS - 1).unwrap().name,
        format!("k{}", MAX_COLUMNS - 2)
    );
}

/// An object cell drills down to a one-row table; `locate` finds rows and members.
#[test]
fn object_tables_and_locate() {
    use braceray_core::table::{drill_source, element_count, locate};
    let bytes = br#"[{"id": 1, "customer": {"name": "Ann", "tags": ["x"]}}, {"id": 2}]"#;
    for adaptive in [false, true] {
        let idx = index(bytes, adaptive);
        let nav = Navigator::new(bytes, &idx);
        let array = nav.root_container().unwrap();
        let cols = columns(&nav, &array, Discovery::Full);
        let first = rows(&nav, &array, &cols, &[0], &CancelToken::new()).unwrap();
        let customer = first[0].cells[1].unwrap();
        let obj = drill_source(&nav, &customer).unwrap();
        assert_eq!(element_count(&nav, &obj), 1);
        let inner = columns(&nav, &obj, Discovery::Sample);
        let names: Vec<_> = inner.as_slice().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["name", "tags"]);
        let got = rows_if_ready(&nav, &obj, &inner, &[0]);
        assert_eq!(
            got.rows[0].cells[0].unwrap().value.slice(bytes),
            br#""Ann""#
        );
        let n = bytes.iter().position(|&b| b == b'A').unwrap() as u64;
        assert_eq!(locate(&nav, &obj, n).unwrap().0, 0);
        let (row, member) = locate(&nav, &array, n).unwrap();
        assert_eq!(
            (row, member.unwrap().key.unwrap().slice(bytes)),
            (0, &br#""customer""#[..])
        );
        let two = bytes.iter().position(|&b| b == b'2').unwrap() as u64;
        assert_eq!(locate(&nav, &array, two).unwrap().0, 1);
        assert_eq!(
            locate(&nav, &array, 0),
            None,
            "the bracket is outside every element"
        );
        let sorted = sort_rows(
            &nav,
            &obj,
            &inner,
            0,
            SortOrder::Ascending,
            &CancelToken::new(),
            &Progress::default(),
        )
        .unwrap();
        assert_eq!(sorted, [0]);
        assert_eq!(
            rows_with_matches(&nav, &obj, &[n], &CancelToken::new()).unwrap(),
            [0]
        );
    }
}
