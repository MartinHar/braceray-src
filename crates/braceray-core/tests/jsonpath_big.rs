//! Big-file JSONPath checks (step 14 acceptance criteria). They need the 2 GB fixtures:
//!
//! ```sh
//! gen-fixtures orders --size 2g --out fixtures-data/orders_2g.json
//! cargo test -p braceray-core --release --test jsonpath_big -- --ignored --nocapture --test-threads 1
//! ```
//! `BRACERAY_FIXTURES` overrides the fixture directory (default: `<repo>/fixtures-data`),
//! `BRACERAY_BIG_FILES` picks the files (default `orders_2g.json,orders_min_2g.json`).
//! The fixture is a top-level array of orders, so the step's `$.orders[*]…` is `$[*]…`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use braceray_core::index::{IndexOptions, build_index};
use braceray_core::job::no_repaint;
use braceray_core::jsonpath::{JsonPath, start_query};
use braceray_core::search::SearchOptions;
use braceray_core::{CancelToken, Document, Index, Progress};

fn fixtures() -> Vec<PathBuf> {
    let dir = std::env::var_os("BRACERAY_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures-data"));
    let names = std::env::var("BRACERAY_BIG_FILES")
        .unwrap_or_else(|_| "orders_2g.json,orders_min_2g.json".to_owned());
    names
        .split(',')
        .map(|n| dir.join(n))
        .filter(|p| {
            let ok = p.exists();
            if !ok {
                eprintln!("skipped: {} not found (run gen-fixtures)", p.display());
            }
            ok
        })
        .collect()
}

fn open(path: &std::path::Path) -> (Arc<Document>, Arc<Index>) {
    let doc = Document::open(path).unwrap();
    let t = Instant::now();
    let index = build_index(
        &doc,
        &IndexOptions::default(),
        &CancelToken::new(),
        &Progress::default(),
    )
    .unwrap();
    eprintln!("  index built in {:.2?}", t.elapsed());
    (doc, Arc::new(index))
}

/// Runs `q` `runs` times; returns (count, best total time, best time to the first result).
fn timed(
    doc: &Arc<Document>,
    index: &Arc<Index>,
    q: &str,
    runs: usize,
) -> (u64, Duration, Duration) {
    let q = JsonPath::parse(q).unwrap();
    let (mut best, mut first_best, mut count) = (Duration::MAX, Duration::MAX, 0);
    for _ in 0..runs {
        let t = Instant::now();
        let h = start_query(
            doc.clone(),
            index.clone(),
            &q,
            SearchOptions::default(),
            no_repaint(),
        );
        let mut first = None;
        while !h.is_done() {
            if first.is_none() && h.stored() > 0 {
                first = Some(t.elapsed());
            }
            std::thread::yield_now();
        }
        let total = t.elapsed();
        best = best.min(total);
        first_best = first_best.min(first.unwrap_or(total));
        count = h.count();
    }
    (count, best, first_best)
}

#[test]
#[ignore = "needs the 2 GB fixtures; run in release"]
fn jsonpath_on_2g() {
    for path in fixtures() {
        eprintln!("{}", path.display());
        let (doc, index) = open(&path);
        let records = index
            .nodes()
            .first()
            .map(|n| n.child_count())
            .unwrap_or_default() as u64;
        for (q, want) in [
            ("$..price", None),
            ("$[*].customer.email", Some(records)),
            ("$[?@.paid == true && @.customer.country == 'DE'].id", None),
            ("$[?length(@.items) >= 4].items[-1].price", None),
            ("$..[?@.qty > 9].sku", None),
        ] {
            let (count, total, first) = timed(&doc, &index, q, 2);
            eprintln!("  {q}: {count} results in {total:.2?}, first after {first:.2?}");
            if let Some(w) = want {
                assert_eq!(count, w, "{q}");
            }
            if q == "$..price" {
                assert!(total < Duration::from_secs(5), "$..price took {total:?}");
            }
            if q.starts_with("$[*].customer") {
                assert!(
                    first < Duration::from_millis(300),
                    "first result after {first:?}"
                );
            }
        }
    }
}

#[test]
#[ignore = "needs the 2 GB fixtures; run in release"]
fn filter_on_2g_reports_progress_and_cancels() {
    for path in fixtures() {
        let (doc, index) = open(&path);
        let q = JsonPath::parse("$[?@.items[*].price && count(@..*) > 30].customer").unwrap();
        let h = start_query(
            doc.clone(),
            index.clone(),
            &q,
            SearchOptions::default(),
            no_repaint(),
        );
        let mut seen = Vec::new();
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(400) {
            seen.push(h.progress());
            std::thread::sleep(Duration::from_millis(50));
        }
        let c = Instant::now();
        h.cancel();
        h.wait();
        let stop = c.elapsed();
        eprintln!(
            "{}: progress {:?} … cancelled with {} results, stopped in {stop:.2?}",
            path.display(),
            &seen[seen.len().saturating_sub(3)..],
            h.count()
        );
        assert!(
            seen.windows(2).all(|w| w[0] <= w[1]),
            "progress must not go back"
        );
        assert!(seen.last().is_some_and(|&p| p > 0.0), "progress moved");
        assert!(stop < Duration::from_millis(100), "stopped in {stop:?}");
        assert!(!h.is_running());
    }
}
