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

/// Suffix of the temporary files exports write before renaming them.
pub const PART_SUFFIX: &str = ".braceray-part";

/// `true` for a temporary file [`write_file`] creates (`<name>.<random><n>.braceray-part`
/// next to the target): such files are left behind only by a crash.
///
/// # Example
/// ```
/// use std::path::Path;
/// use braceray_core::export::is_part_file;
///
/// assert!(is_part_file(Path::new("out/data.csv.1a2b3c4d0.braceray-part")));
/// assert!(!is_part_file(Path::new("out/data.csv")));
/// ```
pub fn is_part_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.to_string_lossy().ends_with(PART_SUFFIX))
}

/// Creates a new temporary file next to `target`. `create_new` (O_EXCL) never opens an
/// existing path, so a file or symlink planted under the name can't redirect the write;
/// the name has a random part and is retried on a clash.
fn create_part(target: &Path) -> Result<(PathBuf, File), Error> {
    use std::hash::{BuildHasher, Hasher};
    let seed = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    let name = target.file_name().unwrap_or_default();
    let mut last = None;
    for n in 0..100u32 {
        let mut tmp_name = name.to_os_string();
        tmp_name.push(format!(".{:08x}{n}{PART_SUFFIX}", seed as u32));
        let tmp = target.with_file_name(tmp_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(Error::write(target, e)),
        }
    }
    Err(Error::write(
        target,
        last.unwrap_or_else(|| std::io::ErrorKind::AlreadyExists.into()),
    ))
}

/// Writes a file safely: refuses a `target` that is one of `sources` (files being read:
/// they are memory-mapped), runs `write` on a buffered new temporary file next to
/// `target` (see [`is_part_file`]), flushes it and renames it to `target`. On any error (including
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
    let (tmp, file) = create_part(target)?;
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
        assert_eq!(leftovers(dir.path()), 0);
    }

    /// Temporary files left in `dir`.
    fn leftovers(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .unwrap()
            .filter(|e| is_part_file(&e.as_ref().unwrap().path()))
            .count()
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_symlink_is_never_written_through() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"keep").unwrap();
        let target = dir.path().join("out.json");
        // Old fixed names and a guess at a new one all point at the victim.
        for name in ["out.json.braceray-part", "out.json.000000000.braceray-part"] {
            std::os::unix::fs::symlink(&victim, dir.path().join(name)).unwrap();
        }
        write_file(&target, &[], |w| {
            w.write_all(b"new").map_err(|e| Error::write(&target, e))
        })
        .unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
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
        assert_eq!(leftovers(dir.path()), 0);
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
