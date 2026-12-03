//! The parallel JSONPath job: a planner cuts the document into byte-range units along the
//! children of big containers, units are walked on the search pool, and their results are
//! published in document order through the same [`SearchHandle`] as a text search.
//!
//! **Planning** reads the children of every container bigger than a unit (with the index's
//! node table, a container child costs one lookup) and emits a unit whenever about
//! `unit` bytes have passed. Each unit carries [`Seek`]s: for every split container
//! around its start, where the child holding the start begins and its number, so the
//! unit's walk starts right there. Units are emitted while planning goes on, so the
//! first results come early.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use super::JsonPath;
use super::eval::{Ctx, Seek, Unit};
use crate::error::Error;
use crate::index::Index;
use crate::job::{CancelToken, Progress, Repaint};
use crate::nav::{Navigator, scan};
use crate::search::run::{Bytes, on_pool, pool};
use crate::search::{Match, Results, SearchHandle, SearchOptions};

/// Largest unit (bytes). Smaller units balance better and stream sooner; each costs a
/// walk down from the root through its seeks.
pub(crate) const QUERY_UNIT: usize = 2 << 20;

/// Checkpoint cache of each unit's navigator (`length()`, negative indices on unstored
/// containers).
const UNIT_CACHE: usize = 4 << 20;

/// Starts `query` over `bytes` (with its `index`) on the search thread pool and returns a
/// handle that serves the results like a text search: [`SearchHandle::get`],
/// [`next_after`](SearchHandle::next_after), [`matches_in`](SearchHandle::matches_in) …
/// Each [`Match`] is a selected value (`offset` = its first byte, `len` = its length,
/// at most `u32::MAX`), in document order, each value once. Beyond
/// `options.max_stored_results` the count stays exact but next / previous stop at the last
/// stored result. `options.chunk_size` caps the unit size (default units are 2 MiB).
/// Dropping the handle cancels the query.
///
/// # Example
/// ```
/// use std::sync::Arc;
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::job::no_repaint;
/// use braceray_core::jsonpath::{start_query, JsonPath};
/// use braceray_core::search::SearchOptions;
/// use braceray_core::{CancelToken, Progress};
///
/// let bytes = Arc::new(br#"[{"id": 1, "tags": ["a"]}, {"id": 2, "tags": []}]"#.to_vec());
/// let index = Arc::new(build_bytes(&bytes[..], &IndexOptions::default(), &CancelToken::new(),
///                                  &Progress::default())?);
/// let q = JsonPath::parse("$[?length(@.tags) > 0].id")?;
/// let found = start_query(bytes.clone(), index, &q, SearchOptions::default(), no_repaint());
/// found.wait();
/// assert_eq!(found.count(), 1);
/// let m = found.get(0).unwrap();
/// assert_eq!(&bytes[m.offset as usize..m.end() as usize], b"1");
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn start_query<B>(
    bytes: Arc<B>,
    index: Arc<Index>,
    query: &JsonPath,
    options: SearchOptions,
    repaint: Repaint,
) -> SearchHandle
where
    B: AsRef<[u8]> + Send + Sync + 'static,
{
    let bytes: Bytes = bytes;
    let len = (*bytes).as_ref().len() as u64;
    let shared = Arc::new(QueryShared {
        bytes,
        index,
        query: query.clone(),
        unit: options.chunk_size.clamp(1, QUERY_UNIT) as u64,
        cap: options.max_stored_results,
        cancel: CancelToken::new(),
        progress: Progress::new(len.max(1)),
        repaint,
        started: Instant::now(),
        active: AtomicUsize::new(1),
        count: AtomicU64::new(0),
        done: AtomicBool::new(false),
        pending: Mutex::default(),
        wake: Condvar::new(),
        store: RwLock::default(),
    });
    let me = Arc::clone(&shared);
    on_pool(move || {
        let planned = me.plan();
        if let Ok(n) = planned {
            let mut p = me.lock();
            p.planned = Some(n);
            let advanced = me.publish_ready(&mut p);
            drop(p);
            if advanced {
                (me.repaint)();
            }
        }
        me.task_done();
    });
    SearchHandle::from_results(shared)
}

/// Runs `f` on the search pool in FIFO order (units start in document order).
fn on_pool_fifo(f: impl FnOnce() + Send + 'static) {
    match pool() {
        Some(p) => p.spawn_fifo(f),
        None => rayon::spawn_fifo(f),
    }
}

/// One link of a unit's seek list; units share the links of the containers around them.
struct SeekLink {
    seek: Seek,
    parent: Option<Arc<SeekLink>>,
}

/// The seeks of a chain, sorted by container start (outermost first).
fn seeks_of(mut link: Option<&Arc<SeekLink>>) -> Vec<Seek> {
    let mut out = Vec::new();
    while let Some(l) = link {
        out.push(l.seek);
        link = l.parent.as_ref();
    }
    out.reverse();
    out
}

pub(crate) struct QueryShared {
    bytes: Bytes,
    index: Arc<Index>,
    query: JsonPath,
    unit: u64,
    cap: usize,
    cancel: CancelToken,
    progress: Progress,
    repaint: Repaint,
    started: Instant,
    /// Running tasks (the planner and the units).
    active: AtomicUsize,
    /// Published results + results of finished, unpublished units.
    count: AtomicU64,
    done: AtomicBool,
    pending: Mutex<Pending>,
    wake: Condvar,
    store: RwLock<Store>,
}

#[derive(Default)]
struct Pending {
    /// Finished, unpublished units.
    slots: BTreeMap<usize, Vec<Match>>,
    /// Next unit to publish.
    next: usize,
    /// Number of units, once planning has finished.
    planned: Option<usize>,
    unpublished: u64,
    finished_in: Option<Duration>,
}

#[derive(Default)]
struct Store {
    offsets: Vec<u64>,
    lens: Vec<u32>,
    count: u64,
    capped: bool,
}

impl QueryShared {
    fn bytes(&self) -> &[u8] {
        (*self.bytes).as_ref()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Store> {
        self.store.read().unwrap_or_else(|p| p.into_inner())
    }

    /// Cuts the document into units and starts each one; returns how many there are.
    fn plan(self: &Arc<Self>) -> Result<usize, Error> {
        let bytes = self.bytes();
        let len = bytes.len() as u64;
        let nav = Navigator::with_cache_budget(bytes, &self.index, 0);
        let mut units = 0usize;
        let mut emit = |lo: u64, hi: u64, chain: Option<&Arc<SeekLink>>| {
            let me = Arc::clone(self);
            let seeks = seeks_of(chain);
            let k = units;
            units += 1;
            me.active.fetch_add(1, Ordering::SeqCst);
            on_pool_fifo(move || {
                me.run_unit(k, lo, hi, &seeks);
                me.task_done();
            });
        };
        let root = nav.root().and_then(|r| nav.container_of(&r));
        let Some(rc) = root.filter(|c| c.end - c.start >= self.unit) else {
            emit(0, len, None);
            return Ok(units);
        };
        if rc.records {
            // JSON Lines: units are runs of records, cut at the first line start at or
            // after every `unit` bytes (one binary search per unit; no record is read).
            let starts = nav.records().map_or(&[][..], |r| r.starts());
            let mut lo = 0u64;
            while lo < len {
                self.cancel.check()?;
                let i = starts.partition_point(|&s| s < lo.saturating_add(self.unit));
                let hi = starts.get(i).copied().unwrap_or(len);
                emit(lo, hi, None);
                lo = hi;
            }
            return Ok(units);
        }

        struct Frame {
            c: crate::nav::Container,
            pos: usize,
            idx: u64,
            hint: usize,
            /// Seeks of the frames below this one.
            chain: Option<Arc<SeekLink>>,
        }
        let mut stack = vec![Frame {
            c: rc,
            pos: rc.start as usize + 1,
            idx: 0,
            hint: nav.first_node_after(rc.start as usize + 1),
            chain: None,
        }];
        let mut ends = scan::Ends::unlimited(&[]);
        let (mut lo, mut lo_chain): (u64, Option<Arc<SeekLink>>) = (0, None);
        let mut ticks = 0u32;
        while let Some(top) = stack.last_mut() {
            ticks = ticks.wrapping_add(1);
            if ticks.is_multiple_of(4096) {
                self.cancel.check()?;
            }
            let (pos, idx) = (top.pos, top.idx);
            let Some((child, next)) = nav.child_at(&top.c, pos, Some(&mut top.hint), &mut ends)
            else {
                stack.pop();
                continue;
            };
            top.pos = next;
            top.idx += 1;
            // JSON Lines: a unit walks every record whose line starts in it from the
            // record's root, so a big record isn't split.
            let big = child.value.end - child.value.start > self.unit && !top.c.records;
            if big && let Some(inner) = nav.container_of(&child) {
                let link = Arc::new(SeekLink {
                    seek: Seek {
                        container: top.c.start,
                        pos,
                        idx,
                    },
                    parent: top.chain.clone(),
                });
                if pos as u64 > lo {
                    emit(lo, pos as u64, lo_chain.as_ref());
                    lo = pos as u64;
                }
                lo_chain = Some(Arc::clone(&link));
                let start = inner.start as usize + 1;
                stack.push(Frame {
                    c: inner,
                    pos: start,
                    idx: 0,
                    hint: nav.first_node_after(start),
                    chain: Some(link),
                });
            } else if child.value.end.saturating_sub(lo) >= self.unit {
                emit(lo, next as u64, lo_chain.as_ref());
                lo = next as u64;
                lo_chain = Some(Arc::new(SeekLink {
                    seek: Seek {
                        container: top.c.start,
                        pos: next,
                        idx: idx + 1,
                    },
                    parent: top.chain.clone(),
                }));
            }
        }
        emit(lo, len, lo_chain.as_ref());
        Ok(units)
    }

    fn run_unit(&self, k: usize, lo: u64, hi: u64, seeks: &[Seek]) {
        if self.cancel.is_cancelled() {
            return;
        }
        let nav = Navigator::with_cache_budget(self.bytes(), &self.index, UNIT_CACHE);
        let ctx = Ctx::new(nav, &self.cancel);
        let mut found = Vec::new();
        let unit = Unit { lo, hi, seeks };
        let ok = ctx.walk(&self.query.query, unit, &mut |c| {
            let len = (c.value.end - c.value.start).min(u64::from(u32::MAX)) as u32;
            found.push(Match {
                offset: c.value.start,
                len,
            });
        });
        if ok.is_err() {
            return; // cancelled
        }
        let total = self.bytes().len() as u64;
        self.progress.add(hi.min(total).saturating_sub(lo));
        let mut p = self.lock();
        p.unpublished += found.len() as u64;
        p.slots.insert(k, found);
        let advanced = self.publish_ready(&mut p);
        drop(p);
        if advanced {
            (self.repaint)();
        }
    }

    /// Publishes every finished unit that is next in document order; `true` if anything
    /// changed (the caller repaints after unlocking).
    fn publish_ready(&self, p: &mut Pending) -> bool {
        let mut advanced = false;
        while let Some(found) = p.slots.remove(&p.next) {
            p.next += 1;
            p.unpublished -= found.len() as u64;
            let mut store = self.store.write().unwrap_or_else(|e| e.into_inner());
            let room = self.cap.saturating_sub(store.offsets.len());
            if found.len() > room {
                store.capped = true;
            }
            for m in found.iter().take(room) {
                store.offsets.push(m.offset);
                store.lens.push(m.len);
            }
            store.count += found.len() as u64;
            advanced = true;
        }
        let published = self.read().count;
        self.count
            .store(published + p.unpublished, Ordering::Relaxed);
        if p.planned == Some(p.next) && !self.done.load(Ordering::Relaxed) {
            p.finished_in = Some(self.started.elapsed());
            self.done.store(true, Ordering::Release);
            advanced = true;
        }
        self.wake.notify_all();
        advanced
    }

    /// A task ends; the last one wakes waiters (a cancelled query ends here).
    fn task_done(&self) {
        let mut p = self.lock();
        if self.active.fetch_sub(1, Ordering::SeqCst) == 1 {
            p.finished_in.get_or_insert(self.started.elapsed());
            self.wake.notify_all();
            drop(p);
            (self.repaint)();
        }
    }
}

impl Results for QueryShared {
    fn count(&self) -> u64 {
        self.count.load(Ordering::Relaxed)
    }

    fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    fn is_running(&self) -> bool {
        self.active.load(Ordering::SeqCst) > 0
    }

    fn progress(&self) -> f32 {
        if self.is_done() {
            1.0
        } else {
            self.progress.fraction()
        }
    }

    fn duration(&self) -> Option<Duration> {
        self.lock().finished_in
    }

    fn stored(&self) -> usize {
        self.read().offsets.len()
    }

    fn is_capped(&self) -> bool {
        self.read().capped
    }

    fn get(&self, i: usize) -> Option<Match> {
        let s = self.read();
        Some(Match {
            offset: *s.offsets.get(i)?,
            len: s.lens[i],
        })
    }

    fn index_of_offset(&self, off: u64) -> Result<usize, usize> {
        self.read().offsets.binary_search(&off)
    }

    fn next_after(&self, off: u64) -> Option<Match> {
        let s = self.read();
        let i = s.offsets.partition_point(|&o| o <= off);
        Some(Match {
            offset: *s.offsets.get(i)?,
            len: s.lens[i],
        })
    }

    fn prev_before(&self, off: u64) -> Option<Match> {
        let s = self.read();
        let i = s.offsets.partition_point(|&o| o < off).checked_sub(1)?;
        Some(Match {
            offset: s.offsets[i],
            len: s.lens[i],
        })
    }

    fn matches_in(&self, start: u64, end: u64, limit: usize) -> Vec<Match> {
        let s = self.read();
        let i = s.offsets.partition_point(|&o| o < start);
        (i..s.offsets.len())
            .take_while(|&j| s.offsets[j] < end)
            .take(limit)
            .map(|j| Match {
                offset: s.offsets[j],
                len: s.lens[j],
            })
            .collect()
    }

    fn cancel(&self) {
        self.cancel.cancel();
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    fn wait(&self) {
        let mut p = self.lock();
        while !self.is_done() && self.is_running() {
            p = self.wake.wait(p).unwrap_or_else(|e| e.into_inner());
        }
    }
}
