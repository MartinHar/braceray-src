//! Parallel text search over the mapped bytes (architecture.md §4).
//!
//! A search runs on the rayon pool in chunks (8 MiB by default). It gives an exact match
//! count, streams matches in document order (the finished prefix of chunks is published
//! while later chunks still run), and is cancellable. It needs only the bytes, so it
//! works before the index is built; paths for results come from the index later.
//!
//! **Semantics.** The search runs on the raw bytes (a string written with escapes, such as
//! `"café"`, doesn't match `café`). Matches are **non-overlapping, leftmost-first**,
//! like editors: `aa` occurs twice in `aaaaa` (at 0 and 2). Case-insensitive search
//! folds ASCII letters for ASCII queries and uses Unicode simple case folding otherwise
//! (`ЁЛКА` finds `ёлка`), plus the Armenian ligature `և` ≡ `եվ` / `եւ`. Whole word
//! requires that a match whose first (last) byte is a word byte (ASCII letter, digit,
//! `_`, or any byte of a non-ASCII character) has no word byte right before (after) it.
//!
//! **Regex** (`regex::bytes`, Unicode, multi-line `^` / `$`): a match never contains a
//! line break and is at most [`MAX_REGEX_MATCH`] bytes (longer matches are cut there);
//! patterns that can match empty text are rejected. Whole word wraps the pattern in
//! `\b(?:…)\b`. **Scope:** [`Scope::Keys`] / [`Scope::Values`] keep matches that lie
//! inside one object key / one value token (a string with its quotes, a number or a
//! literal); a rejected candidate doesn't consume, like a failed whole-word check.

mod chain;
mod engine;
mod pattern;
pub(crate) mod run;
mod scope;

pub use pattern::MAX_REGEX_MATCH;

use std::sync::Arc;
use std::time::Duration;

use crate::error::Error;
use crate::job::Repaint;

use run::Shared;

/// What a [`SearchHandle`] reads its results from: a text search or a JSONPath query.
pub(crate) trait Results: Send + Sync {
    fn count(&self) -> u64;
    fn is_done(&self) -> bool;
    fn is_running(&self) -> bool;
    fn progress(&self) -> f32;
    fn duration(&self) -> Option<Duration>;
    fn stored(&self) -> usize;
    fn is_capped(&self) -> bool;
    fn get(&self, i: usize) -> Option<Match>;
    fn index_of_offset(&self, off: u64) -> Result<usize, usize>;
    fn next_after(&self, off: u64) -> Option<Match>;
    fn prev_before(&self, off: u64) -> Option<Match>;
    fn matches_in(&self, start: u64, end: u64, limit: usize) -> Vec<Match>;
    fn cancel(&self);
    fn is_cancelled(&self) -> bool;
    fn wait(&self);
}

impl Results for Shared {
    fn count(&self) -> u64 {
        Shared::count(self)
    }
    fn is_done(&self) -> bool {
        Shared::is_done(self)
    }
    fn is_running(&self) -> bool {
        Shared::is_running(self)
    }
    fn progress(&self) -> f32 {
        self.progress.fraction()
    }
    fn duration(&self) -> Option<Duration> {
        Shared::duration(self)
    }
    fn stored(&self) -> usize {
        Shared::stored(self)
    }
    fn is_capped(&self) -> bool {
        Shared::is_capped(self)
    }
    fn get(&self, i: usize) -> Option<Match> {
        Shared::get(self, i)
    }
    fn index_of_offset(&self, off: u64) -> Result<usize, usize> {
        Shared::index_of_offset(self, off)
    }
    fn next_after(&self, off: u64) -> Option<Match> {
        Shared::next_after(self, off)
    }
    fn prev_before(&self, off: u64) -> Option<Match> {
        Shared::prev_before(self, off)
    }
    fn matches_in(&self, start: u64, end: u64, limit: usize) -> Vec<Match> {
        Shared::matches_in(self, start, end, limit)
    }
    fn cancel(&self) {
        self.cancel.cancel();
    }
    fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
    fn wait(&self) {
        Shared::wait(self)
    }
}

/// Where a match may be.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    /// Anywhere in the file.
    #[default]
    All,
    /// Only inside object keys (the key string, quotes included).
    Keys,
    /// Only inside values: strings that aren't keys, numbers, `true`, `false`, `null`.
    Values,
}

/// What to search for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// The text (UTF-8). An empty text gives no search and no matches.
    pub text: String,
    /// Match case exactly (default: off).
    pub case_sensitive: bool,
    /// Only whole words (default: off).
    pub whole_word: bool,
    /// Treat `text` as a regular expression (`regex` crate syntax).
    pub regex: bool,
    /// Where matches may be.
    pub scope: Scope,
}

impl SearchQuery {
    /// A plain, case-insensitive query for `text`.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// Tuning knobs (the defaults suit the app; tests use tiny chunks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchOptions {
    /// Bytes per work unit (default 8 MiB, minimum 1; regex searches use at most
    /// [`REGEX_CHUNK`] so a slow pattern still stops quickly when cancelled).
    pub chunk_size: usize,
    /// How many matches are kept for [`SearchHandle::get`] (default 5,000,000, ≈ 60 MB).
    /// Beyond it the count stays exact and next / previous scan on demand.
    pub max_stored_results: usize,
    /// Worker tasks (default: one per thread of the search pool, which has one thread
    /// per core and is separate from the global rayon pool the index build uses).
    pub threads: Option<usize>,
    /// The bytes are JSON Lines (step 16): a keys / values search reads every line as
    /// starting outside a string, so an invalid line can't affect the next ones
    /// (default: off).
    pub json_lines: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            chunk_size: 8 << 20,
            max_stored_results: 5_000_000,
            threads: None,
            json_lines: false,
        }
    }
}

/// Largest chunk of a regex search (1 MiB).
pub const REGEX_CHUNK: usize = 1 << 20;

/// One match: `len` bytes at byte `offset` of the searched content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Match {
    /// Byte offset of the first matched byte.
    pub offset: u64,
    /// Length in bytes (can differ from the query's for case-insensitive Unicode).
    pub len: u32,
}

impl Match {
    /// Offset just past the match.
    pub fn end(&self) -> u64 {
        self.offset + u64::from(self.len)
    }
}

/// Starts a search over `bytes` (usually an `Arc<Document>`) on the search thread pool.
///
/// `repaint` is called whenever more results are published and when the search ends.
/// Dropping the handle cancels the search. A keys / values search first reads the file
/// once to learn where strings are (counted in [`SearchHandle::progress`]). Errors:
/// [`Error::Regex`] for an invalid regex, [`Error::SearchQuery`] if a plain query can't be
/// compiled.
///
/// # Example
/// ```
/// use std::sync::Arc;
/// use braceray_core::job::no_repaint;
/// use braceray_core::search::{start_search, Match, SearchOptions, SearchQuery};
///
/// let bytes = Arc::new(br#"{"name": "Needle", "tags": ["needle", "hay"]}"#.to_vec());
/// let search = start_search(bytes, &SearchQuery::new("needle"), SearchOptions::default(),
///                           no_repaint())?;
/// search.wait();
/// assert_eq!(search.count(), 2);
/// assert_eq!(search.get(0), Some(Match { offset: 10, len: 6 }));
/// assert_eq!(search.next_after(10).map(|m| m.offset), Some(29));
///
/// // Keys only, with a regex: `"name"` is a key, `Needle` and `needle` are values.
/// use braceray_core::search::Scope;
/// let bytes = Arc::new(br#"{"name": "Needle", "tags": ["name"]}"#.to_vec());
/// let q = SearchQuery { regex: true, scope: Scope::Keys, ..SearchQuery::new("na.e") };
/// let search = start_search(bytes, &q, SearchOptions::default(), no_repaint())?;
/// search.wait();
/// assert_eq!(search.count(), 1);
/// # Ok::<(), braceray_core::Error>(())
/// ```
pub fn start_search<B>(
    bytes: Arc<B>,
    query: &SearchQuery,
    options: SearchOptions,
    repaint: Repaint,
) -> Result<SearchHandle, Error>
where
    B: AsRef<[u8]> + Send + Sync + 'static,
{
    let hay: run::Bytes = bytes;
    let Some(engine) = engine::Engine::for_query(query)? else {
        return Ok(SearchHandle { shared: None });
    };
    let chunk_size = if query.regex {
        options.chunk_size.min(REGEX_CHUNK)
    } else {
        options.chunk_size
    };
    let shared = Arc::new(Shared::new(
        hay,
        engine,
        chunk_size as u64,
        options.max_stored_results,
        options.json_lines,
        repaint,
    ));
    let workers = options.threads.unwrap_or_else(run::default_workers);
    shared.spawn(workers);
    Ok(SearchHandle::from_results(shared))
}

/// A running (or finished) search. Every method is cheap and safe to call from the UI
/// thread, except [`next_after`](Self::next_after) / [`prev_before`](Self::prev_before)
/// beyond the stored cap and [`wait`](Self::wait). Dropping it cancels the search.
pub struct SearchHandle {
    /// `None` for an empty query.
    shared: Option<Arc<dyn Results>>,
}

impl SearchHandle {
    pub(crate) fn from_results(results: Arc<dyn Results>) -> SearchHandle {
        SearchHandle {
            shared: Some(results),
        }
    }

    /// Matches found so far; exact once [`is_done`](Self::is_done).
    pub fn count(&self) -> u64 {
        self.shared.as_ref().map_or(0, |s| s.count())
    }

    /// `true` once the whole file was searched (never after a cancel).
    pub fn is_done(&self) -> bool {
        self.shared.as_ref().is_none_or(|s| s.is_done())
    }

    /// `true` while workers are still running.
    pub fn is_running(&self) -> bool {
        self.shared.as_ref().is_some_and(|s| s.is_running())
    }

    /// Searched bytes / total, `0.0..=1.0`.
    pub fn progress(&self) -> f32 {
        self.shared.as_ref().map_or(1.0, |s| s.progress())
    }

    /// How long the search took, once it ended (done or cancelled).
    pub fn duration(&self) -> Option<Duration> {
        match &self.shared {
            None => Some(Duration::ZERO),
            Some(s) => s.duration(),
        }
    }

    /// Number of matches available through [`get`](Self::get): the document-ordered
    /// prefix published so far, at most `max_stored_results`.
    pub fn stored(&self) -> usize {
        self.shared.as_ref().map_or(0, |s| s.stored())
    }

    /// `true` if some found matches aren't stored (the cap was reached).
    pub fn is_capped(&self) -> bool {
        self.shared.as_ref().is_some_and(|s| s.is_capped())
    }

    /// Stored match `i` (document order).
    pub fn get(&self, i: usize) -> Option<Match> {
        self.shared.as_ref()?.get(i)
    }

    /// Binary search of the stored matches by offset: `Ok(i)` if a stored match starts at
    /// `off`, else `Err(i)` with the index where it would be.
    pub fn index_of_offset(&self, off: u64) -> Result<usize, usize> {
        self.shared
            .as_ref()
            .map_or(Err(0), |s| s.index_of_offset(off))
    }

    /// The first match starting after `off`, among the published part of the file. Beyond
    /// the stored cap this scans forward (up to the end of the file in the worst case),
    /// so call it on a worker when [`is_capped`](Self::is_capped).
    pub fn next_after(&self, off: u64) -> Option<Match> {
        self.shared.as_ref()?.next_after(off)
    }

    /// The last match starting before `off`, among the published part of the file. Beyond
    /// the stored cap this scans the chunks between the last stored match and `off`.
    pub fn prev_before(&self, off: u64) -> Option<Match> {
        self.shared.as_ref()?.prev_before(off)
    }

    /// Matches starting in `start..end`, in order, at most `limit` (for highlighting the
    /// rows on screen). Stored matches come from the store; beyond the stored cap the
    /// range is scanned (exact when a chunk's chain start is within 256 KiB before it,
    /// else from `start`, which is exact unless the needle can overlap itself). Only the
    /// published part of the file is answered.
    ///
    /// # Example
    /// ```
    /// use std::sync::Arc;
    /// use braceray_core::job::no_repaint;
    /// use braceray_core::search::{start_search, SearchOptions, SearchQuery};
    ///
    /// let bytes = Arc::new(b"[\"ab\", \"cab\", \"abc\"]".to_vec());
    /// let search = start_search(bytes, &SearchQuery::new("ab"), SearchOptions::default(),
    ///                           no_repaint())?;
    /// search.wait();
    /// let offsets: Vec<u64> = search.matches_in(3, 20, 10).iter().map(|m| m.offset).collect();
    /// assert_eq!(offsets, [9, 15]);
    /// # Ok::<(), braceray_core::Error>(())
    /// ```
    pub fn matches_in(&self, start: u64, end: u64, limit: usize) -> Vec<Match> {
        self.shared
            .as_ref()
            .map_or_else(Vec::new, |s| s.matches_in(start, end, limit))
    }

    /// A cloneable navigation handle for workers (next / previous beyond the cap). It
    /// doesn't keep the search running: dropping the [`SearchHandle`] still cancels it.
    pub fn nav(&self) -> SearchNav {
        SearchNav {
            shared: self.shared.clone(),
        }
    }

    /// Asks the workers to stop (each stops within one chunk or 1024 matches).
    pub fn cancel(&self) {
        if let Some(s) = &self.shared {
            s.cancel();
        }
    }

    /// Blocks until done or, after [`cancel`](Self::cancel), until every worker stopped.
    /// For tests and tools; never call it on the UI thread.
    pub fn wait(&self) {
        if let Some(s) = &self.shared {
            s.wait();
        }
    }
}

/// Next / previous over a search's results from any thread (see [`SearchHandle::nav`]).
#[derive(Clone)]
pub struct SearchNav {
    shared: Option<Arc<dyn Results>>,
}

impl std::fmt::Debug for SearchNav {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchNav").finish_non_exhaustive()
    }
}

impl SearchNav {
    /// See [`SearchHandle::next_after`].
    pub fn next_after(&self, off: u64) -> Option<Match> {
        self.shared.as_ref()?.next_after(off)
    }

    /// See [`SearchHandle::prev_before`].
    pub fn prev_before(&self, off: u64) -> Option<Match> {
        self.shared.as_ref()?.prev_before(off)
    }

    /// See [`SearchHandle::index_of_offset`].
    pub fn index_of_offset(&self, off: u64) -> Result<usize, usize> {
        self.shared
            .as_ref()
            .map_or(Err(0), |s| s.index_of_offset(off))
    }

    /// See [`SearchHandle::get`].
    pub fn get(&self, i: usize) -> Option<Match> {
        self.shared.as_ref()?.get(i)
    }

    /// See [`SearchHandle::stored`].
    pub fn stored(&self) -> usize {
        self.shared.as_ref().map_or(0, |s| s.stored())
    }

    /// `true` once the search was cancelled (its handle dropped or a new search began).
    pub fn is_cancelled(&self) -> bool {
        self.shared.as_ref().is_some_and(|s| s.is_cancelled())
    }
}

/// A read-only view of a search's stored matches that can move to a worker (clone it
/// freely). Unlike [`SearchHandle`], dropping it doesn't cancel the search.
///
/// # Example
/// ```
/// use braceray_core::search::{start_search, SearchOptions, SearchQuery};
/// use braceray_core::job::no_repaint;
/// use std::sync::Arc;
///
/// let bytes = Arc::new(b"[\"ab\", \"cab\"]".to_vec());
/// let handle = start_search(bytes, &SearchQuery::new("ab"), SearchOptions::default(), no_repaint())?;
/// handle.wait();
/// let stored = handle.stored_results().unwrap();
/// let offsets = std::thread::spawn(move || (0..stored.stored()).filter_map(|i| stored.get(i)).map(|m| m.offset).collect::<Vec<_>>())
///     .join()
///     .unwrap();
/// assert_eq!(offsets, [2, 9]);
/// # Ok::<(), braceray_core::Error>(())
/// ```
#[derive(Clone)]
pub struct StoredResults {
    shared: Arc<dyn Results>,
}

impl std::fmt::Debug for StoredResults {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredResults")
            .field("stored", &self.stored())
            .finish()
    }
}

impl StoredResults {
    /// Number of stored matches (see [`SearchHandle::stored`]).
    pub fn stored(&self) -> usize {
        self.shared.stored()
    }

    /// Stored match `i` (document order).
    pub fn get(&self, i: usize) -> Option<Match> {
        self.shared.get(i)
    }
}

impl SearchHandle {
    /// The stored matches, for a worker (`None` for an empty query).
    pub fn stored_results(&self) -> Option<StoredResults> {
        self.shared.as_ref().map(|s| StoredResults {
            shared: Arc::clone(s),
        })
    }
}

impl Drop for SearchHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests;
