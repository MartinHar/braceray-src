//! Writing a diff to a file: the entries as JSON, or a JSON Patch (RFC 6902) that turns A
//! into B. Both re-run the walk with the stored hashes (fast: equal subtrees are skipped)
//! so every entry is written, not only the stored ones, and values stream from the files.

use std::io::Write;
use std::path::Path;

use super::compare::{Seg, Visitor, walk};
use super::{Diff, DiffKind};
use crate::copy::{CopyStyle, write_to};
use crate::error::Error;
use crate::job::{CancelToken, Progress};
use crate::nav::{Child, Navigator, Span, ValueKind};
use crate::path::{PathFormat, decode_key, push_key};

/// What [`write_export`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    /// A JSON array of `{"kind", "path", "path_b"?, "a"?, "b"?}` objects (paths as
    /// JSONPath; `path_b` when B's path differs, as with key or LCS pairing).
    Json,
    /// A JSON Patch (RFC 6902) array of `add` / `remove` / `replace` operations.
    Patch,
}

/// Writes `diff` (made by [`super::diff`] from `a` and `b`) to `out` in `format`. Returns
/// the number of entries or operations. `path` names the file in write errors;
/// `progress` follows the bytes of A.
///
/// The patch removes array elements from the highest index down, then adds B's from the
/// lowest up, after the changes inside them, so applying it in order gives B. An array
/// whose paired elements are in another order (key pairing) is replaced as a whole.
/// Objects are unordered in JSON Patch, so [`DiffKind::Reordered`] has no operation.
///
/// # Errors
/// [`Error::Write`], [`Error::Cancelled`].
///
/// # Example
/// ```
/// use braceray_core::diff::{diff, write_export, DiffOptions, ExportFormat};
/// use braceray_core::index::{build_bytes, IndexOptions};
/// use braceray_core::nav::Navigator;
/// use braceray_core::{CancelToken, Progress};
///
/// let a = br#"{"n": 1, "list": [1, 2, 3]}"#;
/// let b = br#"{"n": 2, "list": [1], "new": true}"#;
/// let (c, p) = (CancelToken::new(), Progress::default());
/// let ia = build_bytes(a, &IndexOptions::default(), &c, &p)?;
/// let ib = build_bytes(b, &IndexOptions::default(), &c, &p)?;
/// let (na, nb) = (Navigator::new(a, &ia), Navigator::new(b, &ib));
/// let d = diff(&na, &nb, &DiffOptions::default(), &c, &p)?;
///
/// let mut out = Vec::new();
/// write_export(&na, &nb, &d, ExportFormat::Patch, &mut out, "p.json".as_ref(), &c, &p)?;
/// assert_eq!(
///     String::from_utf8(out).unwrap(),
///     "[\n{\"op\":\"replace\",\"path\":\"/n\",\"value\":2},\n\
///      {\"op\":\"remove\",\"path\":\"/list/2\"},\n\
///      {\"op\":\"remove\",\"path\":\"/list/1\"},\n\
///      {\"op\":\"add\",\"path\":\"/new\",\"value\":true}\n]\n"
/// );
/// # Ok::<(), braceray_core::Error>(())
/// ```
#[allow(clippy::too_many_arguments)]
pub fn write_export(
    a: &Navigator<'_>,
    b: &Navigator<'_>,
    diff: &Diff,
    format: ExportFormat,
    out: &mut impl Write,
    path: &Path,
    cancel: &CancelToken,
    progress: &Progress,
) -> Result<u64, Error> {
    progress.reset(a.bytes().len() as u64);
    let mut ex = Exporter {
        a,
        b,
        format,
        out,
        path,
        cancel,
        pa: Vec::new(),
        pb: Vec::new(),
        frames: Vec::new(),
        written: 0,
    };
    ex.raw(b"[")?;
    walk(
        a,
        b,
        &diff.hashes,
        &diff.options,
        &mut ex,
        cancel,
        Some(progress),
    )?;
    ex.raw(if ex.written == 0 { b"]\n" } else { b"\n]\n" })?;
    Ok(ex.written)
}

#[derive(Debug, Clone)]
enum Tok {
    Key(String),
    Index(u64),
}

struct Frame {
    array: bool,
    /// A's tokens of this container (patch paths).
    depth: usize,
    removes: Vec<u64>,
    adds: Vec<(u64, Span)>,
    /// Replaced as a whole (or inside such a container): no operations inside.
    skip: bool,
}

struct Exporter<'e, 'n, W: Write> {
    a: &'e Navigator<'n>,
    b: &'e Navigator<'n>,
    format: ExportFormat,
    out: &'e mut W,
    path: &'e Path,
    cancel: &'e CancelToken,
    /// Path of the current container in A and in B.
    pa: Vec<Tok>,
    pb: Vec<Tok>,
    frames: Vec<Frame>,
    written: u64,
}

/// `(token in A, token in B)` of a pair.
fn tokens(seg: &Seg, a: &[u8], b: &[u8]) -> (Option<Tok>, Option<Tok>) {
    match *seg {
        Seg::Root | Seg::Here => (None, None),
        Seg::Key { left, right } => {
            let name = left
                .map(|k| decode_key(k.slice(a)))
                .or_else(|| right.map(|k| decode_key(k.slice(b))))
                .unwrap_or_default();
            (Some(Tok::Key(name.clone())), Some(Tok::Key(name)))
        }
        Seg::Index { left, right } => (left.map(Tok::Index), right.map(Tok::Index)),
    }
}

fn render(path: &[Tok], extra: Option<&Tok>, format: PathFormat) -> String {
    let mut out = String::new();
    if format == PathFormat::JsonPath {
        out.push('$');
    }
    for t in path.iter().chain(extra) {
        match t {
            Tok::Key(name) => push_key(&mut out, name, format),
            Tok::Index(i) if format == PathFormat::Pointer => {
                out.push('/');
                out.push_str(&i.to_string());
            }
            Tok::Index(i) => {
                out.push('[');
                out.push_str(&i.to_string());
                out.push(']');
            }
        }
    }
    out
}

impl<W: Write> Exporter<'_, '_, W> {
    fn raw(&mut self, s: &[u8]) -> Result<(), Error> {
        self.out.write_all(s).map_err(|source| Error::Write {
            path: self.path.to_path_buf(),
            source,
        })
    }

    fn string(&mut self, s: &str) -> Result<(), Error> {
        let quoted = serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned());
        self.raw(quoted.as_bytes())
    }

    fn value(&mut self, left: bool, span: Span) -> Result<(), Error> {
        let nav = if left { self.a } else { self.b };
        if nav.records().is_some() && span.start == 0 && span.end == nav.bytes().len() as u64 {
            // The JSON Lines root isn't one JSON value: write its records as an array.
            return self.records(left);
        }
        let progress = Progress::default();
        write_to(
            nav.bytes(),
            span,
            CopyStyle::Minified,
            self.out,
            self.path,
            self.cancel,
            &progress,
        )
    }

    fn records(&mut self, left: bool) -> Result<(), Error> {
        let nav = if left { self.a } else { self.b };
        let n = nav.records().map_or(0, |r| r.len());
        self.raw(b"[")?;
        for k in 0..n {
            if k > 0 {
                self.raw(b",")?;
            }
            if let Some(rec) = nav.record(k) {
                self.value(left, rec.value)?;
            }
        }
        self.raw(b"]")
    }

    fn begin(&mut self) -> Result<(), Error> {
        self.raw(if self.written == 0 { b"\n" } else { b",\n" })?;
        self.written += 1;
        Ok(())
    }

    fn op(&mut self, op: &str, path: &str, value: Option<(bool, Span)>) -> Result<(), Error> {
        self.begin()?;
        self.raw(b"{\"op\":")?;
        self.string(op)?;
        self.raw(b",\"path\":")?;
        self.string(path)?;
        if let Some((left, span)) = value {
            self.raw(b",\"value\":")?;
            self.value(left, span)?;
        }
        self.raw(b"}")
    }

    fn skipping(&self) -> bool {
        self.frames.last().is_some_and(|f| f.skip)
    }

    fn json_entry(
        &mut self,
        seg: &Seg,
        kind: DiffKind,
        l: Option<&Child>,
        r: Option<&Child>,
    ) -> Result<(), Error> {
        let (ta, tb) = tokens(seg, self.a.bytes(), self.b.bytes());
        let path_a = l.map(|_| render(&self.pa, ta.as_ref(), PathFormat::JsonPath));
        let path_b = r.map(|_| render(&self.pb, tb.as_ref(), PathFormat::JsonPath));
        self.begin()?;
        self.raw(b"{\"kind\":")?;
        self.string(kind.id())?;
        self.raw(b",\"path\":")?;
        let main = path_a
            .clone()
            .or_else(|| path_b.clone())
            .unwrap_or_default();
        self.string(&main)?;
        if let (Some(_), Some(pb)) = (&path_a, &path_b)
            && *pb != main
        {
            self.raw(b",\"path_b\":")?;
            self.string(pb)?;
        }
        if kind != DiffKind::Reordered {
            if let Some(l) = l {
                self.raw(b",\"a\":")?;
                self.value(true, l.value)?;
            }
            if let Some(r) = r {
                self.raw(b",\"b\":")?;
                self.value(false, r.value)?;
            }
        }
        self.raw(b"}")
    }

    fn patch_entry(&mut self, seg: &Seg, kind: DiffKind, r: Option<&Child>) -> Result<(), Error> {
        if self.skipping() || kind == DiffKind::Reordered {
            return Ok(());
        }
        let (ta, tb) = tokens(seg, self.a.bytes(), self.b.bytes());
        let in_array = matches!(seg, Seg::Index { .. });
        match kind {
            DiffKind::Removed if in_array => {
                if let (Some(f), Some(Tok::Index(i))) = (self.frames.last_mut(), ta) {
                    f.removes.push(i);
                }
            }
            DiffKind::Added if in_array => {
                if let (Some(f), Some(Tok::Index(j)), Some(r)) = (self.frames.last_mut(), tb, r) {
                    f.adds.push((j, r.value));
                }
            }
            DiffKind::Removed => {
                let p = render(&self.pa, ta.as_ref(), PathFormat::Pointer);
                self.op("remove", &p, None)?;
            }
            DiffKind::Added => {
                let p = render(&self.pa, tb.as_ref(), PathFormat::Pointer);
                self.op("add", &p, r.map(|r| (false, r.value)))?;
            }
            DiffKind::Changed | DiffKind::TypeChanged => {
                let p = render(&self.pa, ta.as_ref(), PathFormat::Pointer);
                self.op("replace", &p, r.map(|r| (false, r.value)))?;
            }
            DiffKind::Reordered => {}
        }
        Ok(())
    }
}

impl<W: Write> Visitor for Exporter<'_, '_, W> {
    fn enter(&mut self, seg: &Seg, l: &Child, r: &Child, order_kept: bool) -> Result<(), Error> {
        let (ta, tb) = tokens(seg, self.a.bytes(), self.b.bytes());
        self.pa.extend(ta);
        self.pb.extend(tb);
        let parent_skip = self.skipping();
        let replace = self.format == ExportFormat::Patch && !order_kept && !parent_skip;
        if replace {
            let p = render(&self.pa, None, PathFormat::Pointer);
            self.op("replace", &p, Some((false, r.value)))?;
        }
        self.frames.push(Frame {
            array: matches!(l.kind, ValueKind::Array | ValueKind::Records),
            depth: self.pa.len(),
            removes: Vec::new(),
            adds: Vec::new(),
            skip: parent_skip || replace,
        });
        Ok(())
    }

    fn leave(&mut self) -> Result<(), Error> {
        let Some(mut f) = self.frames.pop() else {
            return Ok(());
        };
        if self.format == ExportFormat::Patch && f.array && !f.skip {
            let base = &self.pa[..f.depth.min(self.pa.len())];
            f.removes.sort_unstable_by(|x, y| y.cmp(x));
            let removes: Vec<String> = f
                .removes
                .iter()
                .map(|&i| render(base, Some(&Tok::Index(i)), PathFormat::Pointer))
                .collect();
            f.adds.sort_unstable_by_key(|&(j, _)| j);
            let adds: Vec<(String, Span)> = f
                .adds
                .iter()
                .map(|&(j, s)| (render(base, Some(&Tok::Index(j)), PathFormat::Pointer), s))
                .collect();
            for p in removes {
                self.op("remove", &p, None)?;
            }
            for (p, s) in adds {
                self.op("add", &p, Some((false, s)))?;
            }
        }
        // Back to the parent container's path (the root has no token).
        let parent_depth = self.frames.last().map_or(0, |p| p.depth);
        self.pa.truncate(parent_depth);
        self.pb.truncate(parent_depth.min(self.pb.len()));
        Ok(())
    }

    fn entry(
        &mut self,
        seg: &Seg,
        kind: DiffKind,
        l: Option<&Child>,
        r: Option<&Child>,
    ) -> Result<(), Error> {
        match self.format {
            ExportFormat::Json => self.json_entry(seg, kind, l, r),
            ExportFormat::Patch => self.patch_entry(seg, kind, r),
        }
    }
}
