use super::*;
use crate::index::{IndexOptions, build_bytes};
use crate::job::{CancelToken, Progress};
use serde_json::Value;

const DOC: &[u8] = br#"[
  {"id": 1, "name": "Ann", "address": {"city": "Yerevan", "zip": "0010"}},
  {"id": 2, "name": "Bob", "tags": ["ann", "x"]},
  {"id": 3, "name": "Cy\nline", "note": "Ann again, ann"}
]"#;

fn index(bytes: &[u8]) -> crate::Index {
    index_with(bytes, 0)
}

/// `budget` 1: adaptive mode, only shallow containers are stored.
fn index_with(bytes: &[u8], budget: u64) -> crate::Index {
    let o = IndexOptions {
        memory_budget: budget,
        ..IndexOptions::default()
    };
    build_bytes(bytes, &o, &CancelToken::new(), &Progress::default()).unwrap()
}

/// Case-insensitive matches of `needle` in `bytes`.
fn find(bytes: &[u8], needle: &str) -> Vec<Match> {
    let lower = bytes.to_ascii_lowercase();
    let n = needle.to_ascii_lowercase();
    lower
        .windows(n.len())
        .enumerate()
        .filter(|(_, w)| *w == n.as_bytes())
        .map(|(i, _)| Match {
            offset: i as u64,
            len: n.len() as u32,
        })
        .collect()
}

/// Exports with a full index and with an adaptive one (few stored containers); both
/// must give the same file.
fn export(bytes: &[u8], matches: &[Match], found: Found, o: JsonOptions) -> (String, JsonSummary) {
    let mut results = [0, 1].map(|budget| {
        let index = index_with(bytes, budget);
        let nav = Navigator::new(bytes, &index);
        let mut out = Vec::new();
        let sum = write_results(
            &nav,
            matches.iter().copied(),
            found,
            &o,
            &mut out,
            "out.json".as_ref(),
            &CancelToken::new(),
            &Progress::default(),
        )
        .unwrap();
        (String::from_utf8(out).unwrap(), sum)
    });
    assert_eq!(results[0], results[1], "full vs adaptive index");
    std::mem::take(&mut results[0])
}

fn opts(unit: Unit, layout: Layout, style: CopyStyle, with_path: bool) -> JsonOptions {
    JsonOptions {
        unit,
        layout,
        style,
        with_path,
    }
}

/// The items of an export, parsed.
fn items(text: &str, layout: Layout) -> Vec<Value> {
    match layout {
        Layout::Array => match serde_json::from_str(text).unwrap() {
            Value::Array(v) => v,
            other => panic!("not an array: {other}"),
        },
        Layout::Lines => text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect(),
    }
}

fn parse(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

#[test]
fn records_are_written_once_per_record() {
    let m = find(DOC, "ann");
    assert_eq!(m.len(), 4, "Ann, ann (tag), Ann again, ann");
    let (text, sum) = export(
        DOC,
        &m,
        Found::Text,
        opts(Unit::Record, Layout::Array, CopyStyle::Raw, false),
    );
    assert_eq!(sum.matches, 4);
    assert_eq!(sum.items, 3);
    let all = parse(DOC);
    assert_eq!(items(&text, Layout::Array), all.as_array().unwrap().clone());
    // Original format: the record bytes as in the file.
    assert!(text.contains(r#"{"id": 2, "name": "Bob", "tags": ["ann", "x"]}"#));
}

#[test]
fn every_style_and_layout_reparses_to_the_same_values() {
    let m = find(DOC, "ann");
    let all = parse(DOC);
    let want: Vec<Value> = all.as_array().unwrap().clone();
    for layout in [Layout::Array, Layout::Lines] {
        for style in [
            CopyStyle::Raw,
            CopyStyle::Minified,
            CopyStyle::Pretty { indent: 2 },
            CopyStyle::Pretty { indent: 4 },
        ] {
            for with_path in [false, true] {
                let (text, _) = export(
                    DOC,
                    &m,
                    Found::Text,
                    opts(Unit::Record, layout, style, with_path),
                );
                let got = items(&text, layout);
                if with_path {
                    let paths: Vec<&str> =
                        got.iter().map(|v| v["path"].as_str().unwrap()).collect();
                    assert_eq!(paths, ["$[0]", "$[1]", "$[2]"], "{layout:?} {style:?}");
                    let values: Vec<Value> = got.iter().map(|v| v["value"].clone()).collect();
                    assert_eq!(values, want, "{layout:?} {style:?}");
                } else {
                    assert_eq!(got, want, "{layout:?} {style:?}");
                }
                if layout == Layout::Lines {
                    assert_eq!(text.lines().count(), 3, "one line per item: {text}");
                }
            }
        }
    }
}

#[test]
fn pretty_items_are_indented_inside_the_array() {
    let bytes = br#"[{"a": [1, 2]}]"#;
    let (text, _) = export(
        bytes,
        &[Match { offset: 2, len: 1 }],
        Found::Text,
        opts(
            Unit::Record,
            Layout::Array,
            CopyStyle::Pretty { indent: 2 },
            false,
        ),
    );
    assert_eq!(
        text,
        "[\n  {\n    \"a\": [\n      1,\n      2\n    ]\n  }\n]\n"
    );
    let (text, _) = export(
        bytes,
        &[Match { offset: 2, len: 1 }],
        Found::Text,
        opts(
            Unit::Record,
            Layout::Array,
            CopyStyle::Pretty { indent: 2 },
            true,
        ),
    );
    assert_eq!(
        text,
        "[\n  {\n    \"path\": \"$[0]\",\n    \"value\": {\n      \"a\": [\n        1,\n        \
         2\n      ]\n    }\n  }\n]\n"
    );
}

#[test]
fn values_and_objects() {
    let m = find(DOC, "yerevan");
    // The matched value: the string.
    let (text, _) = export(
        DOC,
        &m,
        Found::Text,
        opts(Unit::Value, Layout::Lines, CopyStyle::Raw, true),
    );
    assert_eq!(
        text,
        "{\"path\": \"$[0]['address']['city']\", \"value\": \"Yerevan\"}\n"
    );
    // The nearest object: the address.
    let (text, _) = export(
        DOC,
        &m,
        Found::Text,
        opts(Unit::Object, Layout::Lines, CopyStyle::Minified, false),
    );
    assert_eq!(text, "{\"city\":\"Yerevan\",\"zip\":\"0010\"}\n");
    // A match in a key gives the member's value.
    let m = find(DOC, "\"zip\"");
    let (text, _) = export(
        DOC,
        &m,
        Found::Text,
        opts(Unit::Value, Layout::Lines, CopyStyle::Raw, false),
    );
    assert_eq!(text, "\"0010\"\n");
    // A match in an array of strings: the nearest object is the record.
    let m = find(DOC, "\"x\"");
    let (text, _) = export(
        DOC,
        &m,
        Found::Text,
        opts(Unit::Object, Layout::Lines, CopyStyle::Minified, false),
    );
    assert_eq!(
        text,
        "{\"id\":2,\"name\":\"Bob\",\"tags\":[\"ann\",\"x\"]}\n"
    );
}

#[test]
fn jsonpath_values_are_the_matches() {
    let index = index(DOC);
    let q = crate::jsonpath::JsonPath::parse("$[*].name").unwrap();
    let found = crate::jsonpath::select(DOC, &index, &q, &CancelToken::new()).unwrap();
    let m: Vec<Match> = found
        .iter()
        .map(|c| Match {
            offset: c.value.start,
            len: (c.value.end - c.value.start) as u32,
        })
        .collect();
    let (text, sum) = export(
        DOC,
        &m,
        Found::Values,
        opts(Unit::Value, Layout::Array, CopyStyle::Raw, true),
    );
    assert_eq!(sum.items, 3);
    let got = items(&text, Layout::Array);
    assert_eq!(got[2]["value"], "Cy\nline");
    assert_eq!(got[2]["path"], "$[2]['name']");
    // The records of the names.
    let (text, _) = export(
        DOC,
        &m,
        Found::Values,
        opts(Unit::Record, Layout::Array, CopyStyle::Raw, false),
    );
    assert_eq!(items(&text, Layout::Array).len(), 3);
}

#[test]
fn an_object_around_an_earlier_item_is_still_written() {
    // "k" matches in the inner object first, then in the outer one after it.
    let bytes = br#"{"a": {"k": 1}, "k": 2}"#;
    let m = find(bytes, "\"k\"");
    let (text, sum) = export(
        bytes,
        &m,
        Found::Text,
        opts(Unit::Object, Layout::Lines, CopyStyle::Minified, false),
    );
    assert_eq!(sum.items, 2);
    assert_eq!(text, "{\"k\":1}\n{\"a\":{\"k\":1},\"k\":2}\n");
}

#[test]
fn json_lines_records_and_original_lines() {
    let bytes = b"{\"a\": \"x\"}\n{\"a\": \"y\"}\n{\"a\": \"x2\"}\n";
    let o = IndexOptions {
        json_lines: true,
        ..IndexOptions::default()
    };
    let index = build_bytes(bytes, &o, &CancelToken::new(), &Progress::default()).unwrap();
    let nav = Navigator::new(bytes, &index);
    assert_eq!(default_unit(&nav), Unit::Record);
    let mut out = Vec::new();
    write_results(
        &nav,
        find(bytes, "x"),
        Found::Text,
        &JsonOptions {
            layout: Layout::Lines,
            with_path: true,
            ..JsonOptions::for_document(&nav)
        },
        &mut out,
        "o.jsonl".as_ref(),
        &CancelToken::new(),
        &Progress::default(),
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "{\"path\": \"$[0]\", \"value\": {\"a\": \"x\"}}\n{\"path\": \"$[2]\", \"value\": {\"a\": \"x2\"}}\n"
    );
}

#[test]
fn no_matches_is_an_empty_array_and_cancel_stops() {
    let (text, sum) = export(
        DOC,
        &[],
        Found::Text,
        opts(Unit::Record, Layout::Array, CopyStyle::Raw, false),
    );
    assert_eq!((text.as_str(), sum.items), ("[]\n", 0));
    let index = index(DOC);
    let nav = Navigator::new(DOC, &index);
    let cancel = CancelToken::new();
    cancel.cancel();
    let many = std::iter::repeat_n(Match { offset: 5, len: 1 }, 5000);
    let r = write_results(
        &nav,
        many,
        Found::Text,
        &JsonOptions::for_document(&nav),
        &mut Vec::new(),
        "o.json".as_ref(),
        &cancel,
        &Progress::default(),
    );
    assert!(matches!(r, Err(Error::Cancelled)));
}

#[test]
fn a_top_level_scalar_or_object() {
    let (text, _) = export(
        b"\"just text\"",
        &[Match { offset: 3, len: 2 }],
        Found::Text,
        opts(Unit::Record, Layout::Array, CopyStyle::Raw, true),
    );
    assert_eq!(text, "[\n{\"path\": \"$\", \"value\": \"just text\"}\n]\n");
    let (text, _) = export(
        br#"{"a": 1, "b": "zz"}"#,
        &[Match { offset: 15, len: 2 }],
        Found::Text,
        opts(Unit::Record, Layout::Lines, CopyStyle::Raw, false),
    );
    assert_eq!(text, "\"zz\"\n");
}

#[test]
fn records_of_a_long_array_dense_sparse_and_far() {
    // 5,000 records: several checkpoint blocks, so the cursor walks and jumps.
    let mut doc = String::from("[");
    for i in 0..5000 {
        if i > 0 {
            doc.push_str(",\n");
        }
        doc.push_str(&format!("{{\"i\": {i}, \"s\": \"r{i}x\"}}"));
    }
    doc.push(']');
    let bytes = doc.as_bytes();
    let all = find(bytes, "x\"");
    assert_eq!(all.len(), 5000);
    for (name, picked) in [
        ("dense", all.clone()),
        (
            "sparse",
            all.iter().copied().step_by(1500).collect::<Vec<_>>(),
        ),
        ("far", vec![all[3], all[4999]]),
    ] {
        let (text, sum) = export(
            bytes,
            &picked,
            Found::Text,
            opts(Unit::Record, Layout::Lines, CopyStyle::Raw, false),
        );
        assert_eq!(sum.items, picked.len() as u64, "{name}");
        let got: Vec<u64> = items(&text, Layout::Lines)
            .iter()
            .map(|v| v["i"].as_u64().unwrap())
            .collect();
        let want: Vec<u64> = picked
            .iter()
            .map(|m| {
                let before = &bytes[..m.offset as usize];
                before.iter().filter(|&&b| b == b'{').count() as u64 - 1
            })
            .collect();
        assert_eq!(got, want, "{name}");
    }
}
