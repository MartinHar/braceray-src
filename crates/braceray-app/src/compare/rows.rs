//! Texts of the differences table, computed only for the rows on screen and cached.

use std::collections::HashMap;
use std::sync::Arc;

use braceray_core::copy::{CopyStyle, render};
use braceray_core::diff::{DiffEntry, DiffKind};
use braceray_core::job::{CancelToken, JobEvent, JobHandle, Progress, Repaint};
use braceray_core::nav::{Child, NavCache, Navigator, Span, ValueKind};
use braceray_core::path::{PathFormat, display_path};

use super::Outcome;
use crate::format;

/// Rows kept before the cache starts over.
const MAX_ROWS: usize = 4096;
/// Values up to this many bytes are previewed in full (minified).
const PREVIEW_BYTES: u64 = 2048;
/// Rows built per job.
const BATCH: usize = 256;
/// Characters of a preview.
const PREVIEW_CHARS: usize = 160;

/// One row's texts.
#[derive(Debug, Clone)]
pub struct Row {
    /// What changed.
    pub kind: DiffKind,
    /// Path in A (or in B for an added value), as JSONPath.
    pub path: String,
    /// Path in B when it differs (key or LCS pairing).
    pub path_b: Option<String>,
    /// The value in A, one line.
    pub a: Option<String>,
    /// The value in B, one line.
    pub b: Option<String>,
}

/// Row texts by entry index, built on a worker: finding a value's path may build the
/// checkpoint table of a huge array first (~50 ms for 1 GB), which the UI thread must
/// not wait for. Rows not ready yet are drawn with a placeholder.
#[derive(Debug, Default)]
pub struct RowCache {
    rows: HashMap<usize, Row>,
    /// Navigator caches of A and B, shared with the worker.
    caches: [Arc<NavCache>; 2],
    /// Rows asked for and not built yet.
    wanted: Vec<usize>,
    /// Rows the running job builds.
    in_flight: Vec<usize>,
    job: Option<JobHandle<(), Vec<(usize, Row)>>>,
}

impl RowCache {
    /// Forgets every row and the navigator caches (a new diff); stops the job.
    pub fn clear(&mut self) {
        *self = RowCache::default();
    }

    /// The texts of entry `i`, or `None` (and asked for) while they're built.
    pub fn get(&mut self, i: usize) -> Option<&Row> {
        if !self.rows.contains_key(&i) {
            if !self.wanted.contains(&i) && !self.in_flight.contains(&i) {
                self.wanted.push(i);
            }
            return None;
        }
        self.rows.get(&i)
    }

    /// `true` while rows are being built.
    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    /// Takes finished rows and starts building the wanted ones.
    pub fn poll(&mut self, outcome: &Arc<Outcome>, repaint: &Repaint) {
        if let Some(event) = self.job.as_mut().and_then(JobHandle::try_recv) {
            self.job = None;
            self.in_flight.clear();
            if let JobEvent::Done(rows) = event {
                if self.rows.len() + rows.len() > MAX_ROWS {
                    self.rows.clear();
                }
                self.rows.extend(rows);
            }
        }
        if self.job.is_some() || self.wanted.is_empty() {
            return;
        }
        let n = self.wanted.len().min(BATCH);
        self.in_flight = self.wanted.drain(..n).collect();
        let todo = self.in_flight.clone();
        let (outcome, caches) = (Arc::clone(outcome), self.caches.clone());
        self.job = Some(JobHandle::spawn(
            "diff-rows",
            0,
            repaint.clone(),
            move |ctx| {
                let na = outcome.nav(0, &caches[0]);
                let nb = outcome.nav(1, &caches[1]);
                let mut out = Vec::with_capacity(todo.len());
                for i in todo {
                    if ctx.cancel().is_cancelled() {
                        break;
                    }
                    if let Some(e) = outcome.diff.entries.get(i) {
                        out.push((i, row(&na, &nb, e)));
                    }
                }
                Ok(out)
            },
        ));
    }
}

fn row(na: &Navigator<'_>, nb: &Navigator<'_>, e: &DiffEntry) -> Row {
    let pa = e.left.map(|s| path(na, s));
    let pb = e.right.map(|s| path(nb, s));
    let (path, path_b) = match (pa, pb) {
        (Some(a), Some(b)) if a == b => (a, None),
        (Some(a), b) => (a, b),
        (None, Some(b)) => (b, None),
        (None, None) => (String::new(), None),
    };
    let show_values = e.kind != DiffKind::Reordered;
    Row {
        kind: e.kind,
        path,
        path_b,
        a: e.left.filter(|_| show_values).map(|s| preview(na, s)),
        b: e.right.filter(|_| show_values).map(|s| preview(nb, s)),
    }
}

/// JSONPath of the value starting at `span.start`.
pub fn path(nav: &Navigator<'_>, span: Span) -> String {
    let p = nav.path_of(&nav.node_at_offset(span.start));
    display_path(nav, &p, PathFormat::JsonPath, "data")
}

/// The type of the value at `span`.
pub fn kind_at(nav: &Navigator<'_>, span: Span) -> ValueKind {
    match nav.bytes().get(span.start as usize) {
        Some(b'{') => ValueKind::Object,
        Some(b'[') => ValueKind::Array,
        Some(b'"') => ValueKind::String,
        Some(b't' | b'f') => ValueKind::Bool,
        Some(b'n') => ValueKind::Null,
        _ if nav.records().is_some() && span.start == 0 && span.end == nav.bytes().len() as u64 => {
            ValueKind::Records
        }
        _ => ValueKind::Number,
    }
}

/// One line: small values minified in full, big containers as a summary.
pub fn preview(nav: &Navigator<'_>, span: Span) -> String {
    let len = span.end - span.start;
    let kind = kind_at(nav, span);
    if matches!(
        kind,
        ValueKind::Object | ValueKind::Array | ValueKind::Records
    ) && len > PREVIEW_BYTES
    {
        let (open, close) = if kind == ValueKind::Object {
            ("{", "}")
        } else {
            ("[", "]")
        };
        let child = Child {
            key: None,
            value: span,
            kind,
        };
        let count = nav
            .container_of(&child)
            .and_then(|c| nav.child_count_if_ready(&c));
        let what = match (kind, count) {
            (ValueKind::Object, Some(n)) => format!("{} keys · ", format::group_digits(n)),
            (_, Some(n)) => format!("{} items · ", format::group_digits(n)),
            _ => String::new(),
        };
        return format!("{open}…{close}  {what}{}", format::bytes(len));
    }
    let text = if len <= PREVIEW_BYTES {
        render(
            nav.bytes(),
            span,
            CopyStyle::Minified,
            PREVIEW_BYTES as usize * 2,
            &CancelToken::new(),
            &Progress::default(),
        )
        .unwrap_or_default()
    } else {
        // A long string or number: its start only.
        let start = span.slice(nav.bytes());
        String::from_utf8_lossy(&start[..start.len().min(PREVIEW_CHARS * 4)]).into_owned()
    };
    truncate(&text, PREVIEW_CHARS)
}

/// `text` cut to `max` characters with an ellipsis.
pub fn truncate(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_owned(),
    }
}
