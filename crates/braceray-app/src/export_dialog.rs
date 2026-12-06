//! Export dialogs (step 17b): what is exported and the options the user picks. The
//! export itself runs as the tab's copy job ([`CopyState::export_file`]), so its progress
//! and Stop show in the breadcrumb bar and the summary lands there when it is done.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use braceray_core::copy::CopyStyle;
use braceray_core::export::csv::{
    CsvColumn, CsvOptions, CsvSummary, EXCEL_MAX_ROWS, Nested, Rows, flatten_columns, write_csv,
};
use braceray_core::export::json::{
    Found, JsonOptions, JsonSummary, Layout as JsonLayout, write_results,
};
use braceray_core::export::write_file;
use braceray_core::job::{JobEvent, JobHandle, Repaint};
use braceray_core::nav::{Container, NavCache, Span};
use braceray_core::search::{Match, SearchNav};
use braceray_core::table::{Discovery, discover_columns};
use braceray_core::{CancelToken, Document, Error};

use crate::copy_job::{CopyState, SaveTarget, file_name};
use crate::format;
use crate::tree_view::{Source, navigator};

/// What an export dialog writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportWhat {
    /// The search or JSONPath results (results header "Export…").
    Results,
    /// The selected value (tree menu "Export value…").
    Value,
    /// The selected array as CSV (tree menu "Export as CSV…").
    Csv,
    /// The table's current level as CSV, in its column order and sort (table strip).
    TableCsv,
}

/// What the dialog exports, with what the worker needs to read it.
pub enum Subject {
    /// Every match of a finished search (stored ones, then beyond the cap).
    Results {
        /// The search's results.
        nav: SearchNav,
        /// Text search or JSONPath.
        found: Found,
        /// Exact match count.
        count: u64,
    },
    /// One value.
    Value(Span),
    /// An array (or the JSON Lines records) as CSV.
    Csv {
        /// The array.
        array: Container,
        /// Display row → element (a table's sort and filter); `None`: every element.
        rows: Option<Arc<Vec<u32>>>,
        /// The columns come from the table (no discovery, no "Scan all").
        from_table: bool,
    },
}

/// One column in the CSV dialog: ticked columns are written, in list order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnChoice {
    /// The column.
    pub column: CsvColumn,
    /// Written when ticked.
    pub on: bool,
}

/// An open export dialog.
pub struct ExportDialog {
    /// What it exports.
    pub subject: Subject,
    /// JSON options (results); `json.style` is also the value export's formatting.
    pub json: JsonOptions,
    /// CSV options.
    pub csv: CsvOptions,
    /// Nested objects as JSON text or flattened one level.
    pub nested: Nested,
    /// Find columns in every element instead of a sample.
    pub scan_all: bool,
    /// CSV columns, in order.
    pub columns: Vec<ColumnChoice>,
    /// Column discovery running.
    discovery: Option<JobHandle<(), Vec<CsvColumn>>>,
    /// Why the dialog can't export (shown in it).
    pub error: Option<String>,
    doc: Arc<Document>,
    source: Source,
    cache: Arc<NavCache>,
    /// Default file name (without extension) and folder of the save dialog.
    stem: String,
}

impl std::fmt::Debug for ExportDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportDialog")
            .field("title", &self.title())
            .field("columns", &self.columns.len())
            .finish_non_exhaustive()
    }
}

impl ExportDialog {
    /// A dialog for `subject` over a tree's or table's shared navigator parts.
    pub fn new(
        subject: Subject,
        shared: (Arc<Document>, Source, Arc<NavCache>),
        json: JsonOptions,
        columns: Option<Vec<CsvColumn>>,
        repaint: &Repaint,
    ) -> Self {
        let (doc, source, cache) = shared;
        let stem = doc
            .path()
            .file_stem()
            .map_or_else(|| "export".to_owned(), |s| s.to_string_lossy().into_owned());
        let mut d = ExportDialog {
            subject,
            json,
            csv: CsvOptions::default(),
            nested: Nested::Json,
            scan_all: false,
            columns: columns
                .unwrap_or_default()
                .into_iter()
                .map(|column| ColumnChoice { column, on: true })
                .collect(),
            discovery: None,
            error: None,
            doc,
            source,
            cache,
            stem,
        };
        if matches!(
            d.subject,
            Subject::Csv {
                from_table: false,
                ..
            }
        ) {
            d.discover(repaint);
        }
        d
    }

    /// Dialog title.
    pub fn title(&self) -> &'static str {
        match self.subject {
            Subject::Results { .. } => "Export results",
            Subject::Value(_) => "Export value",
            Subject::Csv { .. } => "Export as CSV",
        }
    }

    /// `true` for a CSV export.
    pub fn is_csv(&self) -> bool {
        matches!(self.subject, Subject::Csv { .. })
    }

    /// `true` when the CSV columns come from a sample of the elements (offer "Scan all").
    pub fn can_scan_all(&self) -> bool {
        matches!(
            self.subject,
            Subject::Csv {
                from_table: false,
                ..
            }
        )
    }

    /// (Re)finds the columns on a worker: a sample, or every element with `scan_all`.
    pub fn discover(&mut self, repaint: &Repaint) {
        let Subject::Csv { array, .. } = self.subject else {
            return;
        };
        let (doc, source, cache) = (
            Arc::clone(&self.doc),
            self.source.clone(),
            Arc::clone(&self.cache),
        );
        let mode = if self.scan_all {
            Discovery::Full
        } else {
            Discovery::Sample
        };
        self.discovery = Some(JobHandle::spawn(
            "export-columns",
            0,
            repaint.clone(),
            move |ctx| {
                let nav = navigator(&doc, &source, &cache);
                let cols = discover_columns(&nav, &array, mode, ctx.cancel(), ctx.progress())?;
                Ok(CsvColumn::from_table(&cols, &cols.display_order()))
            },
        ));
    }

    /// Column discovery progress while it runs.
    pub fn discovering(&self) -> Option<f32> {
        self.discovery.as_ref().map(|j| j.progress().fraction())
    }

    /// Every frame: takes finished column discovery (keeps the user's unticked columns
    /// unticked).
    pub fn poll(&mut self) {
        let Some(job) = self.discovery.as_mut() else {
            return;
        };
        match job.try_recv() {
            Some(JobEvent::Done(cols)) => {
                let off: Vec<CsvColumn> = self
                    .columns
                    .iter()
                    .filter(|c| !c.on)
                    .map(|c| c.column.clone())
                    .collect();
                self.columns = cols
                    .into_iter()
                    .map(|column| ColumnChoice {
                        on: !off.contains(&column),
                        column,
                    })
                    .collect();
                self.discovery = None;
            }
            Some(JobEvent::Failed(e)) => {
                self.error = Some(e.to_string());
                self.discovery = None;
            }
            Some(JobEvent::Cancelled) => self.discovery = None,
            Some(JobEvent::Partial(())) | None => {}
        }
    }

    /// Why "Export…" is disabled, if it is.
    pub fn blocked(&self) -> Option<&'static str> {
        if self.discovery.is_some() {
            return Some("Finding columns…");
        }
        if self.is_csv() && !self.columns.iter().any(|c| c.on) {
            return Some("Tick at least one column");
        }
        None
    }

    /// Moves column `i` up (`-1`) or down (`1`).
    pub fn move_column(&mut self, i: usize, by: isize) {
        let j = i.checked_add_signed(by).filter(|&j| j < self.columns.len());
        if let Some(j) = j {
            self.columns.swap(i, j);
        }
    }

    /// The save dialog's suggested file name.
    pub fn file_name(&self) -> String {
        match &self.subject {
            Subject::Results { .. } if self.json.layout == JsonLayout::Lines => {
                format!("{}-results.jsonl", self.stem)
            }
            Subject::Results { .. } => format!("{}-results.json", self.stem),
            Subject::Value(_) => format!("{}-value.json", self.stem),
            Subject::Csv { .. } => format!("{}.csv", self.stem),
        }
    }

    /// Starts the export as `copy`'s job: the save dialog (or `fixed`, in UI tests), then
    /// the file on a worker. Consumes the dialog.
    pub fn start(self, copy: &mut CopyState, fixed: Option<&Path>, repaint: &Repaint) {
        let (title, filter): (&str, (&str, &[&str])) = match &self.subject {
            Subject::Csv { .. } => ("Export as CSV", ("CSV", &["csv"])),
            Subject::Results { .. } if self.json.layout == JsonLayout::Lines => {
                ("Export results", ("JSON Lines", &["jsonl", "ndjson"]))
            }
            _ => (self.title(), ("JSON", &["json"])),
        };
        let dir = self.doc.path().parent().map(Path::to_path_buf);
        let target = SaveTarget::new(fixed, title, &self.file_name(), filter, dir.as_deref());
        let ExportDialog {
            subject,
            json,
            csv,
            nested,
            scan_all,
            columns,
            doc,
            source,
            cache,
            ..
        } = self;
        match subject {
            Subject::Value(span) => copy.export_value(&doc, span, json.style, target, repaint),
            Subject::Results { nav, found, .. } => {
                copy.export_file(target, repaint, move |path, cancel, progress| {
                    let tree_nav = navigator(&doc, &source, &cache);
                    let t = Instant::now();
                    let sum = write_file(path, &[doc.path()], |w| {
                        write_results(
                            &tree_nav,
                            all_matches(&nav, cancel),
                            found,
                            &json,
                            w,
                            path,
                            cancel,
                            progress,
                        )
                    })?;
                    nav_cancelled(&nav)?;
                    Ok(json_notice(&sum, path, t))
                });
            }
            Subject::Csv { array, rows, .. } => {
                let cols: Vec<CsvColumn> = columns
                    .into_iter()
                    .filter(|c| c.on)
                    .map(|c| c.column)
                    .collect();
                copy.export_file(target, repaint, move |path, cancel, progress| {
                    let nav = navigator(&doc, &source, &cache);
                    let t = Instant::now();
                    let cols = match nested {
                        Nested::Json => cols,
                        Nested::Flatten => {
                            let mode = if scan_all {
                                Discovery::Full
                            } else {
                                Discovery::Sample
                            };
                            flatten_columns(&nav, &array, cols, mode, cancel, progress)?
                        }
                    };
                    let order: Option<Vec<u64>> =
                        rows.map(|r| r.iter().map(|&e| u64::from(e)).collect());
                    let which = order.as_deref().map_or(Rows::All, Rows::Indices);
                    let sum = write_file(path, &[doc.path()], |w| {
                        write_csv(&nav, &array, &cols, which, &csv, w, path, cancel, progress)
                    })?;
                    Ok(csv_notice(&sum, path, t))
                });
            }
        }
    }
}

/// Every match of `nav` in file order: the stored ones, then the ones beyond the cap
/// (found by scanning on from the last one). Stops early when `cancel` is set.
fn all_matches<'a>(
    nav: &'a SearchNav,
    cancel: &'a CancelToken,
) -> impl Iterator<Item = Match> + 'a {
    let mut i = 0usize;
    let mut last: Option<Match> = None;
    let mut beyond = false;
    std::iter::from_fn(move || {
        if cancel.is_cancelled() || nav.is_cancelled() {
            return None;
        }
        let next = if beyond {
            nav.next_after(last?.offset)
        } else {
            match nav.get(i) {
                Some(m) => {
                    i += 1;
                    Some(m)
                }
                None => {
                    beyond = true;
                    last.and_then(|l| nav.next_after(l.offset))
                }
            }
        };
        // `next_after` wraps to the top at the end of the file.
        let next = next.filter(|m| last.is_none_or(|l| m.offset > l.offset));
        last = next.or(last);
        next
    })
}

/// A search cancelled while the export read it (a new query): the file may miss matches.
fn nav_cancelled(nav: &SearchNav) -> Result<(), Error> {
    if nav.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

/// "Exported 1,204 items to x.json in 0.4 s".
fn json_notice(sum: &JsonSummary, path: &Path, started: Instant) -> String {
    let items = plural(sum.items, "item", "items");
    let dropped = sum.matches.saturating_sub(sum.items);
    let same = if dropped > 0 {
        format!(
            " ({} matches in the same {})",
            format::group_digits(dropped),
            if dropped == 1 { "item" } else { "items" }
        )
    } else {
        String::new()
    };
    format!(
        "Exported {items}{same} to {} in {}",
        file_name(path),
        format::duration(started.elapsed())
    )
}

/// "Exported 12,010 rows × 8 columns to x.csv in 1.2 s · 3 skipped · Excel shows …".
fn csv_notice(sum: &CsvSummary, path: &Path, started: Instant) -> String {
    let mut s = format!(
        "Exported {} × {} to {} in {}",
        plural(sum.rows, "row", "rows"),
        plural(sum.columns as u64, "column", "columns"),
        file_name(path),
        format::duration(started.elapsed())
    );
    if sum.skipped > 0 {
        s.push_str(&format!(
            " · {} skipped (not objects)",
            format::group_digits(sum.skipped)
        ));
    }
    if sum.exceeds_excel() {
        s.push_str(&format!(
            " · Excel opens only the first {} rows",
            format::group_digits(EXCEL_MAX_ROWS - 1)
        ));
    }
    s
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        format::group_digits(n),
        if n == 1 { one } else { many }
    )
}

/// The value styles the value and results dialogs offer.
pub const STYLES: [(CopyStyle, &str); 3] = [
    (CopyStyle::Raw, "As in the file"),
    (CopyStyle::Pretty { indent: 2 }, "Pretty"),
    (CopyStyle::Minified, "Minified"),
];

/// The default path of "Convert to UTF-8…": `<stem>.utf8.<ext>` next to `path`.
pub fn utf8_name(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map_or_else(|| "converted".into(), |s| s.to_string_lossy().into_owned());
    let ext = path
        .extension()
        .map_or_else(|| "json".into(), |e| e.to_string_lossy().into_owned());
    path.with_file_name(format!("{stem}.utf8.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_name_keeps_the_extension() {
        assert_eq!(
            utf8_name(Path::new("/d/data.json")),
            Path::new("/d/data.utf8.json")
        );
        assert_eq!(
            utf8_name(Path::new("/d/log.jsonl")),
            Path::new("/d/log.utf8.jsonl")
        );
        assert_eq!(utf8_name(Path::new("/d/x")), Path::new("/d/x.utf8.json"));
    }

    #[test]
    fn notices_say_what_was_written() {
        let t = Instant::now();
        let s = csv_notice(
            &CsvSummary {
                rows: 2_000_000,
                columns: 1,
                skipped: 3,
            },
            Path::new("/x/o.csv"),
            t,
        );
        assert!(
            s.starts_with("Exported 2,000,000 rows × 1 column to o.csv"),
            "{s}"
        );
        assert!(
            s.contains("3 skipped") && s.contains("Excel opens only"),
            "{s}"
        );
        let s = json_notice(
            &JsonSummary {
                items: 1,
                matches: 3,
            },
            Path::new("o.json"),
            t,
        );
        assert!(
            s.starts_with("Exported 1 item (2 matches in the same items) to o.json"),
            "{s}"
        );
    }
}
