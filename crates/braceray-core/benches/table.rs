//! Table view benchmarks on the 100 MB `orders` fixture (generated into
//! `target/bench-fixtures`): one viewport of cells, sampled column discovery, and a
//! numeric sort (step 16b). The 2 GB sorts are in `tests/table_big.rs`.
//!
//! `cargo bench -p braceray-core --bench table -- --quick` · results go to docs/PERF.md.

use std::path::PathBuf;

use braceray_core::index::{IndexOptions, build_bytes};
use braceray_core::nav::Navigator;
use braceray_core::table::{Discovery, SortOrder, discover_columns, rows_if_ready, sort_rows};
use braceray_core::{CancelToken, Progress};
use criterion::{Criterion, criterion_group, criterion_main};

fn fixture_100m() -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/bench-fixtures");
    std::fs::create_dir_all(&dir).expect("create bench fixture dir");
    let path = dir.join("orders_100m.json");
    if !path.exists() {
        let opts = gen_fixtures::orders::RecordsOpts {
            size: 100 << 20,
            seed: 42,
            minified: false,
        };
        gen_fixtures::orders::generate_orders(&path, opts).expect("generate fixture");
    }
    std::fs::read(&path).expect("read fixture")
}

fn benches(c: &mut Criterion) {
    let bytes = fixture_100m();
    let (cancel, progress) = (CancelToken::new(), Progress::default());
    let idx = build_bytes(&bytes, &IndexOptions::default(), &cancel, &progress).expect("index");
    let nav = Navigator::new(&bytes, &idx);
    let array = nav.root_container().expect("root");

    c.bench_function("table_100m/discover_sampled", |b| {
        b.iter(|| discover_columns(&nav, &array, Discovery::Sample, &cancel, &progress))
    });

    let cols = discover_columns(&nav, &array, Discovery::Sample, &cancel, &progress).expect("cols");
    nav.prepare(&array, &cancel).expect("prepare");
    let n = nav.child_count(&array);
    // 40 rows at changing positions (each read starts from a checkpoint, not a cursor).
    let mut at = 0u64;
    c.bench_function("table_100m/viewport_rows", |b| {
        b.iter(|| {
            at = (at + 7919 * 13) % (n - 40);
            let rows: Vec<u64> = (at..at + 40).collect();
            rows_if_ready(&nav, &array, &cols, &rows)
        })
    });

    let total = cols.member_column(b"total").expect("total column");
    let mut g = c.benchmark_group("table_100m");
    g.sample_size(10);
    g.bench_function("sort_numeric", |b| {
        b.iter(|| {
            sort_rows(
                &nav,
                &array,
                &cols,
                total,
                SortOrder::Ascending,
                &cancel,
                &progress,
            )
        })
    });
    g.finish();
}

criterion_group!(table_benches, benches);
criterion_main!(table_benches);
