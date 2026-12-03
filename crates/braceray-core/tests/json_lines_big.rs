//! Step 16 acceptance on a 1 GB JSON Lines file: the index builds within the targets of
//! JSON of the same size (2 GB < 5 s, so 1 GB < 2.5 s; index ≤ 25 % of the file). Ignored
//! by default:
//!
//! ```sh
//! gen-fixtures ndjson --size 1g --out fixtures-data/logs_1g.ndjson
//! cargo test -p braceray-core --release --test json_lines_big -- --ignored --nocapture
//! ```
//! `BRACERAY_FIXTURES` overrides the fixture directory (default: `<repo>/fixtures-data`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use braceray_core::index::{IndexOptions, build_index};
use braceray_core::jsonpath::{JsonPath, select};
use braceray_core::{CancelToken, Document, Progress};

fn fixture_1g() -> Option<PathBuf> {
    let dir = std::env::var_os("BRACERAY_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures-data"));
    let path = dir.join("logs_1g.ndjson");
    if path.exists() {
        Some(path)
    } else {
        eprintln!("skipped: {} not found (run gen-fixtures)", path.display());
        None
    }
}

#[test]
#[ignore = "needs fixtures-data/logs_1g.ndjson"]
fn index_1g_json_lines_within_the_json_targets() {
    let Some(path) = fixture_1g() else { return };
    let doc = Document::open(&path).unwrap();
    assert_eq!(doc.sniff(), braceray_core::Sniff::NdJson);
    let opts = IndexOptions {
        json_lines: true,
        ..IndexOptions::default()
    };
    let mut best = Duration::MAX;
    let mut index = None;
    for _ in 0..3 {
        let start = Instant::now();
        let built = build_index(&doc, &opts, &CancelToken::new(), &Progress::default()).unwrap();
        best = best.min(start.elapsed());
        index = Some(built);
    }
    let index = index.unwrap();
    let records = index.records().unwrap();
    let share = index.memory_bytes() as f64 / doc.len() as f64;
    let gbps = doc.len() as f64 / best.as_secs_f64() / 1e9;
    eprintln!(
        "logs_1g.ndjson: best of 3 {best:?} ({gbps:.2} GB/s), {} records, {} invalid, {} nodes, index {:.1} % of the file",
        records.len(),
        records.errors().len(),
        index.nodes().len(),
        share * 100.0
    );
    assert!(records.errors().is_empty());
    assert!(best < Duration::from_millis(2500), "{best:?}");
    assert!(share <= 0.25, "{share}");

    let start = Instant::now();
    let q = JsonPath::parse("$.level").unwrap();
    let found = select(doc.bytes(), &index, &q, &CancelToken::new()).unwrap();
    eprintln!(
        "$.level: {} results in {:?} (one thread)",
        found.len(),
        start.elapsed()
    );
    assert_eq!(found.len() as u64, records.len());

    // The parallel job the app runs (all cores).
    let want = found.len() as u64;
    let bytes = std::sync::Arc::new(doc.bytes().to_vec());
    let index = std::sync::Arc::new(index);
    let start = Instant::now();
    let h = braceray_core::jsonpath::start_query(
        bytes,
        index,
        &q,
        braceray_core::search::SearchOptions::default(),
        braceray_core::job::no_repaint(),
    );
    h.wait();
    eprintln!(
        "$.level job: {} results in {:?}",
        h.count(),
        start.elapsed()
    );
    assert_eq!(h.count(), want);
}
