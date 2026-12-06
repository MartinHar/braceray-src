//! Big-file diff checks (step 18 acceptance criteria). They need the 1 GB pair:
//!
//! ```sh
//! gen-fixtures diff --size 1g --changes 1000 --out fixtures-data/diff1g
//! cargo test -p braceray-core --release --test diff_big -- --ignored --nocapture --test-threads 1
//! ```
//! `BRACERAY_FIXTURES` overrides the fixture directory (default: `<repo>/fixtures-data`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use braceray_core::diff::{ArrayMode, DiffKind, DiffOptions, diff};
use braceray_core::index::{IndexOptions, build_index};
use braceray_core::nav::Navigator;
use braceray_core::path::jsonpath;
use braceray_core::{CancelToken, Document, Progress};

fn dir() -> PathBuf {
    std::env::var_os("BRACERAY_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures-data"))
        .join("diff1g")
}

#[derive(serde::Deserialize)]
struct Change {
    kind: String,
    path: String,
}

#[derive(serde::Deserialize)]
struct Manifest {
    file_a: String,
    file_b: String,
    changes: Vec<Change>,
}

#[test]
#[ignore = "needs the 1 GB diff pair; run in release"]
fn diff_of_two_1g_files() {
    let dir = dir();
    let Ok(text) = std::fs::read(dir.join("diff_manifest.json")) else {
        eprintln!("skipped: {} not found (run gen-fixtures)", dir.display());
        return;
    };
    let manifest: Manifest = serde_json::from_slice(&text).unwrap();
    let (c, p) = (CancelToken::new(), Progress::default());
    let open = |name: &str| {
        let doc = Document::open(&dir.join(name)).unwrap();
        let started = Instant::now();
        let index = build_index(&doc, &IndexOptions::default(), &c, &p).unwrap();
        eprintln!("index {name}: {:?}", started.elapsed());
        (doc, index)
    };
    let (da, ia) = open(&manifest.file_a);
    let (db, ib) = open(&manifest.file_b);
    let (na, nb) = (
        Navigator::new(da.bytes(), &ia),
        Navigator::new(db.bytes(), &ib),
    );

    let mut expected: Vec<(DiffKind, String)> = manifest
        .changes
        .iter()
        .map(|c| {
            let kind = match c.kind.as_str() {
                "value_changed" => DiffKind::Changed,
                "key_added" => DiffKind::Added,
                _ => DiffKind::Removed,
            };
            (kind, c.path.clone())
        })
        .collect();
    expected.sort();

    for arrays in [
        ArrayMode::Index,
        ArrayMode::Key("id".into()),
        ArrayMode::Lcs,
    ] {
        let opts = DiffOptions {
            arrays: arrays.clone(),
            ..DiffOptions::default()
        };
        let mut best = Duration::MAX;
        let mut last = None;
        for _ in 0..2 {
            let started = Instant::now();
            let d = diff(&na, &nb, &opts, &c, &Progress::default()).unwrap();
            best = best.min(started.elapsed());
            last = Some(d);
        }
        let d = last.unwrap();
        let mut found: Vec<(DiffKind, String)> = d
            .entries
            .iter()
            .map(|e| {
                let (nav, span) = match e.left {
                    Some(l) => (&na, l),
                    None => (&nb, e.right.unwrap()),
                };
                (
                    e.kind,
                    jsonpath(nav.bytes(), &nav.path_of(&nav.node_at_offset(span.start))),
                )
            })
            .collect();
        found.sort();
        eprintln!(
            "{arrays:?}: {best:?} (best of 2), {} entries, LCS fallbacks {}",
            d.entries.len(),
            d.lcs_fallbacks
        );
        assert_eq!(found, expected, "{arrays:?}");
        assert!(best < Duration::from_secs(30), "{arrays:?}: {best:?}");
    }

    // Identical content: the root hashes are equal.
    let started = Instant::now();
    let same = diff(&na, &na, &DiffOptions::default(), &c, &Progress::default()).unwrap();
    eprintln!("A vs A: {:?}", started.elapsed());
    assert!(same.is_identical());
}
