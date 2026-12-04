//! Table-view fixtures (step 16b): `wide_objects` (1,000 keys per element) and
//! `sparse_objects` (keys missing at random, a few non-object elements).

use crate::emit::Emitter;
use crate::records::{Frame, Out, Stop, record_seed, write_records};
use crate::text::{WORDS, pick};
use fastrand::Rng;
use std::io;
use std::path::Path;

/// Keys per element of `wide_objects`.
pub const WIDE_KEYS: u64 = 1_000;
/// Keys an element of `sparse_objects` may have.
pub const SPARSE_KEYS: u64 = 30;

/// An array of `count` objects with the same `WIDE_KEYS` keys `c0000` … `c0999` (short
/// mixed values), pretty or minified.
pub fn generate_wide_objects(
    path: &Path,
    count: u64,
    seed: u64,
    minified: bool,
) -> io::Result<u64> {
    let pretty = !minified;
    let mut out = Out::create(path, count * WIDE_KEYS * 16)?;
    write_records(
        &mut out,
        &Frame::array(pretty),
        Stop::Count(count),
        |i, o| {
            let mut rng = Rng::with_seed(record_seed(seed, i));
            let mut e = Emitter::new(o, pretty, 1);
            e.begin_obj();
            for k in 0..WIDE_KEYS {
                e.key(&format!("c{k:04}"));
                small_value(&mut e, &mut rng, i);
            }
            e.end_obj();
        },
    )?;
    out.finish()
}

/// An array of `count` objects; each of the keys `k00` … `k29` is present with
/// probability 0.4 (in key order), `id` always first; one element in 5,000 has a
/// `rare_note`, one in 1,000 is a plain number instead of an object.
pub fn generate_sparse_objects(
    path: &Path,
    count: u64,
    seed: u64,
    minified: bool,
) -> io::Result<u64> {
    let pretty = !minified;
    let mut out = Out::create(path, count * 200)?;
    write_records(
        &mut out,
        &Frame::array(pretty),
        Stop::Count(count),
        |i, o| {
            let mut rng = Rng::with_seed(record_seed(seed, i));
            let mut e = Emitter::new(o, pretty, 1);
            if i % 1000 == 999 {
                e.int(i as i64);
                return;
            }
            e.begin_obj();
            e.key("id");
            e.int(i as i64);
            for k in 0..SPARSE_KEYS {
                if rng.u8(..10) < 4 {
                    e.key(&format!("k{k:02}"));
                    small_value(&mut e, &mut rng, i);
                }
            }
            if i % 5000 == 4321 {
                e.key("rare_note");
                e.str_raw("only in a few elements");
            }
            e.end_obj();
        },
    )?;
    out.finish()
}

fn small_value(e: &mut Emitter<'_>, rng: &mut Rng, i: u64) {
    match rng.u8(..8) {
        0 => e.int(rng.i64(-1_000_000..1_000_000)),
        1 => e.dec2(rng.i64(-500..500), rng.u32(..100)),
        2 => e.bool(rng.bool()),
        3 => e.null(),
        4 => e.int(i as i64),
        _ => {
            let w = pick(rng, WORDS);
            e.str_with(|s| s.extend_from_slice(w.as_bytes()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_fixtures_are_valid_and_deterministic() {
        let dir = std::env::temp_dir().join(format!("genfix-table-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for minified in [false, true] {
            let a = dir.join("a.json");
            let b = dir.join("b.json");
            generate_wide_objects(&a, 3, 7, minified).unwrap();
            generate_wide_objects(&b, 3, 7, minified).unwrap();
            assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
            let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&a).unwrap()).unwrap();
            let rows = v.as_array().unwrap();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].as_object().unwrap().len(), WIDE_KEYS as usize);

            generate_sparse_objects(&a, 6000, 7, minified).unwrap();
            let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&a).unwrap()).unwrap();
            let rows = v.as_array().unwrap();
            assert_eq!(rows.len(), 6000);
            assert!(rows[999].is_number());
            assert!(rows[4321].get("rare_note").is_some());
            let with_k0 = rows.iter().filter(|r| r.get("k00").is_some()).count();
            assert!((2000..2800).contains(&with_k0), "{with_k0}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
