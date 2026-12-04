//! Background jobs of the table view: column discovery, sort, the match filter, the
//! combined display order, tree → table location, and preparing big containers.

use std::sync::Arc;

use braceray_core::job::{JobEvent, JobHandle, Repaint};
use braceray_core::nav::{Container, NavCache};
use braceray_core::search::StoredResults;
use braceray_core::table::{
    Columns, Discovery, SortOrder, discover_columns, locate, rows_with_matches, sort_rows,
};
use braceray_core::{Document, Error};

use super::{ColumnLayout, TableView};
use crate::settings::TableLayout;
use crate::tree_view::{Source, navigator};

/// Prepare jobs running at once.
const MAX_PREPARE: usize = 4;

/// A long job of the current table, for the strip above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// Reading the columns from a sample.
    Columns,
    /// "Scan all rows for columns".
    ScanAll,
    /// Sorting.
    Sort,
    /// Finding the rows with matches.
    Filter,
}

impl Busy {
    /// Text for the strip.
    pub fn label(self) -> &'static str {
        match self {
            Busy::Columns => "Reading columns…",
            Busy::ScanAll => "Scanning all rows for columns…",
            Busy::Sort => "Sorting…",
            Busy::Filter => "Finding rows with matches…",
        }
    }
}

/// Where the tree selection is in the table: display row, the member's raw key (an
/// object element), or `None` for a non-object element.
type Located = Option<(u64, Option<Vec<u8>>)>;

#[derive(Default)]
pub(super) struct Jobs {
    discover: Option<(bool, JobHandle<(), Columns>)>,
    sort: Option<JobHandle<(), Vec<u32>>>,
    filter: Option<JobHandle<(), Vec<u64>>>,
    view: Option<JobHandle<(), Option<Vec<u32>>>>,
    locate: Option<JobHandle<(), Located>>,
    prepare: Vec<(u64, JobHandle<(), ()>)>,
}

type Shared = (Arc<Document>, Source, Arc<NavCache>);

impl Jobs {
    /// Cancels the jobs that belong to the current level (drill / back).
    pub(super) fn cancel_level(&mut self) {
        for job in [
            self.discover.take().map(|(_, j)| j.cancel_token().clone()),
            self.sort.take().map(|j| j.cancel_token().clone()),
            self.filter.take().map(|j| j.cancel_token().clone()),
            self.view.take().map(|j| j.cancel_token().clone()),
            self.locate.take().map(|j| j.cancel_token().clone()),
        ]
        .into_iter()
        .flatten()
        {
            job.cancel();
        }
    }

    pub(super) fn prepare(&mut self, shared: &Shared, c: Container, repaint: &Repaint) {
        if self.prepare.iter().any(|(s, _)| *s == c.start) || self.prepare.len() >= MAX_PREPARE {
            return;
        }
        let (doc, source, cache) = shared.clone();
        let job = JobHandle::spawn("table-prepare", 0, repaint.clone(), move |ctx| {
            navigator(&doc, &source, &cache).prepare(&c, ctx.cancel())
        });
        self.prepare.push((c.start, job));
    }
}

impl TableView {
    /// Starts reading the columns of the current table (sampled, or every row).
    pub fn discover(&mut self, full: bool, repaint: &Repaint) {
        let (doc, source, cache) = self.shared();
        let array = self.level().array;
        let mode = if full {
            Discovery::Full
        } else {
            Discovery::Sample
        };
        let job = JobHandle::spawn("table-columns", 0, repaint.clone(), move |ctx| {
            let nav = navigator(&doc, &source, &cache);
            discover_columns(&nav, &array, mode, ctx.cancel(), ctx.progress())
        });
        if let Some((_, old)) = self.jobs.discover.replace((full, job)) {
            old.cancel();
        }
    }

    /// Clicked a header: none → ascending → descending → none.
    pub fn cycle_sort(&mut self, id: usize, repaint: &Repaint) {
        let next = match self.level().sort {
            Some((c, SortOrder::Ascending)) if c == id => Some((id, SortOrder::Descending)),
            Some((c, SortOrder::Descending)) if c == id => None,
            _ => Some((id, SortOrder::Ascending)),
        };
        self.set_sort(next, repaint);
    }

    /// Sorts the current table (on a worker; the old order stays until it is done).
    pub fn set_sort(&mut self, sort: Option<(usize, SortOrder)>, repaint: &Repaint) {
        if let Some(old) = self.jobs.sort.take() {
            old.cancel();
        }
        self.level_mut().sort = sort;
        let Some((id, order)) = sort else {
            self.level_mut().perm = None;
            self.rebuild_view(repaint);
            return;
        };
        let Some(columns) = self.level().columns.clone() else {
            return;
        };
        let (doc, source, cache) = self.shared();
        let array = self.level().array;
        let job = JobHandle::spawn("table-sort", 0, repaint.clone(), move |ctx| {
            let nav = navigator(&doc, &source, &cache);
            sort_rows(
                &nav,
                &array,
                &columns,
                id,
                order,
                ctx.cancel(),
                ctx.progress(),
            )
        });
        self.jobs.sort = Some(job);
    }

    /// "Only rows with matches": on with the search's stored matches, or off.
    pub fn set_only_matches(&mut self, results: Option<StoredResults>, repaint: &Repaint) {
        if let Some(old) = self.jobs.filter.take() {
            old.cancel();
        }
        let Some(results) = results else {
            let level = self.level_mut();
            level.only_matches = false;
            level.matches = None;
            self.rebuild_view(repaint);
            return;
        };
        self.level_mut().only_matches = true;
        let (doc, source, cache) = self.shared();
        let array = self.level().array;
        let job = JobHandle::spawn("table-filter", 0, repaint.clone(), move |ctx| {
            let n = results.stored();
            let mut offsets = Vec::with_capacity(n);
            for i in 0..n {
                if i % (1 << 16) == 0 {
                    ctx.cancel().check()?;
                }
                if let Some(m) = results.get(i) {
                    offsets.push(m.offset);
                }
            }
            let nav = navigator(&doc, &source, &cache);
            rows_with_matches(&nav, &array, &offsets, ctx.cancel())
        });
        self.jobs.filter = Some(job);
    }

    /// Recomputes the display order from the sort permutation and the match rows.
    fn rebuild_view(&mut self, repaint: &Repaint) {
        if let Some(old) = self.jobs.view.take() {
            old.cancel();
        }
        let level = self.level();
        let (perm, matches) = (level.perm.clone(), level.matches.clone());
        let job = JobHandle::spawn("table-view", 0, repaint.clone(), move |ctx| {
            Ok(match (perm, matches) {
                (None, None) => None,
                (Some(p), None) => Some(p.as_ref().clone()),
                (None, Some(m)) => Some(m.iter().map(|&e| e as u32).collect()),
                (Some(p), Some(m)) => {
                    let mut out = Vec::with_capacity(m.len());
                    for (i, &e) in p.iter().enumerate() {
                        if i % (1 << 18) == 0 {
                            ctx.cancel().check()?;
                        }
                        if m.binary_search(&u64::from(e)).is_ok() {
                            out.push(e);
                        }
                    }
                    Some(out)
                }
            })
        });
        self.jobs.view = Some(job);
    }

    /// Finds the cell holding `offset` (tree → table sync) on a worker.
    pub(super) fn locate(&mut self, offset: u64, repaint: &Repaint) {
        let (doc, source, cache) = self.shared();
        let level = self.level();
        let (array, view) = (level.array, level.view.clone());
        let job = JobHandle::spawn("table-locate", 0, repaint.clone(), move |_| {
            let nav = navigator(&doc, &source, &cache);
            let Some((element, member)) = locate(&nav, &array, offset) else {
                return Ok(None);
            };
            let row = match &view {
                None => Some(element),
                Some(v) => v
                    .iter()
                    .position(|&e| u64::from(e) == element)
                    .map(|p| p as u64),
            };
            let key = member.and_then(|m| m.key).map(|k| {
                let raw = k.slice(nav.bytes());
                let inner = raw.strip_prefix(b"\"").unwrap_or(raw);
                inner.strip_suffix(b"\"").unwrap_or(inner).to_vec()
            });
            Ok(row.map(|r| (r, key)))
        });
        if let Some(old) = self.jobs.locate.replace(job) {
            old.cancel();
        }
    }

    /// The running long job of the current table and its progress (`0..=1`).
    pub fn busy(&self) -> Option<(Busy, f32)> {
        if let Some((full, j)) = &self.jobs.discover {
            let kind = if *full { Busy::ScanAll } else { Busy::Columns };
            return Some((kind, j.progress().fraction()));
        }
        if let Some(j) = &self.jobs.sort {
            return Some((Busy::Sort, j.progress().fraction()));
        }
        if self.jobs.filter.is_some() || self.jobs.view.is_some() {
            return Some((Busy::Filter, 0.0));
        }
        None
    }

    /// Cancels the running long job (the Cancel button).
    pub fn cancel_busy(&mut self) {
        if let Some((_, j)) = self.jobs.discover.take() {
            j.cancel();
        } else if let Some(j) = self.jobs.sort.take() {
            j.cancel();
            // Back to the order that is shown (the header arrow follows it).
            let level = self.level_mut();
            if level.perm.is_none() {
                level.sort = None;
            }
        } else if let Some(j) = self.jobs.filter.take() {
            j.cancel();
            self.level_mut().only_matches = false;
        }
    }

    /// Every frame: applies finished jobs. `saved(table)` gives the saved layout of a
    /// table of this file.
    pub fn poll(&mut self, repaint: &Repaint, saved: impl Fn(&str) -> Option<TableLayout>) {
        let mut changed = false;
        self.jobs
            .prepare
            .retain_mut(|(_, job)| match job.try_recv() {
                Some(JobEvent::Done(())) => {
                    changed = true;
                    false
                }
                Some(JobEvent::Failed(e)) => {
                    tracing::warn!("table: preparing a container failed: {e}");
                    false
                }
                Some(JobEvent::Cancelled) => false,
                _ => !job.is_finished(),
            });
        if let Some(columns) = take_done(
            &mut self.jobs.discover.as_mut().map(|(_, j)| j),
            &mut self.notice,
        ) {
            self.jobs.discover = None;
            let columns = Arc::new(columns);
            let path = self.level().path.clone();
            let level = self.level_mut();
            let old = level.columns.replace(Arc::clone(&columns));
            level.layout = match old {
                // A full scan after the sample: keep what the user arranged.
                Some(old) => {
                    let current = level.layout.to_saved(&old, std::path::Path::new(""), &path);
                    ColumnLayout::new(&columns, Some(&current))
                }
                None => ColumnLayout::new(&columns, saved(&path).as_ref()),
            };
            // A sort by column id refers to the old columns.
            level.sort = None;
            level.perm = None;
            let rebuild = level.view.is_some();
            changed = true;
            if rebuild {
                self.rebuild_view(repaint);
            }
        } else if self
            .jobs
            .discover
            .as_ref()
            .is_some_and(|(_, j)| j.is_finished())
        {
            self.jobs.discover = None;
        }
        if let Some(perm) = take_done(&mut self.jobs.sort.as_mut(), &mut self.notice) {
            self.jobs.sort = None;
            self.level_mut().perm = Some(Arc::new(perm));
            self.rebuild_view(repaint);
        } else if self.jobs.sort.as_ref().is_some_and(JobHandle::is_finished) {
            self.jobs.sort = None;
        }
        if let Some(rows) = take_done(&mut self.jobs.filter.as_mut(), &mut self.notice) {
            self.jobs.filter = None;
            self.level_mut().matches = Some(Arc::new(rows));
            self.rebuild_view(repaint);
        } else if self
            .jobs
            .filter
            .as_ref()
            .is_some_and(JobHandle::is_finished)
        {
            self.jobs.filter = None;
        }
        if let Some(view) = take_done(&mut self.jobs.view.as_mut(), &mut self.notice) {
            self.jobs.view = None;
            let level = self.level_mut();
            level.view = view.map(Arc::new);
            level.scroll = 0.0;
            level.cursor = None;
            level.anchor = None;
            changed = true;
        } else if self.jobs.view.as_ref().is_some_and(JobHandle::is_finished) {
            self.jobs.view = None;
        }
        if let Some(found) = take_done(&mut self.jobs.locate.as_mut(), &mut self.notice) {
            self.jobs.locate = None;
            if let Some((row, key)) = found {
                self.show_cell(row, key.as_deref());
            }
        } else if self
            .jobs
            .locate
            .as_ref()
            .is_some_and(JobHandle::is_finished)
        {
            self.jobs.locate = None;
        }
        if changed {
            self.changed();
        }
    }

    /// Moves the cursor to display row `row`, column of `key` (or the `(value)` column),
    /// and scrolls there.
    fn show_cell(&mut self, row: u64, key: Option<&[u8]>) {
        let level = self.level_mut();
        let id = level.columns.as_ref().and_then(|c| match key {
            Some(k) => c.member_column(k),
            None => c.value_column(),
        });
        let col = id
            .and_then(|id| level.layout.visible().iter().position(|&v| v == id))
            .or(level.cursor.map(|(_, c)| c))
            .unwrap_or(0);
        level.cursor = Some((row, col));
        level.anchor = None;
        level.scroll_to = Some(row);
        level.scroll_to_col = Some(col);
    }
}

/// The result of a finished job (`None` while running); a failure goes to `notice`.
fn take_done<T>(job: &mut Option<&mut JobHandle<(), T>>, notice: &mut Option<String>) -> Option<T> {
    match job.as_mut()?.try_recv()? {
        JobEvent::Done(v) => Some(v),
        JobEvent::Failed(Error::Cancelled) | JobEvent::Cancelled => None,
        JobEvent::Failed(e) => {
            *notice = Some(e.to_string());
            None
        }
        JobEvent::Partial(()) => None,
    }
}
