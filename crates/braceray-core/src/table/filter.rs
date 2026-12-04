//! "Only rows with matches": the rows whose element holds a search match.

use std::ops::ControlFlow;

use rayon::prelude::*;

use super::for_each_element;
use crate::error::Error;
use crate::job::CancelToken;
use crate::nav::{CHECKPOINT_EVERY, Container, Navigator};

/// The rows (element indices, ascending, no duplicates) of `array` whose element holds
/// one of `offsets` (sorted ascending: match starts from a search). Offsets between
/// elements or outside the array are ignored. A worker call (parallel per checkpoint
/// block; only blocks with matches are read).
///
/// # Errors
/// [`Error::Cancelled`] when `cancel` fires.
///
/// # Example
/// ```
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::table::rows_with_matches;
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = br#"[{"a": "x"}, {"a": "y"}, {"a": "x"}]"#;
/// let index = build_bytes(bytes, &IndexOptions::default(), &CancelToken::new(), &Progress::default())?;
/// let nav = Navigator::new(bytes, &index);
/// let array = nav.root_container().unwrap();
/// let hits: Vec<u64> = bytes.iter().enumerate().filter(|(_, b)| **b == b'x').map(|(i, _)| i as u64).collect();
/// assert_eq!(rows_with_matches(&nav, &array, &hits, &CancelToken::new())?, [0, 2]);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn rows_with_matches(
    nav: &Navigator<'_>,
    array: &Container,
    offsets: &[u64],
    cancel: &CancelToken,
) -> Result<Vec<u64>, Error> {
    if offsets.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(obj) = super::single(array) {
        let hit = offsets.iter().any(|&o| obj.value.contains(o));
        return Ok(if hit { vec![0] } else { Vec::new() });
    }
    if array.records {
        let Some(records) = nav.records() else {
            return Ok(Vec::new());
        };
        let mut out: Vec<u64> = Vec::new();
        for (n, &off) in offsets.iter().enumerate() {
            if n % (1 << 16) == 0 {
                cancel.check()?;
            }
            if let Some(k) = records.record_at(off)
                && out.last() != Some(&k)
                && nav.record(k).is_some_and(|c| c.value.contains(off))
            {
                out.push(k);
            }
        }
        return Ok(out);
    }
    let cps = nav.checkpoints(array);
    let blocks = cps.starts.len();
    let found: Vec<Vec<u64>> = (0..blocks)
        .into_par_iter()
        .map(|b| {
            let lo = cps.starts[b] as u64;
            let hi = cps.starts.get(b + 1).map_or(array.end, |&s| s as u64);
            let first = offsets.partition_point(|&o| o < lo);
            let last = offsets.partition_point(|&o| o < hi);
            let mut hits = &offsets[first..last];
            let mut rows = Vec::new();
            if hits.is_empty() {
                return Ok(rows);
            }
            let start = b as u64 * CHECKPOINT_EVERY;
            for_each_element(
                nav,
                array,
                start..start + CHECKPOINT_EVERY,
                cancel,
                |i, el| {
                    let skip = hits.partition_point(|&o| o < el.value.start);
                    hits = &hits[skip..];
                    let inside = hits.partition_point(|&o| o < el.value.end);
                    if inside > 0 {
                        rows.push(i);
                        hits = &hits[inside..];
                    }
                    if hits.is_empty() {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    }
                },
            )?;
            Ok(rows)
        })
        .collect::<Result<_, Error>>()?;
    Ok(found.concat())
}
