//! JSONPath benchmarks on the 100 MB `orders` fixture (generated into
//! `target/bench-fixtures`): descendant queries and filters, full result counts on the
//! parallel job (step 14).
//!
//! `cargo bench -p braceray-core --bench jsonpath -- --quick` · results go to docs/PERF.md.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use braceray_core::index::{IndexOptions, build_bytes};
use braceray_core::job::no_repaint;
use braceray_core::jsonpath::{JsonPath, start_query};
use braceray_core::search::SearchOptions;
use braceray_core::{CancelToken, Index, Progress};
use criterion::{Criterion, Throughput, criterion_group, criterion_main};

fn fixture_100m() -> Arc<Vec<u8>> {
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
    Arc::new(std::fs::read(&path).expect("read fixture"))
}

fn count(bytes: &Arc<Vec<u8>>, index: &Arc<Index>, q: &JsonPath) -> u64 {
    let h = start_query(
        bytes.clone(),
        index.clone(),
        q,
        SearchOptions::default(),
        no_repaint(),
    );
    h.wait();
    h.count()
}

fn benches(c: &mut Criterion) {
    let bytes = fixture_100m();
    let index = Arc::new(
        build_bytes(
            &bytes[..],
            &IndexOptions::default(),
            &CancelToken::new(),
            &Progress::default(),
        )
        .expect("index"),
    );
    for (group, queries) in [
        (
            "jsonpath_descendant_100m",
            &[
                ("price", "$..price"),
                ("email_path", "$[*].customer.email"),
                ("wildcard", "$..*"),
            ][..],
        ),
        (
            "jsonpath_filter_100m",
            &[
                ("and", "$[?@.paid == true && @.customer.country == 'DE'].id"),
                ("length", "$[?length(@.items) >= 4].items[-1].price"),
                ("descendant", "$..[?@.qty > 9].sku"),
                (
                    "match",
                    "$[?match(@.customer.email, '.*@example\\\\.com')].id",
                ),
            ][..],
        ),
    ] {
        let mut g = c.benchmark_group(group);
        g.throughput(Throughput::Bytes(bytes.len() as u64));
        g.sample_size(10);
        g.measurement_time(Duration::from_secs(5));
        for (name, text) in queries {
            let q = JsonPath::parse(text).expect("query");
            g.bench_function(*name, |b| b.iter(|| count(&bytes, &index, &q)));
        }
        g.finish();
    }
}

criterion_group!(jsonpath_benches, benches);
criterion_main!(jsonpath_benches);
