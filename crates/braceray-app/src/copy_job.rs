//! Copying values (step 11): small ones right away, big ones on a worker with progress,
//! the size guard ("This value is 1.2 GB…"), and "Export…" of a value's raw bytes.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use braceray_core::copy::{CopyStyle, render, write_to};
use braceray_core::job::{JobEvent, JobHandle, Repaint};
use braceray_core::nav::Span;
use braceray_core::{CancelToken, Document, Error, Progress};

use crate::format;

/// Values up to this size are copied on the UI thread (≈ 1 ms even pretty).
pub const SYNC_BYTES: u64 = 1 << 20;

/// How long a copy notice ("Copied 12.4 MB") stays.
pub const NOTICE: Duration = Duration::from_millis(2500);

/// Indentation of "Copy formatted".
pub const PRETTY: CopyStyle = CopyStyle::Pretty { indent: 2 };

/// What is copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// A value in some style.
    Value,
    /// A key (decoded, without quotes).
    Key,
    /// A path, in the named format.
    Path(&'static str),
}

/// One copy request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    /// The bytes to copy (a value, or a key with its quotes).
    pub span: Span,
    /// How.
    pub style: CopyStyle,
    /// Value or key (for the notice).
    pub what: What,
}

impl Request {
    /// Size of the source bytes.
    pub fn size(&self) -> u64 {
        self.span.end.saturating_sub(self.span.start)
    }
}

/// A copy waiting for the user: the value is over the copy limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guard {
    /// The request.
    pub request: Request,
    /// The tab's document length when asked (the guard is dropped if it changes).
    pub doc_len: u64,
}

enum Running {
    Copy(JobHandle<(), String>, What),
    /// Writes a file; its result is the notice ("Exported … to …").
    Export(JobHandle<(), Option<String>>),
}

/// How long an export's summary stays in the breadcrumb bar.
pub const EXPORT_NOTICE: Duration = Duration::from_secs(12);

/// Where an export goes: the native save dialog (created on the UI thread, awaited on the
/// worker), or a fixed path (UI tests, see `BracerayApp::save_files_to`).
pub enum SaveTarget {
    /// Ask the user.
    Ask(std::pin::Pin<Box<dyn std::future::Future<Output = Option<rfd::FileHandle>> + Send>>),
    /// This file.
    Fixed(PathBuf),
}

impl SaveTarget {
    /// The save dialog (`dir`: the folder it starts in), or `fixed` when given.
    pub fn new(
        fixed: Option<&Path>,
        title: &str,
        file_name: &str,
        filter: (&str, &[&str]),
        dir: Option<&Path>,
    ) -> Self {
        if let Some(p) = fixed {
            return SaveTarget::Fixed(p.to_path_buf());
        }
        let mut d = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_file_name(file_name)
            .add_filter(filter.0, filter.1);
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        SaveTarget::Ask(Box::pin(d.save_file()))
    }

    /// Waits for the user's choice (`None`: cancelled). Call on a worker.
    pub fn resolve(self) -> Option<PathBuf> {
        match self {
            SaveTarget::Ask(f) => pollster::block_on(f).map(|h| h.path().to_path_buf()),
            SaveTarget::Fixed(p) => Some(p),
        }
    }
}

/// A notice in the breadcrumb bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The text.
    pub text: String,
    /// Shown as an error.
    pub error: bool,
    /// Hidden after this.
    pub until: Instant,
}

/// Copy state of one tab.
#[derive(Default)]
pub struct CopyState {
    running: Option<Running>,
    /// The size question, while open.
    pub guard: Option<Guard>,
    /// The last notice.
    pub notice: Option<Notice>,
}

impl std::fmt::Debug for CopyState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CopyState")
            .field("busy", &self.is_busy())
            .field("guard", &self.guard)
            .field("notice", &self.notice)
            .finish()
    }
}

/// Most bytes a copy of `size` source bytes may produce (pretty output is bigger than its
/// input; deeply nested input much bigger, see `braceray_core::copy`).
pub fn max_output(size: u64) -> usize {
    usize::try_from(size.saturating_mul(3).saturating_add(64 << 20)).unwrap_or(usize::MAX)
}

impl CopyState {
    /// Copies `req` from `doc`: returns the text right away for small values, opens the
    /// guard above `limit` bytes, otherwise starts a worker ([`poll`](Self::poll) returns
    /// its text).
    pub fn request(
        &mut self,
        doc: &Arc<Document>,
        req: Request,
        limit: u64,
        repaint: &Repaint,
    ) -> Option<String> {
        if self.is_busy() {
            self.notify("Another copy is still running.".to_owned(), true);
            return None;
        }
        if req.size() > limit {
            self.guard = Some(Guard {
                request: req,
                doc_len: doc.len(),
            });
            return None;
        }
        self.copy_now(doc, req, repaint)
    }

    /// "Copy anyway" in the guard.
    pub fn copy_anyway(&mut self, doc: &Arc<Document>, repaint: &Repaint) -> Option<String> {
        let guard = self.guard.take()?;
        (guard.doc_len == doc.len())
            .then(|| self.copy_now(doc, guard.request, repaint))
            .flatten()
    }

    fn copy_now(&mut self, doc: &Arc<Document>, req: Request, repaint: &Repaint) -> Option<String> {
        if req.size() <= SYNC_BYTES {
            let max = max_output(req.size());
            return match render(
                doc.bytes(),
                req.span,
                req.style,
                max,
                &CancelToken::new(),
                &Progress::default(),
            ) {
                Ok(text) => {
                    self.copied(&text, req.what);
                    Some(text)
                }
                Err(e) => {
                    self.notify(e.to_string(), true);
                    None
                }
            };
        }
        let doc = Arc::clone(doc);
        let job = JobHandle::spawn("copy-value", req.size(), repaint.clone(), move |ctx| {
            render(
                doc.bytes(),
                req.span,
                req.style,
                max_output(req.size()),
                ctx.cancel(),
                ctx.progress(),
            )
        });
        self.running = Some(Running::Copy(job, req.what));
        None
    }

    /// Runs `work` on a worker and copies the text it returns (a deep path, I-016; table
    /// cells as TSV). `work` gets the job's cancel token (Esc / "Cancel" fire it).
    pub fn spawn_text<F>(&mut self, what: What, repaint: &Repaint, work: F)
    where
        F: FnOnce(&braceray_core::CancelToken) -> Result<String, braceray_core::Error>
            + Send
            + 'static,
    {
        let job = JobHandle::spawn("copy-text", 0, repaint.clone(), move |ctx| {
            work(ctx.cancel())
        });
        self.running = Some(Running::Copy(job, what));
    }

    /// "Export…" in the guard: asks for a file and writes the value's raw bytes on a
    /// worker.
    pub fn export(&mut self, doc: &Arc<Document>, target: Option<&Path>, repaint: &Repaint) {
        let Some(guard) = self.guard.take() else {
            return;
        };
        if guard.doc_len != doc.len() {
            return;
        }
        let save = SaveTarget::new(
            target,
            "Export value",
            "value.json",
            ("JSON", &["json"]),
            doc.path().parent(),
        );
        self.export_value(doc, guard.request.span, CopyStyle::Raw, save, repaint);
    }

    /// Writes `doc[span]` in `style` to a file the user picks, on a worker.
    pub fn export_value(
        &mut self,
        doc: &Arc<Document>,
        span: Span,
        style: CopyStyle,
        target: SaveTarget,
        repaint: &Repaint,
    ) {
        let doc = Arc::clone(doc);
        self.export_file(target, repaint, move |path, cancel, progress| {
            export_to(&doc, span, style, path, cancel, progress)?;
            Ok(format!("Exported to {}", file_name(path)))
        });
    }

    /// Runs an export on a worker: resolves `target`, then `work(path, cancel, progress)`
    /// writes the file and returns the notice shown when it is done. Does nothing while
    /// another copy or export runs (and says so).
    pub fn export_file<F>(&mut self, target: SaveTarget, repaint: &Repaint, work: F)
    where
        F: FnOnce(&Path, &CancelToken, &Progress) -> Result<String, Error> + Send + 'static,
    {
        if self.is_busy() {
            self.notify("Another copy or export is still running.".to_owned(), true);
            return;
        }
        let job = JobHandle::spawn("export", 0, repaint.clone(), move |ctx| {
            let Some(path) = target.resolve() else {
                return Ok(None);
            };
            work(&path, ctx.cancel(), ctx.progress()).map(Some)
        });
        self.running = Some(Running::Export(job));
    }

    /// Cancels a running copy or export.
    pub fn cancel(&mut self) {
        // Dropping a handle cancels its job (an export removes its partial file).
        let text = match self.running.take() {
            Some(Running::Export(_)) => "Export stopped. No file was written.",
            _ => "Copy cancelled.",
        };
        self.notify(text.to_owned(), false);
    }

    /// `true` while a copy or export runs.
    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// Progress of the running job and what it does.
    pub fn progress(&self) -> Option<(f32, &'static str)> {
        match self.running.as_ref()? {
            Running::Copy(j, _) => Some((j.progress().fraction(), "Copying…")),
            Running::Export(j) => Some((j.progress().fraction(), "Exporting…")),
        }
    }

    /// Every frame: returns the text of a finished copy (for the clipboard).
    pub fn poll(&mut self) -> Option<String> {
        if self
            .notice
            .as_ref()
            .is_some_and(|n| Instant::now() >= n.until)
        {
            self.notice = None;
        }
        let failed = match self.running.as_mut()? {
            Running::Copy(job, what) => {
                let what = *what;
                match job.try_recv()? {
                    JobEvent::Done(text) => {
                        self.running = None;
                        self.copied(&text, what);
                        return Some(text);
                    }
                    JobEvent::Failed(e) => Some(e),
                    JobEvent::Cancelled => None,
                    JobEvent::Partial(()) => return None,
                }
            }
            Running::Export(job) => match job.try_recv()? {
                JobEvent::Done(text) => {
                    self.running = None;
                    if let Some(text) = text {
                        self.notify_for(text, false, EXPORT_NOTICE);
                    }
                    return None;
                }
                JobEvent::Failed(e) => Some(e),
                JobEvent::Cancelled => None,
                JobEvent::Partial(()) => return None,
            },
        };
        self.running = None;
        if let Some(e) = failed {
            self.notify_for(e.to_string(), true, EXPORT_NOTICE);
        }
        None
    }

    fn copied(&mut self, text: &str, what: What) {
        let text = match what {
            What::Key => "Copied key".to_owned(),
            What::Value => format!("Copied {}", format::bytes(text.len() as u64)),
            What::Path(label) => format!("Copied {label}"),
        };
        self.notify(text, false);
    }

    /// Shows `text` in the breadcrumb bar for a moment.
    pub fn notify(&mut self, text: String, error: bool) {
        self.notify_for(text, error, NOTICE);
    }

    /// Shows `text` in the breadcrumb bar for `how_long`.
    pub fn notify_for(&mut self, text: String, error: bool, how_long: Duration) {
        self.notice = Some(Notice {
            text,
            error,
            until: Instant::now() + how_long,
        });
    }
}

/// The file name of `path` for messages.
pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Writes `doc[span]` in `style` to `path` through a temporary file (see
/// [`braceray_core::export::write_file`]): nothing is left on failure or cancel, and the
/// open file itself is never overwritten.
pub fn export_to(
    doc: &Document,
    span: Span,
    style: CopyStyle,
    path: &Path,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<(), Error> {
    braceray_core::export::write_file(path, &[doc.path()], |w| {
        write_to(doc.bytes(), span, style, w, path, cancel, progress)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(bytes: &[u8]) -> (tempfile::TempDir, Arc<Document>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d.json");
        std::fs::write(&path, bytes).unwrap();
        let d = Document::open(&path).unwrap();
        (dir, d)
    }

    fn span(s: u64, e: u64) -> Span {
        Span { start: s, end: e }
    }

    #[test]
    fn small_values_copy_now_big_ones_ask() {
        let (_dir, d) = doc(br#"{"k": [1, 2], "s": "a\tb"}"#);
        let repaint = braceray_core::job::no_repaint();
        let mut c = CopyState::default();
        let req = Request {
            span: span(6, 12),
            style: CopyStyle::Minified,
            what: What::Value,
        };
        assert_eq!(c.request(&d, req, 100, &repaint).as_deref(), Some("[1,2]"));
        assert_eq!(c.notice.as_ref().unwrap().text, "Copied 5 B");
        // Over the limit: the guard opens; "Copy anyway" copies.
        assert_eq!(c.request(&d, req, 5, &repaint), None);
        assert_eq!(c.guard.unwrap().request, req);
        assert_eq!(c.copy_anyway(&d, &repaint).as_deref(), Some("[1,2]"));
        assert!(c.guard.is_none());
        // A key, decoded.
        let key = Request {
            span: span(19, 25),
            style: CopyStyle::StringContents,
            what: What::Key,
        };
        assert_eq!(c.request(&d, key, 100, &repaint).as_deref(), Some("a\tb"));
        assert_eq!(c.notice.as_ref().unwrap().text, "Copied key");
    }

    #[test]
    fn guard_is_dropped_when_the_document_changed() {
        let (_dir, d) = doc(b"[1, 2, 3]");
        let (_dir2, other) = doc(b"[1, 2, 3, 4]");
        let repaint = braceray_core::job::no_repaint();
        let mut c = CopyState::default();
        let req = Request {
            span: span(0, 9),
            style: CopyStyle::Raw,
            what: What::Value,
        };
        assert_eq!(c.request(&d, req, 1, &repaint), None);
        assert_eq!(c.copy_anyway(&other, &repaint), None);
        assert!(c.guard.is_none());
    }

    #[test]
    fn big_values_copy_on_a_worker_and_cancel() {
        let mut bytes = b"[\"".to_vec();
        bytes.extend(std::iter::repeat_n(b'x', 2 * SYNC_BYTES as usize));
        bytes.extend_from_slice(b"\"]");
        let (_dir, d) = doc(&bytes);
        let repaint = braceray_core::job::no_repaint();
        let mut c = CopyState::default();
        let req = Request {
            span: span(1, bytes.len() as u64 - 1),
            style: CopyStyle::StringContents,
            what: What::Value,
        };
        assert_eq!(c.request(&d, req, u64::MAX, &repaint), None);
        assert!(c.is_busy());
        // A second copy waits for the first.
        assert_eq!(c.request(&d, req, u64::MAX, &repaint), None);
        assert!(c.notice.as_ref().unwrap().error);
        let start = Instant::now();
        let text = loop {
            if let Some(t) = c.poll() {
                break t;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(text.len(), 2 * SYNC_BYTES as usize);
        assert!(!c.is_busy());
        assert!(c.request(&d, req, u64::MAX, &repaint).is_none());
        c.cancel();
        assert!(!c.is_busy());
        assert_eq!(c.poll(), None);
    }

    #[test]
    fn export_writes_the_raw_bytes_and_cleans_up() {
        let (dir, d) = doc(br#"{"a": [1,  2]}"#);
        let out = dir.path().join("out.json");
        let (cancel, progress) = (CancelToken::new(), Progress::default());
        export_to(&d, span(6, 13), CopyStyle::Raw, &out, &cancel, &progress).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"[1,  2]");
        // Cancelled: no partial file left.
        let cancelled = CancelToken::new();
        cancelled.cancel();
        let out2 = dir.path().join("out2.json");
        let r = export_to(
            &d,
            span(0, 14),
            CopyStyle::Raw,
            &out2,
            &cancelled,
            &progress,
        );
        assert!(matches!(r, Err(Error::Cancelled)));
        assert!(!out2.exists());
        // A path that can't be created names the file.
        let bad = dir.path().join("missing/dir/x.json");
        let e = export_to(&d, span(0, 14), CopyStyle::Raw, &bad, &cancel, &progress).unwrap_err();
        assert!(e.to_string().contains("x.json"), "{e}");
        // Never over the open file.
        let e = export_to(
            &d,
            span(6, 13),
            CopyStyle::Raw,
            d.path(),
            &cancel,
            &progress,
        )
        .unwrap_err();
        assert!(matches!(e, Error::WouldOverwriteSource { .. }), "{e}");
        assert_eq!(std::fs::read(d.path()).unwrap(), br#"{"a": [1,  2]}"#);
    }
}
