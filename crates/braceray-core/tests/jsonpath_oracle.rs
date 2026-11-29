//! JSONPath oracle: random documents × generated queries, compared with `serde_json_path`
//! (an RFC 9535 implementation over `serde_json::Value`). Braceray reports each selected
//! value once in document order, so the reference nodelist is compared as a set of paths,
//! and every value is compared too.

use std::collections::{BTreeMap, BTreeSet};

use braceray_core::index::{IndexOptions, build_bytes};
use braceray_core::jsonpath::{JsonPath, select};
use braceray_core::nav::{Navigator, PathSegment};
use braceray_core::path::decode_key;
use braceray_core::{CancelToken, Progress};
use proptest::prelude::*;
use serde_json::Value;

/// A generated document. Keys are written raw (possibly with escapes); `name` is decoded.
#[derive(Debug, Clone)]
enum T {
    Lit(&'static str),
    Arr(Vec<T>),
    Obj(Vec<(usize, T)>),
}

/// (raw key text inside the quotes, decoded name). Escaped spellings of the same names
/// check that keys are compared after decoding.
const KEYS: &[(&str, &str)] = &[
    ("a", "a"),
    ("b", "b"),
    ("key", "key"),
    ("k\\u0065y", "key"),
    ("a b", "a b"),
    ("\\u00e9", "é"),
    ("é", "é"),
    ("\\\"q", "\"q"),
];

const SCALARS: &[&str] = &[
    "0",
    "1",
    "2",
    "-1",
    "1.5",
    "2e0",
    "10",
    "true",
    "false",
    "null",
    "\"a\"",
    "\"b\"",
    "\"vip\"",
    "\"v\\u0069p\"",
    "\"\"",
    "\"ab\"",
    "\"é\"",
];

fn tree() -> impl Strategy<Value = T> {
    let leaf = prop::sample::select(SCALARS).prop_map(T::Lit);
    leaf.prop_recursive(5, 64, 5, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..5).prop_map(T::Arr),
            prop::collection::vec((0..KEYS.len(), inner), 0..5).prop_map(|kv| {
                // One member per decoded name (duplicate names aren't I-JSON).
                let mut seen = BTreeSet::new();
                T::Obj(
                    kv.into_iter()
                        .filter(|(k, _)| seen.insert(KEYS[*k].1))
                        .collect(),
                )
            }),
        ]
    })
}

fn render(t: &T, pretty: bool, out: &mut String) {
    // Explicit stack of pending text pieces and subtrees (generated trees are shallow,
    // but keep the habit).
    enum Item<'a> {
        Tree(&'a T),
        Text(&'static str),
        Key(usize),
    }
    let mut stack = vec![Item::Tree(t)];
    let sep = if pretty { ",\n  " } else { "," };
    while let Some(item) = stack.pop() {
        match item {
            Item::Text(s) => out.push_str(s),
            Item::Key(k) => {
                out.push('"');
                out.push_str(KEYS[k].0);
                out.push_str(if pretty { "\": " } else { "\":" });
            }
            Item::Tree(T::Lit(s)) => out.push_str(s),
            Item::Tree(T::Arr(v)) => {
                out.push('[');
                stack.push(Item::Text("]"));
                for (i, c) in v.iter().enumerate().rev() {
                    stack.push(Item::Tree(c));
                    if i > 0 {
                        stack.push(Item::Text(sep));
                    }
                }
            }
            Item::Tree(T::Obj(v)) => {
                out.push('{');
                stack.push(Item::Text("}"));
                for (i, (k, c)) in v.iter().enumerate().rev() {
                    stack.push(Item::Tree(c));
                    stack.push(Item::Key(*k));
                    if i > 0 {
                        stack.push(Item::Text(sep));
                    }
                }
            }
        }
    }
}

/// Query pieces. Negative indices appear only outside filters: `serde_json_path` 0.7.2
/// doesn't apply them in singular filter queries (`$[?@[-1] == 2]` finds nothing in
/// `[[2]]`); `negative_index_in_a_filter` checks ours directly.
const SEGMENTS: &[&str] = &[
    ".a",
    ".key",
    ".*",
    "..a",
    "..key",
    "..*",
    "['é']",
    "['\"q', 'a b']",
    "[0]",
    "[-1]",
    "[1:3]",
    "[::-1]",
    "[0,1]",
    "[1:]",
    "[-2:]",
    "[::2]",
    "..[0]",
    "..[-1]",
    "[*]",
    "[?@.a]",
    "[?@.a > 1]",
    "[?@ == 'vip']",
    "[?@.key == 'b' || @[0] == 1]",
    "[?length(@) >= 2]",
    "[?count(@.*) > 1]",
    "[?@.a == @.b]",
    "[?!@.key]",
    "[?match(@, 'v.p')]",
    "[?search(@.a, 'b')]",
    "[?value(@..a) == 1]",
    "[?@ == $[0]]",
    "[?@.a < 'b']",
    "[?@.* && @[0]]",
    "[?(@.a == 1 || @.b) && !(@.key == null)]",
    "[?@ == @]",
    "[?@[1] >= 1.5]",
    "[?length(@.a) == 1]",
    "[0, 'a', *]",
];

fn query() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(SEGMENTS), 0..4)
        .prop_map(|v| format!("${}", v.concat()))
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Name(String),
    Index(u64),
}

/// Reference results: path → value (duplicates collapse, as in Braceray).
fn reference(q: &str, doc: &Value) -> Option<BTreeMap<Vec<Step>, Value>> {
    let path = serde_json_path::JsonPath::parse(q).ok()?;
    Some(
        path.query_located(doc)
            .into_iter()
            .map(|n| {
                let steps = n
                    .location()
                    .iter()
                    .map(|e| match e {
                        serde_json_path::PathElement::Name(s) => Step::Name((*s).to_owned()),
                        serde_json_path::PathElement::Index(i) => Step::Index(*i as u64),
                    })
                    .collect();
                (steps, n.node().clone())
            })
            .collect(),
    )
}

fn ours(q: &str, bytes: &[u8]) -> Option<Vec<(Vec<Step>, Value)>> {
    let q = JsonPath::parse(q).ok()?;
    let index = build_bytes(
        bytes,
        &IndexOptions::default(),
        &CancelToken::new(),
        &Progress::default(),
    )
    .unwrap();
    let found = select(bytes, &index, &q, &CancelToken::new()).unwrap();
    let nav = Navigator::new(bytes, &index);
    Some(
        found
            .iter()
            .map(|c| {
                let steps = nav
                    .path_of(&nav.node_at_offset(c.value.start))
                    .iter()
                    .map(|s| match s {
                        PathSegment::Key(k) => Step::Name(decode_key(k.slice(bytes))),
                        PathSegment::Index(i) => Step::Index(*i),
                    })
                    .collect();
                (steps, serde_json::from_slice(c.value.slice(bytes)).unwrap())
            })
            .collect(),
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]

    #[test]
    fn matches_serde_json_path(t in tree(), q in query(), pretty in any::<bool>()) {
        let mut text = String::new();
        render(&t, pretty, &mut text);
        let doc: Value = serde_json::from_str(&text).unwrap();
        let want = reference(&q, &doc);
        let got = ours(&q, text.as_bytes());
        prop_assert_eq!(want.is_some(), got.is_some(), "parse disagreement on {}", q);
        let (Some(want), Some(got)) = (want, got) else { return Ok(()); };
        let got_map: BTreeMap<_, _> = got.iter().cloned().collect();
        prop_assert_eq!(got_map.len(), got.len(), "duplicate results for {}", q);
        prop_assert_eq!(&got_map, &want, "{} on {}", q, text);
    }
}

#[test]
fn escaped_keys_and_strings_compare_decoded() {
    let text = r#"{"key": "vip", "list": ["vip", "vip", "x"]}"#;
    let got = ours("$[?@ == 'vip']", text.as_bytes()).unwrap();
    assert_eq!(got.len(), 1);
    let got = ours("$.key", text.as_bytes()).unwrap();
    assert_eq!(got[0].1, Value::from("vip"));
    let got = ours("$.list[?@ == 'vip']", text.as_bytes()).unwrap();
    assert_eq!(got.len(), 2);
}

#[test]
fn negative_index_in_a_filter() {
    let text = "[[2], [1, 3], [], [0.5, 1.5]]";
    let got = ours("$[?@[-1] >= 1.5]", text.as_bytes()).unwrap();
    let paths: Vec<Vec<Step>> = got.into_iter().map(|(p, _)| p).collect();
    assert_eq!(
        paths,
        [
            vec![Step::Index(0)],
            vec![Step::Index(1)],
            vec![Step::Index(3)]
        ]
    );
}
