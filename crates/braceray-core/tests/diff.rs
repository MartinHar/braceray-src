//! Diff (step 18): property tests against two oracles, and the generated diff fixture.
//!
//! - **Patch oracle:** the exported JSON Patch, applied to A by the `json-patch` crate,
//!   gives B, in every array mode.
//! - **Reference diff:** in index mode, the entries (kind + path, in order) equal a small
//!   recursive diff over `serde_json::Value`.
//! - **Manifest:** `diff_manifest.json` lists every change of the generated pair; the diff
//!   finds exactly those in all three array modes.

use braceray_core::diff::{
    ArrayMode, DiffKind, DiffOptions, ExportFormat, diff, suggest_key_fields, write_export,
};
use braceray_core::index::{IndexOptions, build_bytes};
use braceray_core::nav::{Navigator, Span};
use braceray_core::path::jsonpath;
use braceray_core::{CancelToken, Index, Progress};
use proptest::prelude::*;
use serde_json::Value;

fn index(bytes: &[u8], adaptive: bool) -> Index {
    let opts = IndexOptions {
        memory_budget: if adaptive { 1 } else { 0 },
        ..IndexOptions::default()
    };
    build_bytes(bytes, &opts, &CancelToken::new(), &Progress::default()).unwrap()
}

fn modes() -> [ArrayMode; 3] {
    [
        ArrayMode::Index,
        ArrayMode::Key("id".into()),
        ArrayMode::Lcs,
    ]
}

/// `(kind, path)` per entry, and the JSON Patch, for texts `a` and `b`.
fn run(a: &str, b: &str, opts: &DiffOptions, adaptive: bool) -> (Vec<(DiffKind, String)>, Value) {
    let (ia, ib) = (index(a.as_bytes(), adaptive), index(b.as_bytes(), adaptive));
    let (na, nb) = (
        Navigator::new(a.as_bytes(), &ia),
        Navigator::new(b.as_bytes(), &ib),
    );
    let (c, p) = (CancelToken::new(), Progress::default());
    let d = diff(&na, &nb, opts, &c, &p).unwrap();
    let path = |nav: &Navigator<'_>, s: Span| {
        jsonpath(nav.bytes(), &nav.path_of(&nav.node_at_offset(s.start)))
    };
    let entries = d
        .entries
        .iter()
        .map(|e| {
            let p = match (e.left, e.right) {
                (Some(l), _) => path(&na, l),
                (None, Some(r)) => path(&nb, r),
                (None, None) => String::new(),
            };
            (e.kind, p)
        })
        .collect();
    let mut out = Vec::new();
    write_export(
        &na,
        &nb,
        &d,
        ExportFormat::Patch,
        &mut out,
        "p".as_ref(),
        &c,
        &p,
    )
    .unwrap();
    (entries, serde_json::from_slice(&out).unwrap())
}

fn apply(a: &Value, patch: Value) -> Value {
    let patch: json_patch::Patch = serde_json::from_value(patch).unwrap();
    let mut doc = a.clone();
    json_patch::patch(&mut doc, &patch).unwrap();
    doc
}

// ---------- reference diff (index mode, key order ignored) ----------

fn kind_of(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

fn key_path(base: &str, k: &str) -> String {
    let ident = k
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if ident {
        format!("{base}.{k}")
    } else {
        format!("{base}['{k}']")
    }
}

fn reference(a: &Value, b: &Value, path: String, out: &mut Vec<(DiffKind, String)>) {
    if a == b {
        return;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, va) in x {
                match y.get(k) {
                    Some(vb) => reference(va, vb, key_path(&path, k), out),
                    None => out.push((DiffKind::Removed, key_path(&path, k))),
                }
            }
            for k in y.keys().filter(|k| !x.contains_key(*k)) {
                out.push((DiffKind::Added, key_path(&path, k)));
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            for i in 0..x.len().max(y.len()) {
                let p = format!("{path}[{i}]");
                match (x.get(i), y.get(i)) {
                    (Some(va), Some(vb)) => reference(va, vb, p, out),
                    (Some(_), None) => out.push((DiffKind::Removed, p)),
                    (None, Some(_)) => out.push((DiffKind::Added, p)),
                    (None, None) => {}
                }
            }
        }
        _ if kind_of(a) != kind_of(b) => out.push((DiffKind::TypeChanged, path)),
        _ => out.push((DiffKind::Changed, path)),
    }
}

// ---------- random documents ----------

fn scalar() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        (-5i64..5).prop_map(Value::from),
        prop::sample::select(vec!["a", "b", "x y", "é", "q\"t"]).prop_map(Value::from),
    ]
}

fn json() -> impl Strategy<Value = Value> {
    let keys = prop::sample::select(vec!["id", "a", "b", "name", "k-1", "tags"]);
    scalar().prop_recursive(4, 40, 6, move |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::btree_map(keys.clone(), inner, 0..5).prop_map(|m| Value::Object(
                m.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
            )),
        ]
    })
}

/// A random edit somewhere in `v`, chosen by `seed` (test documents are shallow, so
/// recursion is fine here).
fn mutate(v: &mut Value, seed: u64, fresh: &Value) {
    let s = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let r = (s >> 33) as usize;
    match v {
        Value::Array(items) if !items.is_empty() && !r.is_multiple_of(3) => {
            let i = r % items.len();
            mutate(&mut items[i], s, fresh);
        }
        Value::Array(items) => match r % 4 {
            0 if !items.is_empty() => {
                items.remove(r % items.len());
            }
            _ => items.insert(r % (items.len() + 1), fresh.clone()),
        },
        Value::Object(map) if !map.is_empty() && !r.is_multiple_of(3) => {
            let k = map.keys().nth(r % map.len()).cloned().unwrap_or_default();
            if let Some(child) = map.get_mut(&k) {
                mutate(child, s, fresh);
            }
        }
        Value::Object(map) => match r % 3 {
            0 if !map.is_empty() => {
                let k = map.keys().nth(r % map.len()).cloned().unwrap_or_default();
                map.shift_remove(&k);
            }
            _ => {
                map.insert(format!("new{}", r % 7), fresh.clone());
            }
        },
        _ => *v = fresh.clone(),
    }
}

fn pair() -> impl Strategy<Value = (Value, Value)> {
    (
        json(),
        prop::collection::vec((any::<u64>(), json()), 0..4),
        any::<bool>(),
    )
        .prop_map(|(a, edits, independent)| {
            if independent {
                // Unrelated documents now and then: big differences, type changes.
                let b = edits.first().map_or(Value::Null, |e| e.1.clone());
                return (a, b);
            }
            let mut b = a.clone();
            for (seed, fresh) in &edits {
                mutate(&mut b, *seed, fresh);
            }
            (a, b)
        })
}

fn text(v: &Value, pretty: bool) -> String {
    if pretty {
        serde_json::to_string_pretty(v).unwrap()
    } else {
        serde_json::to_string(v).unwrap()
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(192))]

    #[test]
    fn patch_turns_a_into_b_in_every_mode((a, b) in pair(), pa in any::<bool>(), pb in any::<bool>()) {
        let (ta, tb) = (text(&a, pa), text(&b, pb));
        for arrays in modes() {
            let opts = DiffOptions { arrays: arrays.clone(), ..DiffOptions::default() };
            let (entries, patch) = run(&ta, &tb, &opts, false);
            prop_assert_eq!(entries.is_empty(), a == b, "{:?}", arrays);
            prop_assert_eq!(apply(&a, patch), b.clone(), "{:?}", arrays);
        }
    }

    #[test]
    fn index_mode_matches_the_reference_diff((a, b) in pair(), adaptive in any::<bool>()) {
        let (entries, _) = run(&text(&a, true), &text(&b, false), &DiffOptions::default(), adaptive);
        let mut expected = Vec::new();
        reference(&a, &b, "$".to_owned(), &mut expected);
        prop_assert_eq!(entries, expected);
    }

    #[test]
    fn reformatting_and_key_order_give_no_differences(a in json()) {
        let shuffled = reverse_keys(&a);
        let (entries, _) = run(&text(&a, false), &text(&shuffled, true), &DiffOptions::default(), false);
        prop_assert!(entries.is_empty());
    }
}

fn reverse_keys(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .rev()
                .map(|(k, v)| (k.clone(), reverse_keys(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(reverse_keys).collect()),
        v => v.clone(),
    }
}

#[test]
fn key_order_off_reports_reordered_objects_only() {
    let opts = DiffOptions {
        ignore_key_order: false,
        ..DiffOptions::default()
    };
    let (entries, patch) = run(
        r#"[{"a": 1, "b": 2}]"#,
        r#"[{"b": 2, "a": 1}]"#,
        &opts,
        false,
    );
    assert_eq!(entries, [(DiffKind::Reordered, "$[0]".to_owned())]);
    assert_eq!(patch, serde_json::json!([]));
}

#[test]
fn generated_pair_matches_its_manifest_in_every_mode() {
    let dir = tempfile::tempdir().unwrap();
    let manifest =
        gen_fixtures::diff::generate_diff(dir.path(), 1 << 20, 40, gen_fixtures::DEFAULT_SEED)
            .unwrap();
    let a = std::fs::read(dir.path().join(&manifest.file_a)).unwrap();
    let b = std::fs::read(dir.path().join(&manifest.file_b)).unwrap();
    let (ta, tb) = (String::from_utf8(a).unwrap(), String::from_utf8(b).unwrap());

    let ia = index(ta.as_bytes(), false);
    let nav = Navigator::new(ta.as_bytes(), &ia);
    let keys = suggest_key_fields(&nav, &CancelToken::new()).unwrap();
    assert_eq!(keys.first().map(String::as_str), Some("id"), "{keys:?}");

    let mut expected: Vec<(DiffKind, String)> = manifest
        .changes
        .iter()
        .map(|c| {
            let kind = match c.kind.as_str() {
                "value_changed" => DiffKind::Changed,
                "key_added" => DiffKind::Added,
                "key_removed" => DiffKind::Removed,
                other => panic!("unknown kind {other}"),
            };
            (kind, c.path.clone())
        })
        .collect();
    expected.sort();
    assert_eq!(expected.len(), 40);
    for arrays in modes() {
        let opts = DiffOptions {
            arrays: arrays.clone(),
            ..DiffOptions::default()
        };
        let (mut entries, _) = run(&ta, &tb, &opts, false);
        entries.sort();
        assert_eq!(entries, expected, "{arrays:?}");
    }
}
