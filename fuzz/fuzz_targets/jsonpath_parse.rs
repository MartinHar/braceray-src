//! Arbitrary query text → the parser must not panic. When it parses, the query runs over
//! a small arbitrary document (the second part of the input) sequentially and through the
//! parallel job with tiny units: neither may panic, and both must give the same results
//! in strictly increasing document order.
#![no_main]

use std::sync::Arc;

use braceray_core::index::{IndexOptions, build_bytes};
use braceray_core::job::no_repaint;
use braceray_core::jsonpath::{JsonPath, select, start_query};
use braceray_core::search::SearchOptions;
use braceray_core::{CancelToken, Progress};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // "<query>\0<document>"
    let (query, doc) = match data.iter().position(|&b| b == 0) {
        Some(i) => (&data[..i], &data[i + 1..]),
        None => (data, &b"{\"a\": [1, {\"b\": \"x\"}, [2, 3]], \"c\": null}"[..]),
    };
    let Ok(text) = std::str::from_utf8(query) else {
        return;
    };
    let Ok(q) = JsonPath::parse(text) else {
        return;
    };
    if doc.len() > 4096 {
        return;
    }
    let Ok(index) = build_bytes(doc, &IndexOptions::default(), &CancelToken::new(), &Progress::default())
    else {
        return;
    };
    let seq = select(doc, &index, &q, &CancelToken::new()).expect("not cancelled");
    assert!(seq.windows(2).all(|w| w[0].value.start < w[1].value.start));
    for chunk in [1usize, 17] {
        let opts = SearchOptions {
            chunk_size: chunk,
            ..SearchOptions::default()
        };
        let h = start_query(
            Arc::new(doc.to_vec()),
            Arc::new(index.clone()),
            &q,
            opts,
            no_repaint(),
        );
        h.wait();
        assert_eq!(h.count(), seq.len() as u64);
        for (i, c) in seq.iter().enumerate() {
            assert_eq!(h.get(i).map(|m| m.offset), Some(c.value.start));
        }
    }
});
