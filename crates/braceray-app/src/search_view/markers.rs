//! Tree match markers beyond the stored cap: whether a row's byte range holds a match that
//! isn't stored. Answered on a worker (it may scan the file) and cached per search.

use std::collections::HashMap;

use braceray_core::job::{JobEvent, JobHandle, Repaint};
use braceray_core::search::{Match, SearchNav};

/// Ranges kept; the cache is emptied when it grows past this (rows on screen are asked
/// again on the next frame).
const CAPACITY: usize = 8192;

/// Ranges waiting for the next job at most (a few screens of rows).
const WANTED_MAX: usize = 512;

type MarkerJob = JobHandle<(), Vec<((u64, u64), bool)>>;

/// Cached answers by `(start, end)`, the ranges asked this frame, and the job.
#[derive(Default)]
pub struct MarkerCache {
    map: HashMap<(u64, u64), bool>,
    wanted: Vec<(u64, u64)>,
    job: Option<MarkerJob>,
}

impl std::fmt::Debug for MarkerCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MarkerCache")
            .field("ranges", &self.map.len())
            .field("busy", &self.job.is_some())
            .finish()
    }
}

impl MarkerCache {
    /// The cached answer for `start..end`, or `None` (then it is asked for).
    pub fn get(&mut self, start: u64, end: u64) -> Option<bool> {
        let hit = self.map.get(&(start, end)).copied();
        if hit.is_none() && !self.wanted.contains(&(start, end)) {
            // Scrolling while a long scan runs: keep the most recent rows only.
            if self.wanted.len() >= WANTED_MAX {
                self.wanted.drain(..WANTED_MAX / 2);
            }
            self.wanted.push((start, end));
        }
        hit
    }

    /// `true` while a job runs.
    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    /// Starts a job for the ranges asked since the last call, unless one runs.
    pub fn request(&mut self, nav: SearchNav, repaint: &Repaint) {
        if self.job.is_some() || self.wanted.is_empty() {
            return;
        }
        let ranges = std::mem::take(&mut self.wanted);
        self.job = Some(JobHandle::spawn(
            "tree-markers",
            0,
            repaint.clone(),
            move |ctx| {
                let mut out = Vec::with_capacity(ranges.len());
                for chunk in sorted(ranges).chunks(64) {
                    ctx.cancel().check()?;
                    out.extend(answer(&nav, chunk));
                }
                Ok(out)
            },
        ));
    }

    /// Stores a finished job's answers.
    pub fn poll(&mut self) {
        let Some(event) = self.job.as_mut().and_then(JobHandle::try_recv) else {
            return;
        };
        self.job = None;
        if let JobEvent::Done(answers) = event {
            if self.map.len() + answers.len() > CAPACITY {
                self.map.clear();
            }
            self.map.extend(answers);
        }
    }
}

fn sorted(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    ranges
}

/// Whether a match starts in each of `ranges` (sorted by start). The first match at or
/// after a start also answers the next ranges when it isn't before their start, so rows
/// on screen usually cost one scan in total.
pub fn answer(nav: &SearchNav, ranges: &[(u64, u64)]) -> Vec<((u64, u64), bool)> {
    // The first match at or after the last asked start, once computed.
    let mut first: Option<(u64, Option<Match>)> = None;
    ranges
        .iter()
        .map(|&(start, end)| {
            let m = match first {
                Some((asked, m)) if asked <= start && m.is_none_or(|m| m.offset >= start) => m,
                _ => {
                    let m = match start {
                        0 => nav.get(0).or_else(|| nav.next_after(0)),
                        s => nav.next_after(s - 1),
                    };
                    first = Some((start, m));
                    m
                }
            };
            ((start, end), m.is_some_and(|m| m.offset < end))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use braceray_core::job::no_repaint;
    use braceray_core::search::{SearchOptions, SearchQuery, start_search};

    use super::*;

    /// `answer` equals a brute-force check for ranges before, across and beyond the cap,
    /// in sparse and dense parts of the file, nested and overlapping like tree rows.
    #[test]
    fn answers_match_a_brute_force_check() {
        // Dense hits, then a long gap, then a few hits near the end.
        let mut hay = String::from("[");
        for i in 0..300 {
            hay.push_str(&format!("\"hit{i}\", "));
        }
        hay.push_str(&"0, ".repeat(2000));
        hay.push_str("\"hit-a\", 1, \"hit-b\"]");
        let bytes = hay.as_bytes();
        let hits: Vec<u64> = hay.match_indices("hit").map(|(i, _)| i as u64).collect();
        let opts = SearchOptions {
            chunk_size: 512,
            max_stored_results: 100,
            threads: Some(2),
            json_lines: false,
        };
        let h = start_search(
            Arc::new(bytes.to_vec()),
            &SearchQuery::new("hit"),
            opts,
            no_repaint(),
        )
        .unwrap();
        h.wait();
        assert!(h.is_capped());
        let len = bytes.len() as u64;
        let mut ranges = vec![(0, len), (1, len - 1)];
        for start in (0..len).step_by(37) {
            for w in [1, 6, 50, 900, 4000] {
                ranges.push((start, (start + w).min(len)));
            }
        }
        ranges.sort_unstable();
        let got = answer(&h.nav(), &ranges);
        for ((s, e), marked) in got {
            let want = hits.iter().any(|&o| o >= s && o < e);
            assert_eq!(marked, want, "range {s}..{e}");
        }
    }

    /// Through `TabSearch`: stored matches answer at once; a row past the last stored
    /// match is `false` until the worker answered, then correct; rows before it never ask.
    #[test]
    fn tab_search_markers_past_the_cap() {
        use crate::search_view::TabSearch;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cap.json");
        let mut hay = String::from("[");
        for i in 0..50 {
            hay.push_str(&format!("\"hit {i}\", "));
        }
        hay.push_str("\"plain\", \"hit last\"]");
        std::fs::write(&path, &hay).unwrap();
        let hits: Vec<u64> = hay.match_indices("hit").map(|(i, _)| i as u64).collect();
        let doc = braceray_core::Document::open(&path).unwrap();
        let repaint = no_repaint();
        let mut search = TabSearch::default();
        search.ensure(
            &doc,
            None,
            &SearchQuery::new("hit"),
            false,
            10,
            None,
            &repaint,
        );
        search.handle().unwrap().wait();
        assert_eq!((search.count(), search.stored()), (51, 10));

        let stored = (hits[3], hits[3] + 3);
        assert!(search.marker(stored.0, stored.1));
        let before_last_stored = (hits[2] + 3, hits[3]);
        assert!(!search.marker(before_last_stored.0, before_last_stored.1));
        assert!(!search.markers.is_busy());

        let plain = hay.find("\"plain\"").unwrap() as u64;
        let beyond = [
            (hits[30], hits[30] + 8),
            (plain, plain + 7),
            (hits[50], hits[50] + 8),
        ];
        for (s, e) in beyond {
            assert!(!search.marker(s, e), "not known yet");
        }
        search.request_markers(&repaint);
        let start = std::time::Instant::now();
        while search.markers.is_busy() {
            assert!(start.elapsed().as_secs() < 10, "marker job hangs");
            std::thread::sleep(std::time::Duration::from_millis(1));
            search.poll();
        }
        let got: Vec<bool> = beyond.iter().map(|&(s, e)| search.marker(s, e)).collect();
        assert_eq!(got, [true, false, true]);
    }
}
