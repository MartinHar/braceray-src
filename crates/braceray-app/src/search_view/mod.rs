//! Search state of one tab (no egui; `ui::search` and `ui::results` draw it): the running
//! search, the current match, next / previous (on a worker beyond the stored cap), the
//! lazily computed path + line of the result rows on screen, and "Copy all paths".

use std::sync::Arc;
use std::time::{Duration, Instant};

use braceray_core::job::{JobEvent, JobHandle, Repaint};
use braceray_core::jsonpath::JsonPath;
use braceray_core::search::{Match, SearchHandle, SearchNav, SearchOptions, SearchQuery};
use braceray_core::{Document, Error, Index};

mod copy;
mod counts;
mod info;
mod markers;

pub use copy::{COPY_TO_FILE_ABOVE, CopyOutcome, CopyPaths};
pub use info::{InfoCache, RowInfo};
pub use markers::MarkerCache;

/// How long a toast ("Wrapped to top") stays.
pub const TOAST: Duration = Duration::from_millis(1800);

/// Text of the "wrapped" toasts.
pub const WRAPPED_TOP: &str = "Wrapped to top";
/// See [`WRAPPED_TOP`].
pub const WRAPPED_BOTTOM: &str = "Wrapped to bottom";
/// Count text while a JSONPath query waits for the full index.
pub const WAITING_INDEX: &str = "JSONPath runs when indexing is done…";

/// The selected match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Current {
    /// The match.
    pub m: Match,
    /// Its position among the stored matches (`None` beyond the stored cap, or while it
    /// isn't published yet).
    pub index: Option<usize>,
}

/// Where next / previous starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cursor {
    /// After / before this match.
    Match(Match),
    /// From this offset (the start of the selected value, or of the file).
    Offset(u64),
}

/// The result of next / previous.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// A match in the asked direction.
    Found(Match),
    /// None ahead; this is the first match.
    WrappedTop(Match),
    /// None behind; this is the last match.
    WrappedBottom(Match),
    /// None found in the part searched so far (the search still runs); retried when
    /// more results arrive.
    NotYet {
        /// The asked direction.
        forward: bool,
    },
    /// No match at all.
    Nothing,
}

/// Next (`forward`) or previous match from `cursor`. Cheap while every match is stored;
/// beyond the cap it may scan, so the caller runs it on a worker then.
pub fn step(nav: &SearchNav, cursor: Cursor, forward: bool, done: bool) -> Step {
    let found = match (cursor, forward) {
        (Cursor::Match(m), true) => nav.next_after(m.offset),
        (Cursor::Match(m), false) => nav.prev_before(m.offset),
        (Cursor::Offset(0), true) => nav.get(0).or_else(|| nav.next_after(0)),
        (Cursor::Offset(o), true) => nav.next_after(o - 1),
        (Cursor::Offset(o), false) => nav.prev_before(o),
    };
    match found {
        Some(m) => Step::Found(m),
        None if !done => Step::NotYet { forward },
        None => {
            let wrapped = if forward {
                nav.get(0).map(Step::WrappedTop)
            } else {
                nav.prev_before(u64::MAX).map(Step::WrappedBottom)
            };
            wrapped.unwrap_or(Step::Nothing)
        }
    }
}

/// Search state of one tab.
pub struct TabSearch {
    /// The file is read as JSON Lines (keys / values restart at every line; step 16).
    pub json_lines: bool,
    handle: Option<SearchHandle>,
    query: SearchQuery,
    /// The query text is a JSONPath query (`query`'s toggles don't apply).
    jsonpath: bool,
    /// A JSONPath query waits for the full index.
    waiting_index: bool,
    /// Why the query can't run (shown instead of the count).
    pub error: Option<String>,
    /// Character position of the problem in the query text (JSONPath errors).
    pub error_pos: Option<usize>,
    started: Option<Instant>,
    /// Time from starting the search to the first frame with a stored result.
    pub first_result: Option<Duration>,
    /// Time from the keystroke that led to the search to that frame.
    pub first_result_typed: Option<Duration>,
    typed_at: Option<Instant>,
    /// The selected match.
    pub current: Option<Current>,
    nav_job: Option<(JobHandle<(), Step>, bool)>,
    /// A match to show once the full index is ready (it lies beyond the preview).
    pub pending_jump: Option<Match>,
    /// Path and line of result rows.
    pub info: InfoCache,
    /// Tree markers beyond the stored cap.
    pub markers: MarkerCache,
    /// Scroll position of the results list in rows.
    pub scroll: f64,
    /// Bring this result row into view on the next frame.
    pub scroll_to: Option<usize>,
    /// The results row the keyboard moved to (Enter jumps to it).
    pub list_selected: Option<usize>,
    /// "Copy all paths".
    pub copy: CopyPaths,
    /// Next (`true`) / previous to retry once more results are published.
    pub retry_step: Option<bool>,
    /// A short message and when it disappears.
    pub toast: Option<(String, Instant)>,
    generation: u64,
}

impl Default for TabSearch {
    fn default() -> Self {
        TabSearch {
            json_lines: false,
            handle: None,
            query: SearchQuery::default(),
            jsonpath: false,
            waiting_index: false,
            error: None,
            error_pos: None,
            started: None,
            first_result: None,
            first_result_typed: None,
            typed_at: None,
            current: None,
            nav_job: None,
            pending_jump: None,
            info: InfoCache::default(),
            markers: MarkerCache::default(),
            scroll: 0.0,
            scroll_to: None,
            list_selected: None,
            copy: CopyPaths::default(),
            retry_step: None,
            toast: None,
            generation: 0,
        }
    }
}

impl std::fmt::Debug for TabSearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TabSearch")
            .field("query", &self.query.text)
            .field("count", &self.count())
            .field("current", &self.current)
            .finish_non_exhaustive()
    }
}

impl TabSearch {
    /// Runs `query` over `doc` unless it already does: a text search, or with `jsonpath`
    /// the query text as JSONPath (trimmed; it needs the full `index` and starts once
    /// that is there). Starting a search cancels the previous one (its handle is dropped).
    /// `typed_at` is the keystroke that led to it (for the debug overlay). Returns `true`
    /// if a new search started.
    #[allow(clippy::too_many_arguments)]
    pub fn ensure(
        &mut self,
        doc: &Arc<Document>,
        index: Option<&Arc<Index>>,
        query: &SearchQuery,
        jsonpath: bool,
        max_stored: usize,
        typed_at: Option<Instant>,
        repaint: &Repaint,
    ) -> bool {
        let same = *query == self.query && jsonpath == self.jsonpath;
        if same && !(self.waiting_index && index.is_some()) {
            return false;
        }
        if !same {
            self.typed_at = typed_at;
            self.first_result_typed = None;
            self.query = query.clone();
            self.jsonpath = jsonpath;
            self.handle = None;
            self.error = None;
            self.error_pos = None;
            self.current = None;
            self.nav_job = None;
            self.pending_jump = None;
            self.info.clear();
            self.markers = MarkerCache::default();
            self.copy = CopyPaths::default();
            self.retry_step = None;
            self.scroll = 0.0;
            self.scroll_to = None;
            self.list_selected = None;
            self.first_result = None;
            self.started = None;
            self.generation += 1;
        }
        self.waiting_index = false;
        if query.text.trim().is_empty() || !jsonpath && query.text.is_empty() {
            return true;
        }
        let options = SearchOptions {
            max_stored_results: max_stored,
            json_lines: self.json_lines,
            ..SearchOptions::default()
        };
        if jsonpath {
            let text = query.text.trim();
            let lead = query.text.len() - query.text.trim_start().len();
            match JsonPath::parse(text) {
                Err(Error::JsonPath { message, position }) => {
                    self.error = Some(message);
                    // `lead` bytes of ASCII whitespace = `lead` characters.
                    self.error_pos = Some(position + lead);
                }
                Err(e) => self.error = Some(e.to_string()),
                Ok(q) => match index {
                    Some(index) => {
                        self.handle = Some(braceray_core::jsonpath::start_query(
                            Arc::clone(doc),
                            Arc::clone(index),
                            &q,
                            options,
                            repaint.clone(),
                        ));
                        self.started = Some(Instant::now());
                    }
                    None => self.waiting_index = true,
                },
            }
            return true;
        }
        match braceray_core::search::start_search(Arc::clone(doc), query, options, repaint.clone())
        {
            Ok(h) => {
                self.handle = Some(h);
                self.started = Some(Instant::now());
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        true
    }

    /// `true` for a JSONPath query.
    pub fn is_jsonpath(&self) -> bool {
        self.jsonpath
    }

    /// `true` while a JSONPath query waits for the full index.
    pub fn is_waiting_for_index(&self) -> bool {
        self.waiting_index
    }

    /// The part of match `m` to highlight: a JSONPath result that is an object or array
    /// shows only its opening bracket (the whole value would fill many rows).
    pub fn highlight(&self, m: Match, bytes: &[u8]) -> Match {
        if self.jsonpath && matches!(bytes.get(m.offset as usize), Some(b'{' | b'[')) {
            Match { len: 1, ..m }
        } else {
            m
        }
    }

    /// Forgets the search (the tab's document was reloaded).
    pub fn reset(&mut self) {
        *self = TabSearch {
            generation: self.generation + 1,
            json_lines: self.json_lines,
            ..TabSearch::default()
        };
    }

    /// The query this tab runs.
    pub fn query(&self) -> &SearchQuery {
        &self.query
    }

    /// Bumped by every new search.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The running (or finished) search.
    pub fn handle(&self) -> Option<&SearchHandle> {
        self.handle.as_ref()
    }

    /// Matches found so far.
    pub fn count(&self) -> u64 {
        self.handle.as_ref().map_or(0, SearchHandle::count)
    }

    /// Stored matches (rows of the results list).
    pub fn stored(&self) -> usize {
        self.handle.as_ref().map_or(0, SearchHandle::stored)
    }

    /// `true` once the whole file was searched.
    pub fn is_done(&self) -> bool {
        self.handle.as_ref().is_none_or(SearchHandle::is_done)
    }

    /// `true` while the search or a next / previous job runs.
    pub fn is_busy(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_done())
            || self.nav_job.is_some()
            || self.waiting_index
    }

    /// Stored match `i`.
    pub fn get(&self, i: usize) -> Option<Match> {
        self.handle.as_ref()?.get(i)
    }

    /// `true` if a stored match starts in `start..end` (never scans).
    pub fn has_stored_in(&self, start: u64, end: u64) -> bool {
        let Some(h) = &self.handle else {
            return false;
        };
        let i = h.index_of_offset(start).unwrap_or_else(|i| i);
        h.get(i).is_some_and(|m| m.offset < end)
    }

    /// Tree marker: `true` if a match starts in `start..end`. Stored matches answer at
    /// once. Past the last stored match of a capped, finished search the answer comes
    /// from a worker ([`request_markers`](Self::request_markers)); until it arrives this
    /// returns `false`.
    pub fn marker(&mut self, start: u64, end: u64) -> bool {
        if self.has_stored_in(start, end) {
            return true;
        }
        let Some(h) = &self.handle else {
            return false;
        };
        // Every match before the last stored one is stored (they are kept in order).
        let last = h.stored().checked_sub(1).and_then(|i| h.get(i));
        if !h.is_done() || !h.is_capped() || last.is_none_or(|l| end <= l.offset) {
            return false;
        }
        self.markers.get(start, end).unwrap_or(false)
    }

    /// Starts the worker for the markers asked this frame (see [`marker`](Self::marker)).
    pub fn request_markers(&mut self, repaint: &Repaint) {
        if let Some(h) = &self.handle {
            self.markers.request(h.nav(), repaint);
        }
    }

    /// Matches starting in `start..end` (raw view highlights), at most `limit`.
    pub fn matches_in(&self, start: u64, end: u64, limit: usize) -> Vec<Match> {
        self.handle
            .as_ref()
            .map_or_else(Vec::new, |h| h.matches_in(start, end, limit))
    }

    /// Shows `text` for [`TOAST`].
    pub fn toast(&mut self, text: &str) {
        self.toast = Some((text.to_owned(), Instant::now() + TOAST));
    }

    /// Every frame: timings, the current match's index, finished jobs. Returns a finished
    /// next / previous to apply.
    pub fn poll(&mut self) -> Option<Step> {
        if let (Some(h), Some(started)) = (&self.handle, self.started)
            && self.first_result.is_none()
            && h.stored() > 0
        {
            let took = started.elapsed();
            tracing::info!("search {:?}: first result after {took:?}", self.query.text);
            self.first_result = Some(took);
            self.first_result_typed = self.typed_at.map(|t| t.elapsed());
        }
        if let (Some(h), Some(c)) = (&self.handle, &mut self.current)
            && c.index.is_none()
            && !h.is_capped()
        {
            c.index = h.index_of_offset(c.m.offset).ok();
        }
        self.info.poll();
        self.markers.poll();
        self.copy.poll();
        if self
            .toast
            .as_ref()
            .is_some_and(|(_, t)| Instant::now() >= *t)
        {
            self.toast = None;
        }
        let (job, _) = self.nav_job.as_mut()?;
        let event = job.try_recv()?;
        self.nav_job = None;
        match event {
            JobEvent::Done(step) => Some(step),
            _ => None,
        }
    }

    /// Next / previous from `cursor`: answered now while every match is stored,
    /// otherwise on a worker (the answer comes from [`poll`](Self::poll)).
    pub fn start_step(&mut self, cursor: Cursor, forward: bool, repaint: &Repaint) -> Option<Step> {
        let h = self.handle.as_ref()?;
        let nav = h.nav();
        let done = h.is_done();
        if !h.is_capped() {
            return Some(step(&nav, cursor, forward, done));
        }
        let job = JobHandle::spawn("search-step", 0, repaint.clone(), move |_| {
            Ok(step(&nav, cursor, forward, done))
        });
        self.nav_job = Some((job, forward));
        None
    }

    /// `true` while a next / previous job runs.
    pub fn is_stepping(&self) -> bool {
        self.nav_job.is_some()
    }

    /// Makes `m` the current match.
    pub fn set_current(&mut self, m: Match) {
        let index = self
            .handle
            .as_ref()
            .and_then(|h| h.index_of_offset(m.offset).ok());
        self.current = Some(Current { m, index });
        self.scroll_to = index;
        self.list_selected = index;
    }

    /// A navigation handle for workers.
    pub fn nav(&self) -> Option<SearchNav> {
        self.handle.as_ref().map(SearchHandle::nav)
    }
}
