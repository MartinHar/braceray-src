//! Diff benchmarks on a 100 MB `orders` pair with 100 known changes (generated into
//! `target/bench-fixtures/diff100m`): by position, by key `id` and best match.
//!
//! `cargo bench -p braceray-core --bench diff -- --quick` · results go to docs/PERF.md.

use std::path::PathBuf;
use std::time::Duration;

use braceray_core::diff::{ArrayMode, DiffOptions, diff};
use braceray_core::index::{IndexOptions, build_index};
use braceray_core::nav::Navigator;
use braceray_core::{CancelToken, Document, Index, Progress};
use criterion::{Criterion, Throughput, criterion_group, criterion_main};

fn fixtures() -> (PathBuf, PathBuf) {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/bench-fixtures/diff100m");
    let (a, b) = (dir.join("diff_a_100m.json"), dir.join("diff_b_100m.json"));
    if !a.exists() || !b.exists() {
        std::fs::create_dir_all(&dir).expect("create bench fixture dir");
        gen_fixtures::diff::generate_diff(&dir, 100 << 20, 100, 42).expect("generate fixture");
    }
    (a, b)
}

fn open(path: &std::path::Path) -> (std::sync::Arc<Document>, Index) {
    let doc = Document::open(path).expect("open fixture");
    let index = build_index(
        &doc,
        &IndexOptions::default(),
        &CancelToken::new(),
        &Progress::default(),
    )
    .expect("index");
    (doc, index)
}

fn benches(c: &mut Criterion) {
    let (pa, pb) = fixtures();
    let ((da, ia), (db, ib)) = (open(&pa), open(&pb));
    let (na, nb) = (
        Navigator::new(da.bytes(), &ia),
        Navigator::new(db.bytes(), &ib),
    );
    let mut g = c.benchmark_group("diff_100m");
    g.throughput(Throughput::Bytes(da.len() + db.len()));
    g.sample_size(10);
    g.measurement_time(Duration::from_secs(8));
    for (name, arrays) in [
        ("diff_by_index", ArrayMode::Index),
        ("diff_by_key", ArrayMode::Key("id".to_owned())),
        ("diff_lcs", ArrayMode::Lcs),
    ] {
        let options = DiffOptions {
            arrays,
            ..DiffOptions::default()
        };
        g.bench_function(name, |b| {
            b.iter(|| {
                let d = diff(
                    &na,
                    &nb,
                    &options,
                    &CancelToken::new(),
                    &Progress::default(),
                )
                .expect("diff");
                assert_eq!(d.counts.total(), 100);
            })
        });
    }
    g.bench_function("diff_identical", |b| {
        b.iter(|| {
            let d = diff(
                &na,
                &na,
                &DiffOptions::default(),
                &CancelToken::new(),
                &Progress::default(),
            )
            .expect("diff");
            assert!(d.is_identical());
        })
    });
    g.finish();
}

criterion_group!(diff_benches, benches);
criterion_main!(diff_benches);
