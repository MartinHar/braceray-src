//! Step 15: the bookmark store (round-trip, lenient loading, LRU, limits), file identity
//! matching, and finding bookmarks again by offset or by JSONPath.

use std::time::{Duration, SystemTime};

use braceray_core::bookmarks::{
    Bookmark, BookmarkStore, FileBookmarks, MAX_FILES, MAX_LABEL, MAX_PER_FILE, StoredIdentity,
    describe, resolve,
};
use braceray_core::index::{IndexOptions, build_bytes};
use braceray_core::jsonpath::{JsonPath, select};
use braceray_core::{CancelToken, Document, Index, Progress};
use proptest::prelude::*;

fn index(bytes: &[u8], budget: Option<u64>) -> Index {
    let mut opts = IndexOptions::default();
    if let Some(b) = budget {
        opts.memory_budget = b;
    }
    build_bytes(bytes, &opts, &CancelToken::new(), &Progress::default()).unwrap()
}

fn id(n: u64) -> StoredIdentity {
    StoredIdentity {
        size: n,
        mtime_ns: Some(n * 1_000_000_007),
        content_hash: u64::MAX - n,
    }
}

fn entry(path: &str, bookmarks: Vec<Bookmark>) -> FileBookmarks {
    FileBookmarks {
        path: path.into(),
        identity: id(path.len() as u64),
        bookmarks,
    }
}

fn offset_of(bytes: &[u8], needle: &str) -> u64 {
    bytes
        .windows(needle.len())
        .position(|w| w == needle.as_bytes())
        .unwrap() as u64
}

#[test]
fn the_store_round_trips() {
    let mut store = BookmarkStore::default();
    let mut missing = Bookmark::new("gone", "$.a['x y']", 7);
    missing.not_found = true;
    store.put(entry(
        "/data/a.json",
        vec![Bookmark::new("id", "$.users[0].id", 12), missing],
    ));
    store.put(entry(
        "/data/ünï cödé.json",
        vec![Bookmark::new("★", "$", 0)],
    ));
    let json = store.to_json();
    let loaded = BookmarkStore::from_json(&json);
    assert_eq!(loaded.files().len(), 2);
    for (a, b) in store.files().iter().zip(loaded.files()) {
        assert_eq!(**a, **b);
    }
    // Newest first; `not_found` is only written when set.
    assert_eq!(loaded.files()[0].path.to_str(), Some("/data/ünï cödé.json"));
    assert_eq!(json.matches("not_found").count(), 1);
    // Hashes above 2^53 survive.
    assert_eq!(loaded.files()[1].identity.content_hash, u64::MAX - 12);
}

#[test]
fn loading_skips_what_it_cant_read() {
    for garbage in [
        "",
        "nope",
        "[]",
        "42",
        r#"{"files": 3}"#,
        r#"{"files": [1, "x"]}"#,
    ] {
        assert!(
            BookmarkStore::from_json(garbage).files().is_empty(),
            "{garbage}"
        );
    }
    let long = "é".repeat(MAX_LABEL + 50);
    let text = format!(
        r#"{{"version": 9, "files": [
            {{"path": "/ok.json", "identity": {{"size": 1, "content_hash": 2}},
              "bookmarks": [
                {{"label": "a", "jsonpath": "$.a", "byte_offset": 1, "created_at": 5}},
                {{"label": 3, "jsonpath": "$.b", "byte_offset": 1, "created_at": 5}},
                {{"label": "no path", "jsonpath": "a.b", "byte_offset": 1, "created_at": 5}},
                {{"label": "{long}", "jsonpath": "$.c", "byte_offset": -1, "created_at": 5}},
                {{"label": "{long}", "jsonpath": "$.d", "byte_offset": 4, "created_at": 5}}
              ]}},
            {{"path": "/ok.json", "identity": {{"size": 1, "content_hash": 2}},
              "bookmarks": [{{"label": "dup", "jsonpath": "$", "byte_offset": 0, "created_at": 0}}]}},
            {{"path": "/no-identity.json", "bookmarks": []}},
            {{"path": "", "identity": {{"size": 1, "content_hash": 2}}, "bookmarks": []}},
            {{"path": "/empty.json", "identity": {{"size": 1, "content_hash": 2}}, "bookmarks": []}},
            {{"path": "/bad-id.json", "identity": {{"size": "big", "content_hash": 2}},
              "bookmarks": [{{"label": "a", "jsonpath": "$", "byte_offset": 0, "created_at": 0}}]}}
        ]}}"#
    );
    let store = BookmarkStore::from_json(&text);
    assert_eq!(store.files().len(), 1);
    let f = &store.files()[0];
    assert_eq!(f.identity.mtime_ns, None);
    let paths: Vec<&str> = f.bookmarks.iter().map(|b| b.jsonpath.as_str()).collect();
    assert_eq!(paths, ["$.a", "$.d"]);
    assert_eq!(f.bookmarks[1].label.chars().count(), MAX_LABEL);
}

#[test]
fn least_recently_used_files_are_dropped() {
    let mut store = BookmarkStore::default();
    for i in 0..MAX_FILES + 5 {
        store.put(entry(
            &format!("/f{i}.json"),
            vec![Bookmark::new("x", "$", 0)],
        ));
    }
    assert_eq!(store.files().len(), MAX_FILES);
    assert!(store.get("/f0.json".as_ref()).is_none());
    assert!(store.get("/f5.json".as_ref()).is_some());
    // Touching keeps a file; the next put drops the oldest other one.
    assert!(store.touch("/f5.json".as_ref()));
    assert!(!store.touch("/f5.json".as_ref()), "already first");
    store.put(entry("/new.json", vec![Bookmark::new("x", "$", 0)]));
    assert!(store.get("/f5.json".as_ref()).is_some());
    assert!(store.get("/f6.json".as_ref()).is_none());
    // An empty list removes the file.
    store.put(entry("/new.json", Vec::new()));
    assert!(store.get("/new.json".as_ref()).is_none());
    // At most 10,000 per file.
    let many = (0..MAX_PER_FILE as u64 + 3)
        .map(|i| Bookmark::new("x", format!("$[{i}]"), i))
        .collect();
    store.put(entry("/many.json", many));
    let loaded = BookmarkStore::from_json(&store.to_json());
    assert_eq!(
        loaded.get("/many.json".as_ref()).unwrap().bookmarks.len(),
        MAX_PER_FILE
    );
}

#[test]
fn identity_matches_only_the_same_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.json");
    std::fs::write(&path, br#"{"a": [1, 2, 3]}"#).unwrap();
    let doc = Document::open(&path).unwrap();
    let stored = StoredIdentity::of(doc.identity());
    assert!(stored.matches(doc.identity()));
    let same = Document::open(&path).unwrap();
    assert!(stored.matches(same.identity()));
    let first_hash = doc.identity().content_hash;
    // Windows can't rewrite a file while it is mapped.
    drop((doc, same));

    // Same size, other bytes.
    std::fs::write(&path, br#"{"a": [1, 2, 4]}"#).unwrap();
    let f = std::fs::File::options().write(true).open(&path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
        .unwrap();
    drop(f);
    let changed = Document::open(&path).unwrap();
    assert!(!stored.matches(changed.identity()));
    drop(changed);

    // Same bytes, other mtime (regenerated).
    std::fs::write(&path, br#"{"a": [1, 2, 3]}"#).unwrap();
    let f = std::fs::File::options().write(true).open(&path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000))
        .unwrap();
    drop(f);
    let touched = Document::open(&path).unwrap();
    assert_eq!(touched.identity().content_hash, first_hash);
    assert!(!stored.matches(touched.identity()));
}

/// A document with a grouped array (5,000 elements), keys that need quotes, and depth.
fn document(extra: &str) -> Vec<u8> {
    let mut s = format!("{{{extra}\"meta\": {{\"it's\": \"q\", \"a b\": [true]}}, \"rows\": [");
    for i in 0..5_000 {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{{\"id\": {i}, \"tags\": [\"t{i}\"], \"deep\": {{\"x\": {{\"y\": [{i}]}}}}}}"
        ));
    }
    s.push_str("], \"\": null}");
    s.into_bytes()
}

const TARGETS: [&str; 8] = [
    "$",
    "$.meta",
    "$.meta['it\\'s']",
    "$.meta['a b'][0]",
    "$.rows[4321].deep.x.y[0]",
    "$.rows[4999].tags",
    "$.rows[1234].id",
    "$['']",
];

#[test]
fn describe_then_resolve_by_path_after_the_file_was_regenerated() {
    for budget in [None, Some(1)] {
        let old = document("");
        let old_index = index(&old, budget);
        let q: Vec<JsonPath> = TARGETS
            .iter()
            .map(|t| JsonPath::parse(t).unwrap())
            .collect();
        let mut marks = Vec::new();
        for query in &q {
            let found = select(&old, &old_index, query, &CancelToken::new()).unwrap();
            let d = describe(&old, &old_index, found[0].value.start).unwrap();
            assert_eq!(d.jsonpath, query.as_str(), "describe gives the same path");
            assert_eq!(d.at.value, found[0].value);
            marks.push(Bookmark::new(d.label, d.jsonpath, d.at.value.start));
        }
        let labels: Vec<&str> = marks.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(
            labels,
            ["$", "meta", "it's", "[0]", "[0]", "tags", "id", "\"\""]
        );

        // Same file: offsets.
        let same = resolve(&old, &old_index, &marks, true, &CancelToken::new()).unwrap();
        for (m, r) in marks.iter().zip(&same) {
            assert_eq!(r.unwrap().value.start, m.byte_offset);
        }

        // Regenerated with the same structure but other offsets: by path.
        let new = document("\"first\": [1, 2, 3],\n");
        let new_index = index(&new, budget);
        let again = resolve(&new, &new_index, &marks, false, &CancelToken::new()).unwrap();
        for (query, r) in q.iter().zip(&again) {
            let expect = select(&new, &new_index, query, &CancelToken::new()).unwrap()[0];
            let r = r.unwrap();
            assert_eq!(r.value, expect.value, "{query}");
            assert_eq!(r.line, if query.as_str() == "$" { 1 } else { 2 }, "{query}");
        }
        assert_ne!(again[6].unwrap().value.start, marks[6].byte_offset);
    }
}

#[test]
fn same_identity_but_no_value_at_the_offset_falls_back_to_the_path() {
    let bytes = br#"{"a": {"b": [10, 20]}}"#;
    let idx = index(bytes, None);
    let mut stale = Bookmark::new("[1]", "$.a.b[1]", 3); // offset inside a key
    let found = resolve(bytes, &idx, &[stale.clone()], true, &CancelToken::new()).unwrap();
    assert_eq!(found[0].unwrap().value.slice(bytes), b"20");
    // An offset that is a value start wins over the path while the identity matches.
    stale.byte_offset = offset_of(bytes, "10");
    let found = resolve(bytes, &idx, &[stale.clone()], true, &CancelToken::new()).unwrap();
    assert_eq!(found[0].unwrap().value.slice(bytes), b"10");
    // A bookmark that wasn't found last time is looked up by path.
    stale.not_found = true;
    let found = resolve(bytes, &idx, &[stale], true, &CancelToken::new()).unwrap();
    assert_eq!(found[0].unwrap().value.slice(bytes), b"20");
}

#[test]
fn removed_nodes_are_not_found() {
    let bytes = br#"{"a": [1]}"#;
    let idx = index(bytes, None);
    let marks = [
        Bookmark::new("x", "$.a[1]", 3),
        Bookmark::new("y", "$.b", 3),
        Bookmark::new("broken", "$.a[", 3),
        Bookmark::new("ok", "$.a[0]", 999),
        Bookmark::new("any", "$..*", 0),
    ];
    let found = resolve(bytes, &idx, &marks, false, &CancelToken::new()).unwrap();
    let texts: Vec<Option<&[u8]>> = found
        .iter()
        .map(|r| r.map(|r| r.value.slice(bytes)))
        .collect();
    assert_eq!(texts, [None, None, None, Some(&b"1"[..]), Some(b"[1]")]);
}

#[test]
fn describe_needs_a_value_start() {
    let bytes = br#"{"a": "text", "n": -1.5}"#;
    let idx = index(bytes, None);
    assert!(describe(bytes, &idx, 2).is_none(), "inside a key");
    assert!(describe(bytes, &idx, offset_of(bytes, "ext")).is_none());
    let d = describe(bytes, &idx, offset_of(bytes, "-1.5")).unwrap();
    assert_eq!((d.jsonpath.as_str(), d.label.as_str()), ("$.n", "n"));
    // A top-level scalar.
    let idx = index(b" 42 ", None);
    let d = describe(b" 42 ", &idx, 1).unwrap();
    assert_eq!((d.jsonpath.as_str(), d.at.value.end), ("$", 3));
}

#[test]
fn cancel_stops_resolving() {
    let bytes = document("");
    let idx = index(&bytes, None);
    let marks: Vec<Bookmark> = (0..2_000)
        .map(|i| Bookmark::new("x", format!("$.rows[{i}].id"), 0))
        .collect();
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(resolve(&bytes, &idx, &marks, false, &cancel).is_err());
}

fn json_value() -> impl Strategy<Value = serde_json::Value> {
    use serde_json::Value;
    let key = prop::sample::select(vec![
        "",
        "a",
        "b c",
        "it's",
        "\"q\"",
        "back\\slash",
        "ü",
        "日本",
        "new\nline",
        "$",
        "0",
        "a.b",
        "[x]",
        "@",
        "tab\t",
    ]);
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i32>().prop_map(Value::from),
        "[a-z\"\\\\ ]{0,6}".prop_map(Value::String),
    ];
    leaf.prop_recursive(6, 64, 8, move |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..8).prop_map(Value::Array),
            prop::collection::vec((key.clone(), inner), 0..8).prop_map(|members| {
                Value::Object(
                    members
                        .into_iter()
                        .map(|(k, v)| (k.to_owned(), v))
                        .collect(),
                )
            }),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Every value's described path resolves back to that value (compact and pretty
    /// text, full and adaptive indexes).
    #[test]
    fn every_value_resolves_back_by_path(v in json_value(), pretty in any::<bool>(), adaptive in any::<bool>()) {
        let text = if pretty {
            serde_json::to_string_pretty(&v).unwrap()
        } else {
            serde_json::to_string(&v).unwrap()
        };
        let bytes = text.as_bytes();
        let idx = index(bytes, adaptive.then_some(1));
        let all = select(bytes, &idx, &JsonPath::parse("$..*").unwrap(), &CancelToken::new()).unwrap();
        let mut marks = Vec::new();
        for c in &all {
            let d = describe(bytes, &idx, c.value.start).unwrap();
            prop_assert_eq!(d.at.value, c.value);
            JsonPath::parse(&d.jsonpath).unwrap();
            marks.push(Bookmark::new(d.label, d.jsonpath, c.value.start));
        }
        let found = resolve(bytes, &idx, &marks, false, &CancelToken::new()).unwrap();
        for (c, r) in all.iter().zip(&found) {
            prop_assert_eq!(r.map(|r| r.value), Some(c.value));
        }
    }
}
