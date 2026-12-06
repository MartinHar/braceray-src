//! "Export…" of a diff: the entries as JSON, or a JSON Patch, written on a worker to a
//! temporary file next to the target and renamed when complete (a stopped or failed
//! export leaves nothing). Never over one of the compared files: they are mapped.

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use braceray_core::Error;
use braceray_core::diff::{ExportFormat, write_export};
use braceray_core::job::{JobEvent, JobHandle, Repaint};
use braceray_core::nav::Navigator;

use super::Outcome;
use crate::format;

/// A running export.
#[derive(Default)]
pub struct ExportState {
    job: Option<JobHandle<(), Option<(PathBuf, u64)>>>,
}

impl ExportState {
    /// `true` while it runs (or its file dialog is open).
    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    /// Fraction written.
    pub fn progress(&self) -> Option<f32> {
        self.job.as_ref().map(|j| j.progress().fraction())
    }

    /// Stops it.
    pub fn cancel(&mut self) {
        self.job = None;
    }

    /// Asks for a file (the dialog is created here, on the UI thread) and writes the
    /// export on a worker.
    pub fn start(&mut self, outcome: &Arc<Outcome>, format: ExportFormat, repaint: &Repaint) {
        if self.job.is_some() {
            return;
        }
        let (title, name) = match format {
            ExportFormat::Json => ("Export differences", "differences.json"),
            ExportFormat::Patch => ("Export JSON Patch", "patch.json"),
        };
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_file_name(name)
            .add_filter("JSON", &["json"])
            .save_file();
        let outcome = Arc::clone(outcome);
        self.job = Some(JobHandle::spawn(
            "diff-export",
            0,
            repaint.clone(),
            move |ctx| {
                let Some(file) = pollster::block_on(dialog) else {
                    return Ok(None);
                };
                let path = file.path().to_path_buf();
                let n = export_to(&outcome, format, &path, ctx.cancel(), ctx.progress())?;
                Ok(Some((path, n)))
            },
        ));
    }

    /// Every frame: the notice of a finished export (`text`, `is_error`).
    pub fn poll(&mut self) -> Option<(String, bool)> {
        let event = self.job.as_mut()?.try_recv()?;
        self.job = None;
        match event {
            JobEvent::Done(Some((path, n))) => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                Some((format!("Exported {} to {name}.", plural(n)), false))
            }
            JobEvent::Failed(e) => Some((e.to_string(), true)),
            _ => None,
        }
    }
}

fn plural(n: u64) -> String {
    if n == 1 {
        "1 entry".to_owned()
    } else {
        format!("{} entries", format::group_digits(n))
    }
}

/// Writes the export of `outcome` to `path` (see the module docs). Returns the number of
/// entries or operations.
///
/// # Errors
/// Writing over a compared file, I/O errors, [`Error::Cancelled`].
pub fn export_to(
    outcome: &Outcome,
    format: ExportFormat,
    path: &Path,
    cancel: &braceray_core::CancelToken,
    progress: &braceray_core::Progress,
) -> Result<u64, Error> {
    let target = crate::tab::canonical_key(path);
    if outcome
        .docs
        .iter()
        .any(|d| crate::tab::canonical_key(d.path()) == target)
    {
        return Err(Error::NotComparable {
            message: "the export can't replace one of the compared files. Choose another name."
                .to_owned(),
        });
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".braceray-part");
    let tmp = path.with_file_name(tmp_name);
    let io = |source| Error::Write {
        path: path.to_path_buf(),
        source,
    };
    let file = std::fs::File::create(&tmp).map_err(io)?;
    let mut w = BufWriter::with_capacity(1 << 20, file);
    let na = Navigator::new(outcome.docs[0].bytes(), &outcome.indexes[0]);
    let nb = Navigator::new(outcome.docs[1].bytes(), &outcome.indexes[1]);
    let result = write_export(
        &na,
        &nb,
        &outcome.diff,
        format,
        &mut w,
        path,
        cancel,
        progress,
    )
    .and_then(|n| {
        w.flush().map_err(io)?;
        Ok(n)
    });
    drop(w);
    match result {
        Ok(n) => {
            std::fs::rename(&tmp, path).map_err(io)?;
            Ok(n)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}
