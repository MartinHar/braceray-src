//! Big-file table checks (step 16b acceptance criteria). They need the big fixtures:
//!
//! ```sh
//! gen-fixtures orders --size 2g --out fixtures-data/orders_2g.json
//! cargo test -p braceray-core --release --test table_big -- --ignored --nocapture --test-threads 1
//! ```
//! `BRACERAY_FIXTURES` overrides the fixture directory (default: `<repo>/fixtures-data`),
//! `BRACERAY_BIG_FILES` picks the files (default
//! `orders_2g.json,orders_min_2g.json,logs_1g.ndjson`; `.ndjson` files open as JSON Lines).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use braceray_core::index::{IndexOptions, build_index};
use braceray_core::nav::{NavCache, Navigator};
use braceray_core::table::{
    Discovery, SortOrder, discover_columns, rows_if_ready, sort_rows, table_source,
};
use braceray_core::{CancelToken, Document, Error, Progress};

fn fixtures() -> Vec<PathBuf> {
    let dir = std::env::var_os("BRACERAY_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures-data"));
    let names = std::env::var("BRACERAY_BIG_FILES")
        .unwrap_or_else(|_| "orders_2g.json,orders_min_2g.json,logs_1g.ndjson".to_owned());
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

#[test]
#[ignore = "needs the big fixtures; run in release"]
fn table_on_big_files() {
    for path in fixtures() {
        eprintln!("{}", path.display());
        let doc = Document::open(&path).unwrap();
        let opts = IndexOptions {
            json_lines: path.extension().is_some_and(|e| e == "ndjson"),
            ..IndexOptions::default()
        };
        let index = build_index(&doc, &opts, &CancelToken::new(), &Progress::default()).unwrap();
        let bytes = doc.bytes();
        let (cancel, progress) = (CancelToken::new(), Progress::default());

        // Open as table, warm file, cold navigation cache: what the app does on a worker.
        let mut best = Duration::MAX;
        let mut cols = None;
        let mut array = None;
        for _ in 0..3 {
            let cache = NavCache::default();
            let nav = Navigator::with_cache(bytes, &index, &cache);
            let t = Instant::now();
            let a = table_source(&nav, &nav.root().unwrap()).unwrap();
            nav.prepare(&a, &cancel).unwrap();
            let prepared = t.elapsed();
            let c = discover_columns(&nav, &a, Discovery::Sample, &cancel, &progress).unwrap();
            let first: Vec<u64> = (0..40).collect();
            let rows = rows_if_ready(&nav, &a, &c, &first);
            best = best.min(t.elapsed());
            eprintln!("    prepare {prepared:.2?}, total {:.2?}", t.elapsed());
            assert_eq!(rows.rows.len(), 40);
            assert!(rows.pending.is_empty());
            cols = Some(c);
            array = Some(a);
        }
        let (cols, array) = (cols.unwrap(), array.unwrap());
        let names: Vec<_> = cols.as_slice().iter().map(|c| c.name.as_str()).collect();
        eprintln!(
            "  open as table: {best:.2?} ({} rows, {} columns: {names:?})",
            cols.total_rows(),
            cols.len()
        );

        let nav = Navigator::new(bytes, &index);
        nav.prepare(&array, &cancel).unwrap();
        let n = cols.total_rows();
        let jsonl = opts.json_lines;
        let numeric = if jsonl { "status" } else { "total" };
        let string = if jsonl { "msg" } else { "uuid" };
        for (label, key) in [("numeric", numeric), ("string", string)] {
            let Some(col) = cols.member_column(key.as_bytes()) else {
                eprintln!("  no column {key}");
                continue;
            };
            let t = Instant::now();
            let perm = sort_rows(
                &nav,
                &array,
                &cols,
                col,
                SortOrder::Ascending,
                &cancel,
                &progress,
            )
            .unwrap();
            let took = t.elapsed();
            assert_eq!(perm.len() as u64, n);
            eprintln!(
                "  sort {label} by {key}: {took:.2?} (keys {} MB, result {} MB)",
                (n * 24) >> 20,
                (n * 4) >> 20
            );
        }

        // Cancel during a sort: returns within 50 ms.
        let col = cols.member_column(string.as_bytes()).unwrap_or(0);
        for delay in [Duration::from_millis(30), Duration::from_millis(300)] {
            let token = CancelToken::new();
            let token2 = token.clone();
            let canceller = std::thread::spawn(move || {
                std::thread::sleep(delay);
                token2.cancel();
                Instant::now()
            });
            let r = sort_rows(
                &nav,
                &array,
                &cols,
                col,
                SortOrder::Descending,
                &token,
                &progress,
            );
            let ended = Instant::now();
            let cancelled_at = canceller.join().unwrap();
            let latency = ended.saturating_duration_since(cancelled_at);
            eprintln!(
                "  cancel after {delay:?}: returned {latency:.2?} later ({r:?})",
                r = r.as_ref().map(|_| "done")
            );
            if matches!(r, Err(Error::Cancelled)) {
                assert!(latency < Duration::from_millis(50), "{latency:?}");
            }
        }
    }
}
