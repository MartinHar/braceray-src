//! A comparison of two files (step 18, ADR 048): its two documents (opened and indexed
//! like tabs, with the index cache), the setup, the diff job and the results' filter,
//! selection and row texts. Drawn by `ui::compare`; listed in the sidebar next to the
//! open files.

mod export;
mod model;
mod rows;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use braceray_core::diff::{ArrayMode, DiffKind, DiffOptions, diff, suggest_key_fields};
use braceray_core::job::{JobEvent, JobHandle, Repaint};
use braceray_core::nav::Navigator;

pub use export::{ExportState, export_to};
pub use model::{ArrayChoice, Filter, Outcome, Setup};
pub use rows::{Row, RowCache};

use crate::tab::{OpenDocument, OpenEnv, TabState};

/// How long a notice ("Exported 1,204 differences") stays.
const NOTICE_FOR: Duration = Duration::from_secs(6);

/// A short notice under the headline.
#[derive(Debug, Clone)]
pub struct Notice {
    /// The text.
    pub text: String,
    /// It reports a failure.
    pub error: bool,
    until: Instant,
}

/// One comparison.
pub struct CompareView {
    /// Unique id (widget ids).
    pub id: u64,
    /// File A and file B, once chosen.
    pub sides: [Option<OpenDocument>; 2],
    /// The setup's choices.
    pub setup: Setup,
    /// The results page is shown (else the setup).
    pub show_results: bool,
    job: Option<JobHandle<(), Arc<Outcome>>>,
    /// The last finished diff.
    pub outcome: Option<Arc<Outcome>>,
    /// Why the last run failed.
    pub error: Option<String>,
    /// The table's filter.
    pub filter: Filter,
    /// The selected entry (index into the entries).
    pub selected: Option<usize>,
    /// First visible row (fractional rows).
    pub scroll: f64,
    /// Scroll the selection into view on the next frame.
    pub reveal_selected: bool,
    keys_job: Option<(PathBuf, JobHandle<(), Vec<String>>)>,
    /// Suggested key fields of file A.
    pub suggestions: Vec<String>,
    suggested_for: Option<PathBuf>,
    pick: Option<(usize, Receiver<Option<PathBuf>>)>,
    /// A running export.
    pub export: ExportState,
    /// A notice under the headline.
    pub notice: Option<Notice>,
    /// Texts of the rows drawn recently.
    pub rows: RowCache,
    /// The difference ruler's marks.
    pub ruler: crate::ui::compare::RulerCache,
    /// The detail panel's texts for the selected entry.
    pub detail: Option<Detail>,
    next_side_id: u64,
}

/// Texts of the detail panel for one entry.
#[derive(Debug, Clone)]
pub struct Detail {
    /// The entry they belong to.
    pub entry: usize,
    /// A and B.
    pub texts: [crate::ui::compare::SideText; 2],
}

impl CompareView {
    /// A comparison of `a` and `b` (either may be chosen later). `id` must be unique;
    /// file ids are derived from it.
    pub fn new(
        id: u64,
        a: Option<PathBuf>,
        b: Option<PathBuf>,
        env: &dyn Fn(&Path) -> OpenEnv,
    ) -> Self {
        let mut view = CompareView {
            id,
            sides: [None, None],
            setup: Setup::default(),
            show_results: false,
            job: None,
            outcome: None,
            error: None,
            filter: Filter::All,
            selected: None,
            scroll: 0.0,
            reveal_selected: false,
            keys_job: None,
            suggestions: Vec::new(),
            suggested_for: None,
            pick: None,
            export: ExportState::default(),
            notice: None,
            rows: RowCache::default(),
            ruler: Default::default(),
            detail: None,
            next_side_id: 0,
        };
        for (side, path) in [a, b].into_iter().enumerate() {
            if let Some(p) = path {
                view.set_side(side, &p, env(&p));
            }
        }
        view
    }

    /// Name for the sidebar and toolbar: `a.json vs b.json`.
    pub fn title(&self) -> String {
        format!("{} vs {}", self.side_name(0), self.side_name(1))
    }

    /// File name of side `side`, or "File A" / "File B".
    pub fn side_name(&self, side: usize) -> String {
        match &self.sides[side] {
            Some(t) => t.name.clone(),
            None => ["File A", "File B"][side].to_owned(),
        }
    }

    /// Opens `path` as side `side` (0 = A), replacing what was there.
    pub fn set_side(&mut self, side: usize, path: &Path, env: OpenEnv) {
        let id = (self.id << 16) | self.next_side_id;
        self.next_side_id += 1;
        self.sides[side] = Some(OpenDocument::open(id, path, env));
        if side == 0 {
            self.suggestions.clear();
            self.suggested_for = None;
        }
    }

    /// Swaps A and B.
    pub fn swap(&mut self) {
        self.sides.swap(0, 1);
        self.suggestions.clear();
        self.suggested_for = None;
    }

    /// `true` while a file opens or the diff runs.
    pub fn is_busy(&self) -> bool {
        self.job.is_some()
            || self.export.is_busy()
            || self.rows.is_busy()
            || self.sides.iter().flatten().any(OpenDocument::is_busy)
    }

    /// Fraction done of the running diff.
    pub fn progress(&self) -> Option<f32> {
        self.job.as_ref().map(|j| j.progress().fraction())
    }

    /// Why Compare can't run yet (`None`: it can).
    pub fn blocker(&self) -> Option<String> {
        for (side, slot) in self.sides.iter().enumerate() {
            let name = ["A", "B"][side];
            let Some(tab) = slot else {
                return Some(format!("Choose file {name}."));
            };
            match &tab.state {
                TabState::Opening | TabState::Indexing { .. } => {
                    return Some(format!("File {name} is still being indexed."));
                }
                TabState::Failed { message, .. } => {
                    return Some(format!("File {name} can't be read: {message}"));
                }
                TabState::Cancelled => {
                    return Some(format!("Indexing of file {name} was stopped."));
                }
                TabState::Ready { loaded, .. } if !loaded.index.is_valid() => {
                    return Some(format!(
                        "File {name} is not valid JSON, so it can't be compared."
                    ));
                }
                TabState::Ready { .. } => {}
            }
        }
        if self.setup.arrays == ArrayChoice::Key && self.setup.key_field.trim().is_empty() {
            return Some("Enter the key field that identifies array elements.".to_owned());
        }
        None
    }

    /// Starts the diff with the current setup (cancels a running one).
    pub fn run(&mut self, repaint: &Repaint) {
        if self.blocker().is_some() {
            return;
        }
        let ready = |side: usize| match self.sides[side].as_ref().map(|t| &t.state) {
            Some(TabState::Ready { doc, loaded }) => Some((doc.clone(), loaded.index.clone())),
            _ => None,
        };
        let (Some((da, ia)), Some((db, ib))) = (ready(0), ready(1)) else {
            return;
        };
        let options = self.setup.options();
        let summary = summary(&options);
        let names = [self.side_name(0), self.side_name(1)];
        self.error = None;
        self.job = Some(JobHandle::spawn("diff", 0, repaint.clone(), move |ctx| {
            let (na, nb) = (
                Navigator::new(da.bytes(), &ia),
                Navigator::new(db.bytes(), &ib),
            );
            let d = diff(&na, &nb, &options, ctx.cancel(), ctx.progress())?;
            let by_kind = DiffKind::ALL
                .iter()
                .map(|&k| {
                    let idx = d
                        .entries
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| e.kind == k)
                        .map(|(i, _)| i as u32)
                        .collect();
                    (k, idx)
                })
                .collect();
            Ok(Arc::new(Outcome {
                diff: d,
                by_kind,
                docs: [da, db],
                indexes: [ia, ib],
                names,
                summary,
            }))
        }));
    }

    /// Stops the running diff.
    pub fn stop(&mut self) {
        self.job = None; // dropping the handle cancels the job
    }

    /// Every frame: polls the files, the diff, the key suggestions, the file picker
    /// and the export.
    pub fn poll(&mut self, repaint: &Repaint, env: &dyn Fn(&Path) -> OpenEnv) {
        for tab in self.sides.iter_mut().flatten() {
            tab.poll(repaint);
        }
        if let Some(event) = self.job.as_mut().and_then(JobHandle::try_recv) {
            self.job = None;
            match event {
                JobEvent::Done(outcome) => {
                    self.outcome = Some(outcome);
                    self.show_results = true;
                    self.rows.clear();
                    self.ruler = Default::default();
                    self.detail = None;
                    self.error = None;
                    self.filter = Filter::All;
                    self.scroll = 0.0;
                    self.selected = self
                        .outcome
                        .as_ref()
                        .filter(|o| !o.diff.entries.is_empty())
                        .map(|_| 0);
                }
                JobEvent::Failed(e) => self.error = Some(e.to_string()),
                _ => {}
            }
        }
        self.poll_keys(repaint);
        if let Some((side, rx)) = &self.pick {
            match rx.try_recv() {
                Ok(path) => {
                    let side = *side;
                    self.pick = None;
                    if let Some(p) = path {
                        self.set_side(side, &p, env(&p));
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pick = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(o) = self.outcome.clone() {
            self.rows.poll(&o, repaint);
        }
        if let Some(n) = self.export.poll() {
            self.notify(n.0, n.1);
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|n| Instant::now() >= n.until)
        {
            self.notice = None;
        }
    }

    fn poll_keys(&mut self, repaint: &Repaint) {
        if let Some((path, job)) = &mut self.keys_job
            && let Some(event) = job.try_recv()
        {
            if let JobEvent::Done(keys) = event {
                self.suggestions = keys;
                self.suggested_for = Some(path.clone());
                if self.setup.key_field.is_empty()
                    && let Some(first) = self.suggestions.first()
                {
                    self.setup.key_field = first.clone();
                }
            }
            self.keys_job = None;
        }
        let Some(TabState::Ready { doc, loaded }) = self.sides[0].as_ref().map(|t| &t.state) else {
            return;
        };
        let path = doc.path().to_path_buf();
        if self.keys_job.is_some() || self.suggested_for.as_ref() == Some(&path) {
            return;
        }
        let (doc, index) = (doc.clone(), loaded.index.clone());
        let job = JobHandle::spawn("diff-keys", 0, repaint.clone(), move |ctx| {
            let nav = Navigator::new(doc.bytes(), &index);
            suggest_key_fields(&nav, ctx.cancel())
        });
        self.keys_job = Some((path, job));
    }

    /// Shows the file dialog for side `side` (created here on the UI thread, awaited on
    /// a worker, as macOS needs).
    pub fn choose(&mut self, side: usize, repaint: &Repaint) {
        if self.pick.is_some() {
            return;
        }
        let future = rfd::AsyncFileDialog::new()
            .set_title(if side == 0 {
                "Choose file A"
            } else {
                "Choose file B"
            })
            .add_filter("JSON", &["json", "ndjson", "jsonl"])
            .add_filter("All files", &["*"])
            .pick_file();
        let (tx, rx) = mpsc::channel();
        let repaint = repaint.clone();
        let spawned = std::thread::Builder::new()
            .name("compare-dialog".to_owned())
            .spawn(move || {
                let file = pollster::block_on(future);
                let _ = tx.send(file.map(|f| f.path().to_path_buf()));
                repaint();
            });
        if spawned.is_ok() {
            self.pick = Some((side, rx));
        }
    }

    /// Shows `text` under the headline for a few seconds.
    pub fn notify(&mut self, text: String, error: bool) {
        self.notice = Some(Notice {
            text,
            error,
            until: Instant::now() + NOTICE_FOR,
        });
    }

    /// Rows of the current filter.
    pub fn row_count(&self) -> usize {
        self.outcome.as_ref().map_or(0, |o| o.len(self.filter))
    }

    /// Selects the next (`forward`) or previous difference under the filter, wrapping.
    pub fn step(&mut self, forward: bool) {
        let Some(o) = self.outcome.clone() else {
            return;
        };
        let n = o.len(self.filter);
        if n == 0 {
            return;
        }
        let row = self.selected.and_then(|e| o.row_of(self.filter, e));
        let next = match (row, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(r), true) => (r + 1) % n,
            (Some(r), false) => (r + n - 1) % n,
        };
        self.selected = o.entry_at(self.filter, next);
        self.reveal_selected = true;
    }

    /// Shows `filter`; keeps the selection when it is still listed.
    pub fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
        self.scroll = 0.0;
        if let Some(o) = &self.outcome {
            let kept = self.selected.and_then(|e| o.row_of(filter, e));
            if kept.is_none() {
                self.selected = o.entry_at(filter, 0);
            }
            self.reveal_selected = true;
        }
    }
}

/// "arrays by index · key order ignored".
fn summary(o: &DiffOptions) -> String {
    let arrays = match &o.arrays {
        ArrayMode::Index => "arrays by position".to_owned(),
        ArrayMode::Key(k) => format!("arrays by “{k}”"),
        ArrayMode::Lcs => "arrays by best match".to_owned(),
    };
    let mut parts = vec![arrays];
    parts.push(if o.ignore_key_order {
        "key order ignored".to_owned()
    } else {
        "key order compared".to_owned()
    });
    if o.numbers_by_value {
        parts.push("numbers by value".to_owned());
    }
    parts.join(" · ")
}
