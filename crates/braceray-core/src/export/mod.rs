//! Getting data out (step 17): search or JSONPath results as JSON ([`json`]), arrays of
//! objects as CSV ([`csv`]), and UTF-16 / UTF-32 files converted to UTF-8 ([`utf8`]).
//!
//! Every exporter streams from the mapped file into a [`BufWriter`] and writes through
//! [`write_file`]: the output goes to a temporary file next to the target, which is
//! renamed over the target only when everything was written. A cancelled or failed export
//! leaves nothing behind, and a full disk gives [`Error::DiskFull`].

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::error::Error;

pub mod csv;
pub mod json;
pub mod utf8;

/// Buffer between the exporters and the file (16 MiB: few, large writes).
pub const WRITE_BUFFER: usize = 16 << 20;

/// Suffix of the temporary file an export writes before it is renamed.
pub const PART_SUFFIX: &str = ".braceray-part";

/// The temporary file [`write_file`] writes for `target`: `<name>.braceray-part` in the
/// same folder (same volume, so the final rename is atomic).
///
/// # Example
/// ```
/// use std::path::Path;
/// use braceray_core::export::part_path;
///
/// assert_eq!(part_path(Path::new("out/data.csv")), Path::new("out/data.csv.braceray-part"));
/// ```
pub fn part_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(PART_SUFFIX);
    target.with_file_name(name)
}

/// Writes a file safely: refuses a `target` that is one of `sources` (files being read:
/// they are memory-mapped), runs `write` on a buffered temporary file next to `target`
/// ([`part_path`]), flushes it and renames it to `target`. On any error (including
/// [`Error::Cancelled`] from `write`) the temporary file is removed and `target` is left
/// as it was.
///
/// # Errors
/// [`Error::WouldOverwriteSource`], [`Error::Write`] / [`Error::DiskFull`] for I/O, or
/// whatever `write` returns.
///
/// # Example
/// ```
/// use std::io::Write;
/// use braceray_core::export::write_file;
/// use braceray_core::Error;
///
/// let dir = tempfile::tempdir()?;
/// let target = dir.path().join("out.json");
/// let n = write_file(&target, &[], |w| {
///     w.write_all(b"[1, 2]").map_err(|e| Error::write(&target, e))?;
///     Ok(2)
/// })?;
/// assert_eq!(n, 2);
/// assert_eq!(std::fs::read(&target)?, b"[1, 2]");
///
/// // A failing writer leaves nothing.
/// let other = dir.path().join("other.json");
/// let r: Result<(), _> = write_file(&other, &[], |_| Err(Error::Cancelled));
/// assert!(r.is_err() && !other.exists());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn write_file<T>(
    target: &Path,
    sources: &[&Path],
    write: impl FnOnce(&mut BufWriter<File>) -> Result<T, Error>,
) -> Result<T, Error> {
    let key = canonical(target);
    if sources.iter().any(|s| canonical(s) == key) {
        return Err(Error::WouldOverwriteSource {
            path: target.to_path_buf(),
        });
    }
    let tmp = part_path(target);
    let file = File::create(&tmp).map_err(|e| Error::write(target, e))?;
    let mut w = BufWriter::with_capacity(WRITE_BUFFER, file);
    let result = write(&mut w).and_then(|value| {
        w.flush().map_err(|e| Error::write(target, e))?;
        Ok(value)
    });
    // Close the file before renaming or removing it (Windows needs that).
    drop(w);
    match result {
        Ok(value) => match std::fs::rename(&tmp, target) {
            Ok(()) => Ok(value),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(Error::write(target, e))
            }
        },
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Fails with [`Error::NotEnoughSpace`] when the disk holding `target` has less than
/// `needed` bytes free. Passes when the free space can't be read (the write will report a
/// full disk anyway).
///
/// # Errors
/// [`Error::NotEnoughSpace`].
///
/// # Example
/// ```
/// use braceray_core::export::check_free_space;
///
/// let dir = tempfile::tempdir()?;
/// let target = dir.path().join("big.json");
/// check_free_space(&target, 1)?;
/// assert!(check_free_space(&target, u64::MAX).is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn check_free_space(target: &Path, needed: u64) -> Result<(), Error> {
    let dir = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    match fs4::available_space(dir) {
        Ok(available) if available < needed => Err(Error::NotEnoughSpace {
            path: target.to_path_buf(),
            needed,
            available,
        }),
        _ => Ok(()),
    }
}

/// Canonical form of `path` for comparing files (the path itself when it doesn't exist).
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_replace_a_source() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.json");
        std::fs::write(&src, b"[1]").unwrap();
        // Another spelling of the same file.
        let alias = dir.path().join(".").join("a.json");
        let r = write_file(&alias, &[&src], |_| Ok(()));
        assert!(matches!(r, Err(Error::WouldOverwriteSource { .. })));
        assert_eq!(std::fs::read(&src).unwrap(), b"[1]");
        assert!(!part_path(&src).exists());
    }

    #[test]
    fn a_failed_write_keeps_the_old_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("out.json");
        std::fs::write(&target, b"old").unwrap();
        let r: Result<(), Error> = write_file(&target, &[], |w| {
            w.write_all(b"half").unwrap();
            Err(Error::Cancelled)
        });
        assert!(matches!(r, Err(Error::Cancelled)));
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert!(!part_path(&target).exists());
        // A successful write replaces it.
        write_file(&target, &[], |w| {
            w.write_all(b"new").map_err(|e| Error::write(&target, e))
        })
        .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }

    #[test]
    fn a_missing_folder_is_a_write_error() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("no").join("out.json");
        let r = write_file(&target, &[], |_| Ok(()));
        assert!(matches!(r, Err(Error::Write { .. })));
    }
}
