//! The parallel JSONPath job: results equal the sequential evaluation for any unit size
//! (unit boundaries anywhere, seeks through nested containers, adaptive indexes), the
//! handle navigates like a text search, the stored cap holds, and cancel stops it.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use braceray_core::index::{IndexOptions, build_bytes};
use braceray_core::job::no_repaint;
use braceray_core::jsonpath::{JsonPath, select, start_query};
use braceray_core::search::{Match, SearchHandle, SearchOptions};
use braceray_core::{CancelToken, Index, Progress};
use common::{json_tree, layout, serialize};
use proptest::prelude::*;

const QUERIES: &[&str] = &[
    "$",
    "$..*",
    "$..a",
    "$..key",
    "$..[0]",
    "$..[-1]",
    "$..[1:3]",
    "$..[::-2]",
    "$[*]",
    "$.*.*",
    "$..[?@.key]",
    "$..[?@ == 'a']",
    "$..[?length(@) > 1]",
    "$..key..a",
    "$..[?count(@.*) >= 2][0]",
    "$[0]..*",
    "$[-1]..[*]",
];

fn index(bytes: &[u8], budget: Option<u64>) -> Index {
    let mut opts = IndexOptions::default();
    if let Some(b) = budget {
        opts.memory_budget = b;
    }
    build_bytes(bytes, &opts, &CancelToken::new(), &Progress::default()).unwrap()
}

fn all(h: &SearchHandle) -> Vec<Match> {
    (0..h.stored()).map(|i| h.get(i).unwrap()).collect()
}

fn parallel(bytes: &[u8], index: &Index, q: &JsonPath, chunk: usize) -> SearchHandle {
    let opts = SearchOptions {
        chunk_size: chunk,
        ..SearchOptions::default()
    };
    let h = start_query(
        Arc::new(bytes.to_vec()),
        Arc::new(index.clone()),
        q,
        opts,
        no_repaint(),
    );
    h.wait();
    h
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn units_match_the_sequential_walk(
        t in json_tree(),
        l in layout(),
        qi in 0..QUERIES.len(),
        adaptive in any::<bool>(),
    ) {
        let (bytes, _) = serialize(&t, &l);
        let index = index(&bytes, adaptive.then_some(1));
        let q = JsonPath::parse(QUERIES[qi]).unwrap();
        let want: Vec<Match> = select(&bytes, &index, &q, &CancelToken::new())
            .unwrap()
            .iter()
            .map(|c| Match { offset: c.value.start, len: (c.value.end - c.value.start) as u32 })
            .collect();
        for chunk in [1usize, 3, 64, 1000, 8 << 20] {
            let h = parallel(&bytes, &index, &q, chunk);
            prop_assert!(h.is_done());
            prop_assert_eq!(h.count(), want.len() as u64);
            prop_assert_eq!(&all(&h), &want, "{} with units of {}", QUERIES[qi], chunk);
            prop_assert_eq!(h.progress(), 1.0);
        }
    }
}

/// An array of `n` order-like records.
fn records(n: usize) -> Vec<u8> {
    let mut s = String::from("[");
    for i in 0..n {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            r#"{{"id": {i}, "customer": {{"email": "u{i}@x.io", "tags": ["a", "b"]}}, "items": [{{"price": {}.5}}, {{"price": {}}}]}}"#,
            i % 50,
            i % 7
        ));
    }
    s.push(']');
    s.into_bytes()
}

#[test]
fn navigation_like_a_text_search() {
    let bytes = records(2000);
    let idx = index(&bytes, None);
    let q = JsonPath::parse("$[*].customer.email").unwrap();
    let h = parallel(&bytes, &idx, &q, 4096);
    assert_eq!(h.count(), 2000);
    assert!(!h.is_capped());
    let first = h.get(0).unwrap();
    assert_eq!(
        &bytes[first.offset as usize..first.end() as usize],
        b"\"u0@x.io\""
    );
    let second = h.next_after(first.offset).unwrap();
    assert_eq!(h.get(1), Some(second));
    assert_eq!(h.prev_before(second.offset), Some(first));
    assert_eq!(h.prev_before(first.offset), None);
    assert_eq!(h.index_of_offset(second.offset), Ok(1));
    let in_range = h.matches_in(first.offset, second.end(), 10);
    assert_eq!(in_range, [first, second]);
    assert!(h.duration().is_some());
}

#[test]
fn stored_results_are_capped_but_the_count_is_exact() {
    let bytes = records(3000);
    let idx = index(&bytes, None);
    let q = JsonPath::parse("$..price").unwrap();
    let opts = SearchOptions {
        chunk_size: 2048,
        max_stored_results: 1000,
        ..SearchOptions::default()
    };
    let h = start_query(
        Arc::new(bytes.clone()),
        Arc::new(idx),
        &q,
        opts,
        no_repaint(),
    );
    h.wait();
    assert_eq!(h.count(), 6000);
    assert_eq!(h.stored(), 1000);
    assert!(h.is_capped());
    let last = h.get(999).unwrap();
    assert_eq!(h.next_after(last.offset), None);
}

#[test]
fn filters_on_a_container_value_of_the_root() {
    // The root array is split into units; the filter compares whole objects.
    let mut s = String::from("{\"meta\": {\"k\": 1}, \"list\": [");
    for i in 0..500 {
        if i > 0 {
            s.push(',');
        }
        s.push_str(if i % 3 == 0 {
            "{\"k\": 1}"
        } else {
            "{\"k\": 2}"
        });
    }
    s.push_str("]}");
    let bytes = s.into_bytes();
    let idx = index(&bytes, None);
    let q = JsonPath::parse("$.list[?@ == $.meta]").unwrap();
    let h = parallel(&bytes, &idx, &q, 100);
    assert_eq!(h.count(), 167);
}

#[test]
fn cancel_stops_quickly() {
    let bytes = records(60_000); // ~7 MB
    let idx = Arc::new(index(&bytes, None));
    let bytes = Arc::new(bytes);
    // Heavy: each unit counts every value of the document once (`$..*`), and every
    // value's descendants.
    let q = JsonPath::parse("$..[?count(@..*) >= 0 && count($..*) > 0]").unwrap();
    let opts = SearchOptions {
        chunk_size: 64 << 10,
        ..SearchOptions::default()
    };
    let h = start_query(bytes, idx, &q, opts, no_repaint());
    std::thread::sleep(Duration::from_millis(20));
    let t = Instant::now();
    h.cancel();
    h.wait();
    let stopped = t.elapsed();
    assert!(
        !h.is_done(),
        "finished before the cancel; make the query heavier"
    );
    assert!(!h.is_running());
    assert!(stopped < Duration::from_millis(200), "took {stopped:?}");
}

#[test]
fn empty_and_scalar_documents() {
    for (text, q, n) in [
        ("", "$", 0),
        ("  ", "$..*", 0),
        ("42", "$", 1),
        ("\"s\"", "$..*", 0),
    ] {
        let bytes = text.as_bytes();
        let idx = index(bytes, None);
        let h = parallel(bytes, &idx, &JsonPath::parse(q).unwrap(), 1);
        assert!(h.is_done(), "{text:?}");
        assert_eq!(h.count(), n, "{text:?} {q}");
    }
}
