//! Export benchmarks on the 100 MB `orders` fixture (generated into
//! `target/bench-fixtures`): the records holding `"paid": true` as a JSON array in
//! original format and minified, all records as CSV, and 100 MB of UTF-16 → UTF-8 (step
//! 17). The 2 GB / 1 GB runs are in `tests/export_big.rs`.
//!
//! `cargo bench -p braceray-core --bench export -- --quick` · results go to docs/PERF.md.

use std::io::sink;
use std::path::PathBuf;

use braceray_core::copy::CopyStyle;
use braceray_core::export::csv::{CsvColumn, CsvOptions, Rows, write_csv};
use braceray_core::export::json::{Found, JsonOptions, Layout, Unit, write_results};
use braceray_core::export::utf8::{CHUNK, transcode};
use braceray_core::index::{IndexOptions, build_bytes};
use braceray_core::nav::Navigator;
use braceray_core::search::Match;
use braceray_core::table::{Discovery, discover_columns};
use braceray_core::{CancelToken, Encoding, Progress};
use criterion::{Criterion, Throughput, criterion_group, criterion_main};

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
    let needle = b"\"paid\": true";
    let matches: Vec<Match> = memchr::memmem::find_iter(&bytes, needle)
        .map(|o| Match {
            offset: o as u64,
            len: needle.len() as u32,
        })
        .collect();

    let mut g = c.benchmark_group("export_100m");
    g.sample_size(10);
    for (name, style) in [
        ("records_raw", CopyStyle::Raw),
        ("records_minified", CopyStyle::Minified),
    ] {
        let opts = JsonOptions {
            unit: Unit::Record,
            layout: Layout::Array,
            style,
            with_path: false,
        };
        g.bench_function(name, |b| {
            b.iter(|| {
                write_results(
                    &nav,
                    matches.iter().copied(),
                    Found::Text,
                    &opts,
                    &mut sink(),
                    "o.json".as_ref(),
                    &cancel,
                    &progress,
                )
            })
        });
    }

    let array = nav.root_container().expect("root");
    let table =
        discover_columns(&nav, &array, Discovery::Sample, &cancel, &progress).expect("cols");
    let cols = CsvColumn::from_table(&table, &table.display_order());
    g.bench_function("csv_all", |b| {
        b.iter(|| {
            write_csv(
                &nav,
                &array,
                &cols,
                Rows::All,
                &CsvOptions::default(),
                &mut sink(),
                "o.csv".as_ref(),
                &cancel,
                &progress,
            )
        })
    });

    let text = String::from_utf8_lossy(&bytes);
    let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    g.throughput(Throughput::Bytes(utf16.len() as u64));
    g.bench_function("utf16_to_utf8", |b| {
        b.iter(|| {
            transcode(
                &utf16,
                Encoding::Utf16Le,
                CHUNK,
                &mut sink(),
                "o.json".as_ref(),
                &cancel,
                &progress,
            )
        })
    });
    g.finish();
}

criterion_group!(group, benches);
criterion_main!(group);
