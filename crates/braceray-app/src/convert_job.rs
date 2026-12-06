//! "Convert to UTF-8…" on the encoding error screen (step 17, ADR 031): writes a UTF-8
//! copy of a UTF-16 / UTF-32 file on a worker; the tab then opens the copy.

use std::path::{Path, PathBuf};
use std::time::Instant;

use braceray_core::Error;
use braceray_core::export::utf8::{Converted, convert_file};
use braceray_core::job::{JobEvent, JobHandle, Repaint};

use crate::copy_job::{SaveTarget, file_name};
use crate::format;

/// A running or finished conversion of one tab's file.
#[derive(Default)]
pub struct ConvertState {
    job: Option<JobHandle<(), Option<(PathBuf, Converted)>>>,
    started: Option<Instant>,
    /// The last conversion's error or summary (error flag).
    pub message: Option<(String, bool)>,
}

impl std::fmt::Debug for ConvertState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConvertState")
            .field("running", &self.job.is_some())
            .field("message", &self.message)
            .finish()
    }
}

impl ConvertState {
    /// Asks where to save (default `<name>.utf8.json` next to `src`; `fixed` in UI tests)
    /// and converts on a worker.
    pub fn start(&mut self, src: &Path, fixed: Option<&Path>, repaint: &Repaint) {
        if self.job.is_some() {
            return;
        }
        self.message = None;
        self.started = Some(Instant::now());
        let default = crate::export_dialog::utf8_name(src);
        let target = SaveTarget::new(
            fixed,
            "Convert to UTF-8",
            &file_name(&default),
            ("JSON", &["json", "jsonl", "ndjson"]),
            src.parent(),
        );
        let src = src.to_path_buf();
        self.job = Some(JobHandle::spawn(
            "convert-utf8",
            0,
            repaint.clone(),
            move |ctx| {
                let Some(dst) = target.resolve() else {
                    return Ok(None);
                };
                let done = convert_file(&src, &dst, ctx.cancel(), ctx.progress())?;
                Ok(Some((dst, done)))
            },
        ));
    }

    /// Progress while converting.
    pub fn progress(&self) -> Option<f32> {
        self.job.as_ref().map(|j| j.progress().fraction())
    }

    /// Stops the conversion (the partial file is removed).
    pub fn cancel(&mut self) {
        self.job = None; // dropping the handle cancels the job
        self.message = Some(("Conversion stopped.".to_owned(), false));
    }

    /// Every frame: the converted file to open, once done.
    pub fn poll(&mut self) -> Option<PathBuf> {
        let event = self.job.as_mut()?.try_recv()?;
        if !matches!(event, JobEvent::Partial(())) {
            self.job = None;
        }
        match event {
            JobEvent::Done(Some((path, c))) => {
                let mut text = format!(
                    "Converted from {} to {} ({}) in {}",
                    c.encoding.name(),
                    file_name(&path),
                    format::bytes(c.written),
                    format::duration(self.started.map_or_else(Default::default, |t| t.elapsed())),
                );
                if c.replaced > 0 {
                    text.push_str(&format!(
                        " · {} invalid characters replaced with �",
                        format::group_digits(c.replaced)
                    ));
                }
                self.message = Some((text, false));
                Some(path)
            }
            JobEvent::Done(None) | JobEvent::Partial(()) => None,
            JobEvent::Failed(e) => {
                self.message = Some((e.to_string(), true));
                None
            }
            JobEvent::Cancelled => {
                self.message = Some((Error::Cancelled.to_string(), false));
                None
            }
        }
    }
}
