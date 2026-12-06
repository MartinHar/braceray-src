//! Big-file export checks (step 17 acceptance criteria). They need the 2 GB orders file:
//!
//! ```sh
//! gen-fixtures orders --size 2g --out fixtures-data
//! cargo test -p braceray-core --release --test export_big -- --ignored --nocapture --test-threads 1
//! ```
//! `BRACERAY_FIXTURES` overrides the fixture directory (default: `<repo>/fixtures-data`).
//! Outputs go to `<fixtures>/export-out` and are deleted at the end.

use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use braceray_core::copy::CopyStyle;
use braceray_core::export::json::{Found, JsonOptions, Layout, Unit, write_results};
use braceray_core::export::utf8::convert_file;
use braceray_core::export::{is_part_file, write_file};
use braceray_core::index::{IndexOptions, build_index};
use braceray_core::job::no_repaint;
use braceray_core::nav::Navigator;
use braceray_core::search::{SearchOptions, SearchQuery, start_search};
use braceray_core::{CancelToken, Document, Encoding, Error, Progress};
use serde::de::IgnoredAny;

fn fixtures() -> PathBuf {
    std::env::var_os("BRACERAY_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures-data"))
}

fn out_dir() -> PathBuf {
    let d = fixtures().join("export-out");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mb_per_s(bytes: u64, d: Duration) -> f64 {
    bytes as f64 / (1 << 20) as f64 / d.as_secs_f64()
}

/// Items of a JSON array file, checked by serde without building values.
fn count_array(path: &Path) -> usize {
    let r = BufReader::with_capacity(1 << 20, std::fs::File::open(path).unwrap());
    let items: Vec<IgnoredAny> = serde_json::from_reader(r).unwrap();
    items.len()
}

/// Lines of a JSON Lines file, each checked by serde.
fn count_lines(path: &Path) -> usize {
    let r = BufReader::with_capacity(1 << 20, std::fs::File::open(path).unwrap());
    serde_json::Deserializer::from_reader(r)
        .into_iter::<IgnoredAny>()
        .map(Result::unwrap)
        .count()
}

#[test]
#[ignore = "needs orders_2g.json; run in release"]
fn export_a_million_records_from_2g() {
    let src = fixtures().join("orders_2g.json");
    let Ok(doc) = Document::open(&src) else {
        eprintln!("skipped: {} not found (run gen-fixtures)", src.display());
        return;
    };
    let (c, p) = (CancelToken::new(), Progress::default());
    let t = Instant::now();
    let index = build_index(&doc, &IndexOptions::default(), &c, &p).unwrap();
    eprintln!("index: {:?}", t.elapsed());
    let doc: Arc<Document> = doc;
    let t = Instant::now();
    let search = start_search(
        Arc::clone(&doc),
        &SearchQuery::new("\"paid\": true"),
        SearchOptions::default(),
        no_repaint(),
    )
    .unwrap();
    search.wait();
    let n = search.count();
    eprintln!("search: {n} matches in {:?}", t.elapsed());
    assert!(n >= 1_000_000, "{n} matches");
    assert!(!search.is_capped());
    let matches: Vec<_> = (0..search.stored()).filter_map(|i| search.get(i)).collect();
    let nav = Navigator::new(doc.bytes(), &index);
    let dir = out_dir();
    for (layout, style, name) in [
        (Layout::Array, CopyStyle::Raw, "records.json"),
        (Layout::Lines, CopyStyle::Raw, "records.jsonl"),
        (Layout::Array, CopyStyle::Minified, "records.min.json"),
    ] {
        let out = dir.join(name);
        let opts = JsonOptions {
            unit: Unit::Record,
            layout,
            style,
            with_path: false,
        };
        let t = Instant::now();
        let sum = write_file(&out, &[&src], |w| {
            write_results(
                &nav,
                matches.iter().copied(),
                Found::Text,
                &opts,
                w,
                &out,
                &c,
                &p,
            )
        })
        .unwrap();
        let took = t.elapsed();
        let bytes = std::fs::metadata(&out).unwrap().len();
        let speed = mb_per_s(bytes, took);
        eprintln!(
            "{name}: {} items, {} MB in {took:?} = {speed:.0} MB/s",
            sum.items,
            bytes >> 20
        );
        assert_eq!(sum.items, n, "one record per match");
        let parsed = match layout {
            Layout::Array => count_array(&out),
            Layout::Lines => count_lines(&out),
        };
        assert_eq!(parsed as u64, n);
        // The criterion: original format (an array keeps every record's bytes; JSON Lines
        // has to minify records that span lines).
        if layout == Layout::Array && style == CopyStyle::Raw && !cfg!(debug_assertions) {
            assert!(speed >= 500.0, "{name}: {speed:.0} MB/s < 500");
        }
        std::fs::remove_file(&out).unwrap();
    }
}

/// Writes about `size` bytes of UTF-16 LE (with a BOM) made from the start of the orders
/// file.
fn make_utf16(src: &Path, dst: &Path, size: u64) {
    let mut r = BufReader::with_capacity(1 << 20, std::fs::File::open(src).unwrap());
    let mut w = BufWriter::with_capacity(1 << 20, std::fs::File::create(dst).unwrap());
    w.write_all(&[0xFF, 0xFE]).unwrap();
    let mut written = 2u64;
    let mut buf = vec![0u8; 1 << 20];
    let mut carry = Vec::new();
    while written < size {
        let got = r.read(&mut buf).unwrap();
        if got == 0 {
            break;
        }
        carry.extend_from_slice(&buf[..got]);
        // Up to the last complete UTF-8 character.
        let valid = match std::str::from_utf8(&carry) {
            Ok(_) => carry.len(),
            Err(e) => e.valid_up_to(),
        };
        let text = std::str::from_utf8(&carry[..valid]).unwrap();
        for u in text.encode_utf16() {
            w.write_all(&u.to_le_bytes()).unwrap();
        }
        written += 2 * text.encode_utf16().count() as u64;
        carry.drain(..valid);
    }
    w.flush().unwrap();
}

#[test]
#[ignore = "needs orders_2g.json; writes 1 GB; run in release"]
fn convert_1g_utf16_with_flat_memory_and_cancel() {
    let src = fixtures().join("orders_2g.json");
    if !src.exists() {
        eprintln!("skipped: {} not found (run gen-fixtures)", src.display());
        return;
    }
    let dir = out_dir();
    let utf16 = dir.join("orders_utf16.json");
    let t = Instant::now();
    make_utf16(&src, &utf16, 1 << 30);
    let in_len = std::fs::metadata(&utf16).unwrap().len();
    eprintln!("made {} MB of UTF-16 in {:?}", in_len >> 20, t.elapsed());
    let out = dir.join("orders_utf16.utf8.json");
    let rss = || memory_stats::memory_stats().map_or(0, |m| m.physical_mem as i64);

    // Cancel half-way: no partial file.
    let (c, p) = (CancelToken::new(), Arc::new(Progress::default()));
    let (c2, p2) = (c.clone(), Arc::clone(&p));
    let stopper = std::thread::spawn(move || {
        // `done` (not `fraction`, which is 1.0 until the job sets the total).
        while p2.done() < in_len * 3 / 10 {
            std::thread::sleep(Duration::from_millis(2));
        }
        c2.cancel();
    });
    let r = convert_file(&utf16, &out, &c, &p);
    stopper.join().unwrap();
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    assert!(!out.exists());
    let left = std::fs::read_dir(&dir)
        .unwrap()
        .filter(|e| is_part_file(&e.as_ref().unwrap().path()))
        .count();
    assert_eq!(left, 0, "temporary file left");
    eprintln!("cancelled at {:.0} %", p.fraction() * 100.0);

    // The whole file, sampling memory while it runs.
    let (c, p) = (CancelToken::new(), Arc::new(Progress::default()));
    let before = rss();
    let peak = Arc::new(std::sync::atomic::AtomicI64::new(before));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (peak2, done2) = (Arc::clone(&peak), Arc::clone(&done));
    let sampler = std::thread::spawn(move || {
        while !done2.load(std::sync::atomic::Ordering::Relaxed) {
            peak2.fetch_max(rss(), std::sync::atomic::Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let t = Instant::now();
    let converted = convert_file(&utf16, &out, &c, &p).unwrap();
    let took = t.elapsed();
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    sampler.join().unwrap();
    let growth = (peak.load(std::sync::atomic::Ordering::Relaxed) - before) >> 20;
    eprintln!(
        "converted {} MB → {} MB in {took:?} ({:.0} MB/s of input), memory +{growth} MB",
        in_len >> 20,
        converted.written >> 20,
        mb_per_s(in_len, took),
    );
    assert_eq!(converted.encoding, Encoding::Utf16Le);
    assert_eq!(converted.replaced, 0);
    assert!((p.fraction() - 1.0).abs() < 1e-6);
    // The output equals the start of the original UTF-8 file.
    let got = std::fs::read(&out).unwrap();
    let mut want = vec![0u8; got.len()];
    std::fs::File::open(&src)
        .unwrap()
        .read_exact(&mut want)
        .unwrap();
    assert!(got == want, "the UTF-8 copy differs from the original");
    drop(got);
    drop(want);
    std::fs::remove_file(&out).unwrap();
    std::fs::remove_file(&utf16).unwrap();
    // Flat memory: the read buffer, the decoded piece and the 16 MiB write buffer.
    assert!(growth < 64, "memory grew by {growth} MB");
}
